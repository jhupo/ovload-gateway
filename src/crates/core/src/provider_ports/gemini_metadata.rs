//! Storage port for Gemini account metadata.

use futures::future::BoxFuture;

use crate::account::{CredentialRevision, ProviderAccountId};

use super::ProviderStoreError;

/// Non-sensitive routing and activation metadata for a Gemini account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeminiAccountMetadataRecord {
    pub account_id: ProviderAccountId,
    pub channel_kind: String,
    pub cloudaicompanion_project: Option<String>,
    pub onboarding_state: String,
    pub google_one_ai_credits_available: bool,
    pub action_required_verify_url: Option<String>,
}

/// Gemini metadata storage guarded by the provider account revision.
pub trait GeminiAccountMetadataPort: Send + Sync {
    fn project_reference(&self, project: &str) -> String;

    /// Upsert metadata only if the provider account revision matches.
    fn upsert_fenced<'a>(
        &'a self,
        record: GeminiAccountMetadataRecord,
        expected_revision: CredentialRevision,
    ) -> BoxFuture<'a, Result<bool, ProviderStoreError>>;

    /// Record the verification URL for a validation-required account.
    fn record_action_required<'a>(
        &'a self,
        account_id: &'a ProviderAccountId,
        expected_revision: CredentialRevision,
        verify_url: Option<&'a str>,
    ) -> BoxFuture<'a, Result<bool, ProviderStoreError>>;

    fn clear_action_required<'a>(
        &'a self,
        account_id: &'a ProviderAccountId,
        expected_revision: CredentialRevision,
    ) -> BoxFuture<'a, Result<(), ProviderStoreError>>;
}
