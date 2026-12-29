//! Claude `ProviderAdmin` implementation (OAuth + API key import, rotation, models, quota, profiles).

use std::sync::atomic::Ordering;
use std::time::Duration;

use async_trait::async_trait;
use chrono::Utc;
use ovload_admin::model::accounts::{
    CredentialState as AdminCredentialState, ProviderAccountCapabilities,
};
use ovload_admin::model::observability::{
    CalculatedBillingBreakdown, CurrencyCost, DashboardWireProfile, ProviderBillingInput,
};
use ovload_admin::model::pricing::ProviderPricingCatalog;
use ovload_admin::model::provider_credentials::{
    AuthorizationStarted, CompleteAuthorization, CredentialCommitGuard,
    PendingAuthorizationMutation, PrepareCredentialImport, PrepareCredentialRefresh,
    PrepareCredentialRotation, PreparedAuthorizationCommit, PreparedCredentialCreate,
    PreparedCredentialImport, PreparedCredentialRotation, PreparedCredentialRotationFacts,
    ProviderDocument, ProviderExport, ProviderExportCredentialInput, ProviderModel, ProviderModels,
    ProviderQuota, ProviderQuotaRequest,
};
use ovload_admin::ports::provider::{
    ProviderAdmin, ProviderAdminError, ProviderAdminErrorKind, ProviderUsagePricingInput,
};
use ovload_core::account::{
    CredentialRevision, OpaqueProviderData, ProviderAccount, ProviderAccountId,
};
use ovload_core::error::{ProviderError, ProviderErrorKind};
use ovload_core::metering::{
    BillingSurchargePolicy, CalculatedCostBreakdown, ModelPriceOverride, Money, Usage,
};
use ovload_core::operation::{GenerateRequest, Operation, ProtocolPayload};
use ovload_core::routing::{ProviderKind, UpstreamModelId};
use serde::Deserialize;
use serde_json::{Map, Value};

use super::network::{base_url, fetch_models};
use super::profile;
use super::{ClaudeCredential, ClaudeProvider, pricing};

#[derive(Deserialize)]
struct ImportDoc {
    #[serde(default = "default_claude_schema_version")]
    schema_version: u32,
    name: String,
    api_key: String,
    base_url: String,
    #[serde(default)]
    email: Option<String>,
    #[serde(default)]
    plan_type: Option<String>,
    #[serde(default)]
    authentication_kind: Option<String>,
    #[serde(default = "default_claude_enabled")]
    enabled: bool,
    #[serde(default)]
    oauth: Option<super::oauth::Tokens>,
}

#[derive(Deserialize)]
struct ImportBundle {
    accounts: Vec<ImportDoc>,
}

const fn default_claude_schema_version() -> u32 {
    1
}

const fn default_claude_enabled() -> bool {
    true
}

fn parse_claude_import_docs(
    doc: &Map<String, Value>,
) -> Result<Vec<ImportDoc>, ProviderAdminError> {
    if doc.contains_key("accounts") {
        let bundle: ImportBundle =
            serde_json::from_value(Value::Object(doc.clone())).map_err(|_| admin_invalid())?;
        if bundle.accounts.is_empty() {
            return Err(admin_invalid());
        }
        return Ok(bundle.accounts);
    }
    let single: ImportDoc =
        serde_json::from_value(Value::Object(doc.clone())).map_err(|_| admin_invalid())?;
    Ok(vec![single])
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RotationDoc {
    base_url: String,
    transport: String,
    api_key: Option<String>,
}

impl RotationDoc {
    fn apply(
        self,
        current: ClaudeCredential,
    ) -> Result<(ClaudeCredential, bool), ProviderAdminError> {
        if self.transport != "http" {
            return Err(admin_unsupported());
        }
        let current_base = base_url(&current.base_url).map_err(|_| admin_invalid())?;
        let base = base_url(&self.base_url).map_err(|_| admin_invalid())?;
        let preserve_credential_state = current_base == base
            && self
                .api_key
                .as_ref()
                .is_none_or(|key| key == &current.api_key);
        if self.api_key.is_none() && current_base.origin() != base.origin() {
            return Err(admin_invalid());
        }
        let credential = ClaudeCredential {
            schema_version: 1,
            api_key: self.api_key.unwrap_or(current.api_key),
            base_url: base.into(),
            oauth: None,
        };
        credential.validate().map_err(|_| admin_invalid())?;
        Ok((credential, preserve_credential_state))
    }
}

pub(crate) struct NoopCommitGuard;
impl CredentialCommitGuard for NoopCommitGuard {
    fn finish(self: Box<Self>) {}
}

fn admin_invalid() -> ProviderAdminError {
    ProviderAdminError::new(ProviderAdminErrorKind::Invalid)
}
fn admin_unsupported() -> ProviderAdminError {
    ProviderAdminError::new(ProviderAdminErrorKind::Unsupported)
}
pub(crate) fn admin_request_error(error: ProviderError) -> ProviderAdminError {
    let msg = match error.kind() {
        ProviderErrorKind::Unauthorized => {
            "Upstream rejected Claude credentials (401); check API key or reauthorize"
        }
        ProviderErrorKind::PermissionDenied => {
            "Upstream denied access (403); check Claude account permissions"
        }
        ProviderErrorKind::RateLimited => "Upstream rate limited (429); retry later",
        ProviderErrorKind::Timeout => {
            "Timed out connecting to Anthropic upstream; check outbound proxy and network"
        }
        ProviderErrorKind::Transport => {
            "Failed to connect to Anthropic upstream; check endpoint URL and network"
        }
        _ => "Claude service is temporarily unavailable; retry later",
    };
    let kind = match error.kind() {
        ProviderErrorKind::Unauthorized => ProviderAdminErrorKind::CredentialRefreshRequired,
        ProviderErrorKind::PermissionDenied => ProviderAdminErrorKind::UpstreamPermissionDenied,
        ProviderErrorKind::RateLimited | ProviderErrorKind::QuotaExhausted | ProviderErrorKind::ProviderInfrastructureUnavailable => ProviderAdminErrorKind::Unavailable,
        _ => ProviderAdminErrorKind::BadGateway,
    };
    ProviderAdminError::new(kind)
        .with_public_message(msg)
        .with_source(error)
}

#[async_trait]
impl ProviderAdmin for ClaudeProvider {
    fn account_capabilities(
        &self,
        _account_id: &ProviderAccountId,
        authentication_kind: &str,
    ) -> ProviderAccountCapabilities {
        let oauth = authentication_kind == "oauth";
        ProviderAccountCapabilities {
            quota: oauth,
            quota_refresh: oauth,
            profile: oauth,
            ..Default::default()
        }
    }

    fn client_profile_options(&self) -> Result<OpaqueProviderData, ProviderAdminError> {
        Ok(profile::options())
    }

    fn default_client_profile(&self) -> Option<OpaqueProviderData> {
        Some(profile::defaults())
    }

    fn preview_client_profile(
        &self,
        configuration: &OpaqueProviderData,
    ) -> Result<OpaqueProviderData, ProviderAdminError> {
        let status = self.release_service.status_snapshot();
        profile::preview(&status, configuration).map_err(|_| admin_invalid())
    }

    fn provider_kind(&self) -> &ProviderKind {
        &self.kind
    }

    async fn account_unavailable(&self, account_id: &ProviderAccountId) {
        super::network::evict_account_clients(account_id);
        self.catalogs.lock().await.remove(account_id);
        self.generation.fetch_add(1, Ordering::Relaxed);
    }

    async fn account_facts_changed(&self, account_ids: &[ProviderAccountId]) {
        let mut catalogs = self.catalogs.lock().await;
        for id in account_ids {
            super::network::evict_account_clients(id);
            catalogs.remove(id);
        }
        self.generation.fetch_add(1, Ordering::Relaxed);
    }

    async fn connection_test_operation(
        &self,
        model: &UpstreamModelId,
        input_text: &str,
    ) -> Result<Operation, ProviderAdminError> {
        self.connection_test_operation_with_reasoning(model, input_text, None)
            .await
    }

    async fn connection_test_operation_with_reasoning(
        &self,
        model: &UpstreamModelId,
        input_text: &str,
        reasoning_effort: Option<&str>,
    ) -> Result<Operation, ProviderAdminError> {
        let mut body = Map::new();
        body.insert("model".into(), Value::String(model.as_str().to_owned()));
        body.insert("input".into(), Value::String(input_text.to_owned()));
        body.insert("stream".into(), Value::Bool(true));
        body.insert("store".into(), Value::Bool(false));
        body.insert("max_output_tokens".into(), Value::from(64));
        if let Some(effort) = reasoning_effort
            .map(str::trim)
            .filter(|e| !e.is_empty() && !e.eq_ignore_ascii_case("default"))
        {
            body.insert("max_output_tokens".into(), Value::from(4096));
            body.insert(
                "reasoning".into(),
                serde_json::json!({ "effort": effort.to_ascii_lowercase() }),
            );
        }
        let payload = ProtocolPayload::json_object("openai", body).map_err(|_| admin_invalid())?;
        Ok(Operation::Generate(GenerateRequest::from_protocol_payload(
            payload,
        )))
    }

    fn pricing_catalog(&self) -> ProviderPricingCatalog {
        pricing::pricing_catalog()
    }

    fn dashboard_wire_profile(&self) -> Option<DashboardWireProfile> {
        None
    }

    fn calculated_billing(
        &self,
        input: &ProviderBillingInput,
    ) -> Result<Option<CalculatedBillingBreakdown>, ProviderAdminError> {
        let (Some(input_tokens), Some(output_tokens)) = (input.input_tokens, input.output_tokens)
        else {
            return Ok(None);
        };
        let usage = Usage {
            input_tokens: Some(input_tokens),
            output_tokens: Some(output_tokens),
            cached_input_tokens: Some(input.cached_input_tokens.unwrap_or_default()),
            cache_write_input_tokens: Some(input.cache_write_input_tokens.unwrap_or_default()),
            reasoning_output_tokens: None,
            image_input_tokens: Some(0),
            image_output_tokens: Some(0),
            total_tokens: Some(input_tokens.saturating_add(output_tokens)),
        };
        let tier = input.service_tier.as_deref();
        let Some(breakdown) = BillingSurchargePolicy::ALL.into_iter().find_map(|policy| {
            pricing::evaluate(&input.upstream_model_id, &usage, tier, None, policy).filter(
                |breakdown| {
                    currency_cost(breakdown.total_amount()).is_ok_and(|total| total == input.total)
                },
            )
        }) else {
            return Ok(None);
        };
        let total_amount = input.total.clone();
        Ok(Some(CalculatedBillingBreakdown {
            long_context_billing_applied: breakdown.long_context_billing_applied(),
            image: None,
            custom_multiplier_bps: breakdown.custom_multiplier_bps(),
            input_amount: currency_cost(breakdown.input_amount())?,
            output_amount: currency_cost(breakdown.output_amount())?,
            cache_read_amount: currency_cost(breakdown.cache_read_amount())?,
            cache_write_amount: currency_cost(breakdown.cache_write_amount())?,
            standard_amount: currency_cost(breakdown.standard_amount())?,
            total_amount,
            input_price_per_million: currency_cost(breakdown.input_price_per_million())?,
            output_price_per_million: currency_cost(breakdown.output_price_per_million())?,
            cache_read_price_per_million: currency_cost(breakdown.cache_read_price_per_million())?,
            cache_write_price_per_million: currency_cost(
                breakdown.cache_write_price_per_million(),
            )?,
            service_tier: breakdown.service_tier().map(str::to_owned),
            multiplier_percent: breakdown.multiplier_percent(),
        }))
    }

    fn evaluate_usage_pricing(
        &self,
        input: &ProviderUsagePricingInput,
        explicit_pricing: Option<&ModelPriceOverride>,
    ) -> Result<Option<CalculatedCostBreakdown>, ProviderAdminError> {
        Ok(pricing::evaluate(
            &input.upstream_model_id,
            &input.usage,
            input.service_tier.as_deref(),
            explicit_pricing,
            Default::default(),
        ))
    }

    async fn preview_import_models(
        &self,
        command: PrepareCredentialImport,
    ) -> Result<ProviderModels, ProviderAdminError> {
        let _slot = self
            .catalog_capacity
            .try_acquire()
            .map_err(|_| ProviderAdminError::new(ProviderAdminErrorKind::Unavailable))?;
        let prepared = self.prepare_import(command).await?;
        let entry = prepared
            .credentials
            .into_iter()
            .next()
            .ok_or_else(admin_invalid)?;
        let credential = ClaudeCredential::decode(
            entry
                .provider_material
                .expose_to_provider()
                .expose_to_provider(),
        )
        .map_err(|_| admin_invalid())?;
        let account = ProviderAccount::new(
            entry.account_id,
            self.kind.clone(),
            entry.name,
            None,
            entry.authentication_kind,
            CredentialRevision::new(1).map_err(|_| admin_invalid())?,
            None,
        )
        .with_outbound_proxy(entry.outbound_proxy);
        let models = tokio::time::timeout(
            Duration::from_secs(30),
            fetch_models(self.active_request_profile().await.map_err(admin_request_error)?.as_ref(), &account, &credential),
        )
        .await
        .map_err(|_| ProviderAdminError::new(ProviderAdminErrorKind::BadGateway))?
        .map_err(admin_request_error)?;
        Ok(ProviderModels {
            models: models
                .into_iter()
                .map(|id| ProviderModel {
                    name: id.as_str().to_owned(),
                    id,
                })
                .collect(),
            observed_at: Some(Utc::now()),
        })
    }

    async fn prepare_import(
        &self,
        command: PrepareCredentialImport,
    ) -> Result<PreparedCredentialImport, ProviderAdminError> {
        let items =
            parse_claude_import_docs(command.document.expose_to_provider().expose_to_provider())?;
        let observed_at = Utc::now();
        let mut credentials = Vec::with_capacity(items.len());
        for imported in items {
            if imported.name.trim().is_empty()
                || imported.name.len() > 512
                || imported.name.chars().any(char::is_control)
            {
                return Err(admin_invalid());
            }
            let is_oauth = imported.oauth.is_some();
            if let Some(kind) = imported.authentication_kind.as_deref()
                && kind != if is_oauth { "oauth" } else { "api_key" }
            {
                return Err(admin_invalid());
            }
            let email = imported
                .email
                .or_else(|| imported.oauth.as_ref().and_then(|o| o.email.clone()))
                .map(|e| e.trim().to_owned())
                .filter(|e| !e.is_empty());
            let upstream_user_id = imported.oauth.as_ref().map(|o| o.subject.clone());
            let expires_at = imported.oauth.as_ref().map(|o| o.expires_at);
            let credential = ClaudeCredential {
                schema_version: imported.schema_version,
                api_key: imported.api_key,
                base_url: base_url(&imported.base_url)
                    .map_err(|_| admin_invalid())?
                    .into(),
                oauth: imported.oauth,
            };
            credential.validate().map_err(|_| admin_invalid())?;
            let id = ProviderAccountId::new(format!("acct_{}", uuid::Uuid::now_v7().simple()))
                .map_err(|_| admin_invalid())?;
            credentials.push(PreparedCredentialCreate {
                model_access: None,
                outbound_proxy: command.default_outbound_proxy.clone(),
                account_id: id,
                provider_kind: self.kind.clone(),
                name: imported.name.trim().to_owned(),
                email,
                upstream_user_id,
                upstream_account_id: None,
                plan_type: imported.plan_type.filter(|p| !p.trim().is_empty()),
                authentication_kind: if is_oauth {
                    "oauth".to_owned()
                } else {
                    "api_key".to_owned()
                },
                provider_material: credential.document()?,
                has_refresh_token: is_oauth,
                access_token_expires_at: expires_at,
                next_refresh_at: expires_at.map(|t| t - chrono::TimeDelta::minutes(5)),
                enabled: imported.enabled,
                credential_state: AdminCredentialState::Unknown,
                credential_observed_at: observed_at,
            });
        }
        Ok(PreparedCredentialImport {
            provider_kind: self.kind.clone(),
            credentials,
        })
    }

    async fn prepare_rotation(
        &self,
        command: PrepareCredentialRotation,
    ) -> Result<PreparedCredentialRotation, ProviderAdminError> {
        if command.account.provider_kind != self.kind
            || command.account.authentication_kind != "api_key"
        {
            return Err(admin_invalid());
        }
        let rotation: RotationDoc = serde_json::from_value(Value::Object(
            command
                .provider_material
                .expose_to_provider()
                .expose_to_provider()
                .clone(),
        ))
        .map_err(|_| admin_invalid())?;
        let id = ProviderAccountId::new(command.account.id.clone()).map_err(|_| admin_invalid())?;
        let revision = CredentialRevision::new(command.account.credential_revision.get())
            .map_err(|_| admin_invalid())?;
        let loaded = self
            .ports
            .accounts()
            .load_credential(&id, revision)
            .await
            .map_err(|_| ProviderAdminError::new(ProviderAdminErrorKind::Conflict))?;
        let current = ClaudeCredential::decode(loaded.credential.expose_to_provider())
            .map_err(|_| ProviderAdminError::new(ProviderAdminErrorKind::Internal))?;
        let (credential, preserve_credential_state) = rotation.apply(current)?;
        Ok(PreparedCredentialRotation::new(
            PreparedCredentialRotationFacts {
                account_id: id,
                provider_kind: self.kind.clone(),
                expected_credential_revision: command.account.credential_revision,
                replacement_identity: None,
                name: command.account.name,
                email: command.account.email,
                plan_type: command.account.plan_type,
                preserve_profile: true,
                preserve_credential_state,
                provider_material: credential.document()?,
                has_refresh_token: false,
                access_token_expires_at: None,
                next_refresh_at: None,
            },
            Box::new(NoopCommitGuard),
        ))
    }

    async fn account_configuration(
        &self,
        account_id: &ProviderAccountId,
    ) -> Result<Option<ProviderDocument>, ProviderAdminError> {
        let account = self
            .account(account_id)
            .await
            .map_err(|_| ProviderAdminError::new(ProviderAdminErrorKind::NotFound))?;
        let loaded = self
            .ports
            .accounts()
            .load_credential(account_id, account.revision())
            .await
            .map_err(|_| ProviderAdminError::new(ProviderAdminErrorKind::Unavailable))?;
        let credential = ClaudeCredential::decode(loaded.credential.expose_to_provider())
            .map_err(|_| ProviderAdminError::new(ProviderAdminErrorKind::Internal))?;
        let fields = Map::from_iter([
            ("base_url".into(), Value::String(credential.base_url)),
            ("transport".into(), Value::String("http".into())),
        ]);
        Ok(Some(ProviderDocument::new(OpaqueProviderData::new(fields))))
    }

    async fn models(
        &self,
        account_id: &ProviderAccountId,
        refresh: bool,
    ) -> Result<ProviderModels, ProviderAdminError> {
        let account = self
            .account(account_id)
            .await
            .map_err(|_| ProviderAdminError::new(ProviderAdminErrorKind::NotFound))?;
        let catalog = self
            .catalog(&account, refresh)
            .await
            .map_err(admin_request_error)?;
        Ok(ProviderModels {
            models: catalog
                .models
                .into_iter()
                .map(|id| ProviderModel {
                    name: id.as_str().to_owned(),
                    id,
                })
                .collect(),
            observed_at: Some(catalog.observed_at),
        })
    }

    async fn quota(
        &self,
        request: ProviderQuotaRequest,
    ) -> Result<ProviderQuota, ProviderAdminError> {
        self.fetch_quota(request).await
    }

    async fn start_authorization(
        &self,
        pending: PendingAuthorizationMutation,
    ) -> Result<AuthorizationStarted, ProviderAdminError> {
        self.start_oauth(pending).await
    }

    async fn complete_authorization(
        &self,
        command: CompleteAuthorization,
    ) -> Result<PreparedAuthorizationCommit, ProviderAdminError> {
        self.complete_oauth(command).await
    }

    async fn prepare_refresh(
        &self,
        command: PrepareCredentialRefresh,
    ) -> Result<PreparedCredentialRotation, ProviderAdminError> {
        self.prepare_oauth_refresh(command).await
    }

    async fn export_credentials(
        &self,
        credentials: Vec<ProviderExportCredentialInput>,
    ) -> Result<ProviderExport, ProviderAdminError> {
        let mut account_ids = Vec::with_capacity(credentials.len());
        let mut entries = Vec::with_capacity(credentials.len());
        for input in credentials {
            if input.account.provider_kind != self.kind {
                return Err(admin_invalid());
            }
            let account_id =
                ProviderAccountId::new(input.account.id.clone()).map_err(|_| admin_invalid())?;
            let material = ClaudeCredential::decode(
                input
                    .provider_material
                    .expose_to_provider()
                    .expose_to_provider(),
            )
            .map_err(|_| ProviderAdminError::new(ProviderAdminErrorKind::Internal))?;
            account_ids.push(account_id);
            entries.push(serde_json::json!({
                "schema_version": material.schema_version,
                "id": input.account.id,
                "name": input.account.name,
                "email": input.account.email,
                "authentication_kind": input.account.authentication_kind,
                "plan_type": input.account.plan_type,
                "enabled": input.account.enabled,
                "base_url": material.base_url,
                "api_key": material.api_key,
                "oauth": material.oauth,
            }));
        }
        let mut doc = Map::new();
        doc.insert("schema_version".to_owned(), Value::from(1));
        doc.insert(
            "provider".to_owned(),
            Value::String(self.kind.as_str().to_owned()),
        );
        doc.insert(
            "exported_at".to_owned(),
            Value::String(Utc::now().to_rfc3339()),
        );
        doc.insert("accounts".to_owned(), Value::Array(entries));
        Ok(ProviderExport {
            provider_kind: self.kind.clone(),
            account_ids,
            document: ProviderDocument::new(OpaqueProviderData::new(doc)),
        })
    }
}

fn currency_cost(money: Money) -> Result<CurrencyCost, ProviderAdminError> {
    CurrencyCost::from_money(money)
        .ok_or_else(|| ProviderAdminError::new(ProviderAdminErrorKind::Internal))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotation_requires_a_key_for_new_origins_and_resets_changed_credentials() {
        let rotate = |base: &str, key: Option<&str>| {
            RotationDoc {
                base_url: base.into(),
                api_key: key.map(str::to_owned),
                transport: "http".into(),
            }
            .apply(ClaudeCredential {
                schema_version: 1,
                api_key: "test-key".into(),
                base_url: "https://relay.example/v1".into(),
                oauth: None,
            })
        };
        assert!(
            rotate("https://RELAY.example:443/v1/messages/", None)
                .unwrap()
                .1
        );
        assert!(!rotate("https://relay.example/proxy", None).unwrap().1);
        assert!(
            !rotate("https://relay.example/v1", Some("new-key"))
                .unwrap()
                .1
        );
        for base in ["https://other.example/v1", "https://relay.example:8443/v1"] {
            assert!(
                matches!(rotate(base, None), Err(error) if error.kind() == ProviderAdminErrorKind::Invalid)
            );
            assert!(!rotate(base, Some("new-key")).unwrap().1);
        }
    }

    #[test]
    fn parse_claude_import_accepts_single_and_exported_bundle() {
        let single = serde_json::json!({
            "schema_version": 1,
            "name": "relay-1",
            "api_key": "sk-ant-api03-test",
            "base_url": "https://api.anthropic.com"
        });
        let docs = parse_claude_import_docs(single.as_object().unwrap()).unwrap();
        assert_eq!(docs.len(), 1);
        assert_eq!(docs[0].name, "relay-1");
        assert!(docs[0].oauth.is_none());

        let exported = serde_json::json!({
            "schema_version": 1,
            "provider": "claude",
            "exported_at": "2026-11-26T00:00:00Z",
            "accounts": [
                {
                    "schema_version": 1,
                    "id": "acct_1",
                    "name": "api-relay",
                    "authentication_kind": "api_key",
                    "enabled": true,
                    "base_url": "https://api.anthropic.com",
                    "api_key": "sk-ant-api03-key"
                },
                {
                    "schema_version": 1,
                    "id": "acct_2",
                    "name": "oauth-sub",
                    "email": "dev@example.com",
                    "authentication_kind": "oauth",
                    "plan_type": "max",
                    "enabled": false,
                    "base_url": "https://api.anthropic.com",
                    "api_key": "sk-ant-oat01-token",
                    "oauth": {
                        "refresh_token": "sk-ant-ort01-refresh",
                        "expires_at": "2026-12-01T00:00:00Z",
                        "subject": "sub_123",
                        "email": "dev@example.com"
                    }
                }
            ]
        });
        let bundle = parse_claude_import_docs(exported.as_object().unwrap()).unwrap();
        assert_eq!(bundle.len(), 2);
        assert!(bundle[0].enabled);
        assert!(!bundle[1].enabled);
        assert_eq!(
            bundle[1].oauth.as_ref().map(|o| o.subject.as_str()),
            Some("sub_123")
        );
    }
}
