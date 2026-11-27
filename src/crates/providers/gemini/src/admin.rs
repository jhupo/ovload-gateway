//! Gemini 管理面完整适配器（双通道导入、Google OAuth2 PKCE 授权、Token 刷新、实时配额与目录同步）

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use base64::{
    Engine as _,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use chrono::{TimeDelta, Utc};
use ovload_admin::{
    model::{
        AdminError,
        accounts::{CredentialState, ProviderAccountCapabilities},
        observability::{
            CalculatedBillingBreakdown, CurrencyCost, DashboardWireProfile, ProviderBillingInput,
        },
        pricing::ProviderPricingCatalog,
        provider_credentials::{
            AuthorizationCommitGuard, AuthorizationMutationTarget, AuthorizationOwner,
            AuthorizationOwnerBinding, AuthorizationStarted, CompleteAuthorization,
            CredentialCommitGuard, PendingAuthorizationMutation, PrepareCredentialImport,
            PrepareCredentialRefresh, PrepareCredentialRotation, PreparedAuthorizationCommit,
            PreparedAuthorizationCredential, PreparedCredentialCreate, PreparedCredentialImport,
            PreparedCredentialRotation, PreparedCredentialRotationFacts, ProviderDocument,
            ProviderExport, ProviderExportCredentialInput, ProviderModel, ProviderModels,
            ProviderQuota, ProviderQuotaRequest, ProviderQuotaWindow, QuotaLocalUsageAttribution,
        },
    },
    ports::provider::{ProviderAdmin, ProviderAdminError, ProviderAdminErrorKind},
};
use ovload_core::{
    account::{CredentialRevision, OpaqueProviderData, ProviderAccountId},
    operation::{GenerateRequest, Operation, ProtocolPayload},
    provider_ports::{
        GeminiAccountMetadataRecord, NewOAuthPendingFlow, OAuthPendingBinding,
        OAuthPendingClaimOutcome, OAuthPendingConsumeOutcome, OAuthPendingFlowPort,
        OAuthPendingPutOutcome, OAuthPendingReleaseOutcome,
    },
    routing::{ProviderKind, UpstreamModelId},
};
use secrecy::ExposeSecret;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::credential::model::{GeminiChannelKind, GeminiCredentialEnvelope};
use crate::credential::oauth::{
    GOOGLE_OAUTH_AUTH_URL, GOOGLE_OAUTH_TOKEN_URL, OAuthTokenResponse, build_refresh_form,
    resolve_oauth_client_credentials,
};
use crate::credential::onboarding::resolve_or_onboard_project;
use crate::credential::quota::{
    GeminiQuotaSyncResult, GeminiQuotaWindowSample, fetch_available_models_and_credits,
};
use crate::provider::GeminiProvider;
use crate::transport::catalog::{GeminiCatalogSnapshot, default_catalog_models};

const GEMINI_REDIRECT_URI: &str = "https://antigravity.google/oauth-callback";
const GEMINI_OAUTH_SCOPES: &str = "openid https://www.googleapis.com/auth/cloud-platform https://www.googleapis.com/auth/userinfo.email https://www.googleapis.com/auth/userinfo.profile https://www.googleapis.com/auth/cclog https://www.googleapis.com/auth/experimentsandconfigs";

#[derive(Deserialize)]
struct GeminiImportDocument {
    #[serde(default = "default_import_name")]
    name: String,
    #[serde(default)]
    email: Option<String>,
    #[serde(default)]
    plan_type: Option<String>,
    #[serde(default = "default_import_enabled")]
    enabled: bool,
    #[serde(default)]
    channel_kind: GeminiChannelKind,
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    cloudaicompanion_project: Option<String>,
    #[serde(default)]
    expires_at_ms: Option<i64>,
    #[serde(default)]
    google_one_ai_credits_available: bool,
}

#[derive(Deserialize)]
struct GeminiImportBundle {
    accounts: Vec<GeminiImportDocument>,
}

fn default_import_name() -> String {
    "Gemini Account".to_owned()
}

const fn default_import_enabled() -> bool {
    true
}

fn parse_gemini_import_documents(
    doc: &Map<String, Value>,
) -> Result<Vec<GeminiImportDocument>, ProviderAdminError> {
    if doc.contains_key("accounts") {
        let bundle: GeminiImportBundle =
            serde_json::from_value(Value::Object(doc.clone())).map_err(|_| invalid())?;
        if bundle.accounts.is_empty() {
            return Err(invalid());
        }
        return Ok(bundle.accounts);
    }
    let single: GeminiImportDocument =
        serde_json::from_value(Value::Object(doc.clone())).map_err(|_| invalid())?;
    Ok(vec![single])
}

struct NoopCommitGuard;
impl CredentialCommitGuard for NoopCommitGuard {
    fn finish(self: Box<Self>) {}
}

struct PendingOAuthGuard {
    port: Arc<dyn OAuthPendingFlowPort>,
    kind: ProviderKind,
    flow: OAuthPendingBinding,
    owner: OAuthPendingBinding,
    claim: OAuthPendingBinding,
}

#[async_trait]
impl AuthorizationCommitGuard for PendingOAuthGuard {
    async fn commit(self: Box<Self>) -> Result<(), AdminError> {
        match self
            .port
            .consume_claim(&self.kind, &self.flow, &self.owner, &self.claim)
            .await
            .map_err(|_| AdminError::unavailable("authorization state could not be confirmed"))?
        {
            OAuthPendingConsumeOutcome::Consumed => Ok(()),
            _ => Err(AdminError::conflict("authorization state changed")),
        }
    }

    async fn abort(self: Box<Self>) -> Result<(), AdminError> {
        match self
            .port
            .release_claim(&self.kind, &self.flow, &self.owner, &self.claim)
            .await
            .map_err(|_| AdminError::unavailable("authorization state could not be released"))?
        {
            OAuthPendingReleaseOutcome::Released => Ok(()),
            _ => Err(AdminError::conflict("authorization state changed")),
        }
    }
}

pub struct GeminiAdminProvider {
    provider: Arc<GeminiProvider>,
}

impl GeminiAdminProvider {
    #[must_use]
    pub fn new(provider: Arc<GeminiProvider>) -> Self {
        Self { provider }
    }

    async fn fetch_quota_sync_with_refresh(
        &self,
        account: ovload_core::account::ProviderAccount,
    ) -> Result<
        (
            ovload_core::account::ProviderAccount,
            GeminiCredentialEnvelope,
            GeminiQuotaSyncResult,
        ),
        ProviderAdminError,
    > {
        let (mut active_account, mut active_env) = match self
            .provider
            .refresh_oauth_if_needed(account.clone(), false)
            .await
        {
            Ok(pair) => pair,
            Err(err) if err.kind() == ovload_core::error::ProviderErrorKind::Unauthorized => {
                return Err(admin_err(ProviderAdminErrorKind::CredentialRefreshRequired));
            }
            Err(_) => {
                let env = self
                    .provider
                    .repository()
                    .load_envelope(account.id(), account.revision())
                    .await
                    .map_err(|_| unavailable())?;
                (account, env)
            }
        };

        let proxy_url = active_account
            .outbound_proxy()
            .map(|p| p.expose_url().to_owned());
        let client = self
            .provider
            .transport()
            .build_account_reqwest_client(proxy_url.as_deref())
            .map_err(|_| unavailable())?;

        match fetch_available_models_and_credits(
            &client,
            &self.provider.config().sandbox_origin,
            active_env.channel_kind,
            &active_env.access_secret(),
            active_env.cloudaicompanion_project.as_deref(),
        )
        .await
        {
            Ok(sync) => Ok((active_account, active_env, sync)),
            Err(err)
                if err.status() == Some(reqwest::StatusCode::UNAUTHORIZED)
                    && active_account.authentication_kind() == "oauth" =>
            {
                let (refreshed_account, refreshed_env) = self
                    .provider
                    .refresh_oauth_if_needed(active_account, true)
                    .await
                    .map_err(|e| {
                        if e.kind() == ovload_core::error::ProviderErrorKind::Unauthorized {
                            admin_err(ProviderAdminErrorKind::CredentialRefreshRequired)
                        } else {
                            bad_gateway()
                        }
                    })?;
                active_account = refreshed_account;
                active_env = refreshed_env;
                let sync = fetch_available_models_and_credits(
                    &client,
                    &self.provider.config().sandbox_origin,
                    active_env.channel_kind,
                    &active_env.access_secret(),
                    active_env.cloudaicompanion_project.as_deref(),
                )
                .await
                .map_err(|_| bad_gateway())?;
                Ok((active_account, active_env, sync))
            }
            Err(_) => Err(bad_gateway()),
        }
    }

    async fn complete_claimed_authorization(
        &self,
        command: &CompleteAuthorization,
        pending_data: &OpaqueProviderData,
    ) -> Result<PreparedAuthorizationCommit, ProviderAdminError> {
        #[derive(Deserialize)]
        struct StoredPending {
            verifier: String,
            state: String,
            mutation: Map<String, Value>,
        }

        #[derive(Deserialize)]
        struct GoogleUserInfo {
            sub: Option<String>,
            email: Option<String>,
        }

        let (client_id, client_secret) = oauth_client_credentials()?;
        let stored: StoredPending =
            serde_json::from_value(Value::Object(pending_data.expose_to_provider().clone()))
                .map_err(|_| invalid())?;
        let mutation =
            PendingAuthorizationMutation::from_storage_v1(Value::Object(stored.mutation))
                .map_err(|_| invalid())?;
        if mutation.provider_kind() != self.provider.kind()
            || !mutation.owner_binding().matches_context(&command.context)
        {
            return Err(invalid());
        }

        let code = parse_gemini_callback_code(&command.callback_url, &stored.state)?;

        let proxy_url = mutation
            .outbound_proxy()
            .map(|p| p.expose_url().to_owned());
        let client = self
            .provider
            .transport()
            .build_account_reqwest_client(proxy_url.as_deref())
            .map_err(|_| unavailable())?;
        let token_resp: OAuthTokenResponse = client
            .post(GOOGLE_OAUTH_TOKEN_URL)
            .form(&[
                ("client_id", client_id.as_str()),
                ("client_secret", client_secret.as_str()),
                ("code", code.as_str()),
                ("code_verifier", stored.verifier.as_str()),
                ("redirect_uri", GEMINI_REDIRECT_URI),
                ("grant_type", "authorization_code"),
            ])
            .send()
            .await
            .map_err(|_| bad_gateway())?
            .error_for_status()
            .map_err(|_| bad_gateway())?
            .json()
            .await
            .map_err(|_| bad_gateway())?;

        let userinfo: Option<GoogleUserInfo> = match client
            .get("https://www.googleapis.com/oauth2/v3/userinfo")
            .bearer_auth(&token_resp.access_token)
            .send()
            .await
        {
            Ok(resp) if resp.status().is_success() => resp.json().await.ok(),
            _ => None,
        };
        let subject = userinfo
            .as_ref()
            .and_then(|u| u.sub.as_deref())
            .filter(|id| !id.is_empty() && id.len() <= 512)
            .map(str::to_owned);
        let email = userinfo
            .as_ref()
            .and_then(|u| u.email.as_deref())
            .filter(|e| !e.trim().is_empty())
            .map(str::to_owned);

        let access_secret = secrecy::SecretString::from(token_resp.access_token.clone());
        let project = resolve_or_onboard_project(
            &client,
            &self.provider.config().sandbox_origin,
            GeminiChannelKind::Antigravity,
            &access_secret,
            None,
        )
        .await
        .ok();
        let expires_at = token_resp
            .expires_in
            .map(|secs| Utc::now() + TimeDelta::seconds(secs));
        let envelope = GeminiCredentialEnvelope {
            schema_version: 2,
            channel_kind: GeminiChannelKind::Antigravity,
            access_token: token_resp.access_token,
            refresh_token: token_resp.refresh_token.clone(),
            cloudaicompanion_project: project,
            expires_at_ms: expires_at.map(|t| t.timestamp_millis()),
            google_one_ai_credits_available: false,
        };
        let credential = match mutation.target() {
            AuthorizationMutationTarget::Create { name } => {
                let account_id =
                    ProviderAccountId::new(format!("acct_{}", uuid::Uuid::now_v7().simple()))
                        .map_err(|_| invalid())?;
                PreparedAuthorizationCredential::Create(Box::new(PreparedCredentialCreate {
                    model_access: None,
                    outbound_proxy: mutation.outbound_proxy().cloned(),
                    account_id,
                    provider_kind: self.provider.kind().clone(),
                    name: name.into(),
                    email,
                    upstream_user_id: subject,
                    upstream_account_id: None,
                    plan_type: Some("antigravity".to_owned()),
                    authentication_kind: "oauth".to_owned(),
                    provider_material: envelope_to_document(&envelope)?,
                    has_refresh_token: token_resp.refresh_token.is_some(),
                    access_token_expires_at: expires_at,
                    next_refresh_at: expires_at.map(|t| t - TimeDelta::minutes(5)),
                    enabled: true,
                    credential_state: CredentialState::Ready,
                    credential_observed_at: Utc::now(),
                }))
            }
            AuthorizationMutationTarget::Reauthorize { account_id } => {
                let account = self
                    .provider
                    .repository()
                    .get_account(account_id)
                    .await
                    .map_err(|_| unavailable())?;
                if let (Some(existing), Some(current)) =
                    (account.upstream_user_id(), subject.as_deref())
                    && existing != current
                {
                    return Err(admin_err(ProviderAdminErrorKind::Conflict));
                }
                PreparedAuthorizationCredential::Reauthorize(Box::new(
                    PreparedCredentialRotation::new(
                        PreparedCredentialRotationFacts {
                            account_id: account_id.clone(),
                            provider_kind: self.provider.kind().clone(),
                            expected_credential_revision: ovload_admin::model::Revision::new(
                                account.revision().get(),
                            )
                            .map_err(|_| invalid())?,
                            replacement_identity: None,
                            name: account.name().to_owned(),
                            email: email.or_else(|| account.email().map(str::to_owned)),
                            plan_type: Some("antigravity".to_owned()),
                            preserve_profile: true,
                            preserve_credential_state: false,
                            provider_material: envelope_to_document(&envelope)?,
                            has_refresh_token: token_resp.refresh_token.is_some(),
                            access_token_expires_at: expires_at,
                            next_refresh_at: expires_at.map(|t| t - TimeDelta::minutes(5)),
                        },
                        Box::new(NoopCommitGuard),
                    ),
                ))
            }
        };
        Ok(PreparedAuthorizationCommit::new(mutation, credential))
    }
}

/// 解析 Gemini Antigravity OAuth 回调：支持官方回调 URL、本地回环回调 URL、`code#state` 及手动授权页裸 `code`
pub fn parse_gemini_callback_code(
    callback: &str,
    expected_state: &str,
) -> Result<String, ProviderAdminError> {
    let callback = callback.trim();
    if callback.is_empty() || callback.len() > 16_384 || callback.chars().any(char::is_control) {
        return Err(invalid());
    }
    if callback.contains("://") {
        let url = url::Url::parse(callback).map_err(|_| invalid())?;
        let expected = url::Url::parse(GEMINI_REDIRECT_URI).map_err(|_| invalid())?;
        let hosted = url.origin() == expected.origin() && url.path() == expected.path();
        let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
            && url.port().is_some()
            && matches!(url.path(), "/oauth-callback" | "/auth/callback");
        if (!hosted && !local)
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
        {
            return Err(invalid());
        }
        let values: Vec<_> = url.query_pairs().collect();
        let states: Vec<_> = values.iter().filter(|(k, _)| k == "state").collect();
        let codes: Vec<_> = values.iter().filter(|(k, _)| k == "code").collect();
        if codes.len() != 1
            || codes[0].1.is_empty()
            || states.len() != 1
            || states[0].1 != expected_state
            || values.iter().any(|(k, _)| k == "error")
        {
            return Err(invalid());
        }
        return Ok(codes[0].1.to_string());
    }
    if let Some((code, returned_state)) = callback.split_once('#') {
        if returned_state != expected_state || code.is_empty() {
            return Err(invalid());
        }
        return Ok(code.to_owned());
    }
    if callback.contains(char::is_whitespace) {
        return Err(invalid());
    }
    Ok(callback.to_owned())
}

fn admin_err(kind: ProviderAdminErrorKind) -> ProviderAdminError {
    ProviderAdminError::new(kind)
}

fn invalid() -> ProviderAdminError {
    admin_err(ProviderAdminErrorKind::Invalid)
}

fn unavailable() -> ProviderAdminError {
    admin_err(ProviderAdminErrorKind::Unavailable)
}

fn bad_gateway() -> ProviderAdminError {
    admin_err(ProviderAdminErrorKind::BadGateway)
}

fn random_urlsafe_token() -> Result<String, ProviderAdminError> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| unavailable())?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

fn hash_owner(owner: &AuthorizationOwner) -> String {
    let raw = match owner {
        AuthorizationOwner::ManagementSession { principal_id } => {
            format!("management:{principal_id}")
        }
        AuthorizationOwner::AdminSession { admin_user_id } => format!("admin:{admin_user_id}"),
        AuthorizationOwner::AdminApiKey => "key".to_owned(),
        AuthorizationOwner::System => "system".to_owned(),
    };
    hex::encode(Sha256::digest(raw.as_bytes()))
}

fn oauth_client_credentials() -> Result<(String, String), ProviderAdminError> {
    resolve_oauth_client_credentials().ok_or_else(|| {
        unavailable().with_public_message(
            "Gemini OAuth credentials are not configured (CPR_ANTIGRAVITY_CLIENT_ID / CPR_ANTIGRAVITY_CLIENT_SECRET)",
        )
    })
}

fn envelope_to_document(
    envelope: &GeminiCredentialEnvelope,
) -> Result<ProviderDocument, ProviderAdminError> {
    let value = serde_json::to_value(envelope).map_err(|_| invalid())?;
    let map = value.as_object().cloned().ok_or_else(invalid)?;
    Ok(ProviderDocument::new(OpaqueProviderData::new(map)))
}

#[async_trait]
impl ProviderAdmin for GeminiAdminProvider {
    fn provider_kind(&self) -> &ProviderKind {
        self.provider.kind()
    }

    fn account_capabilities(
        &self,
        _account_id: &ProviderAccountId,
        authentication_kind: &str,
    ) -> ProviderAccountCapabilities {
        let oauth = authentication_kind == "oauth";
        ProviderAccountCapabilities {
            quota: oauth,
            quota_refresh: oauth,
            ..Default::default()
        }
    }

    async fn account_unavailable(&self, _account_id: &ProviderAccountId) {
        self.provider.bump_catalog_generation();
    }

    async fn account_facts_changed(&self, _account_ids: &[ProviderAccountId]) {
        self.provider.bump_catalog_generation();
    }

    async fn connection_test_operation(
        &self,
        upstream_model: &UpstreamModelId,
        input_text: &str,
    ) -> Result<Operation, ProviderAdminError> {
        self.connection_test_operation_with_reasoning(upstream_model, input_text, None)
            .await
    }

    async fn connection_test_operation_with_reasoning(
        &self,
        upstream_model: &UpstreamModelId,
        input_text: &str,
        reasoning_effort: Option<&str>,
    ) -> Result<Operation, ProviderAdminError> {
        let mut body = Map::new();
        body.insert("model".into(), Value::String(upstream_model.as_str().to_owned()));
        body.insert(
            "contents".into(),
            json!([{ "role": "user", "parts": [{ "text": input_text }] }]),
        );
        if let Some(effort) = reasoning_effort
            .map(str::trim)
            .filter(|e| !e.is_empty() && !e.eq_ignore_ascii_case("default"))
        {
            if effort.eq_ignore_ascii_case("none") {
                body.insert(
                    "generationConfig".into(),
                    json!({ "thinkingConfig": { "thinkingBudget": 0 } }),
                );
            } else {
                body.insert(
                    "generationConfig".into(),
                    json!({ "thinkingConfig": { "thinkingLevel": effort.to_ascii_uppercase() } }),
                );
            }
            body.insert("reasoning".into(), json!({ "effort": effort.to_ascii_lowercase() }));
        }
        let payload = ProtocolPayload::json_object("gemini", body).map_err(|_| invalid())?;
        Ok(Operation::Generate(GenerateRequest::from_protocol_payload(
            payload,
        )))
    }

    fn connection_test_kind(&self, model: &str, _authentication: &str) -> Option<&'static str> {
        let lower = model.to_ascii_lowercase();
        if lower.contains("image") || lower.contains("imagen") {
            return Some("image");
        }
        if ["embedding", "tts", "whisper", "audio", "video", "veo"]
            .iter()
            .any(|part| lower.contains(part))
        {
            return None;
        }
        Some("text")
    }

    fn connection_test_images(
        &self,
        wire: &[ovload_core::event::ProtocolWireEvent],
    ) -> Vec<String> {
        let mut images = Vec::new();
        for event in wire {
            if !event.has_json_data() {
                continue;
            }
            let data = event.data();
            let Some(candidates) = data.get("candidates").and_then(Value::as_array) else {
                continue;
            };
            for candidate in candidates {
                let Some(parts) = candidate
                    .get("content")
                    .and_then(|c| c.get("parts"))
                    .and_then(Value::as_array)
                else {
                    continue;
                };
                for part in parts {
                    if images.len() >= 4 {
                        return images;
                    }
                    let Some(inline) = part.get("inlineData").and_then(Value::as_object) else {
                        continue;
                    };
                    let Some(b64) = inline.get("data").and_then(Value::as_str) else {
                        continue;
                    };
                    if b64.len() > 8 * 1024 * 1024 {
                        continue;
                    }
                    let Ok(bytes) = STANDARD.decode(b64) else {
                        continue;
                    };
                    let mime = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
                        "image/png"
                    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
                        "image/jpeg"
                    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
                        "image/webp"
                    } else {
                        continue;
                    };
                    let uri = format!("data:{mime};base64,{b64}");
                    if !images.contains(&uri) {
                        images.push(uri);
                    }
                }
            }
        }
        images
    }

    fn pricing_catalog(&self) -> ProviderPricingCatalog {
        crate::transport::billing::pricing_catalog()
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
        let usage = ovload_core::metering::Usage {
            input_tokens: Some(input_tokens),
            output_tokens: Some(output_tokens),
            cached_input_tokens: Some(input.cached_input_tokens.unwrap_or_default()),
            cache_write_input_tokens: Some(input.cache_write_input_tokens.unwrap_or_default()),
            reasoning_output_tokens: None,
            image_input_tokens: Some(0),
            image_output_tokens: Some(0),
            total_tokens: Some(input_tokens.saturating_add(output_tokens)),
        };
        let Some(breakdown) = crate::transport::billing::billing_breakdown(
            &input.upstream_model_id,
            &usage,
            input.service_tier.as_deref(),
        ) else {
            return Ok(None);
        };
        let total_amount = currency_cost(breakdown.total_amount())?;
        if total_amount != input.total {
            return Ok(None);
        }
        Ok(Some(CalculatedBillingBreakdown {
            long_context_billing_applied: false,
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
        input: &ovload_admin::ports::provider::ProviderUsagePricingInput,
        explicit_pricing: Option<&ovload_core::metering::ModelPriceOverride>,
    ) -> Result<Option<ovload_core::metering::CalculatedCostBreakdown>, ProviderAdminError> {
        Ok(crate::transport::billing::billing_breakdown_with_override(
            &input.upstream_model_id,
            &input.usage,
            input.service_tier.as_deref(),
            explicit_pricing,
        ))
    }

    async fn account_configuration(
        &self,
        account_id: &ProviderAccountId,
    ) -> Result<Option<ProviderDocument>, ProviderAdminError> {
        let account = self
            .provider
            .repository()
            .get_account(account_id)
            .await
            .map_err(|_| admin_err(ProviderAdminErrorKind::NotFound))?;
        let env = self
            .provider
            .repository()
            .load_envelope(account_id, account.revision())
            .await
            .map_err(|_| unavailable())?;
        let mut map = Map::new();
        map.insert(
            "channel_kind".to_owned(),
            Value::String(env.channel_kind.as_str().to_owned()),
        );
        map.insert(
            "cloudaicompanion_project".to_owned(),
            env.cloudaicompanion_project
                .map_or(Value::Null, Value::String),
        );
        map.insert(
            "google_one_ai_credits_available".to_owned(),
            Value::Bool(env.google_one_ai_credits_available),
        );
        Ok(Some(ProviderDocument::new(OpaqueProviderData::new(map))))
    }

    async fn prepare_import(
        &self,
        command: PrepareCredentialImport,
    ) -> Result<PreparedCredentialImport, ProviderAdminError> {
        let items = parse_gemini_import_documents(
            command
                .document
                .expose_to_provider()
                .expose_to_provider(),
        )?;
        let mut credentials = Vec::with_capacity(items.len());
        let observed_at = Utc::now();
        for imported in items {
            if imported.name.trim().is_empty()
                || imported.access_token.trim().is_empty()
                || imported.name.len() > 512
            {
                return Err(invalid());
            }
            let has_refresh = imported
                .refresh_token
                .as_deref()
                .is_some_and(|t| !t.trim().is_empty());
            let envelope = GeminiCredentialEnvelope {
                schema_version: 2,
                channel_kind: imported.channel_kind,
                access_token: imported.access_token.trim().to_owned(),
                refresh_token: imported
                    .refresh_token
                    .map(|t| t.trim().to_owned())
                    .filter(|t| !t.is_empty()),
                cloudaicompanion_project: imported
                    .cloudaicompanion_project
                    .map(|p| p.trim().to_owned())
                    .filter(|p| !p.is_empty()),
                expires_at_ms: imported.expires_at_ms,
                google_one_ai_credits_available: imported.google_one_ai_credits_available,
            };
            let id = ProviderAccountId::new(format!("acct_{}", uuid::Uuid::now_v7().simple()))
                .map_err(|_| invalid())?;
            let expires_at = envelope
                .expires_at_ms
                .and_then(chrono::DateTime::from_timestamp_millis);
            credentials.push(PreparedCredentialCreate {
                model_access: None,
                outbound_proxy: command.default_outbound_proxy.clone(),
                account_id: id,
                provider_kind: self.provider.kind().clone(),
                name: imported.name.trim().to_owned(),
                email: imported
                    .email
                    .map(|e| e.trim().to_owned())
                    .filter(|e| !e.is_empty()),
                upstream_user_id: None,
                upstream_account_id: None,
                plan_type: imported
                    .plan_type
                    .filter(|p| !p.trim().is_empty())
                    .or_else(|| Some(envelope.channel_kind.as_str().to_owned())),
                authentication_kind: "oauth".to_owned(),
                provider_material: envelope_to_document(&envelope)?,
                has_refresh_token: has_refresh,
                access_token_expires_at: expires_at,
                next_refresh_at: expires_at.map(|t| t - TimeDelta::minutes(5)),
                enabled: imported.enabled,
                credential_state: CredentialState::Unknown,
                credential_observed_at: observed_at,
            });
        }
        Ok(PreparedCredentialImport {
            provider_kind: self.provider.kind().clone(),
            credentials,
        })
    }

    async fn start_authorization(
        &self,
        pending: PendingAuthorizationMutation,
    ) -> Result<AuthorizationStarted, ProviderAdminError> {
        let (client_id, _) = oauth_client_credentials()?;
        let flow_id = random_urlsafe_token()?;
        let state = random_urlsafe_token()?;
        let verifier = random_urlsafe_token()?;
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let owner_binding = OAuthPendingBinding::try_new(hash_owner(pending.owner_binding().owner()))
            .map_err(|_| invalid())?;
        let flow_binding = OAuthPendingBinding::try_new(flow_id.clone()).map_err(|_| invalid())?;

        let doc_val = json!({
            "verifier": verifier,
            "state": state,
            "mutation": pending.to_storage_v1(),
        });
        let doc = OpaqueProviderData::new(doc_val.as_object().cloned().ok_or_else(invalid)?);
        let new_flow = NewOAuthPendingFlow::try_new(
            self.provider.kind().clone(),
            flow_binding,
            owner_binding,
            Duration::from_secs(600),
            doc,
        )
        .map_err(|_| unavailable())?;
        let put = self
            .provider
            .ports()
            .oauth_pending()
            .put_if_absent(new_flow)
            .await
            .map_err(|_| unavailable())?;
        if !matches!(put, OAuthPendingPutOutcome::Stored) {
            return Err(admin_err(ProviderAdminErrorKind::Conflict));
        }

        let mut url = url::Url::parse(GOOGLE_OAUTH_AUTH_URL).map_err(|_| invalid())?;
        url.query_pairs_mut()
            .append_pair("client_id", &client_id)
            .append_pair("redirect_uri", GEMINI_REDIRECT_URI)
            .append_pair("response_type", "code")
            .append_pair("scope", GEMINI_OAUTH_SCOPES)
            .append_pair("access_type", "offline")
            .append_pair("prompt", "consent")
            .append_pair("state", &state)
            .append_pair("code_challenge", &challenge)
            .append_pair("code_challenge_method", "S256");

        Ok(AuthorizationStarted {
            flow_id,
            authorization_url: url.to_string(),
            expires_at: Utc::now() + TimeDelta::seconds(600),
        })
    }

    async fn complete_authorization(
        &self,
        command: CompleteAuthorization,
    ) -> Result<PreparedAuthorizationCommit, ProviderAdminError> {
        let flow_binding =
            OAuthPendingBinding::try_new(command.flow_id.clone()).map_err(|_| invalid())?;
        let owner_binding = OAuthPendingBinding::try_new(hash_owner(
            AuthorizationOwnerBinding::from_context(&command.context).owner(),
        ))
        .map_err(|_| invalid())?;
        let claim_binding =
            OAuthPendingBinding::try_new(random_urlsafe_token()?).map_err(|_| invalid())?;

        let guard = Box::new(PendingOAuthGuard {
            port: self.provider.ports().oauth_pending(),
            kind: self.provider.kind().clone(),
            flow: flow_binding.clone(),
            owner: owner_binding.clone(),
            claim: claim_binding.clone(),
        });

        let claimed = self
            .provider
            .ports()
            .oauth_pending()
            .claim_if_owner(
                self.provider.kind(),
                &flow_binding,
                &owner_binding,
                &claim_binding,
                Duration::from_secs(120),
            )
            .await
            .map_err(|_| unavailable())?;
        let pending_data = match claimed {
            OAuthPendingClaimOutcome::Claimed(data) => data,
            OAuthPendingClaimOutcome::InProgress => {
                return Err(admin_err(ProviderAdminErrorKind::Conflict));
            }
            _ => return Err(admin_err(ProviderAdminErrorKind::NotFound)),
        };

        let result = self
            .complete_claimed_authorization(&command, &pending_data)
            .await;
        match result {
            Ok(prepared) => Ok(prepared.with_authorization_guard(guard)),
            Err(error) => {
                let _ = guard.abort().await;
                Err(error)
            }
        }
    }

    async fn prepare_rotation(
        &self,
        command: PrepareCredentialRotation,
    ) -> Result<PreparedCredentialRotation, ProviderAdminError> {
        let id = ProviderAccountId::new(command.account.id.clone()).map_err(|_| invalid())?;
        let revision = CredentialRevision::new(command.account.credential_revision.get())
            .map_err(|_| invalid())?;
        let mut envelope = self
            .provider
            .repository()
            .load_envelope(&id, revision)
            .await
            .map_err(|_| admin_err(ProviderAdminErrorKind::Conflict))?;
        let raw = command
            .provider_material
            .expose_to_provider()
            .expose_to_provider();
        if let Some(token) = raw.get("access_token").and_then(Value::as_str)
            && !token.trim().is_empty()
        {
            envelope.access_token = token.trim().to_owned();
        }
        if let Some(refresh) = raw.get("refresh_token").and_then(Value::as_str)
            && !refresh.trim().is_empty()
        {
            envelope.refresh_token = Some(refresh.trim().to_owned());
        }
        if let Some(proj) = raw.get("cloudaicompanion_project").and_then(Value::as_str)
            && !proj.trim().is_empty()
        {
            envelope.cloudaicompanion_project = Some(proj.trim().to_owned());
        }
        Ok(PreparedCredentialRotation::new(
            PreparedCredentialRotationFacts {
                account_id: id,
                provider_kind: self.provider.kind().clone(),
                expected_credential_revision: command.account.credential_revision,
                replacement_identity: None,
                name: command.account.name,
                email: command.account.email,
                plan_type: command.account.plan_type,
                preserve_profile: true,
                preserve_credential_state: true,
                provider_material: envelope_to_document(&envelope)?,
                has_refresh_token: envelope.refresh_token.is_some(),
                access_token_expires_at: envelope
                    .expires_at_ms
                    .and_then(chrono::DateTime::from_timestamp_millis),
                next_refresh_at: None,
            },
            Box::new(NoopCommitGuard),
        ))
    }

    async fn prepare_refresh(
        &self,
        command: PrepareCredentialRefresh,
    ) -> Result<PreparedCredentialRotation, ProviderAdminError> {
        let (client_id, client_secret) = oauth_client_credentials()?;
        let id = ProviderAccountId::new(command.account.id.clone()).map_err(|_| invalid())?;
        let revision = CredentialRevision::new(command.account.credential_revision.get())
            .map_err(|_| invalid())?;
        let account = self
            .provider
            .repository()
            .get_account(&id)
            .await
            .map_err(|_| admin_err(ProviderAdminErrorKind::NotFound))?;
        let mut envelope = self
            .provider
            .repository()
            .load_envelope(&id, revision)
            .await
            .map_err(|_| admin_err(ProviderAdminErrorKind::Conflict))?;
        let refresh_secret = envelope.refresh_secret().ok_or_else(invalid)?;
        let proxy_url = account.outbound_proxy().map(|p| p.expose_url().to_owned());
        let client = self
            .provider
            .transport()
            .build_account_reqwest_client(proxy_url.as_deref())
            .map_err(|_| unavailable())?;
        let form = build_refresh_form(&client_id, &client_secret, refresh_secret.expose_secret());
        let refreshed: OAuthTokenResponse = client
            .post(GOOGLE_OAUTH_TOKEN_URL)
            .form(&form)
            .send()
            .await
            .map_err(|_| bad_gateway())?
            .error_for_status()
            .map_err(|_| bad_gateway())?
            .json()
            .await
            .map_err(|_| bad_gateway())?;

        envelope.access_token = refreshed.access_token;
        if let Some(next_refresh) = refreshed.refresh_token.filter(|v| !v.is_empty()) {
            envelope.refresh_token = Some(next_refresh);
        }
        let expires_at = refreshed
            .expires_in
            .map(|secs| Utc::now() + TimeDelta::seconds(secs));
        envelope.expires_at_ms = expires_at.map(|t| t.timestamp_millis());

        Ok(PreparedCredentialRotation::new(
            PreparedCredentialRotationFacts {
                account_id: id,
                provider_kind: self.provider.kind().clone(),
                expected_credential_revision: command.account.credential_revision,
                replacement_identity: None,
                name: command.account.name,
                email: command.account.email,
                plan_type: command.account.plan_type,
                preserve_profile: true,
                preserve_credential_state: false,
                provider_material: envelope_to_document(&envelope)?,
                has_refresh_token: envelope.refresh_token.is_some(),
                access_token_expires_at: expires_at,
                next_refresh_at: expires_at.map(|t| t - TimeDelta::minutes(5)),
            },
            Box::new(NoopCommitGuard),
        ))
    }

    async fn quota(
        &self,
        request: ProviderQuotaRequest,
    ) -> Result<ProviderQuota, ProviderAdminError> {
        let mut account = self
            .provider
            .repository()
            .get_account(&request.account_id)
            .await
            .map_err(|_| admin_err(ProviderAdminErrorKind::NotFound))?;
        let mut env = self
            .provider
            .repository()
            .load_envelope(&request.account_id, account.revision())
            .await
            .map_err(|_| unavailable())?;
        let mut credits_available = env.google_one_ai_credits_available;
        let mut observed_at: Option<chrono::DateTime<Utc>> = None;
        let mut windows = Vec::new();
        if let Ok(snapshots) = self
            .provider
            .ports()
            .accounts()
            .get_quotas(std::slice::from_ref(&request.account_id))
            .await
            && let Some(snapshot) = snapshots.into_iter().find(|s| {
                s.account_id == request.account_id && s.expected_revision == account.revision()
            })
        {
            observed_at = Some(snapshot.observed_at.into());
            windows = decode_persisted_quota_windows(
                snapshot.quota.expose_to_provider(),
                observed_at.unwrap_or_else(Utc::now),
            );
        }

        if request.refresh || windows.is_empty() {
            let (fresh_account, fresh_env, sync) =
                self.fetch_quota_sync_with_refresh(account).await?;
            account = fresh_account;
            env = fresh_env;

            let snapshot = GeminiCatalogSnapshot::from_raw_models(&sync.raw_models);
            self.provider
                .store_account_catalog(request.account_id.clone(), snapshot);

            credits_available = sync.google_one_ai_credits_available;
            windows = project_gemini_quota_windows(&sync.quota_windows);
            let now_sys = std::time::SystemTime::now();
            observed_at = Some(now_sys.into());

            let persisted_windows: Vec<Value> = sync
                .quota_windows
                .iter()
                .map(|w| {
                    json!({
                        "key": w.key,
                        "label": w.label,
                        "limitId": w.limit_id,
                        "windowSeconds": w.window_seconds,
                        "usedPercent": w.used_percent,
                        "resetAt": w.reset_at.map(|dt| dt.to_rfc3339()),
                        "limitReached": w.limit_reached,
                    })
                })
                .collect();
            let mut quota_doc = Map::new();
            quota_doc.insert(
                "channel_kind".to_owned(),
                Value::String(env.channel_kind.as_str().to_owned()),
            );
            quota_doc.insert(
                "google_one_ai_credits_available".to_owned(),
                Value::Bool(credits_available),
            );
            quota_doc.insert("windows".to_owned(), Value::Array(persisted_windows));
            let observation = ovload_core::account::QuotaObservation {
                account_id: request.account_id.clone(),
                expected_revision: account.revision(),
                quota: OpaqueProviderData::new(quota_doc),
                plan_type: Some(env.channel_kind.as_str().to_owned()),
                observed_at: now_sys,
                state: account.quota(),
            };
            let _ = self
                .provider
                .ports()
                .accounts()
                .compare_and_swap_quota(observation)
                .await;

            if let Some(meta_port) = self.provider.ports().gemini_metadata() {
                let _ = meta_port
                    .upsert_fenced(
                        GeminiAccountMetadataRecord {
                            account_id: request.account_id.clone(),
                            channel_kind: env.channel_kind.as_str().to_owned(),
                            cloudaicompanion_project: env.cloudaicompanion_project.clone(),
                            onboarding_state: "active".to_owned(),
                            google_one_ai_credits_available: credits_available,
                            google_one_ai_credit_balance: None,
                            action_required_verify_url: None,
                        },
                        account.revision(),
                    )
                    .await;
            }
        }
        let mut pdata = Map::new();
        pdata.insert(
            "channel_kind".to_owned(),
            Value::String(env.channel_kind.as_str().to_owned()),
        );
        pdata.insert(
            "google_one_ai_credits_available".to_owned(),
            Value::Bool(credits_available),
        );
        Ok(ProviderQuota {
            plan_type: Some(env.channel_kind.as_str().to_owned()),
            observed_at,
            refresh_token_expires_at: None,
            limit_reached: windows.iter().any(|w| w.limit_reached),
            windows,
            credits: None,
            provider_data: Some(ProviderDocument::new(OpaqueProviderData::new(pdata))),
        })
    }

    async fn models(
        &self,
        account_id: &ProviderAccountId,
        refresh: bool,
    ) -> Result<ProviderModels, ProviderAdminError> {
        if !refresh
            && let Some(cached) = self.provider.cached_account_catalog(account_id)
            && !cached.is_empty()
        {
            return Ok(ProviderModels {
                models: cached
                    .models()
                    .iter()
                    .filter_map(|m| {
                        let id = UpstreamModelId::new(m.id.clone()).ok()?;
                        Some(ProviderModel {
                            id,
                            name: m.display_name.clone(),
                        })
                    })
                    .collect(),
                observed_at: Some(Utc::now()),
            });
        }

        let live_result: Result<GeminiCatalogSnapshot, ProviderAdminError> = async {
            let account = self
                .provider
                .repository()
                .get_account(account_id)
                .await
                .map_err(|_| admin_err(ProviderAdminErrorKind::NotFound))?;
            let (_, _, sync) = self.fetch_quota_sync_with_refresh(account).await?;
            let snapshot = GeminiCatalogSnapshot::from_raw_models(&sync.raw_models);
            self.provider
                .store_account_catalog(account_id.clone(), snapshot.clone());
            Ok(snapshot)
        }
        .await;

        let snapshot = match live_result {
            Ok(snap) if !snap.is_empty() => snap,
            Err(err) if refresh => return Err(err),
            _ => {
                let fallback: Vec<(String, Option<String>)> = default_catalog_models()
                    .iter()
                    .map(|m| ((*m).to_owned(), None))
                    .collect();
                GeminiCatalogSnapshot::from_raw_models(&fallback)
            }
        };

        let models = snapshot
            .models()
            .iter()
            .filter_map(|m| {
                let id = UpstreamModelId::new(m.id.clone()).ok()?;
                Some(ProviderModel {
                    id,
                    name: m.display_name.clone(),
                })
            })
            .collect();
        Ok(ProviderModels {
            models,
            observed_at: Some(Utc::now()),
        })
    }

    async fn export_credentials(
        &self,
        credentials: Vec<ProviderExportCredentialInput>,
    ) -> Result<ProviderExport, ProviderAdminError> {
        let mut account_ids = Vec::with_capacity(credentials.len());
        let mut entries = Vec::with_capacity(credentials.len());
        for input in credentials {
            if &input.account.provider_kind != self.provider.kind() {
                return Err(invalid());
            }
            let account_id =
                ProviderAccountId::new(input.account.id.clone()).map_err(|_| invalid())?;
            let envelope: GeminiCredentialEnvelope = serde_json::from_value(Value::Object(
                input
                    .provider_material
                    .expose_to_provider()
                    .expose_to_provider()
                    .clone(),
            ))
            .map_err(|_| admin_err(ProviderAdminErrorKind::Internal))?;
            account_ids.push(account_id);
            entries.push(json!({
                "schema_version": envelope.schema_version,
                "id": input.account.id,
                "name": input.account.name,
                "email": input.account.email,
                "authentication_kind": input.account.authentication_kind,
                "plan_type": input.account.plan_type,
                "enabled": input.account.enabled,
                "channel_kind": envelope.channel_kind,
                "access_token": envelope.access_token,
                "refresh_token": envelope.refresh_token,
                "cloudaicompanion_project": envelope.cloudaicompanion_project,
                "expires_at_ms": envelope.expires_at_ms,
                "google_one_ai_credits_available": envelope.google_one_ai_credits_available,
            }));
        }
        let mut doc = Map::new();
        doc.insert("schema_version".to_owned(), Value::from(2));
        doc.insert(
            "provider".to_owned(),
            Value::String(self.provider.kind().as_str().to_owned()),
        );
        doc.insert(
            "exported_at".to_owned(),
            Value::String(Utc::now().to_rfc3339()),
        );
        doc.insert("accounts".to_owned(), Value::Array(entries));
        Ok(ProviderExport {
            provider_kind: self.provider.kind().clone(),
            account_ids,
            document: ProviderDocument::new(OpaqueProviderData::new(doc)),
        })
    }
}

fn currency_cost(money: ovload_core::metering::Money) -> Result<CurrencyCost, ProviderAdminError> {
    CurrencyCost::from_money(money).ok_or_else(|| admin_err(ProviderAdminErrorKind::Internal))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_gemini_import_accepts_single_and_exported_bundle() {
        let single = json!({
            "name": "single-acct",
            "channel_kind": "antigravity",
            "access_token": "tok_single",
            "refresh_token": "rt_single"
        });
        let parsed = parse_gemini_import_documents(single.as_object().unwrap()).unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].name, "single-acct");
        assert!(parsed[0].enabled);

        let exported_bundle = json!({
            "schema_version": 2,
            "provider": "gemini",
            "exported_at": "2026-11-26T00:00:00Z",
            "accounts": [
                {
                    "schema_version": 2,
                    "id": "acct_1",
                    "name": "acct-a",
                    "email": "a@example.com",
                    "authentication_kind": "oauth",
                    "plan_type": "antigravity",
                    "enabled": true,
                    "channel_kind": "antigravity",
                    "access_token": "tok_a",
                    "refresh_token": "rt_a",
                    "cloudaicompanion_project": "proj-a",
                    "expires_at_ms": 1795630000000_i64,
                    "google_one_ai_credits_available": true
                },
                {
                    "schema_version": 2,
                    "id": "acct_2",
                    "name": "acct-b",
                    "enabled": false,
                    "channel_kind": "gemini_cli",
                    "access_token": "tok_b"
                }
            ]
        });
        let bundle = parse_gemini_import_documents(exported_bundle.as_object().unwrap()).unwrap();
        assert_eq!(bundle.len(), 2);
        assert_eq!(bundle[0].email.as_deref(), Some("a@example.com"));
        assert_eq!(bundle[0].cloudaicompanion_project.as_deref(), Some("proj-a"));
        assert!(bundle[0].google_one_ai_credits_available);
        assert!(!bundle[1].enabled);
        assert_eq!(bundle[1].channel_kind, GeminiChannelKind::GeminiCli);
    }
}

fn project_gemini_quota_windows(samples: &[GeminiQuotaWindowSample]) -> Vec<ProviderQuotaWindow> {
    samples
        .iter()
        .map(|s| {
            let role = match s.window_seconds {
                Some(secs) if secs >= 604_800 => {
                    Some(ovload_admin::model::provider_credentials::ProviderQuotaWindowRole::Secondary)
                }
                _ => Some(ovload_admin::model::provider_credentials::ProviderQuotaWindowRole::Primary),
            };
            let limit_name = s.limit_id.as_deref().map(|id| match id {
                "gemini" => "Gemini".to_owned(),
                "claude_gpt" => "Claude / GPT".to_owned(),
                other => other.to_owned(),
            });
            ProviderQuotaWindow {
                key: s.key.clone(),
                group: "antigravity".to_owned(),
                label: s.label.clone(),
                limit_id: s.limit_id.clone(),
                limit_name,
                role,
                local_usage_attribution: QuotaLocalUsageAttribution::Unavailable,
                window_seconds: s.window_seconds.and_then(|v| u64::try_from(v).ok()),
                used_percent: s.used_percent,
                reset_at: s.reset_at,
                limit_reached: s.limit_reached,
                local_usage: None,
                provider_data: None,
            }
        })
        .collect()
}

fn decode_persisted_quota_windows(
    doc: &Map<String, Value>,
    observed_at: chrono::DateTime<Utc>,
) -> Vec<ProviderQuotaWindow> {
    let Some(items) = doc.get("windows").and_then(Value::as_array) else {
        return Vec::new();
    };
    let raw_samples: Vec<GeminiQuotaWindowSample> = items
        .iter()
        .filter_map(|item| {
            let key = item.get("key").and_then(Value::as_str)?.to_owned();
            let label = item
                .get("label")
                .and_then(Value::as_str)
                .unwrap_or(&key)
                .to_owned();
            Some(GeminiQuotaWindowSample {
                key,
                label,
                limit_id: item
                    .get("limitId")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                window_seconds: item.get("windowSeconds").and_then(Value::as_i64),
                used_percent: item.get("usedPercent").and_then(Value::as_f64),
                reset_at: item
                    .get("resetAt")
                    .and_then(Value::as_str)
                    .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                    .map(|dt| dt.with_timezone(&Utc)),
                limit_reached: item
                    .get("limitReached")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            })
        })
        .collect();
    let aggregated = crate::credential::quota::aggregate_quota_pool_samples(&raw_samples, observed_at);
    project_gemini_quota_windows(&aggregated)
}
