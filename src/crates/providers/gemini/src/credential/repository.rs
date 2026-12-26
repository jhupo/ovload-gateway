//! Encrypted Gemini credential loading and revision checks.

use std::sync::Arc;

use ovload_core::account::{
    CredentialRevision, ProviderAccount, ProviderAccountId, ProviderAccountStore,
};
use ovload_core::error::{ProviderError, ProviderErrorKind};
use ovload_core::routing::ProviderKind;
use ovload_core::upstream::UpstreamSendState;

use super::model::GeminiCredentialEnvelope;

pub struct GeminiCredentialRepository {
    provider_kind: ProviderKind,
    accounts: Arc<dyn ProviderAccountStore>,
}

impl GeminiCredentialRepository {
    #[must_use]
    pub fn new(provider_kind: ProviderKind, accounts: Arc<dyn ProviderAccountStore>) -> Self {
        Self {
            provider_kind,
            accounts,
        }
    }

    pub async fn list_accounts(&self) -> Result<Vec<ProviderAccount>, ProviderError> {
        self.accounts
            .list_for_provider(&self.provider_kind, None)
            .await
            .map_err(|_| {
                ProviderError::new(
                    ProviderErrorKind::ProviderInfrastructureUnavailable,
                    UpstreamSendState::NotSent,
                )
            })
    }

    pub async fn get_account(
        &self,
        account_id: &ProviderAccountId,
    ) -> Result<ProviderAccount, ProviderError> {
        self.accounts
            .get_account(account_id)
            .await
            .map_err(|_| {
                ProviderError::new(
                    ProviderErrorKind::ProviderInfrastructureUnavailable,
                    UpstreamSendState::NotSent,
                )
            })?
            .filter(|a| a.provider() == &self.provider_kind)
            .ok_or_else(|| {
                ProviderError::new(
                    ProviderErrorKind::NoEligibleAccount,
                    UpstreamSendState::NotSent,
                )
            })
    }

    pub async fn load_envelope(
        &self,
        account_id: &ProviderAccountId,
        expected_revision: CredentialRevision,
    ) -> Result<GeminiCredentialEnvelope, ProviderError> {
        let loaded = self
            .accounts
            .load_credential(account_id, expected_revision)
            .await
            .map_err(|_| {
                ProviderError::new(
                    ProviderErrorKind::ProviderInfrastructureUnavailable,
                    UpstreamSendState::NotSent,
                )
            })?;
        serde_json::from_value::<GeminiCredentialEnvelope>(serde_json::Value::Object(
            loaded.credential.expose_to_provider().clone(),
        ))
        .map_err(|_| {
            ProviderError::new(ProviderErrorKind::Unauthorized, UpstreamSendState::NotSent)
        })
    }
}
