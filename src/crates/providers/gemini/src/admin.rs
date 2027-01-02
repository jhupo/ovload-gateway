//! Gemini account import, OAuth authorization, refresh, and catalog administration.

mod catalog;
mod oauth_profile;

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::{TimeDelta, Utc};
use futures::StreamExt;
use ovload_admin::{
    model::{
        AdminError,
        accounts::{AccountRecord, AccountTestModel, CredentialState, ProviderAccountCapabilities},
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
            ProviderProfileStatistics, ProviderQuota, ProviderQuotaRequest, ProviderQuotaWindow,
            QuotaLocalUsageAttribution,
        },
    },
    ports::provider::{
        ProfileCredentialRevisions, ProviderAdmin, ProviderAdminError, ProviderAdminErrorKind,
    },
};
use ovload_core::{
    account::{AccountModelAccessMode, CredentialRevision, OpaqueProviderData, ProviderAccountId},
    operation::{
        GenerateRequest, ImageRequest, ImageRequestKind, Operation, OperationKind, ProtocolPayload,
        RawJsonPayload,
    },
    provider_ports::{
        NewOAuthPendingFlow, OAuthPendingBinding, OAuthPendingClaimOutcome,
        OAuthPendingConsumeOutcome, OAuthPendingFlowPort, OAuthPendingPutOutcome,
        OAuthPendingReleaseOutcome,
    },
    routing::{ProviderKind, UpstreamModelId},
};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::credential::model::{
    DEFAULT_API_BASE_URL, GeminiChannelKind, GeminiCredentialEnvelope, GeminiQuotaProjectId,
    parse_api_base_url,
};
use crate::credential::oauth::{
    GOOGLE_OAUTH_AUTH_URL, GOOGLE_OAUTH_TOKEN_URL, OAuthTokenResponse, compute_refresh_schedule,
    refresh_before_expiry, refresh_grant_rejected, refresh_token, resolve_oauth_client_credentials,
};
use crate::credential::onboarding::{observed_plan, resolve_or_onboard_project};
use crate::credential::quota::GeminiQuotaWindowSample;
use crate::credential::rpc::{RpcFailure, read_json};
use crate::provider::GeminiProvider;

const CLOUD_PLATFORM_SCOPE: &str = "https://www.googleapis.com/auth/cloud-platform";
const GEMINI_OAUTH_SCOPES: &str = concat!(
    "openid https://www.googleapis.com/auth/cloud-platform ",
    "https://www.googleapis.com/auth/userinfo.email ",
    "https://www.googleapis.com/auth/userinfo.profile"
);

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
    #[serde(default)]
    authentication_kind: Option<String>,
    #[serde(default)]
    api_key: Option<String>,
    #[serde(default)]
    base_url: Option<String>,
    #[serde(default)]
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    cloudaicompanion_project: Option<String>,
    #[serde(default)]
    quota_project_id: Option<GeminiQuotaProjectId>,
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

struct RefreshCommitGuard(tokio::sync::OwnedMutexGuard<()>);

impl CredentialCommitGuard for RefreshCommitGuard {
    fn finish(self: Box<Self>) {
        drop(self.0);
    }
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

    async fn complete_claimed_authorization(
        &self,
        command: &CompleteAuthorization,
        pending_data: &OpaqueProviderData,
    ) -> Result<PreparedAuthorizationCommit, ProviderAdminError> {
        #[derive(Deserialize)]
        struct StoredPending {
            verifier: String,
            state: String,
            redirect_uri: String,
            client_id: String,
            challenge: String,
            channel: GeminiChannelKind,
            mutation: Map<String, Value>,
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

        if stored.client_id != client_id
            || self.provider.config().oauth_redirect_uri() != Some(stored.redirect_uri.as_str())
            || !valid_flow_token(&stored.state)
            || !valid_flow_token(&stored.verifier)
            || URL_SAFE_NO_PAD.encode(Sha256::digest(stored.verifier.as_bytes()))
                != stored.challenge
        {
            return Err(invalid());
        }
        let code =
            parse_gemini_callback_code(&command.callback_url, &stored.redirect_uri, &stored.state)?;

        let client = self
            .provider
            .transport()
            .build_account_reqwest_client(mutation.outbound_proxy())
            .map_err(|_| unavailable())?;
        let response = client
            .post(GOOGLE_OAUTH_TOKEN_URL)
            .form(&[
                ("client_id", client_id.as_str()),
                ("client_secret", client_secret.as_str()),
                ("code", code.as_str()),
                ("code_verifier", stored.verifier.as_str()),
                ("redirect_uri", stored.redirect_uri.as_str()),
                ("grant_type", "authorization_code"),
            ])
            .send()
            .await;
        let (status, token_resp): (_, OAuthTokenResponse) =
            read_json("oauth_code_exchange", response)
                .await
                .map_err(|failure| {
                    failure.warn(None);
                    bad_gateway()
                })?;

        if !token_resp
            .token_type
            .as_deref()
            .is_some_and(|t| t.eq_ignore_ascii_case("bearer"))
            || token_resp.access_token.trim().is_empty()
            || !token_resp.scope.as_deref().is_some_and(|s| {
                s.split_ascii_whitespace()
                    .any(|scope| scope == CLOUD_PLATFORM_SCOPE)
            })
        {
            RpcFailure::new("oauth_code_exchange", Some(status), "invalid_token_grant").warn(None);
            return Err(admin_err(ProviderAdminErrorKind::Invalid)
                .with_public_message("Google did not grant the required Gemini access."));
        }
        let userinfo = google_userinfo(&client, &token_resp.access_token).await?;
        let subject = userinfo.id;
        let email = userinfo
            .email
            .filter(|e| userinfo.verified_email && !e.trim().is_empty());
        let access_secret = secrecy::SecretString::from(token_resp.access_token.clone());
        let existing = match mutation.target() {
            AuthorizationMutationTarget::Create { .. } => None,
            AuthorizationMutationTarget::Reauthorize { account_id } => Some(
                self.provider.repository().get_account(account_id).await.map_err(|_| unavailable())?,
            ),
        };
        let os = existing.as_ref().and_then(|account| account.os_persona().effective_os());
        let user_agent = self.provider.active_user_agent(os).await;
        let (project, account_info) = resolve_or_onboard_project(
            &client,
            self.provider.config(),
            &access_secret,
            None,
            user_agent,
        )
        .await
        .map_err(|error| {
            let failure = RpcFailure::from(error);
            failure.warn(None);
            match failure.decision_status() {
                Some(401) => admin_err(ProviderAdminErrorKind::CredentialRefreshRequired),
                Some(403) => admin_err(ProviderAdminErrorKind::UpstreamPermissionDenied),
                Some(400) => invalid(),
                _ if failure.transient_read() => unavailable(),
                _ => bad_gateway(),
            }
        })?;
        let plan = account_info.as_ref().and_then(observed_plan);
        let (expires_at, next_refresh_at) = compute_refresh_schedule(Utc::now(), token_resp.expires_in);
        let mut envelope = GeminiCredentialEnvelope {
            schema_version: 2,
            channel_kind: stored.channel,
            api_key: None,
            base_url: None,
            access_token: token_resp.access_token,
            refresh_token: token_resp.refresh_token.clone(),
            cloudaicompanion_project: Some(project),
            quota_project_id: None,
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
                    upstream_user_id: Some(subject),
                    upstream_account_id: None,
                    plan_type: plan.clone(),
                    authentication_kind: "oauth".to_owned(),
                    provider_material: envelope_to_document(&envelope)?,
                    has_refresh_token: token_resp.refresh_token.is_some(),
                    access_token_expires_at: expires_at,
                    next_refresh_at,
                    enabled: true,
                    credential_state: CredentialState::Ready,
                    credential_observed_at: Utc::now(),
                }))
            }
            AuthorizationMutationTarget::Reauthorize { account_id } => {
                let account = existing.ok_or_else(unavailable)?;
                let (account, current_env, existing) =
                    if let Some(known) = account.upstream_user_id() {
                        let known = known.to_owned();
                        let env = self
                            .provider
                            .repository()
                            .load_envelope(account.id(), account.revision())
                            .await
                            .map_err(|_| unavailable())?;
                        (account, env, known)
                    } else {
                        let (account, env) = self
                            .provider
                            .refresh_oauth_if_needed(account, false)
                            .await
                            .map_err(|_| unavailable())?;
                        let previous_client = self.provider.transport()
                            .build_account_reqwest_client(account.outbound_proxy())
                            .map_err(|_| unavailable())?;
                        let previous = google_userinfo(&previous_client, &env.access_token).await?.id;
                        (account, env, previous)
                    };
                if current_env.channel_kind != stored.channel {
                    return Err(admin_err(ProviderAdminErrorKind::Conflict));
                }
                if existing != subject {
                    return Err(admin_err(ProviderAdminErrorKind::Conflict));
                }
                envelope.quota_project_id = current_env.quota_project_id;
                PreparedAuthorizationCredential::Reauthorize(Box::new(
                    PreparedCredentialRotation::new(
                        PreparedCredentialRotationFacts {
                            account_id: account_id.clone(),
                            provider_kind: self.provider.kind().clone(),
                            expected_credential_revision: ovload_admin::model::Revision::new(
                                account.revision().get(),
                            )
                            .map_err(|_| invalid())?,
                            replacement_identity: Some(
                                ovload_core::account::ProviderAccountIdentity::new(subject, None),
                            ),
                            name: account.name().to_owned(),
                            email: email.or_else(|| account.email().map(str::to_owned)),
                            plan_type: plan.or_else(|| {
                                account
                                    .plan_type()
                                    .map(str::to_owned)
                            }),
                            preserve_profile: true,
                            preserve_credential_state: false,
                            provider_material: envelope_to_document(&envelope)?,
                            has_refresh_token: token_resp.refresh_token.is_some(),
                            access_token_expires_at: expires_at,
                            next_refresh_at,
                        },
                        Box::new(NoopCommitGuard),
                    ),
                ))
            }
        };
        Ok(PreparedAuthorizationCommit::new(mutation, credential))
    }
}

#[derive(Deserialize)]
struct GoogleUserInfo {
    id: String,
    name: Option<String>,
    email: Option<String>,
    picture: Option<String>,
    #[serde(default)]
    verified_email: bool,
}

async fn google_userinfo(
    client: &reqwest::Client,
    token: &str,
) -> Result<GoogleUserInfo, ProviderAdminError> {
    fetch_google_userinfo(client, token)
        .await
        .map_err(|failure| {
            failure.warn(None);
            bad_gateway()
        })
}

async fn fetch_google_userinfo(
    client: &reqwest::Client,
    token: &str,
) -> Result<GoogleUserInfo, RpcFailure> {
    let response = client
        .get("https://www.googleapis.com/oauth2/v2/userinfo")
        .header(reqwest::header::USER_AGENT, crate::profile::GO_HTTP_CLIENT_UA)
        .bearer_auth(token)
        .send()
        .await;
    let (status, info): (_, GoogleUserInfo) = read_json("userinfo", response).await?;
    if info.id.is_empty() || info.id.len() > 255 || !info.id.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(RpcFailure::new("userinfo", Some(status), "invalid_subject"));
    }
    Ok(info)
}

fn valid_flow_token(value: &str) -> bool {
    value.len() == 43
        && URL_SAFE_NO_PAD
            .decode(value)
            .is_ok_and(|bytes| bytes.len() == 32)
}

fn parse_gemini_callback_code(
    callback: &str,
    redirect_uri: &str,
    expected_state: &str,
) -> Result<String, ProviderAdminError> {
    if callback.len() > 16_384
        || callback
            .chars()
            .any(|c| c.is_whitespace() || c.is_control())
        || callback.contains('#')
        || callback.split_once('?').map(|pair| pair.0) != Some(redirect_uri)
    {
        return Err(invalid());
    }
    let url = url::Url::parse(callback).map_err(|_| invalid())?;
    let mut names = std::collections::BTreeSet::new();
    let mut code = None;
    let mut state = None;
    for (key, value) in url.query_pairs() {
        if !names.insert(key.clone()) {
            return Err(invalid());
        }
        match key.as_ref() {
            "code" if !value.is_empty() && value.bytes().all(|b| b.is_ascii_graphic()) => {
                code = Some(value.into_owned())
            }
            "state" => state = Some(value.into_owned()),
            "scope" | "authuser" | "prompt" | "hd" | "session_state" => (),
            "iss" if value == "https://accounts.google.com" => (),
            _ => return Err(invalid()),
        }
    }
    if expected_state.is_empty() || state.as_deref() != Some(expected_state) {
        return Err(invalid());
    }
    code.ok_or_else(invalid)
}

fn admin_err(kind: ProviderAdminErrorKind) -> ProviderAdminError {
    ProviderAdminError::new(kind)
}

fn probe_model_kind(operations: &std::collections::BTreeSet<OperationKind>) -> &'static str {
    if operations.contains(&OperationKind::GenerateImage) {
        "image"
    } else {
        "text"
    }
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
            "Gemini OAuth credentials are not configured.",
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
    fn client_profile_options(&self) -> Result<OpaqueProviderData, ProviderAdminError> {
        Ok(crate::profile::options())
    }

    fn default_client_profile(&self) -> Option<OpaqueProviderData> {
        Some(crate::profile::defaults())
    }

    fn preview_client_profile(
        &self,
        configuration: &OpaqueProviderData,
    ) -> Result<OpaqueProviderData, ProviderAdminError> {
        crate::profile::preview(configuration, &self.provider.cli_release.snapshot())
            .map_err(|_| invalid())
    }

    fn provider_kind(&self) -> &ProviderKind {
        self.provider.kind()
    }

    fn plan_type_display(&self, plan_type: &str) -> String {
        plan_type.to_owned()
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
            profile: oauth,
            avatar: oauth,
            ..Default::default()
        }
    }

    async fn profile_statistics(
        &self,
        account_id: &ProviderAccountId,
    ) -> Result<ProviderProfileStatistics, ProviderAdminError> {
        self.profile_statistics_with_revision(account_id)
            .await
            .map(|(profile, _)| profile)
    }

    async fn profile_statistics_with_revision(
        &self,
        account_id: &ProviderAccountId,
    ) -> Result<
        (
            ProviderProfileStatistics,
            Option<ProfileCredentialRevisions>,
        ),
        ProviderAdminError,
    > {
        self.oauth_profile_statistics(account_id).await
    }

    async fn profile_avatar(
        &self,
        account_id: &ProviderAccountId,
    ) -> Result<ovload_admin::model::provider_credentials::ProviderProfileAvatar, ProviderAdminError>
    {
        self.oauth_profile_avatar(account_id).await
    }

    async fn account_unavailable(&self, account_id: &ProviderAccountId) {
        self.provider
            .invalidate_account_catalogs(std::slice::from_ref(account_id));
    }

    async fn account_facts_changed(&self, account_ids: &[ProviderAccountId]) {
        self.provider.invalidate_account_catalogs(account_ids);
        let refresh = futures::stream::iter(account_ids)
            .for_each_concurrent(8, |account_id| async move {
                let Ok(account) = self.provider.repository().get_account(account_id).await else {
                    return;
                };
                if account.enabled()
                    && account.authentication_kind() == "api_key"
                    && let Err(error) = self.provider.account_catalog(account_id, false).await
                {
                    tracing::warn!(provider = "gemini", account_id = %account_id,
                        error_kind = ?error.kind(), "Gemini API key catalog could not be initialized");
                }
            });
        let _ = tokio::time::timeout(Duration::from_secs(20), refresh).await;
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
        body.insert(
            "model".into(),
            Value::String(upstream_model.as_str().to_owned()),
        );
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
                    json!({ "thinkingConfig": { "thinkingLevel": crate::transport::catalog::native_thinking_level(&effort.to_ascii_lowercase()).ok_or_else(invalid)? } }),
                );
            }
            body.insert(
                "reasoning".into(),
                json!({ "effort": effort.to_ascii_lowercase() }),
            );
        }
        let payload = ProtocolPayload::json_object("gemini", body).map_err(|_| invalid())?;
        Ok(Operation::Generate(GenerateRequest::from_protocol_payload(
            payload,
        )))
    }

    async fn connection_test_models(
        &self,
        account_id: &ProviderAccountId,
        account: &AccountRecord,
    ) -> Result<Vec<AccountTestModel>, ProviderAdminError> {
        let mut models = match self.provider.account_catalog(account_id, false).await {
            Ok(observation) => observation
                .catalog
                .public_models()
                .into_iter()
                .map(|model| AccountTestModel {
                    id: model.id,
                    label: model.display_name,
                    kind: probe_model_kind(&model.operations),
                    compact: false,
                })
                .collect::<Vec<_>>(),
            Err(error) => {
                if account.authentication_kind == "api_key"
                    && account.model_access.mode() == AccountModelAccessMode::Allowlist
                {
                    Vec::new()
                } else {
                    return Err(error);
                }
            }
        };
        if account.authentication_kind == "api_key"
            && account.model_access.mode() == AccountModelAccessMode::Allowlist
        {
            for id in account.model_access.models() {
                if models.iter().any(|existing| existing.id == *id) {
                    continue;
                }
                if let Some(entry) = crate::transport::rest::explicit_model(
                    &account.authentication_kind,
                    &account.model_access,
                    id,
                ) {
                    models.push(AccountTestModel {
                        id: entry.id,
                        label: entry.display_name,
                        kind: if entry.image_generation {
                            "image"
                        } else {
                            "text"
                        },
                        compact: false,
                    });
                }
            }
        }
        Ok(models)
    }

    async fn resolve_connection_test_kind(
        &self,
        account_id: &ProviderAccountId,
        account: &AccountRecord,
        model: &str,
    ) -> Result<Option<&'static str>, ProviderAdminError> {
        let explicit = crate::transport::rest::explicit_model(
            &account.authentication_kind,
            &account.model_access,
            model,
        );
        let observation = self.provider.account_catalog(account_id, false).await;
        if let Ok(observation) = &observation {
            let catalog = &observation.catalog;
            if catalog.image_model(model).is_some() {
                return Ok(Some("image"));
            }
            if catalog.resolve_upstream_model(model, None).is_some() {
                return Ok(Some("text"));
            }
            if catalog.models().iter().any(|entry| entry.id == model) {
                return Ok(None);
            }
        }
        if let Some(entry) = explicit {
            return Ok(Some(if entry.image_generation {
                "image"
            } else {
                "text"
            }));
        }
        observation.map(|_| None)
    }

    async fn connection_test_operation_for_kind(
        &self,
        model: &UpstreamModelId,
        input: &str,
        kind: &str,
        effort: Option<&str>,
    ) -> Result<Operation, ProviderAdminError> {
        if kind != "image" {
            return self
                .connection_test_operation_with_reasoning(model, input, effort)
                .await;
        }
        if effort.is_some_and(|effort| {
            !effort.trim().is_empty() && !effort.eq_ignore_ascii_case("default")
        }) {
            return Err(invalid());
        }
        let body = serde_json::to_vec(&json!({"model": model.as_str(), "prompt": input}))
            .map_err(|_| invalid())?;
        let payload = RawJsonPayload::new("openai", body.into()).map_err(|_| invalid())?;
        Ok(Operation::GenerateImage(ImageRequest::from_raw_json(
            ImageRequestKind::Generation,
            payload,
        )))
    }

    fn connection_test_images(
        &self,
        wire: &[ovload_core::event::ProtocolWireEvent],
    ) -> Vec<String> {
        crate::provider::images::probe_images(wire)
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
        let tier = input.service_tier.as_deref();
        let Some(breakdown) = ovload_core::metering::BillingSurchargePolicy::ALL
            .into_iter()
            .find_map(|policy| {
                crate::transport::billing::billing_breakdown_with_override(
                    &input.upstream_model_id,
                    &usage,
                    tier,
                    None,
                    policy,
                )
                .filter(|breakdown| {
                    currency_cost(breakdown.total_amount()).is_ok_and(|total| total == input.total)
                })
            })
        else {
            return Ok(None);
        };
        let total_amount = input.total.clone();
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
            Default::default(),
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
        if env.channel_kind == GeminiChannelKind::ApiKey {
            map.insert(
                "base_url".to_owned(),
                json!(env.base_url.as_deref().unwrap_or(DEFAULT_API_BASE_URL)),
            );
            map.insert("transport".to_owned(), json!("http"));
            return Ok(Some(ProviderDocument::new(OpaqueProviderData::new(map))));
        }
        map.insert(
            "cloudaicompanion_project".to_owned(),
            env.cloudaicompanion_project
                .map_or(Value::Null, Value::String),
        );
        map.insert("quota_project_id".to_owned(), json!(env.quota_project_id));
        map.insert(
            "google_one_ai_credits_available".to_owned(),
            Value::Bool(env.google_one_ai_credits_available),
        );
        Ok(Some(ProviderDocument::new(OpaqueProviderData::new(map))))
    }

    async fn preview_import_models(
        &self,
        command: PrepareCredentialImport,
    ) -> Result<ProviderModels, ProviderAdminError> {
        let prepared = self.prepare_import(command).await?;
        let [entry] = prepared.credentials.as_slice() else {
            return Err(invalid());
        };
        if entry.authentication_kind != "api_key" {
            return Err(admin_err(ProviderAdminErrorKind::Unsupported));
        }
        let env: GeminiCredentialEnvelope = serde_json::from_value(Value::Object(
            entry
                .provider_material
                .expose_to_provider()
                .expose_to_provider()
                .clone(),
        ))
        .map_err(|_| invalid())?;
        let catalog = self
            .provider
            .rest_catalog(&env, entry.outbound_proxy.as_ref())
            .await?;
        Ok(present_catalog(&catalog, Utc::now()))
    }

    async fn prepare_import(
        &self,
        command: PrepareCredentialImport,
    ) -> Result<PreparedCredentialImport, ProviderAdminError> {
        let items = parse_gemini_import_documents(
            command.document.expose_to_provider().expose_to_provider(),
        )?;
        let mut credentials = Vec::with_capacity(items.len());
        let observed_at = Utc::now();
        for imported in items {
            if imported.name.trim().is_empty() || imported.name.len() > 512 {
                return Err(invalid());
            }
            let api_key = imported.api_key.is_some()
                || imported.channel_kind == GeminiChannelKind::ApiKey
                || imported.authentication_kind.as_deref() == Some("api_key");
            let authentication_kind = if api_key { "api_key" } else { "oauth" };
            let has_oauth_token = !imported.access_token.trim().is_empty();
            if imported
                .authentication_kind
                .as_deref()
                .is_some_and(|kind| kind != authentication_kind)
                || api_key == has_oauth_token
            {
                return Err(invalid());
            }
            let envelope = if api_key {
                GeminiCredentialEnvelope::for_api_key(
                    imported.api_key.as_deref().ok_or_else(invalid)?,
                    imported.base_url.as_deref().unwrap_or(DEFAULT_API_BASE_URL),
                )
                .map_err(|_| invalid())?
            } else {
                GeminiCredentialEnvelope {
                    schema_version: 2,
                    channel_kind: imported.channel_kind,
                    api_key: None,
                    base_url: None,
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
                    quota_project_id: imported.quota_project_id,
                    google_one_ai_credits_available: imported.google_one_ai_credits_available,
                }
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
                plan_type: imported.plan_type.filter(|p| !p.trim().is_empty()),
                authentication_kind: authentication_kind.to_owned(),
                provider_material: envelope_to_document(&envelope)?,
                has_refresh_token: envelope.refresh_token.is_some(),
                access_token_expires_at: expires_at,
                next_refresh_at: expires_at.map(|expiry| refresh_before_expiry(observed_at, expiry)),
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
        let redirect_uri = self.provider.config().oauth_redirect_uri().ok_or_else(|| {
            unavailable().with_public_message(
                "Configure an HTTPS identity public origin or a loopback origin for Gemini OAuth.",
            )
        })?;
        let channel = match pending.target() {
            AuthorizationMutationTarget::Create { .. } => GeminiChannelKind::Antigravity,
            AuthorizationMutationTarget::Reauthorize { account_id } => {
                let account = self
                    .provider
                    .repository()
                    .get_account(account_id)
                    .await
                    .map_err(|_| unavailable())?;
                self.provider
                    .repository()
                    .load_envelope(account_id, account.revision())
                    .await
                    .map_err(|_| unavailable())?
                    .channel_kind
            }
        };
        if channel != GeminiChannelKind::Antigravity {
            return Err(admin_err(ProviderAdminErrorKind::Unsupported));
        }
        let flow_id = random_urlsafe_token()?;
        let state = random_urlsafe_token()?;
        let verifier = random_urlsafe_token()?;
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let owner_binding =
            OAuthPendingBinding::try_new(hash_owner(pending.owner_binding().owner()))
                .map_err(|_| invalid())?;
        let flow_binding = OAuthPendingBinding::try_new(flow_id.clone()).map_err(|_| invalid())?;

        let doc_val = json!({
            "verifier": verifier,
            "state": state,
            "redirect_uri": redirect_uri,
            "client_id": client_id,
            "challenge": challenge,
            "channel": channel,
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
            .append_pair("redirect_uri", redirect_uri)
            .append_pair("response_type", "code")
            .append_pair("scope", GEMINI_OAUTH_SCOPES)
            .append_pair("access_type", "offline")
            .append_pair("prompt", "consent")
            .append_pair("state", &state)
            .append_pair("code_challenge", &challenge)
            .append_pair("code_challenge_method", "S256");
        // Google's installed-app flow requires all scopes in one request.
        if redirect_uri.starts_with("https://") {
            url.query_pairs_mut()
                .append_pair("include_granted_scopes", "true");
        }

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
                if let Err(error) = guard.abort().await {
                    tracing::warn!(provider = "gemini", operation = "abort_oauth_claim",
                        error_kind = ?error.kind(), "Gemini OAuth claim release failed");
                }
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
        if command.account.authentication_kind == "api_key" {
            envelope = rotate_rest_credential(&envelope, raw)?;
        } else {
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
            if let Some(value) = raw.get("quota_project_id") {
                envelope.quota_project_id =
                    serde_json::from_value(value.clone()).map_err(|_| invalid())?;
            }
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
                preserve_credential_state: command.account.authentication_kind != "api_key",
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
        if command.account.authentication_kind != "oauth" {
            return Err(admin_err(ProviderAdminErrorKind::Unsupported));
        }
        let (client_id, client_secret) = oauth_client_credentials()?;
        let id = ProviderAccountId::new(command.account.id.clone()).map_err(|_| invalid())?;
        let revision = CredentialRevision::new(command.account.credential_revision.get())
            .map_err(|_| invalid())?;
        let guard = self.provider.lock_account_refresh(&id).await;
        let account = self
            .provider
            .repository()
            .get_account(&id)
            .await
            .map_err(|_| admin_err(ProviderAdminErrorKind::NotFound))?;
        if account.revision() != revision {
            return Err(admin_err(ProviderAdminErrorKind::Conflict));
        }
        let mut envelope = self
            .provider
            .repository()
            .load_envelope(&id, revision)
            .await
            .map_err(|_| admin_err(ProviderAdminErrorKind::Conflict))?;
        let refresh_secret = envelope.refresh_secret().ok_or_else(invalid)?;
        let client = self
            .provider
            .transport()
            .build_account_reqwest_client(account.outbound_proxy())
            .map_err(|_| unavailable())?;
        let refreshed = refresh_token(&client, "oauth_manual_refresh", &client_id, &client_secret, &refresh_secret)
            .await
            .map_err(|failure| {
                failure.warn(Some(id.as_str()));
                if refresh_grant_rejected(failure) {
                    admin_err(ProviderAdminErrorKind::CredentialRefreshRequired)
                } else {
                    bad_gateway()
                }
            })?;

        envelope.access_token = refreshed.access_token;
        if let Some(next_refresh) = refreshed.refresh_token.filter(|v| !v.is_empty()) {
            envelope.refresh_token = Some(next_refresh);
        }
        let (expires_at, next_refresh_at) = compute_refresh_schedule(Utc::now(), refreshed.expires_in);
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
                next_refresh_at,
            },
            Box::new(RefreshCommitGuard(guard)),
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
        if account.authentication_kind() != "oauth" {
            return Err(admin_err(ProviderAdminErrorKind::Unsupported));
        }
        if request.refresh {
            self.provider
                .account_catalog(&request.account_id, true)
                .await?;
            account = self
                .provider
                .repository()
                .get_account(&request.account_id)
                .await
                .map_err(|_| admin_err(ProviderAdminErrorKind::NotFound))?;
        }
        let data = self.provider.catalog_document(&account).await?;
        let observed_at = data
            .get("model_catalog_observation")
            .and_then(|catalog| catalog.get("observed_at"))
            .and_then(|value| serde_json::from_value(value.clone()).ok());
        let windows = decode_persisted_quota_windows(&data, observed_at.unwrap_or_else(Utc::now));
        Ok(ProviderQuota {
            plan_type: account
                .plan_type()
                .map(str::to_owned),
            observed_at,
            refresh_token_expires_at: None,
            limit_reached: windows.iter().any(|w| w.limit_reached),
            windows,
            credits: None,
            provider_data: Some(ProviderDocument::new(OpaqueProviderData::new(data))),
        })
    }

    async fn models(
        &self,
        account_id: &ProviderAccountId,
        refresh: bool,
    ) -> Result<ProviderModels, ProviderAdminError> {
        let observation = self.provider.account_catalog(account_id, refresh).await?;
        Ok(present_catalog(
            &observation.catalog,
            observation.observed_at,
        ))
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
                "api_key": envelope.api_key,
                "base_url": envelope.base_url,
                "access_token": envelope.access_token,
                "refresh_token": envelope.refresh_token,
                "cloudaicompanion_project": envelope.cloudaicompanion_project,
                "quota_project_id": envelope.quota_project_id,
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

fn rotate_rest_credential(
    current: &GeminiCredentialEnvelope,
    raw: &Map<String, Value>,
) -> Result<GeminiCredentialEnvelope, ProviderAdminError> {
    let existing_base = current.base_url.as_deref().unwrap_or(DEFAULT_API_BASE_URL);
    let base = match raw.get("base_url") {
        Some(value) => value.as_str().ok_or_else(invalid)?,
        None => existing_base,
    };
    let key = match raw.get("api_key") {
        Some(value) => value.as_str().ok_or_else(invalid)?,
        None => {
            let existing = parse_api_base_url(existing_base).map_err(|_| invalid())?;
            let replacement = parse_api_base_url(base).map_err(|_| invalid())?;
            if existing.origin() != replacement.origin() {
                return Err(invalid());
            }
            current.api_key.as_deref().ok_or_else(invalid)?
        }
    };
    GeminiCredentialEnvelope::for_api_key(key, base).map_err(|_| invalid())
}

fn present_catalog(
    catalog: &crate::transport::catalog::GeminiCatalogSnapshot,
    observed_at: chrono::DateTime<Utc>,
) -> ProviderModels {
    ProviderModels {
        models: catalog
            .public_models()
            .into_iter()
            .filter_map(|model| {
                Some(ProviderModel {
                    id: UpstreamModelId::new(model.id).ok()?,
                    name: model.display_name,
                })
            })
            .collect(),
        observed_at: Some(observed_at),
    }
}

fn currency_cost(money: ovload_core::metering::Money) -> Result<CurrencyCost, ProviderAdminError> {
    CurrencyCost::from_money(money).ok_or_else(|| admin_err(ProviderAdminErrorKind::Internal))
}

fn project_gemini_quota_windows(samples: &[GeminiQuotaWindowSample]) -> Vec<ProviderQuotaWindow> {
    samples
        .iter()
        .map(|s| {
            let role = match s.window_seconds {
                Some(secs) if secs >= 604_800 => Some(
                    ovload_admin::model::provider_credentials::ProviderQuotaWindowRole::Secondary,
                ),
                _ => Some(
                    ovload_admin::model::provider_credentials::ProviderQuotaWindowRole::Primary,
                ),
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
    let aggregated =
        crate::credential::quota::aggregate_quota_pool_samples(&raw_samples, observed_at);
    project_gemini_quota_windows(&aggregated)
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rest_rotation_requires_a_replacement_key_for_a_new_origin() {
        let current =
            GeminiCredentialEnvelope::for_api_key("test-key", "https://relay.example/v1beta")
                .unwrap();
        let same = json!({"base_url":"https://RELAY.example:443/proxy/models/"});
        let rotated = rotate_rest_credential(&current, same.as_object().unwrap()).unwrap();
        assert_eq!(
            rotated.base_url.as_deref(),
            Some("https://relay.example/proxy")
        );
        assert!(rotated.api_key == current.api_key);
        for base in [
            "https://other.example/v1beta",
            "https://relay.example:8443/v1beta",
        ] {
            let change = json!({"base_url":base});
            let result = rotate_rest_credential(&current, change.as_object().unwrap());
            assert!(
                matches!(result, Err(error) if error.kind() == ProviderAdminErrorKind::Invalid)
            );
            let change = json!({"base_url":base,"api_key":"new-key"});
            assert!(rotate_rest_credential(&current, change.as_object().unwrap()).is_ok());
        }
    }

    #[test]
    fn google_userinfo_v2_requires_an_account_id_and_reads_email_verification() {
        let info: GoogleUserInfo = serde_json::from_value(json!({
            "id": "123456789", "email": "a@example.test", "verified_email": true
        }))
        .unwrap();
        assert_eq!(info.id, "123456789");
        assert!(info.verified_email);
        let info: GoogleUserInfo = serde_json::from_value(json!({
            "id": "123456789", "email": "a@example.test"
        }))
        .unwrap();
        assert!(!info.verified_email);
        assert!(
            serde_json::from_value::<GoogleUserInfo>(json!({
                "email": "a@example.test", "verified_email": true
            }))
            .is_err()
        );
    }

    #[test]
    fn gemini_callback_requires_the_registered_address_and_exactly_one_matching_state_and_code() {
        let base = "https://gateway.example/auth/callback";
        let parse = |url: &str| parse_gemini_callback_code(url, base, "expected");
        assert_eq!(
            parse(&format!("{base}?state=expected&code=4%2Fauth&scope=openid")).unwrap(),
            "4/auth"
        );
        for suffix in [
            "?code=auth",
            "?state=expected",
            "?code=auth&state=wrong",
            "?code=auth&state=expected&state=expected",
            "?code=auth&code=auth&state=expected",
            "?code=&state=expected",
            "?code=auth&state=expected#",
            "?code=auth&state=expected&error=access_denied",
            "?code=auth&state=expected&access_token=token",
            "?code=%0A&state=expected",
            "?code=auth&state=expected&iss=https://other.example",
        ] {
            assert!(parse(&format!("{base}{suffix}")).is_err());
        }
        for other in [
            "raw-code",
            "code#expected",
            "https://gateway.example@other.example/auth/callback?code=a&state=expected",
            "https://user@gateway.example/auth/callback?code=a&state=expected",
            "https://gateway.example/oauth/gemini/other/../callback?code=a&state=expected",
            "http://localhost:7000/auth/callback?code=a&state=expected",
        ] {
            assert!(parse(other).is_err());
        }
        let token = random_urlsafe_token().unwrap();
        assert!(valid_flow_token(&token));
        assert!(!valid_flow_token("short"));
        assert!(!valid_flow_token(&format!("{token}=")));
    }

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
                    "quota_project_id": "my-quota-project",
                    "expires_at_ms": 1795630000000_i64,
                    "google_one_ai_credits_available": true
                },
                {
                    "schema_version": 2,
                    "id": "acct_2",
                    "name": "acct-b",
                    "enabled": false,
                    "channel_kind": "antigravity",
                    "access_token": "tok_b"
                }
            ]
        });
        let bundle = parse_gemini_import_documents(exported_bundle.as_object().unwrap()).unwrap();
        assert_eq!(bundle.len(), 2);
        assert_eq!(bundle[0].email.as_deref(), Some("a@example.com"));
        assert_eq!(
            bundle[0].cloudaicompanion_project.as_deref(),
            Some("proj-a")
        );
        assert!(bundle[0].google_one_ai_credits_available);
        assert_eq!(
            bundle[0].quota_project_id.as_ref().unwrap().as_str(),
            "my-quota-project"
        );
        assert!(bundle[1].quota_project_id.is_none());
        assert!(!bundle[1].enabled);
        assert_eq!(bundle[1].channel_kind, GeminiChannelKind::Antigravity);
    }
}
