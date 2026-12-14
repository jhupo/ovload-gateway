//! Claude Code PKCE OAuth authorization, profile lookup, and token refresh with permanent revocation tracking.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use async_trait::async_trait;
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::{DateTime, TimeDelta, Utc};
use ovload_admin::model::accounts::CredentialState as AdminCredentialState;
use ovload_admin::model::provider_credentials::{
    AuthorizationCommitGuard, AuthorizationMutationTarget, AuthorizationOwner,
    AuthorizationOwnerBinding, AuthorizationStarted, CompleteAuthorization, CredentialCommitGuard,
    PendingAuthorizationMutation, PrepareCredentialRefresh, PreparedAuthorizationCommit,
    PreparedAuthorizationCredential, PreparedCredentialCreate, PreparedCredentialRotation,
    PreparedCredentialRotationFacts,
};
use ovload_admin::model::{AdminError, Revision};
use ovload_admin::ports::provider::{ProviderAdminError, ProviderAdminErrorKind};
use ovload_core::account::{
    AccountErrorReason, AccountStateChange, CredentialCasOutcome, CredentialCasUpdate,
    CredentialState, OpaqueProviderData, OutboundProxy, ProviderAccount, ProviderAccountId,
    ProviderAccountUpdate,
};
use ovload_core::error::{ProviderError, ProviderErrorKind};
use ovload_core::provider_ports::{
    NewOAuthPendingFlow, OAuthPendingBinding, OAuthPendingClaimOutcome, OAuthPendingConsumeOutcome,
    OAuthPendingFlowPort, OAuthPendingPutOutcome, OAuthPendingReleaseOutcome,
    ProviderLeaseAcquisition, ProviderLeaseGuard, ProviderLeaseRequest,
    ProviderRefreshCapacityRequest, ProviderRefreshLeaseRequest,
};
use ovload_core::routing::ProviderKind;
use ovload_core::upstream::UpstreamSendState;
use reqwest::header::HeaderMap;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::network::build_custom_ca_client;
use super::profile::{self, ClaudeWireProfileState};
use super::{CLAUDE_PROVIDER_NAME, ClaudeCredential, ClaudeProvider};

const CLAUDE_CLIENT_ID: &str = "9d1c250a-e61b-44d9-88ed-5944d1962f5e";
const CLAUDE_AUTHORIZE_URL: &str = "https://claude.ai/oauth/authorize";
const CLAUDE_TOKEN_URL: &str = "https://platform.claude.com/v1/oauth/token";
const CLAUDE_PROFILE_URL: &str = "https://api.anthropic.com/api/oauth/profile";
const CLAUDE_REDIRECT_URI: &str = "http://localhost:54545/callback";
const CLAUDE_SCOPES: &str =
    "user:profile user:inference user:sessions:claude_code user:mcp_servers user:file_upload";

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Tokens {
    pub refresh_token: String,
    pub expires_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    pub subject: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
}

fn admin_invalid() -> ProviderAdminError {
    ProviderAdminError::new(ProviderAdminErrorKind::Invalid)
}

fn admin_unavailable() -> ProviderAdminError {
    ProviderAdminError::new(ProviderAdminErrorKind::Unavailable)
}

fn admin_upstream(msg: &'static str) -> ProviderAdminError {
    ProviderAdminError::new(ProviderAdminErrorKind::BadGateway).with_public_message(msg)
}

fn binding(value: &str) -> Result<OAuthPendingBinding, ProviderAdminError> {
    OAuthPendingBinding::try_new(value).map_err(|_| admin_invalid())
}

fn random_b64url() -> Result<String, ProviderAdminError> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| admin_unavailable())?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

fn owner_hash(owner: &AuthorizationOwner) -> String {
    let value = match owner {
        AuthorizationOwner::ManagementSession { principal_id } => {
            format!("management:{principal_id}")
        }
        AuthorizationOwner::AdminSession { admin_user_id } => format!("admin:{admin_user_id}"),
        AuthorizationOwner::AdminApiKey => "key".into(),
        AuthorizationOwner::System => "system".into(),
    };
    super::network::sha256_hex(value.as_bytes())
}

fn oauth_client(proxy: Option<&OutboundProxy>) -> Result<reqwest::Client, ProviderAdminError> {
    let mut builder = reqwest::Client::builder()
        .use_rustls_tls()
        .no_proxy()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .timeout(Duration::from_secs(30));
    if let Some(proxy) = proxy {
        let normalized = super::network::normalize_remote_dns_proxy(proxy.expose_url());
        builder = builder
            .local_address(proxy.ip_family().local_address())
            .proxy(reqwest::Proxy::all(normalized.as_ref()).map_err(|_| admin_invalid())?);
    }
    build_custom_ca_client(builder).map_err(|_| admin_unavailable())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OAuthRefreshFailureKind {
    PermanentRevocation,
    Transient,
}

async fn post_oauth_json(
    client: &reqwest::Client,
    profile_state: &ClaudeWireProfileState,
    url: &str,
    bearer: Option<&str>,
    body: Option<&Value>,
) -> Result<Value, (ProviderAdminError, OAuthRefreshFailureKind)> {
    let mut headers = HeaderMap::new();
    headers.insert(
        reqwest::header::ACCEPT,
        reqwest::header::HeaderValue::from_static("application/json"),
    );
    headers.insert(
        "anthropic-version",
        reqwest::header::HeaderValue::from_static(ovload_protocol::claude::ANTHROPIC_VERSION),
    );
    profile::apply_cli_headers(profile_state, None, &mut headers)
        .map_err(|_| (admin_unavailable(), OAuthRefreshFailureKind::Transient))?;

    let mut req = if let Some(json_body) = body {
        client.post(url).headers(headers).json(json_body)
    } else {
        client.get(url).headers(headers)
    };
    if let Some(token) = bearer {
        req = req.bearer_auth(token);
    }

    let response = req.send().await.map_err(|e| {
        let msg = if e.is_timeout() || e.is_connect() {
            "Claude OAuth could not connect to upstream; check account outbound proxy or server network"
        } else {
            "Claude OAuth request transport failed; retry later"
        };
        (admin_upstream(msg), OAuthRefreshFailureKind::Transient)
    })?;

    let status = response.status();
    let bytes = super::network::bounded_body(response, 2 * 1024 * 1024)
        .await
        .map_err(|_| {
            (
                admin_upstream("Claude OAuth response was invalid; retry later"),
                OAuthRefreshFailureKind::Transient,
            )
        })?;
    let parsed: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    if !status.is_success() {
        let err_code = parsed
            .get("error")
            .and_then(|e| e.as_str().or_else(|| e.get("type").and_then(Value::as_str)));
        let permanent = matches!(err_code, Some("invalid_grant" | "unauthorized_client"))
            || matches!(status.as_u16(), 401 | 403);
        let kind = if permanent {
            OAuthRefreshFailureKind::PermanentRevocation
        } else {
            OAuthRefreshFailureKind::Transient
        };
        let msg = if err_code == Some("invalid_grant") {
            "Claude OAuth credentials expired or were revoked; reauthorize the account"
        } else {
            "Claude OAuth request was rejected by upstream; check account status and server logs"
        };
        tracing::warn!(
            provider = CLAUDE_PROVIDER_NAME,
            upstream_status = status.as_u16(),
            permanent,
            "Claude OAuth HTTP request rejected"
        );
        return Err((admin_upstream(msg), kind));
    }
    if parsed.is_null() {
        return Err((
            admin_upstream("Claude OAuth response format is invalid"),
            OAuthRefreshFailureKind::Transient,
        ));
    }
    Ok(parsed)
}

fn callback_code(callback: &str, state: &str) -> Result<String, ProviderAdminError> {
    let callback = callback.trim();
    if callback.is_empty() || callback.len() > 16_384 || callback.chars().any(char::is_control) {
        return Err(admin_invalid());
    }
    if callback.contains("://") {
        let url = reqwest::Url::parse(callback).map_err(|_| admin_invalid())?;
        let expected = reqwest::Url::parse(CLAUDE_REDIRECT_URI).map_err(|_| admin_invalid())?;
        let hosted = url.origin() == expected.origin() && url.path() == expected.path();
        if !hosted
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
        {
            return Err(admin_invalid());
        }
        let values = url.query_pairs().collect::<Vec<_>>();
        let states: Vec<_> = values.iter().filter(|(k, _)| k == "state").collect();
        let codes: Vec<_> = values.iter().filter(|(k, _)| k == "code").collect();
        if codes.len() != 1
            || codes[0].1.is_empty()
            || states.len() != 1
            || states[0].1 != state
            || values.iter().any(|(k, _)| k == "error")
        {
            return Err(admin_invalid());
        }
        return Ok(codes[0].1.to_string());
    }
    if let Some((code, returned_state)) = callback.split_once('#') {
        if returned_state != state || code.is_empty() {
            return Err(admin_invalid());
        }
        return Ok(code.to_owned());
    }
    if callback.contains(char::is_whitespace) {
        return Err(admin_invalid());
    }
    Ok(callback.to_owned())
}

fn parse_tokens(
    value: Value,
    previous: Option<Tokens>,
) -> Result<ClaudeCredential, ProviderAdminError> {
    let access = value
        .get("access_token")
        .and_then(Value::as_str)
        .ok_or_else(|| admin_upstream("Claude token response missing access_token"))?
        .to_owned();
    let refresh = value
        .get("refresh_token")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .or_else(|| previous.as_ref().map(|t| t.refresh_token.clone()))
        .ok_or_else(|| admin_upstream("Claude token response missing refresh_token"))?;
    let expires = value
        .get("expires_in")
        .and_then(Value::as_u64)
        .filter(|s| *s > 0 && *s <= 31_536_000)
        .ok_or_else(|| admin_upstream("Claude token expires_in is invalid"))?;
    if refresh.is_empty() || refresh.len() > 16_384 || refresh.chars().any(char::is_control) {
        return Err(admin_upstream("Claude refresh_token format is invalid"));
    }
    let cred = ClaudeCredential {
        schema_version: 1,
        api_key: access,
        base_url: "https://api.anthropic.com/v1".to_owned(),
        oauth: Some(Tokens {
            refresh_token: refresh,
            expires_at: Utc::now() + TimeDelta::seconds(expires as i64),
            project: previous.as_ref().and_then(|t| t.project.clone()),
            subject: previous
                .as_ref()
                .map_or_else(String::new, |t| t.subject.clone()),
            email: previous.and_then(|t| t.email),
        }),
    };
    cred.validate()
        .map_err(|_| admin_upstream("Claude credential validation failed"))?;
    Ok(cred)
}

struct PendingGuard {
    port: Arc<dyn OAuthPendingFlowPort>,
    kind: ProviderKind,
    flow: OAuthPendingBinding,
    owner: OAuthPendingBinding,
    claim: OAuthPendingBinding,
}

#[async_trait]
impl AuthorizationCommitGuard for PendingGuard {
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

pub(crate) struct RefreshGuard {
    _lease: Box<dyn ProviderLeaseGuard>,
    _capacity: Box<dyn ProviderLeaseGuard>,
}

impl CredentialCommitGuard for RefreshGuard {
    fn finish(self: Box<Self>) {}
}

struct NoopGuard;
impl CredentialCommitGuard for NoopGuard {
    fn finish(self: Box<Self>) {}
}

impl ClaudeProvider {
    pub(crate) async fn start_oauth(
        &self,
        pending: PendingAuthorizationMutation,
    ) -> Result<AuthorizationStarted, ProviderAdminError> {
        if pending.provider_kind() != &self.kind {
            return Err(admin_invalid());
        }
        if let AuthorizationMutationTarget::Reauthorize { account_id } = pending.target() {
            let account = self
                .account(account_id)
                .await
                .map_err(|_| admin_invalid())?;
            if account.authentication_kind() != "oauth" {
                return Err(admin_invalid());
            }
        }
        let state = random_b64url()?;
        let verifier = random_b64url()?;
        let flow_id = random_b64url()?;
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let expires_at = Utc::now() + TimeDelta::minutes(30);
        let mut url = reqwest::Url::parse(CLAUDE_AUTHORIZE_URL).map_err(|_| admin_invalid())?;
        url.query_pairs_mut().extend_pairs([
            ("client_id", CLAUDE_CLIENT_ID),
            ("response_type", "code"),
            ("redirect_uri", CLAUDE_REDIRECT_URI),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
            ("state", &state),
            ("scope", CLAUDE_SCOPES),
            ("code", "true"),
        ]);
        let payload = profile::object(json!({
            "mutation": pending.to_storage_v1(),
            "verifier": verifier,
            "state": state,
            "expiresAt": expires_at
        }));
        let flow = NewOAuthPendingFlow::try_new(
            self.kind.clone(),
            binding(&flow_id)?,
            binding(&owner_hash(pending.owner_binding().owner()))?,
            Duration::from_secs(1800),
            payload,
        )
        .map_err(|_| admin_invalid())?;
        match self
            .ports
            .oauth_pending()
            .put_if_absent(flow)
            .await
            .map_err(|_| admin_unavailable())?
        {
            OAuthPendingPutOutcome::Stored => Ok(AuthorizationStarted {
                flow_id,
                authorization_url: url.to_string(),
                expires_at,
            }),
            _ => Err(ProviderAdminError::new(ProviderAdminErrorKind::Conflict)),
        }
    }

    pub(crate) async fn complete_oauth(
        &self,
        command: CompleteAuthorization,
    ) -> Result<PreparedAuthorizationCommit, ProviderAdminError> {
        let guard = Box::new(PendingGuard {
            port: self.ports.oauth_pending(),
            kind: self.kind.clone(),
            flow: binding(&command.flow_id)?,
            owner: binding(&owner_hash(
                AuthorizationOwnerBinding::from_context(&command.context).owner(),
            ))?,
            claim: binding(&random_b64url()?)?,
        });
        let payload = match guard
            .port
            .claim_if_owner(
                &guard.kind,
                &guard.flow,
                &guard.owner,
                &guard.claim,
                Duration::from_secs(120),
            )
            .await
            .map_err(|_| admin_unavailable())?
        {
            OAuthPendingClaimOutcome::Claimed(payload) => payload,
            OAuthPendingClaimOutcome::InProgress => {
                return Err(ProviderAdminError::new(ProviderAdminErrorKind::Conflict));
            }
            _ => return Err(ProviderAdminError::new(ProviderAdminErrorKind::NotFound)),
        };
        let result = tokio::time::timeout(
            Duration::from_secs(90),
            self.complete_claimed(&command, &payload),
        )
        .await
        .map_err(|_| admin_unavailable())
        .and_then(|res| res);
        match result {
            Ok(prepared) => Ok(prepared.with_authorization_guard(guard)),
            Err(error) => {
                guard.abort().await.map_err(|_| admin_unavailable())?;
                Err(error)
            }
        }
    }

    async fn complete_claimed(
        &self,
        command: &CompleteAuthorization,
        payload: &OpaqueProviderData,
    ) -> Result<PreparedAuthorizationCommit, ProviderAdminError> {
        let data = payload.expose_to_provider();
        let pending = PendingAuthorizationMutation::from_storage_v1(
            data.get("mutation").cloned().ok_or_else(admin_invalid)?,
        )
        .map_err(|_| admin_invalid())?;
        if pending.provider_kind() != &self.kind
            || !pending.owner_binding().matches_context(&command.context)
        {
            return Err(admin_invalid());
        }
        let expires: DateTime<Utc> =
            serde_json::from_value(data.get("expiresAt").cloned().ok_or_else(admin_invalid)?)
                .map_err(|_| admin_invalid())?;
        if expires <= Utc::now() {
            return Err(admin_invalid());
        }
        let state = data
            .get("state")
            .and_then(Value::as_str)
            .ok_or_else(admin_invalid)?;
        let code = callback_code(&command.callback_url, state)?;
        let verifier = data
            .get("verifier")
            .and_then(Value::as_str)
            .ok_or_else(admin_invalid)?;
        let client = oauth_client(pending.outbound_proxy())?;
        let token_body = json!({
            "grant_type": "authorization_code",
            "client_id": CLAUDE_CLIENT_ID,
            "code": code,
            "redirect_uri": CLAUDE_REDIRECT_URI,
            "code_verifier": verifier,
            "state": state,
        });
        let token_resp = post_oauth_json(
            &client,
            &self.profile,
            CLAUDE_TOKEN_URL,
            None,
            Some(&token_body),
        )
        .await
        .map_err(|(e, _)| e)?;
        let mut credential = parse_tokens(token_resp, None)?;
        let identity = post_oauth_json(
            &client,
            &self.profile,
            CLAUDE_PROFILE_URL,
            Some(&credential.api_key),
            None,
        )
        .await
        .map_err(|(e, _)| e)?;

        let token = credential.oauth.as_mut().ok_or_else(admin_invalid)?;
        token.subject = identity
            .get("account")
            .and_then(|a| a.get("uuid"))
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty() && id.len() <= 512)
            .ok_or_else(|| admin_upstream("Unable to read Claude account UUID"))?
            .to_owned();
        token.email = identity
            .get("account")
            .and_then(|a| a.get("email"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        let token_subject = token.subject.clone();
        let token_email = token.email.clone();
        let token_expires_at = token.expires_at;

        let prepared = match pending.target() {
            AuthorizationMutationTarget::Create { name } => {
                PreparedAuthorizationCredential::Create(Box::new(PreparedCredentialCreate {
                    model_access: None,
                    outbound_proxy: pending.outbound_proxy().cloned(),
                    account_id: ProviderAccountId::new(format!(
                        "acct_{}",
                        uuid::Uuid::now_v7().simple()
                    ))
                    .map_err(|_| admin_invalid())?,
                    provider_kind: self.kind.clone(),
                    name: name.into(),
                    email: token_email,
                    upstream_user_id: Some(token_subject),
                    upstream_account_id: None,
                    plan_type: None,
                    authentication_kind: "oauth".into(),
                    provider_material: credential.document()?,
                    has_refresh_token: true,
                    access_token_expires_at: Some(token_expires_at),
                    next_refresh_at: None,
                    enabled: true,
                    credential_state: AdminCredentialState::Ready,
                    credential_observed_at: Utc::now(),
                }))
            }
            AuthorizationMutationTarget::Reauthorize { account_id } => {
                let account = self
                    .account(account_id)
                    .await
                    .map_err(|_| admin_invalid())?;
                if account.upstream_user_id() != Some(token_subject.as_str()) {
                    return Err(ProviderAdminError::new(ProviderAdminErrorKind::Conflict));
                }
                PreparedAuthorizationCredential::Reauthorize(Box::new(build_rotation(
                    &self.kind,
                    &account,
                    credential,
                    Box::new(NoopGuard),
                )?))
            }
        };
        Ok(PreparedAuthorizationCommit::new(pending, prepared))
    }

    pub(crate) async fn prepare_oauth_refresh(
        &self,
        command: PrepareCredentialRefresh,
    ) -> Result<PreparedCredentialRotation, ProviderAdminError> {
        let id = ProviderAccountId::new(command.account.id.clone()).map_err(|_| admin_invalid())?;
        let account = self.account(&id).await.map_err(|_| admin_invalid())?;
        if account.revision().get() != command.account.credential_revision.get() {
            return Err(ProviderAdminError::new(ProviderAdminErrorKind::Conflict));
        }
        let (credential, guard) = self.refresh_oauth_tokens(&account).await?;
        build_rotation(&self.kind, &account, credential, Box::new(guard))
    }

    async fn refresh_oauth_tokens(
        &self,
        account: &ProviderAccount,
    ) -> Result<(ClaudeCredential, RefreshGuard), ProviderAdminError> {
        if account.provider() != &self.kind || account.authentication_kind() != "oauth" {
            return Err(admin_invalid());
        }
        let policy = self
            .ports
            .runtime_policy()
            .load_refresh_policy()
            .await
            .map_err(|_| admin_unavailable())?;
        let capacity = match self
            .ports
            .leases()
            .try_acquire(ProviderLeaseRequest::RefreshCapacity(
                ProviderRefreshCapacityRequest::new(policy.concurrency()),
            ))
            .await
            .map_err(|_| admin_unavailable())?
        {
            ProviderLeaseAcquisition::Acquired(guard) => guard,
            _ => return Err(ProviderAdminError::new(ProviderAdminErrorKind::Conflict)),
        };
        let lease = match self
            .ports
            .leases()
            .try_acquire(ProviderLeaseRequest::Refresh(
                ProviderRefreshLeaseRequest::new(account.id().clone(), account.revision()),
            ))
            .await
            .map_err(|_| admin_unavailable())?
        {
            ProviderLeaseAcquisition::Acquired(guard) => guard,
            _ => return Err(ProviderAdminError::new(ProviderAdminErrorKind::Conflict)),
        };
        let loaded = self
            .ports
            .accounts()
            .load_credential(account.id(), account.revision())
            .await
            .map_err(|_| ProviderAdminError::new(ProviderAdminErrorKind::Conflict))?;
        let credential = ClaudeCredential::decode(loaded.credential.expose_to_provider())
            .map_err(|_| admin_invalid())?;
        let current = credential.oauth.ok_or_else(admin_invalid)?;
        let body = json!({
            "grant_type": "refresh_token",
            "client_id": CLAUDE_CLIENT_ID,
            "refresh_token": current.refresh_token,
        });
        let client = oauth_client(account.outbound_proxy())?;
        match post_oauth_json(&client, &self.profile, CLAUDE_TOKEN_URL, None, Some(&body)).await {
            Ok(resp) => Ok((
                parse_tokens(resp, Some(current))?,
                RefreshGuard {
                    _lease: lease,
                    _capacity: capacity,
                },
            )),
            Err((err, OAuthRefreshFailureKind::PermanentRevocation)) => {
                // Immediately quarantine revoked OAuth accounts instead of leaving them Ready.
                if let Err(error) = self
                    .ports
                    .accounts()
                    .apply_state_change(AccountStateChange {
                        account_id: account.id().clone(),
                        expected_revision: account.revision(),
                        expected_state: Some(account.credential_state()),
                        credential_state: CredentialState::Expired,
                        observed_at: SystemTime::now(),
                        error_reason: Some(AccountErrorReason::CredentialExpired),
                        message: None,
                    })
                    .await
                {
                    tracing::warn!(provider = CLAUDE_PROVIDER_NAME, account_id = %account.id(),
                        operation = "mark_oauth_expired", error_kind = ?error.kind(),
                        "Claude credential state write failed");
                }
                Err(err)
            }
            Err((err, OAuthRefreshFailureKind::Transient)) => Err(err),
        }
    }

    pub(crate) async fn fresh_account(
        &self,
        account: ProviderAccount,
    ) -> Result<ProviderAccount, ProviderError> {
        if account.authentication_kind() != "oauth" {
            return Ok(account);
        }
        let policy = self
            .ports
            .runtime_policy()
            .load_refresh_policy()
            .await
            .map_err(|_| super::invalid())?;
        if account
            .access_token_expires_at()
            .is_some_and(|expires| expires > SystemTime::now() + policy.margin())
        {
            return Ok(account);
        }
        let (credential, _guard) = match self.refresh_oauth_tokens(&account).await {
            Ok(refreshed) => refreshed,
            Err(_) => {
                let latest = self.account(account.id()).await?;
                if !matches!(
                    latest.credential_state(),
                    CredentialState::Unknown | CredentialState::Ready
                ) {
                    return Err(super::err(
                        ProviderErrorKind::Unauthorized,
                        UpstreamSendState::NotSent,
                    ));
                }
                if latest
                    .access_token_expires_at()
                    .is_some_and(|expires| expires > SystemTime::now() + Duration::from_secs(30))
                {
                    return Ok(latest);
                }
                return Err(super::err(
                    ProviderErrorKind::ProviderInfrastructureUnavailable,
                    UpstreamSendState::NotSent,
                ));
            }
        };
        let token = credential.oauth.as_ref().ok_or_else(super::invalid)?;
        let fields = serde_json::to_value(&credential)
            .map_err(|_| super::invalid())?
            .as_object()
            .cloned()
            .ok_or_else(super::invalid)?;
        let update = CredentialCasUpdate::new(
            account.id().clone(),
            account.revision(),
            ProviderAccountUpdate {
                account_id: account.id().clone(),
                name: account.name().to_owned(),
                email: account.email().map(str::to_owned),
                plan_type: account.plan_type().map(str::to_owned),
            },
            ovload_core::account::PlaintextCredential::new(fields),
            true,
            Some(token.expires_at.into()),
            None,
        )
        .map_err(|_| super::invalid())?
        .preserving_profile();
        match self
            .ports
            .accounts()
            .compare_and_swap_credential(update)
            .await
            .map_err(|_| super::invalid())?
        {
            CredentialCasOutcome::Updated(_) => self.account(account.id()).await,
            CredentialCasOutcome::Conflict => Err(super::err(
                ProviderErrorKind::ProviderInfrastructureUnavailable,
                UpstreamSendState::NotSent,
            )),
        }
    }
}

fn build_rotation(
    kind: &ProviderKind,
    account: &ProviderAccount,
    credential: ClaudeCredential,
    guard: Box<dyn CredentialCommitGuard>,
) -> Result<PreparedCredentialRotation, ProviderAdminError> {
    let token = credential.oauth.as_ref().ok_or_else(admin_invalid)?;
    Ok(PreparedCredentialRotation::new(
        PreparedCredentialRotationFacts {
            account_id: account.id().clone(),
            provider_kind: kind.clone(),
            expected_credential_revision: Revision::new(account.revision().get())
                .map_err(|_| admin_invalid())?,
            replacement_identity: None,
            name: account.name().into(),
            email: account.email().map(str::to_owned),
            plan_type: account.plan_type().map(str::to_owned),
            preserve_profile: true,
            preserve_credential_state: false,
            provider_material: credential.document()?,
            has_refresh_token: true,
            access_token_expires_at: Some(token.expires_at),
            next_refresh_at: None,
        },
        guard,
    ))
}
