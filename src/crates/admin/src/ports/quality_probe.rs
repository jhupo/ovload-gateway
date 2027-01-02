use async_trait::async_trait;
use chrono::{DateTime, Utc};
use ovload_core::account::AccountQualitySnapshot;

use super::store::AdminStoreResult;
use crate::model::MutationContext;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelQualityProbeSchedule {
    pub enabled: bool,
    pub interval_hours: u32,
    pub group_ids: Vec<String>,
}

impl Default for ChannelQualityProbeSchedule {
    fn default() -> Self {
        Self {
            enabled: false,
            interval_hours: 12,
            group_ids: Vec::new(),
        }
    }
}

#[async_trait]
pub trait QualityProbeStore: Send + Sync {
    async fn load_channel_quality_probe_schedule(
        &self,
    ) -> AdminStoreResult<ChannelQualityProbeSchedule>;

    async fn due_quality_probe_accounts(
        &self,
        now: DateTime<Utc>,
        schedule: &ChannelQualityProbeSchedule,
        limit: u32,
    ) -> AdminStoreResult<Vec<String>>;

    /// Compare against the supplied revision and return the committed revision.
    async fn save_quality_status(
        &self,
        account_id: &str,
        snapshot: &AccountQualitySnapshot,
        context: Option<&MutationContext>,
    ) -> AdminStoreResult<u64>;
}
