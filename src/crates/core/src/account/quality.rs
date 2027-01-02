use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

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
    pub revision: u64,
}
