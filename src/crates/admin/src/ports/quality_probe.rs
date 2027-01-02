use async_trait::async_trait;
use chrono::{DateTime, Utc};
use ovload_core::account::{AccountQualitySnapshot, QualityProbePolicy};

use super::store::AdminStoreResult;
use crate::model::MutationContext;

#[async_trait]
pub trait QualityProbeStore: Send + Sync {
    async fn due_quality_probe_accounts(
        &self,
        now: DateTime<Utc>,
        policy: &QualityProbePolicy,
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
