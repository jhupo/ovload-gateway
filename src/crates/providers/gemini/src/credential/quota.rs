//! `fetchAvailableModels` 与 `retrieveUserQuota` 配额同步及 `GOOGLE_ONE_AI` 积分池探测

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use secrecy::{ExposeSecret, SecretString};
use serde_json::{Value, json};

use crate::credential::model::GeminiChannelKind;
use crate::transport::catalog::split_thinking_effort_suffix;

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

/// 将 Antigravity 按模型拆分的配额样本归并到共享配额池（Gemini 池 / Claude·GPT 池），
/// 并过滤内部 `tab_*` 预览噪声项。
pub fn aggregate_quota_pool_samples(
    samples: &[GeminiQuotaWindowSample],
    reference_time: DateTime<Utc>,
) -> Vec<GeminiQuotaWindowSample> {
    let mut pools: BTreeMap<(u8, String, i64), GeminiQuotaWindowSample> = BTreeMap::new();
    for sample in samples {
        let Some((order, pool_id, pool_label)) = classify_quota_pool(&sample.key, sample.limit_id.as_deref()) else {
            continue;
        };
        let window_seconds = sample
            .window_seconds
            .or_else(|| infer_window_seconds(sample.reset_at, reference_time))
            .unwrap_or(FIVE_HOUR_SECONDS);
        let duration_tag = if window_seconds >= SEVEN_DAY_SECONDS { "7d" } else { "5h" };
        let key = format!("{pool_id}:{duration_tag}");
        let label = format!("{pool_label} ({})", duration_tag.to_ascii_uppercase());
        pools
            .entry((order, pool_id.to_owned(), window_seconds))
            .and_modify(|existing| {
                if let Some(used) = sample.used_percent {
                    existing.used_percent = Some(
                        existing
                            .used_percent
                            .map_or(used, |prev| prev.max(used)),
                    );
                }
                if let Some(reset) = sample.reset_at {
                    existing.reset_at = Some(
                        existing
                            .reset_at
                            .map_or(reset, |prev| prev.min(reset)),
                    );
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
    pools.into_values().collect()
}

fn classify_quota_pool(key: &str, limit_id: Option<&str>) -> Option<(u8, &'static str, &'static str)> {
    let candidate = limit_id.unwrap_or(key).to_ascii_lowercase();
    if candidate.starts_with("tab_") {
        return None;
    }
    if candidate == "gemini" || candidate.starts_with("gemini") {
        return Some((0, "gemini", "Gemini"));
    }
    if candidate == "claude_gpt"
        || candidate.starts_with("claude")
        || candidate.starts_with("gpt")
    {
        return Some((1, "claude_gpt", "Claude / GPT"));
    }
    None
}

fn infer_window_seconds(reset_at: Option<DateTime<Utc>>, reference_time: DateTime<Utc>) -> Option<i64> {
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
    /// `(raw_model_id, optional_display_name)`
    pub raw_models: Vec<(String, Option<String>)>,
    /// 聚合后的真实配额窗口列表
    pub quota_windows: Vec<GeminiQuotaWindowSample>,
    pub google_one_ai_credits_available: bool,
}

/// 同步指定账号当前可用模型清单、真实配额窗口并探测 `GOOGLE_ONE_AI` 积分池资格
pub async fn fetch_available_models_and_credits(
    client: &reqwest::Client,
    origin: &str,
    channel: GeminiChannelKind,
    access_token: &SecretString,
    project_id: Option<&str>,
) -> Result<GeminiQuotaSyncResult, reqwest::Error> {
    let url = format!("{origin}/v1internal:fetchAvailableModels");
    let body = project_id
        .filter(|p| !p.is_empty())
        .map_or_else(|| json!({}), |p| json!({ "project": p }));
    let doc: Value = client
        .post(&url)
        .bearer_auth(access_token.expose_secret())
        .header(reqwest::header::USER_AGENT, channel.http_user_agent("quota"))
        .json(&body)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;

    let mut raw_models = Vec::new();
    let mut credits = false;
    let mut windows_by_base: BTreeMap<String, GeminiQuotaWindowSample> = BTreeMap::new();

    if let Some(map) = doc.get("models").and_then(Value::as_object) {
        for (model_id, info) in map {
            let display_name = info
                .get("displayName")
                .or_else(|| info.get("label"))
                .and_then(Value::as_str)
                .map(str::to_owned);
            raw_models.push((model_id.clone(), display_name.clone()));

            if let Some(quota) = info.get("quotaInfo").and_then(Value::as_object) {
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
                    let limit_reached = remaining.is_some_and(|r| r <= 0.0)
                        || used_percent.is_some_and(|u| u >= 100.0);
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
    }

    let mut quota_windows: Vec<GeminiQuotaWindowSample> = windows_by_base.into_values().collect();

    // 若 fetchAvailableModels 未包含 quotaInfo，尝试补充拉取 retrieveUserQuota
    if quota_windows.is_empty()
        && let Ok(extra) = fetch_retrieve_user_quota(client, origin, channel, access_token, project_id).await
    {
        quota_windows = extra;
    }

    let quota_windows = aggregate_quota_pool_samples(&quota_windows, Utc::now());

    Ok(GeminiQuotaSyncResult {
        raw_models,
        quota_windows,
        google_one_ai_credits_available: credits,
    })
}

async fn fetch_retrieve_user_quota(
    client: &reqwest::Client,
    origin: &str,
    channel: GeminiChannelKind,
    access_token: &SecretString,
    project_id: Option<&str>,
) -> Result<Vec<GeminiQuotaWindowSample>, reqwest::Error> {
    let url = format!("{origin}/v1internal:retrieveUserQuota");
    let body = project_id
        .filter(|p| !p.is_empty())
        .map_or_else(|| json!({}), |p| json!({ "project": p }));
    let doc: Value = client
        .post(&url)
        .bearer_auth(access_token.expose_secret())
        .header(reqwest::header::USER_AGENT, channel.http_user_agent("quota"))
        .json(&body)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;

    let mut windows = Vec::new();
    if let Some(groups) = doc.get("groups").and_then(Value::as_array) {
        for group in groups {
            if let Some(buckets) = group.get("buckets").and_then(Value::as_array) {
                for bucket in buckets {
                    if let Some(w) = parse_bucket(bucket) {
                        windows.push(w);
                    }
                }
            }
        }
    }
    if let Some(buckets) = doc.get("buckets").and_then(Value::as_array) {
        for bucket in buckets {
            if let Some(w) = parse_bucket(bucket) {
                windows.push(w);
            }
        }
    }
    Ok(windows)
}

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
        .or_else(|| {
            remaining.map(|v| ((1.0 - v) * 100.0 * 1_000_000.0).round() / 1_000_000.0)
        });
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
