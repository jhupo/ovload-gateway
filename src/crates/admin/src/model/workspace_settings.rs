//! Validated configuration documents for feature and page controls.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::net::IpAddr;
use url::{Host, Url};

use super::identity_access::{IdentityError, IdentityResult};

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceSettingsKind {
    Features,
    Pages,
}

impl WorkspaceSettingsKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Features => "features",
            Self::Pages => "pages",
        }
    }

    pub fn defaults(self) -> Value {
        match self {
            Self::Features => {
                let response = json!({"enabled":false,"rules":[],"mode":"observe","emailOnHit":false,"autoBan":false,"failureAction":"allow","blockMessage":"","banThreshold":"10","violationHours":"720"});
                let mut content = response.clone();
                content["delivery"] = json!("buffered");
                json!({
                    "audit":{"version":2,"shared":{"endpoints":[],"groupIds":[],"recordNonHits":false,"hitRetentionDays":"30","keywordMode":"keyword_and_api","keywords":""},"prompt":response,"content":content},
                    "referral":{"enabled":false,"rate":"0","freezeHours":"0","eligibilityDays":"0","cap":"0","overrides":[]}
                })
            }
            Self::Pages => json!({
                "channelStatusEnabled":true,"lotteryEnabled":true,
                "monitoring":{"version":1,"thresholds":{"samples":"20","errorWarning":"5","errorCritical":"10","ttftTarget":"1000","ttftWarning":"3000","ttftCritical":"5000","cacheWarning":"50","cacheCritical":"20"},"groupIds":[],"ignoredErrors":[],"qualityProbe":{"enabled":false,"intervalHours":12}}
            }),
        }
    }

    pub fn validate(self, value: &Value) -> IdentityResult<()> {
        if serde_json::to_vec(value)
            .map_err(|_| IdentityError::Invalid)?
            .len()
            > 256 * 1024
        {
            return Err(IdentityError::Invalid);
        }
        match self {
            Self::Features => validate_features(value),
            Self::Pages => validate_pages(value),
        }
    }
}

pub fn is_public_audit_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            !ip.is_private()
                && !ip.is_loopback()
                && !ip.is_link_local()
                && !ip.is_documentation()
                && (1..224).contains(&a)
                && !(a == 100 && (64..128).contains(&b))
                && !(a == 192 && b == 0 && c == 0)
                && !(a == 198 && (18..=19).contains(&b))
        }
        IpAddr::V6(ip) => {
            if let Some(mapped) = ip.to_ipv4_mapped() {
                return is_public_audit_ip(mapped.into());
            }
            let [a, b, ..] = ip.segments();
            a & 0xe000 == 0x2000
                && a != 0x2002
                && a != 0x3fff
                && !(a == 0x2001 && (b < 0x0200 || b == 0x0db8))
        }
    }
}

pub fn validate_public_audit_url(raw: &str) -> Result<Url, IdentityError> {
    let url = Url::parse(raw).map_err(|_| IdentityError::Invalid)?;
    require(
        matches!(url.scheme(), "http" | "https")
            && url.username().is_empty()
            && url.password().is_none(),
    )?;
    require(match url.host() {
        Some(Host::Domain(host)) => {
            let host = host.trim_end_matches('.');
            !host.is_empty()
                && !["localhost", "local", "internal"].iter().any(|suffix| {
                    host == *suffix
                        || host
                            .strip_suffix(*suffix)
                            .is_some_and(|prefix| prefix.ends_with('.'))
                })
        }
        Some(Host::Ipv4(ip)) => is_public_audit_ip(ip.into()),
        Some(Host::Ipv6(ip)) => is_public_audit_ip(ip.into()),
        None => false,
    })?;
    Ok(url)
}

fn valid_audit_model(model: &str) -> bool {
    let Some(version) = model.strip_prefix("jev-") else {
        return false;
    };
    if matches!(version, "latest" | "preview") {
        return true;
    }
    let mut parts = version.split('.');
    (0..3).all(|_| {
        parts
            .next()
            .is_some_and(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
    }) && parts.next().is_none()
}

#[derive(Debug, Clone, Serialize)]
pub struct WorkspaceSettings {
    pub revision: u64,
    pub values: Value,
    pub updated_at: DateTime<Utc>,
}

#[derive(Serialize)]
pub struct FeatureSettings {
    #[serde(flatten)]
    pub settings: WorkspaceSettings,
    pub credentials_revision: u64,
    pub has_audit_secrets: std::collections::BTreeMap<String, bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateFeatureSettings {
    pub values: Value,
    pub credentials_revision: u64,
    pub audit_secrets: std::collections::BTreeMap<String, Option<String>>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceVisibility {
    pub recharge: bool,
    pub security_audit: bool,
    pub referral: bool,
    pub channel_status: bool,
    pub lottery: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelStatusWindow {
    Minutes90,
    Hours24,
    Days7,
    Days30,
}

impl ChannelStatusWindow {
    pub fn parse(raw: Option<&str>) -> IdentityResult<Self> {
        match raw.unwrap_or("24h") {
            "90m" => Ok(Self::Minutes90),
            "24h" => Ok(Self::Hours24),
            "7d" => Ok(Self::Days7),
            "30d" => Ok(Self::Days30),
            _ => Err(IdentityError::Invalid),
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Minutes90 => "90m",
            Self::Hours24 => "24h",
            Self::Days7 => "7d",
            Self::Days30 => "30d",
        }
    }

    pub const fn window_seconds(self) -> i64 {
        match self {
            Self::Minutes90 => 90 * 60,
            Self::Hours24 => 24 * 3600,
            Self::Days7 => 7 * 86400,
            Self::Days30 => 30 * 86400,
        }
    }

    pub const fn bucket_count(self) -> usize {
        match self {
            Self::Minutes90 => 18,
            Self::Hours24 => 24,
            Self::Days7 => 28,
            Self::Days30 => 60,
        }
    }

    pub const fn bucket_seconds(self) -> i64 {
        self.window_seconds() / (self.bucket_count() as i64)
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelMonitoringThresholds {
    pub samples: u64,
    pub error_warning: f64,
    pub error_critical: f64,
    pub ttft_target: f64,
    pub ttft_warning: f64,
    pub ttft_critical: f64,
    pub cache_warning: f64,
    pub cache_critical: f64,
}

impl Default for ChannelMonitoringThresholds {
    fn default() -> Self {
        Self {
            samples: 20,
            error_warning: 5.0,
            error_critical: 10.0,
            ttft_target: 1000.0,
            ttft_warning: 3000.0,
            ttft_critical: 5000.0,
            cache_warning: 50.0,
            cache_critical: 20.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelQualityProbeSettings {
    pub enabled: bool,
    pub interval_hours: u32,
}

impl Default for ChannelQualityProbeSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            interval_hours: 12,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ChannelMonitoringConfig {
    pub channel_status_enabled: bool,
    pub group_ids: Vec<String>,
    pub ignored_errors: Vec<String>,
    pub thresholds: ChannelMonitoringThresholds,
    pub quality_probe: ChannelQualityProbeSettings,
}

impl ChannelMonitoringConfig {
    pub fn from_pages(pages: &Value) -> Self {
        let defaults = ChannelMonitoringThresholds::default();
        let monitor = &pages["monitoring"];
        let t = &monitor["thresholds"];
        let parse_u64 = |v: &Value, fallback: u64| -> u64 {
            v.as_str()
                .and_then(|s| s.parse::<u64>().ok())
                .or_else(|| v.as_u64())
                .unwrap_or(fallback)
        };
        let parse_f64 = |v: &Value, fallback: f64| -> f64 {
            v.as_str()
                .and_then(|s| s.parse::<f64>().ok())
                .or_else(|| v.as_f64())
                .filter(|n| n.is_finite())
                .unwrap_or(fallback)
        };
        let group_ids = monitor["groupIds"]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .filter_map(|v| v.as_str().map(ToOwned::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        let ignored_errors = monitor["ignoredErrors"]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .filter_map(|v| v.as_str().map(ToOwned::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        let probe = &monitor["qualityProbe"];
        let probe_defaults = ChannelQualityProbeSettings::default();
        let interval_hours = probe["intervalHours"]
            .as_u64()
            .and_then(|v| u32::try_from(v).ok())
            .filter(|v| (1..=168).contains(v))
            .unwrap_or(probe_defaults.interval_hours);
        Self {
            channel_status_enabled: pages["channelStatusEnabled"] == true,
            group_ids,
            ignored_errors,
            thresholds: ChannelMonitoringThresholds {
                samples: parse_u64(&t["samples"], defaults.samples),
                error_warning: parse_f64(&t["errorWarning"], defaults.error_warning),
                error_critical: parse_f64(&t["errorCritical"], defaults.error_critical),
                ttft_target: parse_f64(&t["ttftTarget"], defaults.ttft_target),
                ttft_warning: parse_f64(&t["ttftWarning"], defaults.ttft_warning),
                ttft_critical: parse_f64(&t["ttftCritical"], defaults.ttft_critical),
                cache_warning: parse_f64(&t["cacheWarning"], defaults.cache_warning),
                cache_critical: parse_f64(&t["cacheCritical"], defaults.cache_critical),
            },
            quality_probe: ChannelQualityProbeSettings {
                enabled: probe["enabled"] == true,
                interval_hours,
            },
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelStatusSummary {
    pub availability: Option<f64>,
    pub cache_rate: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelStatusBucket {
    pub bucket: DateTime<Utc>,
    pub status: String,
    pub availability: Option<f64>,
    pub cache_rate: Option<f64>,
    pub first_token_ms: Option<f64>,
    pub requests: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChannelGroupQualityState {
    Normal,
    Suspected,
    Partial,
    Degraded,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelGroupQuality {
    pub state: ChannelGroupQualityState,
    pub normal: u64,
    pub suspected: u64,
    pub degraded: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checked_at: Option<DateTime<Utc>>,
}

pub fn aggregate_channel_group_quality(
    normal: u64,
    suspected: u64,
    degraded: u64,
    checked_at: Option<DateTime<Utc>>,
) -> Option<ChannelGroupQuality> {
    let state = if degraded > 0 && normal == 0 {
        ChannelGroupQualityState::Degraded
    } else if degraded > 0 {
        ChannelGroupQualityState::Partial
    } else if suspected > 0 {
        ChannelGroupQualityState::Suspected
    } else if normal > 0 {
        ChannelGroupQualityState::Normal
    } else {
        return None;
    };
    Some(ChannelGroupQuality {
        state,
        normal,
        suspected,
        degraded,
        checked_at,
    })
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelStatusGroup {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub provider_counts: std::collections::BTreeMap<String, u64>,
    pub health: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quality: Option<ChannelGroupQuality>,
    pub availability: Option<f64>,
    pub cache_rate: Option<f64>,
    pub first_token_ms: Option<f64>,
    pub total_requests: i64,
    pub history: Vec<ChannelStatusBucket>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelStatusSnapshot {
    pub window: String,
    pub fetched_at: DateTime<Utc>,
    pub summary: ChannelStatusSummary,
    pub thresholds: ChannelMonitoringThresholds,
    pub groups: Vec<ChannelStatusGroup>,
}

/// Checks whether a non-succeeded request matches any configured ignored error category.
pub fn is_ignored_monitoring_error(
    ignored: &[String],
    outcome: &str,
    error_kind: Option<&str>,
    client_status: Option<i32>,
    upstream_status: Option<i32>,
    content_policy_hint: bool,
    context_limit_hint: bool,
) -> bool {
    if ignored.is_empty() {
        return false;
    }
    let status = upstream_status.or(client_status);
    let kind = error_kind.unwrap_or("");
    ignored.iter().any(|cat| match cat.as_str() {
        "client_cancelled" => outcome == "cancelled" || kind == "cancelled",
        "content_policy" => {
            content_policy_hint || matches!(kind, "policy_denied" | "request_policy_denied")
        }
        "context_limit" => context_limit_hint || kind == "message_too_big",
        "model_unsupported" => matches!(kind, "unsupported" | "model_not_found"),
        "quota_or_balance" => kind == "quota_exhausted" || client_status == Some(402),
        "rate_or_capacity" => {
            matches!(
                kind,
                "rate_limited"
                    | "account_capacity_unavailable"
                    | "middleware_capacity_unavailable"
                    | "concurrency_queue_full"
                    | "concurrency_queue_timeout"
                    | "upstream_capacity_unavailable"
            ) || status == Some(429)
        }
        "transport_or_stream" => matches!(
            kind,
            "transport"
                | "protocol"
                | "upstream_unavailable"
                | "unavailable"
                | "process_interrupted"
                | "process_terminated"
        ),
        "not_found" => kind == "model_not_found" || status == Some(404),
        "authentication" => {
            matches!(
                kind,
                "unauthorized" | "authentication" | "invalid_credential"
            ) || status == Some(401)
        }
        "invalid_request" => {
            matches!(kind, "invalid_request" | "continuation_recovery_required")
                || matches!(status, Some(400 | 422))
        }
        "group_access" => matches!(
            kind,
            "policy_denied" | "session_policy_restricted" | "request_policy_denied"
        ),
        "account_pool_unavailable" => matches!(
            kind,
            "no_available_provider" | "no_eligible_account" | "provider_infrastructure_unavailable"
        ),
        "timeout" => {
            matches!(kind, "timeout" | "concurrency_queue_timeout")
                || matches!(status, Some(408 | 504))
        }
        "upstream_forbidden" => {
            matches!(kind, "permission_denied" | "authorization") || upstream_status == Some(403)
        }
        _ => false,
    })
}

/// Evaluates group health strictly against configured channel monitoring thresholds.
pub fn evaluate_channel_health(
    enabled: bool,
    effective_requests: i64,
    availability: Option<f64>,
    cache_rate: Option<f64>,
    first_token_ms: Option<f64>,
    thresholds: &ChannelMonitoringThresholds,
) -> &'static str {
    if !enabled {
        return "paused";
    }
    if effective_requests <= 0 {
        return "empty";
    }
    if (effective_requests as u64) < thresholds.samples {
        return "insufficient";
    }
    let error_rate = availability.map(|a| (100.0 - a).max(0.0)).unwrap_or(0.0);
    let is_critical = error_rate >= thresholds.error_critical
        || first_token_ms.is_some_and(|ms| ms >= thresholds.ttft_critical)
        || cache_rate
            .is_some_and(|cr| thresholds.cache_critical > 0.0 && cr <= thresholds.cache_critical);
    if is_critical {
        return "critical";
    }
    let is_warning = error_rate >= thresholds.error_warning
        || first_token_ms.is_some_and(|ms| ms >= thresholds.ttft_warning)
        || cache_rate
            .is_some_and(|cr| thresholds.cache_warning > 0.0 && cr <= thresholds.cache_warning);
    if is_warning {
        return "warning";
    }
    "healthy"
}

/// Evaluates a single history bucket's visual status against configured thresholds.
pub fn evaluate_bucket_status(
    enabled: bool,
    requests: i64,
    succeeded: i64,
    first_token_ms: Option<f64>,
    thresholds: &ChannelMonitoringThresholds,
) -> &'static str {
    if !enabled {
        return "paused";
    }
    if requests <= 0 {
        return "empty";
    }
    let failed = (requests - succeeded).max(0);
    let error_rate = (failed as f64 / requests as f64) * 100.0;
    if succeeded == 0 || error_rate >= thresholds.error_critical {
        return "down";
    }
    if error_rate >= thresholds.error_warning
        || first_token_ms.is_some_and(|ms| ms >= thresholds.ttft_warning)
    {
        return "degraded";
    }
    "healthy"
}

pub fn visibility(features: &Value, pages: &Value) -> WorkspaceVisibility {
    WorkspaceVisibility {
        recharge: false,
        security_audit: features["audit"]["prompt"]["enabled"] == true
            || features["audit"]["content"]["enabled"] == true,
        referral: features["referral"]["enabled"] == true,
        channel_status: pages["channelStatusEnabled"] == true,
        lottery: pages["lotteryEnabled"] == true,
    }
}

fn require(valid: bool) -> IdentityResult<()> {
    if valid {
        Ok(())
    } else {
        Err(IdentityError::Invalid)
    }
}

fn object(value: &Value, keys: &[&str]) -> IdentityResult<()> {
    require(value.as_object().is_some_and(|map| {
        map.len() == keys.len() && keys.iter().all(|key| map.contains_key(*key))
    }))
}

fn text(value: &Value, min: usize, max: usize) -> IdentityResult<&str> {
    let text = value.as_str().ok_or(IdentityError::Invalid)?;
    require((min..=max).contains(&text.chars().count()) && !text.contains('\0'))?;
    Ok(text)
}

fn number(value: &Value, min: f64, max: f64, decimal: bool) -> IdentityResult<f64> {
    let raw = text(value, 1, 16)?;
    let parts: Vec<_> = raw.split('.').collect();
    require(
        parts.len() <= if decimal { 2 } else { 1 }
            && parts
                .iter()
                .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
            && (parts.len() == 1 || parts[1].len() <= 2),
    )?;
    let number = raw.parse::<f64>().map_err(|_| IdentityError::Invalid)?;
    require(number.is_finite() && number >= min && number <= max)?;
    Ok(number)
}

fn boolean(value: &Value) -> IdentityResult<()> {
    require(value.is_boolean())
}
fn choice(value: &Value, choices: &[&str]) -> IdentityResult<()> {
    require(value.as_str().is_some_and(|item| choices.contains(&item)))
}
fn list(value: &Value, max: usize) -> IdentityResult<&Vec<Value>> {
    let items = value.as_array().ok_or(IdentityError::Invalid)?;
    require(items.len() <= max)?;
    Ok(items)
}
fn group_ids(value: &Value, max: usize) -> IdentityResult<()> {
    let mut seen = std::collections::HashSet::new();
    for item in list(value, max)? {
        let id = text(item, 1, 64)?;
        let valid = id.strip_prefix("grp_").is_some_and(|suffix| {
            suffix.len() == 32 && suffix.bytes().all(|byte| byte.is_ascii_hexdigit())
        });
        require(valid && seen.insert(id))?;
    }
    Ok(())
}

fn validate_pages(value: &Value) -> IdentityResult<()> {
    object(
        value,
        &["channelStatusEnabled", "lotteryEnabled", "monitoring"],
    )?;
    boolean(&value["channelStatusEnabled"])?;
    boolean(&value["lotteryEnabled"])?;
    let monitor = &value["monitoring"];
    object(
        monitor,
        &[
            "version",
            "thresholds",
            "groupIds",
            "ignoredErrors",
            "qualityProbe",
        ],
    )?;
    require(monitor["version"] == 1)?;
    let quality_probe = &monitor["qualityProbe"];
    object(quality_probe, &["enabled", "intervalHours"])?;
    boolean(&quality_probe["enabled"])?;
    let interval_hours = quality_probe["intervalHours"]
        .as_u64()
        .ok_or(IdentityError::Invalid)?;
    require((1..=168).contains(&interval_hours))?;
    group_ids(&monitor["groupIds"], 200)?;
    let mut seen = std::collections::HashSet::new();
    for item in list(&monitor["ignoredErrors"], 20)? {
        let name = text(item, 1, 64)?;
        choice(
            item,
            &[
                "content_policy",
                "context_limit",
                "model_unsupported",
                "quota_or_balance",
                "rate_or_capacity",
                "transport_or_stream",
                "not_found",
                "authentication",
                "invalid_request",
                "group_access",
                "account_pool_unavailable",
                "timeout",
                "upstream_forbidden",
                "client_cancelled",
            ],
        )?;
        require(seen.insert(name))?;
    }
    let thresholds = &monitor["thresholds"];
    object(
        thresholds,
        &[
            "samples",
            "errorWarning",
            "errorCritical",
            "ttftTarget",
            "ttftWarning",
            "ttftCritical",
            "cacheWarning",
            "cacheCritical",
        ],
    )?;
    number(&thresholds["samples"], 1.0, 1_000_000.0, false)?;
    for key in [
        "errorWarning",
        "errorCritical",
        "cacheWarning",
        "cacheCritical",
    ] {
        number(&thresholds[key], 0.0, 100.0, true)?;
    }
    for key in ["ttftTarget", "ttftWarning", "ttftCritical"] {
        number(&thresholds[key], 0.0, 3_600_000.0, false)?;
    }
    for (lower, upper) in [
        ("errorWarning", "errorCritical"),
        ("ttftTarget", "ttftWarning"),
        ("ttftWarning", "ttftCritical"),
        ("cacheCritical", "cacheWarning"),
    ] {
        require(
            number(&thresholds[lower], 0.0, f64::MAX, true)?
                <= number(&thresholds[upper], 0.0, f64::MAX, true)?,
        )?;
    }
    Ok(())
}

fn validate_features(value: &Value) -> IdentityResult<()> {
    object(value, &["audit", "referral"])?;
    let referral = &value["referral"];
    object(
        referral,
        &[
            "enabled",
            "rate",
            "freezeHours",
            "eligibilityDays",
            "cap",
            "overrides",
        ],
    )?;
    boolean(&referral["enabled"])?;
    number(&referral["rate"], 0.0, 100.0, true)?;
    number(&referral["freezeHours"], 0.0, 876_000.0, false)?;
    number(&referral["eligibilityDays"], 0.0, 36_500.0, false)?;
    number(&referral["cap"], 0.0, 999_999_999.99, true)?;
    let mut users = std::collections::HashSet::new();
    let mut codes = std::collections::HashSet::new();
    for item in list(&referral["overrides"], 1000)? {
        object(item, &["userId", "invitationCode", "rate"])?;
        require(uuid::Uuid::parse_str(text(&item["userId"], 1, 36)?).is_ok())?;
        require(users.insert(text(&item["userId"], 1, 64)?.to_owned()))?;
        let code = text(&item["invitationCode"], 0, 32)?;
        if !code.is_empty() {
            require(
                code.len() >= 4
                    && code
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                    && codes.insert(code.to_ascii_lowercase()),
            )?;
        }
        let rate = text(&item["rate"], 0, 16)?;
        require(!code.is_empty() || !rate.is_empty())?;
        if !rate.is_empty() {
            number(&item["rate"], 0.0, 100.0, true)?;
        }
    }
    let audit = &value["audit"];
    object(audit, &["version", "shared", "prompt", "content"])?;
    require(audit["version"] == 2)?;
    let shared = &audit["shared"];
    object(
        shared,
        &[
            "endpoints",
            "groupIds",
            "recordNonHits",
            "hitRetentionDays",
            "keywordMode",
            "keywords",
        ],
    )?;
    group_ids(&shared["groupIds"], 20)?;
    number(&shared["hitRetentionDays"], 1.0, 3650.0, false)?;
    boolean(&shared["recordNonHits"])?;
    choice(
        &shared["keywordMode"],
        &["keyword_only", "keyword_and_api", "api_only"],
    )?;
    let keywords = text(&shared["keywords"], 0, 20000)?;
    let mut nodes = std::collections::HashSet::new();
    let endpoints = list(&shared["endpoints"], 20)?;
    for node in endpoints {
        object(
            node,
            &["id", "name", "baseUrl", "model", "enabled", "proxyId"],
        )?;
        require(nodes.insert(text(&node["id"], 1, 64)?))?;
        text(&node["name"], 1, 80)?;
        validate_public_audit_url(text(&node["baseUrl"], 1, 2048)?)?;
        require(valid_audit_model(text(&node["model"], 1, 160)?.trim()))?;
        text(&node["proxyId"], 0, 80)?;
        boolean(&node["enabled"])?;
    }
    for stage in ["prompt", "content"] {
        let config = &audit[stage];
        let mut keys = vec![
            "enabled",
            "rules",
            "mode",
            "emailOnHit",
            "autoBan",
            "failureAction",
            "blockMessage",
            "banThreshold",
            "violationHours",
        ];
        if stage == "content" {
            keys.push("delivery");
        }
        object(config, &keys)?;
        for key in ["enabled", "emailOnHit", "autoBan"] {
            boolean(&config[key])?;
        }
        choice(&config["mode"], &["observe", "block"])?;
        choice(&config["failureAction"], &["allow", "block"])?;
        text(&config["blockMessage"], 0, 1000)?;
        number(&config["banThreshold"], 1.0, 10000.0, false)?;
        number(&config["violationHours"], 1.0, 87600.0, false)?;
        let mut rule_ids = std::collections::HashSet::new();
        let rules = list(&config["rules"], 20)?;
        for rule in rules {
            object(
                rule,
                &[
                    "id",
                    "name",
                    "enabled",
                    "instructions",
                    "trueCriteria",
                    "falseCriteria",
                    "flagThreshold",
                    "hitThreshold",
                ],
            )?;
            require(rule_ids.insert(text(&rule["id"], 1, 64)?))?;
            text(&rule["name"], 1, 80)?;
            boolean(&rule["enabled"])?;
            for key in ["instructions", "trueCriteria", "falseCriteria"] {
                text(&rule[key], 1, 2000)?;
            }
            require(
                number(&rule["flagThreshold"], 0.0, 100.0, true)?
                    < number(&rule["hitThreshold"], 0.0, 100.0, true)?,
            )?;
        }
        if config["enabled"] == true {
            require(!list(&shared["groupIds"], 20)?.is_empty())?;
            if shared["keywordMode"] != "api_only" {
                require(!keywords.trim().is_empty())?;
            }
            if shared["keywordMode"] != "keyword_only" {
                require(
                    endpoints.iter().any(|n| n["enabled"] == true)
                        && rules.iter().any(|r| r["enabled"] == true),
                )?;
            }
        }
        if stage == "content" {
            choice(&config["delivery"], &["buffered", "observe"])?;
            if config["delivery"] == "observe" {
                require(config["mode"] == "observe" && config["failureAction"] == "allow")?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audit_url_requires_public_destination() {
        for url in [
            "https://audit.example.com/v1",
            "https://8.8.8.8",
            "https://[2606:4700::1111]",
        ] {
            assert!(validate_public_audit_url(url).is_ok(), "{url}");
        }
        for url in [
            "ftp://audit.example.com",
            "https://user@audit.example.com",
            "http://localhost.",
            "http://test.localhost",
            "http://test.local",
            "http://test.internal",
            "http://127.0.0.1",
            "http://10.0.0.1",
            "http://169.254.0.1",
            "http://0.0.0.0",
            "http://255.255.255.255",
            "http://224.0.0.1",
            "http://[::1]",
            "http://[fc00::1]",
            "http://[fe80::1]",
            "http://[::ffff:127.0.0.1]",
        ] {
            assert!(validate_public_audit_url(url).is_err(), "{url}");
        }
    }

    #[test]
    fn audit_models_require_exact_numeric_versions_or_named_aliases() {
        for model in ["jev-latest", "jev-preview", "jev-1.2.3", "jev-00.01.02"] {
            assert!(valid_audit_model(model), "{model}");
        }
        for model in [
            "jev-1.2",
            "jev-1.2.3.4",
            "jev-1.2.3-rc.1",
            "jev-1.2.3+build",
        ] {
            assert!(!valid_audit_model(model), "{model}");
        }
    }

    #[test]
    fn defaults_and_bounds() {
        for kind in [
            WorkspaceSettingsKind::Features,
            WorkspaceSettingsKind::Pages,
        ] {
            assert!(kind.validate(&kind.defaults()).is_ok());
        }
        let mut pages = WorkspaceSettingsKind::Pages.defaults();
        pages["monitoring"]["thresholds"]["errorWarning"] = json!("11");
        assert!(WorkspaceSettingsKind::Pages.validate(&pages).is_err());
        pages = WorkspaceSettingsKind::Pages.defaults();
        pages["channelStatusEnabled"] = json!("false");
        assert!(WorkspaceSettingsKind::Pages.validate(&pages).is_err());
        pages = WorkspaceSettingsKind::Pages.defaults();
        pages["monitoring"]["qualityProbe"]["intervalHours"] = json!(0);
        assert!(WorkspaceSettingsKind::Pages.validate(&pages).is_err());
        pages["monitoring"]["qualityProbe"]["intervalHours"] = json!(169);
        assert!(WorkspaceSettingsKind::Pages.validate(&pages).is_err());
        pages["monitoring"]["qualityProbe"]["intervalHours"] = json!(6);
        pages["monitoring"]["qualityProbe"]["enabled"] = json!(true);
        assert!(WorkspaceSettingsKind::Pages.validate(&pages).is_ok());
        let cfg = ChannelMonitoringConfig::from_pages(&pages);
        assert_eq!(
            cfg.quality_probe,
            ChannelQualityProbeSettings {
                enabled: true,
                interval_hours: 6,
            }
        );
        let mut features = WorkspaceSettingsKind::Features.defaults();
        features["referral"]["rate"] = json!("100.01");
        assert!(WorkspaceSettingsKind::Features.validate(&features).is_err());
        features = WorkspaceSettingsKind::Features.defaults();
        features["audit"]["prompt"]["enabled"] = json!(true);
        assert!(WorkspaceSettingsKind::Features.validate(&features).is_err());
    }

    #[test]
    fn channel_monitoring_thresholds_and_ignored_errors() {
        let mut pages = WorkspaceSettingsKind::Pages.defaults();
        pages["monitoring"]["groupIds"] = json!(["grp_0123456789abcdef0123456789abcdef"]);
        pages["monitoring"]["ignoredErrors"] = json!(["client_cancelled", "rate_or_capacity"]);
        let cfg = ChannelMonitoringConfig::from_pages(&pages);
        assert!(cfg.channel_status_enabled);
        assert_eq!(cfg.group_ids.len(), 1);
        assert_eq!(cfg.thresholds.samples, 20);
        assert_eq!(cfg.thresholds.error_warning, 5.0);

        assert!(is_ignored_monitoring_error(
            &cfg.ignored_errors,
            "cancelled",
            Some("cancelled"),
            None,
            None,
            false,
            false
        ));
        assert!(is_ignored_monitoring_error(
            &cfg.ignored_errors,
            "failed",
            Some("rate_limited"),
            Some(429),
            Some(429),
            false,
            false
        ));
        assert!(!is_ignored_monitoring_error(
            &cfg.ignored_errors,
            "failed",
            Some("timeout"),
            Some(504),
            Some(504),
            false,
            false
        ));

        // Small samples have no reliable health classification.
        assert_eq!(
            evaluate_channel_health(
                true,
                10,
                Some(80.0),
                Some(10.0),
                Some(6000.0),
                &cfg.thresholds
            ),
            "insufficient"
        );
        // Above minimum samples evaluates error / TTFT / cache thresholds.
        assert_eq!(
            evaluate_channel_health(
                true,
                25,
                Some(94.0),
                Some(80.0),
                Some(500.0),
                &cfg.thresholds
            ),
            "warning"
        );
        assert_eq!(
            evaluate_channel_health(
                true,
                25,
                Some(88.0),
                Some(80.0),
                Some(500.0),
                &cfg.thresholds
            ),
            "critical"
        );
        assert_eq!(
            evaluate_channel_health(
                true,
                25,
                Some(100.0),
                Some(80.0),
                Some(3500.0),
                &cfg.thresholds
            ),
            "warning"
        );
        assert_eq!(
            evaluate_channel_health(
                true,
                25,
                Some(100.0),
                Some(15.0),
                Some(500.0),
                &cfg.thresholds
            ),
            "critical"
        );
        assert_eq!(
            evaluate_channel_health(
                false,
                25,
                Some(100.0),
                Some(80.0),
                Some(500.0),
                &cfg.thresholds
            ),
            "paused"
        );
        assert_eq!(
            evaluate_bucket_status(true, 10, 9, Some(500.0), &cfg.thresholds),
            "down"
        );
        assert_eq!(
            evaluate_bucket_status(true, 20, 19, Some(500.0), &cfg.thresholds),
            "degraded"
        );
        assert_eq!(
            evaluate_bucket_status(true, 0, 0, None, &cfg.thresholds),
            "empty"
        );
    }

    #[test]
    fn channel_group_quality_aggregates_probed_accounts() {
        let checked_at = Utc::now();
        assert_eq!(aggregate_channel_group_quality(0, 0, 0, None), None);
        assert_eq!(
            aggregate_channel_group_quality(2, 0, 0, Some(checked_at)).map(|q| q.state),
            Some(ChannelGroupQualityState::Normal)
        );
        assert_eq!(
            aggregate_channel_group_quality(2, 1, 0, Some(checked_at)).map(|q| q.state),
            Some(ChannelGroupQualityState::Suspected)
        );
        assert_eq!(
            aggregate_channel_group_quality(2, 0, 1, Some(checked_at)).map(|q| q.state),
            Some(ChannelGroupQualityState::Partial)
        );
        assert_eq!(
            aggregate_channel_group_quality(0, 1, 1, Some(checked_at)).map(|q| q.state),
            Some(ChannelGroupQualityState::Degraded)
        );
        assert_eq!(
            aggregate_channel_group_quality(0, 0, 1, Some(checked_at)).map(|q| q.state),
            Some(ChannelGroupQualityState::Degraded)
        );
    }
}
