use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::routing::{ProviderKind, UpstreamModelId};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountQualityState {
    #[default]
    Unknown,
    Normal,
    Suspected,
    Degraded,
}

impl AccountQualityState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Normal => "normal",
            Self::Suspected => "suspected",
            Self::Degraded => "degraded",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        [Self::Unknown, Self::Normal, Self::Suspected, Self::Degraded]
            .into_iter()
            .find(|state| state.as_str() == value)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DegradedAccountAction {
    #[default]
    Deprioritize,
    Cooldown,
    TagOnly,
}

impl DegradedAccountAction {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Deprioritize => "deprioritize",
            Self::Cooldown => "cooldown",
            Self::TagOnly => "tag_only",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        [Self::Deprioritize, Self::Cooldown, Self::TagOnly]
            .into_iter()
            .find(|action| action.as_str() == value)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AccountQualitySnapshot {
    pub state: AccountQualityState,
    pub score: u8,
    pub total: u8,
    pub reasoning_tokens: Option<u64>,
    pub model: Option<String>,
    pub checked_at: Option<DateTime<Utc>>,
    pub deferred_until: Option<DateTime<Utc>>,
    pub consecutive_suspected: u8,
    pub consecutive_errors: u8,
    pub last_probe_error: Option<String>,
    pub schedule_override: Option<bool>,
    pub revision: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct QualityProbePolicy {
    pub enabled: bool,
    pub interval_hours: u32,
    pub degraded_action: DegradedAccountAction,
    pub provider_models: BTreeMap<ProviderKind, UpstreamModelId>,
}

impl Default for QualityProbePolicy {
    fn default() -> Self {
        Self {
            enabled: false,
            interval_hours: 12,
            degraded_action: DegradedAccountAction::default(),
            provider_models: BTreeMap::new(),
        }
    }
}

impl QualityProbePolicy {
    pub fn validate(&self) -> Result<(), &'static str> {
        if !(1..=168).contains(&self.interval_hours) {
            return Err("Quality probe interval must be between 1 and 168 hours");
        }
        if self.provider_models.len() > 32 {
            return Err("Quality probe supports at most 32 provider models");
        }
        Ok(())
    }
}

#[test]
fn quality_policy_validates_intervals_and_model_count() {
    let mut policy = QualityProbePolicy::default();
    assert_eq!(serde_json::to_value(&policy).unwrap(), serde_json::json!({
        "enabled": false, "intervalHours": 12, "degradedAction": "deprioritize", "providerModels": {}
    }));
    for hours in [0, 1, 168, 169] {
        policy.interval_hours = hours;
        assert_eq!(policy.validate().is_ok(), matches!(hours, 1 | 168));
    }
    policy.interval_hours = 12;
    for i in 0..33 {
        policy.provider_models.insert(
            ProviderKind::new(format!("provider{i}")).unwrap(),
            UpstreamModelId::new("test-model").unwrap(),
        );
        assert_eq!(policy.validate().is_ok(), i < 32);
    }
}
