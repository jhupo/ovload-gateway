//! Gemini model discovery, quota windows, and credit eligibility.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use chrono::{DateTime, Utc};
use secrecy::SecretString;
use serde_json::{Value, json};

use super::rpc::{RpcFailure, cloudcode_post, read_json};
use crate::transport::catalog::{GeminiCatalogSnapshot, split_thinking_effort_suffix};

#[derive(Debug, Clone, PartialEq)]
pub struct GeminiQuotaWindowSample {
    pub key: String,
    pub label: String,
    pub limit_id: Option<String>,
    pub window_seconds: Option<i64>,
    pub used_percent: Option<f64>,
    pub reset_at: Option<DateTime<Utc>>,
    pub limit_reached: bool,
}

const FIVE_HOUR_SECONDS: i64 = 18_000;
const SEVEN_DAY_SECONDS: i64 = 604_800;

/// Group Antigravity model quotas into shared Gemini and Claude/GPT pools,
/// excluding internal `tab_*` preview models.
pub fn aggregate_quota_pool_samples(
    samples: &[GeminiQuotaWindowSample],
    reference_time: DateTime<Utc>,
) -> Vec<GeminiQuotaWindowSample> {
    let mut pools: BTreeMap<(u8, String, i64), GeminiQuotaWindowSample> = BTreeMap::new();
    let mut grouped = BTreeMap::new();
    for sample in samples {
        if sample.key.starts_with("summary/") && sample.limit_id.is_some() {
            grouped.insert(sample.key.clone(), sample.clone());
            continue;
        }
        let Some((order, pool_id, pool_label)) =
            classify_quota_pool(&sample.key, sample.limit_id.as_deref())
        else {
            continue;
        };
        let window_seconds = sample
            .window_seconds
            .or_else(|| infer_window_seconds(sample.reset_at, reference_time))
            .unwrap_or(FIVE_HOUR_SECONDS);
        let duration_tag = if window_seconds >= SEVEN_DAY_SECONDS {
            "7d"
        } else {
            "5h"
        };
        let key = format!("{pool_id}:{duration_tag}");
        let label = format!("{pool_label} ({})", duration_tag.to_ascii_uppercase());
        pools
            .entry((order, pool_id.to_owned(), window_seconds))
            .and_modify(|existing| {
                if let Some(used) = sample.used_percent {
                    existing.used_percent =
                        Some(existing.used_percent.map_or(used, |prev| prev.max(used)));
                }
                if let Some(reset) = sample.reset_at {
                    existing.reset_at =
                        Some(existing.reset_at.map_or(reset, |prev| prev.min(reset)));
                }
                existing.limit_reached |= sample.limit_reached;
            })
            .or_insert_with(|| GeminiQuotaWindowSample {
                key,
                label,
                limit_id: Some(pool_id.to_owned()),
                window_seconds: Some(window_seconds),
                used_percent: sample.used_percent,
                reset_at: sample.reset_at,
                limit_reached: sample.limit_reached,
            });
    }
    // Summary buckets carry explicit group identity and duration. Keep them intact,
    // including when this function runs again while reading a persisted observation.
    for bucket in grouped.values() {
        let pool = match bucket.limit_id.as_deref() {
            Some("gemini") => (0, "gemini"),
            Some("3p" | "claude" | "claude_gpt") => (1, "claude_gpt"),
            _ => continue,
        };
        if let Some(seconds) = bucket.window_seconds {
            pools.remove(&(pool.0, pool.1.to_owned(), seconds));
        }
    }
    pools.into_values().chain(grouped.into_values()).collect()
}

fn classify_quota_pool(
    key: &str,
    limit_id: Option<&str>,
) -> Option<(u8, &'static str, &'static str)> {
    let candidate = limit_id.unwrap_or(key).to_ascii_lowercase();
    if candidate.starts_with("tab_") {
        return None;
    }
    if candidate == "gemini" || candidate.starts_with("gemini") {
        return Some((0, "gemini", "Gemini"));
    }
    if candidate == "claude_gpt" || candidate.starts_with("claude") || candidate.starts_with("gpt")
    {
        return Some((1, "claude_gpt", "Claude / GPT"));
    }
    None
}

fn infer_window_seconds(
    reset_at: Option<DateTime<Utc>>,
    reference_time: DateTime<Utc>,
) -> Option<i64> {
    let reset = reset_at?;
    let delta = reset.signed_duration_since(reference_time).num_seconds();
    if delta > 86_400 {
        Some(SEVEN_DAY_SECONDS)
    } else {
        Some(FIVE_HOUR_SECONDS)
    }
}

#[derive(Debug, Clone, Default)]
pub struct GeminiQuotaSyncResult {
    pub catalog: GeminiCatalogSnapshot,
    pub(crate) http_status: u16,
    pub discovered_models: Vec<String>,
    pub(crate) decisions: Vec<ModelDecision>,
    pub(crate) unrecognized_fields: BTreeSet<&'static str>,
    /// Aggregated upstream quota windows.
    pub quota_windows: Vec<GeminiQuotaWindowSample>,
    pub google_one_ai_credits_available: bool,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct AvailableModelsResponse {
    models: BTreeMap<String, RawModel>,
    #[serde(default)]
    grouped_models: BTreeMap<String, GroupedModel>,
    #[serde(default)]
    agent_model_sorts: Vec<AgentModelSort>,
    #[serde(default)]
    image_generation_model_ids: Vec<String>,
    #[serde(default)]
    tiered_model_ids: BTreeMap<String, TierSelection>,
}

#[derive(Default, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Visibility {
    disabled: bool,
    is_disabled: bool,
    is_internal: bool,
    internal: bool,
    hidden: bool,
    is_hidden: bool,
    is_visible: Option<bool>,
}

impl Visibility {
    fn exclusion(&self) -> Option<&'static str> {
        if self.disabled || self.is_disabled {
            Some("disabled")
        } else if self.internal || self.is_internal {
            Some("internal")
        } else if self.hidden || self.is_hidden || self.is_visible == Some(false) {
            Some("hidden")
        } else {
            None
        }
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawModel {
    #[serde(rename = "model")]
    model_enum: Option<String>,
    #[serde(default)]
    supports_thinking: bool,
    max_output_tokens: Option<u32>,
    display_name: Option<String>,
    label: Option<String>,
    quota_info: Option<serde_json::Map<String, Value>>,
    quota_group_id: Option<String>,
    thinking_level: Option<Value>,
    #[serde(default)]
    supported_output_modalities: Vec<String>,
    #[serde(flatten)]
    visibility: Visibility,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct GroupedModel {
    display_name: Option<String>,
    #[serde(default)]
    supported_thinking_levels: Vec<ThinkingLevel>,
    #[serde(flatten)]
    visibility: Visibility,
    #[serde(flatten)]
    extra: BTreeMap<String, serde::de::IgnoredAny>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct ThinkingLevel {
    thinking_suffix: Option<String>,
    thinking_display_name: Option<String>,
    #[serde(flatten)]
    visibility: Visibility,
}

#[derive(serde::Deserialize)]
struct AgentModelSort {
    groups: Vec<SortGroup>,
    #[serde(rename = "displayName")]
    display_name: Option<String>,
    #[serde(flatten)]
    visibility: Visibility,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct SortGroup {
    model_ids: Vec<String>,
    display_name: Option<String>,
    #[serde(flatten)]
    visibility: Visibility,
}

#[derive(serde::Deserialize)]
#[serde(untagged)]
enum TierSelection {
    Candidates(Vec<String>),
    Explicit {
        #[serde(rename = "requestableModelId")]
        requestable: String,
        #[serde(rename = "modelIds", default)]
        candidates: Vec<String>,
        #[serde(flatten)]
        visibility: Visibility,
    },
    Unknown(serde::de::IgnoredAny),
}

#[derive(Debug, Default, Clone, serde::Serialize)]
pub(crate) struct ModelDecision {
    id: String,
    display_name: Option<String>,
    sources: BTreeSet<&'static str>,
    sort_order: Option<usize>,
    sort_labels: BTreeSet<String>,
    tiered_candidates: Vec<String>,
    pricing_parent: Option<String>,
    thinking_level: Option<String>,
    quota_group: Option<String>,
    operations: Vec<&'static str>,
    reason: &'static str,
    #[serde(skip)]
    visible_generation_candidate: bool,
    #[serde(skip)]
    families: BTreeSet<(String, String)>,
    #[serde(skip)]
    selection_exclusion: Option<&'static str>,
}

impl ModelDecision {
    fn generation_source(&mut self, source: &'static str, visible: bool) {
        self.sources.insert(source);
        self.visible_generation_candidate |= visible;
    }
}

impl AvailableModelsResponse {
    fn qualify(
        &self,
    ) -> (
        GeminiCatalogSnapshot,
        Vec<ModelDecision>,
        BTreeSet<&'static str>,
    ) {
        let mut rows = BTreeMap::<String, ModelDecision>::new();
        let mut unrecognized = BTreeSet::new();
        for (id, raw) in &self.models {
            let row = rows.entry(id.clone()).or_default();
            row.sources.insert("models");
            row.display_name = self.model_display_name(id, raw);
            if let Some(level) = &raw.thinking_level {
                match level.as_str().map(str::to_ascii_lowercase).as_deref() {
                    Some("extra_high" | "xhigh") => row.thinking_level = Some("xhigh".into()),
                    Some(name @ ("minimal" | "low" | "medium" | "high" | "max")) => {
                        row.thinking_level = Some(name.to_owned());
                    }
                    _ => {
                        unrecognized.insert("models.thinkingLevel");
                    }
                }
            }
            row.quota_group = raw
                .quota_group_id
                .as_deref()
                .or_else(|| raw.quota_info.as_ref()?.get("quotaGroupId")?.as_str())
                .filter(|name| !name.is_empty() && name.trim() == *name)
                .map(str::to_owned);
        }
        for (id, group) in &self.grouped_models {
            let group_exclusion = group.visibility.exclusion();
            let visible = group_exclusion.is_none();
            if group.supported_thinking_levels.is_empty() {
                let row = rows.entry(id.clone()).or_default();
                row.selection_exclusion = group_exclusion;
                if group.extra.is_empty() {
                    row.generation_source("groupedModels", visible);
                } else {
                    unrecognized.insert("groupedModels");
                    row.sources.insert("groupedModels.unrecognized");
                }
            }
            for level in &group.supported_thinking_levels {
                let Some(suffix) = level
                    .thinking_suffix
                    .as_deref()
                    .filter(|value| !value.is_empty())
                else {
                    unrecognized.insert("groupedModels.supportedThinkingLevels");
                    continue;
                };
                let row = rows.entry(format!("{id}-{suffix}")).or_default();
                let exclusion = group_exclusion.or_else(|| level.visibility.exclusion());
                row.selection_exclusion = row.selection_exclusion.or(exclusion);
                let authorized = exclusion.is_none();
                row.generation_source("groupedModels.supportedThinkingLevels", authorized);
                if authorized {
                    row.families.insert((id.clone(), suffix.to_owned()));
                }
            }
        }
        let mut position = 0;
        for sort in &self.agent_model_sorts {
            for group in &sort.groups {
                let visible =
                    sort.visibility.exclusion().is_none() && group.visibility.exclusion().is_none();
                for id in &group.model_ids {
                    let row = rows.entry(id.clone()).or_default();
                    row.generation_source("agentModelSorts", visible);
                    row.sort_order.get_or_insert(position);
                    row.sort_labels.extend(
                        [&sort.display_name, &group.display_name]
                            .into_iter()
                            .flatten()
                            .cloned(),
                    );
                    position += 1;
                }
            }
        }
        for id in &self.image_generation_model_ids {
            rows.entry(id.clone())
                .or_default()
                .sources
                .insert("imageGenerationModelIds");
        }
        for (tier, selection) in &self.tiered_model_ids {
            let row = rows.entry(tier.clone()).or_default();
            row.sources.insert("tieredModelIds");
            let candidates = match selection {
                TierSelection::Candidates(candidates) => candidates,
                TierSelection::Explicit {
                    requestable,
                    candidates,
                    visibility,
                } => {
                    rows.entry(requestable.clone())
                        .or_default()
                        .generation_source(
                            "tieredModelIds.requestableModelId",
                            visibility.exclusion().is_none(),
                        );
                    candidates
                }
                TierSelection::Unknown(_) => {
                    unrecognized.insert("tieredModelIds");
                    continue;
                }
            };
            rows.get_mut(tier)
                .unwrap()
                .tiered_candidates
                .clone_from(candidates);
            for candidate in candidates {
                rows.entry(candidate.clone())
                    .or_default()
                    .sources
                    .insert("tieredModelIds.candidate");
            }
        }
        let mut selected = Vec::new();
        for (id, row) in &mut rows {
            row.id.clone_from(id);
            if row.families.len() == 1
                && let Some((family, level)) = row.families.pop_first()
            {
                row.pricing_parent = Some(family);
                row.thinking_level = Some(level);
            }
            let raw = self.models.get(id);
            let image_generation = row.sources.contains("imageGenerationModelIds");
            let text_generation = row.visible_generation_candidate
                && (!image_generation
                    || raw.is_some_and(|model| {
                        model
                            .supported_output_modalities
                            .iter()
                            .any(|value| value.eq_ignore_ascii_case("text"))
                    }));
            row.reason = if id.trim() != id || id.is_empty() {
                "invalid_model_id"
            } else if raw.is_none() {
                "missing_raw_model"
            } else if let Some(exclusion) = raw
                .and_then(|model| model.visibility.exclusion())
                .or(row.selection_exclusion)
            {
                exclusion
            } else if text_generation || image_generation {
                if text_generation {
                    row.operations.push("generate");
                }
                if image_generation {
                    row.operations.push("image_generation");
                }
                let family_display_name = row.pricing_parent.as_deref().and_then(|parent| {
                    self.grouped_models
                        .get(parent)
                        .and_then(|group| group.display_name.as_deref())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                });
                selected.push(crate::transport::catalog::GeminiCatalogModel {
                    id: id.clone(),
                    display_name: row.display_name.clone().unwrap_or_else(|| id.clone()),
                    family_display_name,
                    pricing_parent: row.pricing_parent.clone(),
                    thinking_level: row.thinking_level.clone(),
                    quota_group: row.quota_group.clone(),
                    text_generation,
                    count_tokens: text_generation,
                    image_generation,
                    model_enum: raw.and_then(|model| model.model_enum.clone()),
                    supports_thinking: raw.is_some_and(|model| model.supports_thinking),
                    max_output_tokens: raw.and_then(|model| model.max_output_tokens),
                });
                "selectable"
            } else if row.sources.iter().any(|s| {
                matches!(
                    *s,
                    "groupedModels"
                        | "groupedModels.supportedThinkingLevels"
                        | "agentModelSorts"
                        | "tieredModelIds.requestableModelId"
                )
            }) {
                "selection_hidden"
            } else if row.sources.iter().any(|s| s.starts_with("tieredModelIds")) {
                "tiered_indirect"
            } else if row.sources.contains("groupedModels.unrecognized") {
                "unrecognized_selection"
            } else {
                "raw_only"
            };
        }
        (
            GeminiCatalogSnapshot::from_qualified_models(selected),
            rows.into_values().collect(),
            unrecognized,
        )
    }

    fn model_display_name(&self, model_id: &str, info: &RawModel) -> Option<String> {
        let (base, suffix) = split_thinking_effort_suffix(model_id);
        if let Some(group) = self.grouped_models.get(base)
            && let Some(label) = group
                .display_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        {
            if let Some(effort) = suffix {
                if let Some(level) = group
                    .supported_thinking_levels
                    .iter()
                    .find(|level| level.thinking_suffix.as_deref() == Some(effort))
                {
                    let name = level
                        .thinking_display_name
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(effort);
                    return Some(format!("{label} {name}"));
                }
            } else {
                return Some(label.to_owned());
            }
        }
        [info.display_name.as_deref(), info.label.as_deref()]
            .into_iter()
            .flatten()
            .map(str::trim)
            .find(|s| !s.is_empty())
            .map(str::to_owned)
    }
}

/// Fetch Cloud Code models, quota windows, and credit eligibility.
pub async fn fetch_available_models_and_credits(
    client: &reqwest::Client,
    origin: &str,
    access_token: &SecretString,
    project_id: &str,
    catalog_timeout: Option<Duration>,
    deadline: tokio::time::Instant,
    user_agent: &str,
) -> Result<GeminiQuotaSyncResult, RpcFailure> {
    if project_id.trim().is_empty() {
        return Err(
            RpcFailure::new("fetchAvailableModels", None, "project_unavailable").at_origin(origin),
        );
    }
    let url = format!("{origin}/v1internal:fetchAvailableModels");
    let body = json!({ "project": project_id });
    let mut request = cloudcode_post(client, &url, access_token, user_agent, &body);
    if let Some(timeout) = catalog_timeout {
        request = request.timeout(timeout);
    }
    let (http_status, doc): (_, AvailableModelsResponse) =
        read_json("fetchAvailableModels", request.send().await)
            .await
            .map_err(|failure| failure.at_origin(origin))?;

    let (catalog, decisions, unrecognized_fields) = doc.qualify();
    let mut credits = false;
    let mut windows_by_base: BTreeMap<String, GeminiQuotaWindowSample> = BTreeMap::new();

    for (model_id, info) in &doc.models {
        let display_name = doc.model_display_name(model_id, info);

        if let Some(quota) = &info.quota_info {
            if quota.get("creditType").and_then(Value::as_str) == Some("GOOGLE_ONE_AI") {
                credits = true;
            }
            let remaining = quota
                .get("remainingFraction")
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite() && (0.0..=1.0).contains(v));
            let used_percent = quota
                .get("utilization")
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite() && *v >= 0.0)
                .or_else(|| {
                    remaining.map(|v| ((1.0 - v) * 100.0 * 1_000_000.0).round() / 1_000_000.0)
                });
            let reset_at = quota
                .get("resetTime")
                .or_else(|| quota.get("resetAt"))
                .and_then(Value::as_str)
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .map(|dt| dt.with_timezone(&Utc));

            if used_percent.is_some() || reset_at.is_some() {
                let (base_id, _) = split_thinking_effort_suffix(model_id);
                let key = base_id.to_owned();
                let limit_reached =
                    remaining.is_some_and(|r| r <= 0.0) || used_percent.is_some_and(|u| u >= 100.0);
                let window_seconds = quota
                    .get("windowSeconds")
                    .or_else(|| quota.get("limitWindowSeconds"))
                    .and_then(Value::as_i64)
                    .filter(|v| *v > 0);
                windows_by_base
                    .entry(key.clone())
                    .or_insert_with(|| GeminiQuotaWindowSample {
                        key: key.clone(),
                        label: display_name.unwrap_or(key),
                        limit_id: None,
                        window_seconds,
                        used_percent,
                        reset_at,
                        limit_reached,
                    });
            }
        }
    }

    let mut quota_windows: Vec<GeminiQuotaWindowSample> = windows_by_base.into_values().collect();

    // Near the caller's deadline, publish the already-read catalog immediately.
    let quota_timeout = Duration::from_secs(2);
    if deadline.saturating_duration_since(tokio::time::Instant::now())
        > quota_timeout + Duration::from_millis(100)
    {
        // The supplementary quota RPC cannot invalidate a successful catalog read.
        let method = "retrieveUserQuotaSummary";
        let url = format!("{origin}/v1internal:{method}");
        let response = cloudcode_post(client, &url, access_token, user_agent, &body)
            .timeout(quota_timeout)
            .send()
            .await;
        match read_json::<Value>(method, response).await {
            Ok((_, document)) => quota_windows.extend(summary_windows(&document)),
            Err(failure) => failure.at_origin(origin).warn(None),
        }
    }

    let quota_windows = aggregate_quota_pool_samples(&quota_windows, Utc::now());

    Ok(GeminiQuotaSyncResult {
        catalog,
        http_status,
        discovered_models: doc.models.into_keys().collect(),
        decisions,
        unrecognized_fields,
        quota_windows,
        google_one_ai_credits_available: credits,
    })
}

fn summary_windows(doc: &Value) -> Vec<GeminiQuotaWindowSample> {
    let Some(groups) = doc.get("groups").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut samples = Vec::new();
    for group in groups {
        let Some(buckets) = group.get("buckets").and_then(Value::as_array) else {
            continue;
        };
        for bucket in buckets {
            if let Some(sample) = summary_bucket(group, bucket) {
                samples.push(sample);
            }
        }
    }
    samples
}

fn summary_bucket(group: &Value, bucket: &Value) -> Option<GeminiQuotaWindowSample> {
    let id = bucket.get("bucketId")?.as_str()?.trim();
    if id.is_empty() || id.len() > 256 || id.chars().any(char::is_control) {
        return None;
    }
    let window = bucket.get("window")?.as_str()?.to_ascii_lowercase();
    let window_seconds = match window.as_str() {
        "5h" => FIVE_HOUR_SECONDS,
        "weekly" => SEVEN_DAY_SECONDS,
        "1h" => 3600,
        _ => return None,
    };
    let fraction = bucket.get("remainingFraction")?.as_f64()?;
    if !(0.0..=1.0).contains(&fraction) {
        return None;
    }
    let pool = id
        .rsplit_once('-')
        .filter(|(stem, suffix)| !stem.is_empty() && suffix.eq_ignore_ascii_case(&window))
        .map_or(id, |(stem, _)| stem);
    let label = group
        .get("displayName")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or(pool);
    Some(GeminiQuotaWindowSample {
        key: format!("summary/{id}/{window}"),
        label: label.to_owned(),
        limit_id: Some(pool.to_owned()),
        window_seconds: Some(window_seconds),
        used_percent: Some(((1.0 - fraction) * 100_000_000.0).round() / 1_000_000.0),
        reset_at: bucket
            .get("resetTime")
            .and_then(Value::as_str)
            .and_then(|time| DateTime::parse_from_rfc3339(time).ok())
            .map(|time| time.to_utc()),
        limit_reached: fraction == 0.0,
    })
}

#[cfg(test)]
fn parse_bucket(bucket: &Value) -> Option<GeminiQuotaWindowSample> {
    let raw_id = bucket
        .get("bucketId")
        .or_else(|| bucket.get("modelId"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && s.len() <= 256)?;
    let (base_id, _) = split_thinking_effort_suffix(raw_id);
    let remaining = bucket
        .get("remainingFraction")
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite() && (0.0..=1.0).contains(v));
    let used_percent = bucket
        .get("utilization")
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite() && *v >= 0.0)
        .or_else(|| remaining.map(|v| ((1.0 - v) * 100.0 * 1_000_000.0).round() / 1_000_000.0));
    let reset_at = bucket
        .get("resetTime")
        .or_else(|| bucket.get("resetAt"))
        .and_then(Value::as_str)
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|dt| dt.with_timezone(&Utc));
    if used_percent.is_none() && reset_at.is_none() {
        return None;
    }
    let limit_reached =
        remaining.is_some_and(|r| r <= 0.0) || used_percent.is_some_and(|u| u >= 100.0);
    let window_seconds = bucket
        .get("windowSeconds")
        .or_else(|| bucket.get("limitWindowSeconds"))
        .and_then(Value::as_i64)
        .filter(|v| *v > 0);
    Some(GeminiQuotaWindowSample {
        key: base_id.to_owned(),
        label: base_id.to_owned(),
        limit_id: None,
        window_seconds,
        used_percent,
        reset_at,
        limit_reached,
    })
}

#[cfg(test)]
mod quota_summary_tests {
    use super::*;

    #[test]
    fn group_windows_survive_aggregation_and_persisted_read() {
        let mut samples = summary_windows(&json!({"groups": [
            {"displayName": "Gemini Models", "buckets": [
                {"bucketId": "gemini-5h", "window": "5H", "remainingFraction": 0.83},
                {"bucketId": "gemini-weekly", "window": "WEEKLY", "remainingFraction": 0.0,
                 "resetTime": "2026-12-02T06:30:00Z"}
            ]},
            {"displayName": "Claude and GPT models", "buckets": [
                {"bucketId": "3p-weekly", "window": "weekly", "remainingFraction": 0.25}
            ]},
            {"displayName": "Gemini Neon", "buckets": [
                {"bucketId": "gemini-neon-wtu-weekly", "window": "weekly", "remainingFraction": 0.5}
            ]}
        ]}));
        // A weekly bucket may reset sooner than the short window.
        let now = "2026-12-02T06:15:00Z".parse::<DateTime<Utc>>().unwrap();
        let model = parse_bucket(&json!({
            "modelId": "gemini-pro", "windowSeconds": 18000, "remainingFraction": 0.05
        }))
        .unwrap();
        samples.push(model);
        let result = aggregate_quota_pool_samples(&samples, now);
        assert_eq!(result.len(), 4);
        assert_eq!(aggregate_quota_pool_samples(&result, now), result);
        let by_key: BTreeMap<_, _> = result.iter().map(|w| (w.key.as_str(), w)).collect();
        let short = by_key["summary/gemini-5h/5h"];
        assert_eq!(short.used_percent, Some(17.0));
        assert_eq!(short.window_seconds, Some(FIVE_HOUR_SECONDS));
        let weekly = by_key["summary/gemini-weekly/weekly"];
        assert_eq!(weekly.window_seconds, Some(SEVEN_DAY_SECONDS));
        assert!(weekly.limit_reached);
        assert_eq!(weekly.limit_id.as_deref(), short.limit_id.as_deref());
        assert_eq!(by_key["summary/3p-weekly/weekly"].used_percent, Some(75.0));
        assert_eq!(
            by_key["summary/gemini-neon-wtu-weekly/weekly"].label,
            "Gemini Neon"
        );
    }

    #[test]
    fn unmeasured_or_unknown_buckets_do_not_create_usage_figures() {
        let doc = json!({"groups": [{"buckets": [
            {"window": "weekly", "remainingFraction": 1.0},
            {"bucketId": "gemini-weekly", "window": "weekly"},
            {"bucketId": "gemini-weekly", "window": "weekly", "remainingFraction": -1.0},
            {"bucketId": "gemini-future", "window": "other", "remainingFraction": 1.0}
        ]}]});
        assert!(summary_windows(&doc).is_empty());
    }
}

#[cfg(test)]
mod available_models_tests {
    use super::*;

    #[tokio::test]
    async fn catalog_does_not_send_a_request_without_a_project() {
        let failure = fetch_available_models_and_credits(
            &reqwest::Client::new(),
            "https://catalog.example.invalid",
            &SecretString::from("test-fixture".to_owned()),
            " ",
            None,
            tokio::time::Instant::now(),
            crate::config::GATEWAY_USER_AGENT,
        )
        .await
        .err()
        .expect("project validation must precede network I/O");
        assert_eq!(failure.kind, "project_unavailable");
        assert_eq!(failure.http_status, None);
    }

    #[test]
    fn explicit_empty_catalog_is_valid() {
        let response: AvailableModelsResponse =
            serde_json::from_value(json!({"models": {}})).unwrap();
        assert!(response.models.is_empty());
    }

    #[test]
    fn group_names_label_only_returned_model_variants() {
        let response: AvailableModelsResponse = serde_json::from_value(json!({
            "models": {"alpha-low": {}, "alpha-high": {"label":"other"}},
            "groupedModels":{
                "alpha":{"displayName":"Alpha","supportedThinkingLevels":[{"thinkingSuffix":"low"}]},
                "unlisted":{"displayName":"Unlisted"}
            }
        })).unwrap();
        assert_eq!(response.models.len(), 2);
        assert_eq!(
            response
                .model_display_name("alpha-low", &response.models["alpha-low"])
                .as_deref(),
            Some("Alpha low")
        );
        assert_eq!(
            response
                .model_display_name("alpha-high", &response.models["alpha-high"])
                .as_deref(),
            Some("other")
        );
    }

    #[test]
    fn publishes_only_observed_and_selectable_exact_models() {
        let response: AvailableModelsResponse = serde_json::from_value(json!({
"models": {"alpha-low":{"model":"MODEL_PLACEHOLDER_M533","supportsThinking":true,"maxOutputTokens":8192}, "alpha-high":{}, "beta":{}, "helper":{}, "internal":{"isInternal":true}, "ordered":{}},
            "groupedModels": {"alpha":{"supportedThinkingLevels":[{"thinkingSuffix":"low"},{"thinkingSuffix":"max"}]},
                              "beta":{}},
            "agentModelSorts":[{"groups":[{"modelIds":["ordered","missing","internal"]}]}]
        })).unwrap();
        let (catalog, _, _) = response.qualify();
        let model = &catalog.models()[0];
        assert_eq!(model.pricing_parent.as_deref(), Some("alpha"));
        assert_eq!(model.model_enum.as_deref(), Some("MODEL_PLACEHOLDER_M533"));
        assert!(model.supports_thinking);
        assert_eq!(model.max_output_tokens, Some(8192));
        let public = &catalog.public_models()[0];
        assert_eq!(public.max_output_tokens, Some(8192));
        assert!(public.operations.contains(&ovload_core::operation::OperationKind::CountTokens));
        assert!(
            catalog.models()[1..]
                .iter()
                .all(|m| m.pricing_parent.is_none())
        );
        assert_eq!(
            catalog
                .models()
                .iter()
                .map(|m| m.id.as_str())
                .collect::<Vec<_>>(),
            ["alpha-low", "beta", "ordered"]
        );
    }

    #[test]
    fn missing_or_malformed_model_maps_fail_decoding() {
        for doc in [
            json!({}),
            json!({"error": {}}),
            json!({"models": null}),
            json!({"models": []}),
            json!({"models": {"alpha": null}}),
            json!({"models": {}, "agentModelSorts": "unrecognized"}),
            json!({"models": {"alpha": {"disabled": "yes"}}}),
        ] {
            assert!(serde_json::from_value::<AvailableModelsResponse>(doc).is_err());
        }
    }

    #[test]
    fn qualification_keeps_per_operation_evidence_and_visibility() {
        let response: AvailableModelsResponse = serde_json::from_value(json!({
            "models": {
                "family-high": {"quotaInfo": {"quotaGroupId": "pool-b"}},
                "orchestrator": {}, "image": {}, "chooser": {}, "backend": {},
                "standalone-high": {}, "hidden": {}, "disabled": {"disabled": true},
                "internal": {"isInternal": true}, "future": {}
            },
            "groupedModels": {"family": {"displayName": "Family", "supportedThinkingLevels": [
                {"thinkingSuffix":"high", "thinkingDisplayName":"High"}
            ]}, "future": {"futureSelector": ["new-format"]}},
            "agentModelSorts": [{"displayName":"Top", "groups": [
                {"modelIds": ["orchestrator", "family-high", "disabled", "internal", "missing"]},
                {"hidden": true, "modelIds": ["hidden"]}
            ]}],
            "imageGenerationModelIds": ["image", "disabled"],
            "tieredModelIds": {
                "chooser": ["backend", "family-high"],
                "explicit": {"requestableModelId": "standalone-high", "modelIds": ["backend"]},
                "unknown": {"newSelector": true}
            }
        }))
        .unwrap();
        let (catalog, decisions, unrecognized) = response.qualify();
        let by_id: BTreeMap<_, _> = decisions.iter().map(|row| (row.id.as_str(), row)).collect();
        assert_eq!(
            catalog
                .models()
                .iter()
                .map(|m| m.id.as_str())
                .collect::<Vec<_>>(),
            ["family-high", "image", "orchestrator", "standalone-high"]
        );
        let high = &catalog.models()[0];
        assert_eq!(high.quota_group.as_deref(), Some("pool-b"));
        assert_eq!(high.pricing_parent.as_deref(), Some("family"));
        assert_eq!(high.display_name, "Family High");
        assert_eq!(catalog.models()[3].pricing_parent, None);
        assert_eq!(by_id["family-high"].sources.len(), 4);
        assert_eq!(by_id["orchestrator"].sort_order, Some(0));
        assert_eq!(
            by_id["chooser"].tiered_candidates,
            ["backend", "family-high"]
        );
        assert_eq!(by_id["image"].operations, ["image_generation"]);
        assert!(catalog.image_model("image").is_some());
        assert!(catalog.image_model("disabled").is_none());
        assert!(catalog.resolve_upstream_model("image", None).is_none());
        for (id, reason) in [
            ("missing", "missing_raw_model"),
            ("image", "selectable"),
            ("disabled", "disabled"),
            ("internal", "internal"),
            ("hidden", "selection_hidden"),
            ("backend", "tiered_indirect"),
            ("future", "unrecognized_selection"),
        ] {
            assert_eq!(by_id[id].reason, reason, "{id}");
        }
        assert_eq!(unrecognized, ["groupedModels", "tieredModelIds"].into());
    }
}
