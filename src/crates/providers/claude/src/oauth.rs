//! Claude Code PKCE OAuth authorization, profile lookup, and token refresh with permanent revocation tracking.

use std::collections::BTreeMap;
use std::sync::{Arc, Weak};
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
    AccountErrorReason, AccountStateChange, CredentialCasUpdate, CredentialRevision,
    CredentialState, OpaqueProviderData, OutboundProxy, ProviderAccount, ProviderAccountId,
    ProviderAccountUpdate,
};
use ovload_core::error::{ProviderError, ProviderErrorKind};
use ovload_core::provider_ports::{
    NewOAuthPendingFlow, OAuthPendingBinding, OAuthPendingClaimOutcome, OAuthPendingConsumeOutcome,
    OAuthPendingFlowPort, OAuthPendingPutOutcome, OAuthPendingReleaseOutcome,
    ProviderLeaseAcquisition, ProviderLeaseGuard, ProviderLeaseRequest,
    ProviderRefreshCapacityRequest, ProviderRefreshLeaseRequest, ProviderStorePorts,
};
use ovload_core::routing::ProviderKind;
use ovload_core::upstream::UpstreamSendState;
use reqwest::header::HeaderMap;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::{Mutex, OwnedMutexGuard, watch};

use super::network::build_custom_ca_client;
use super::profile;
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
        .connect_timeout(Duration::from_secs(10))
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
    request_profile: Option<&OpaqueProviderData>,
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
    profile::apply_cli_headers(request_profile, &mut headers, false)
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
        let permanent = oauth_revoked(status, err_code);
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
        let failure = if permanent {
            ProviderAdminError::new(ProviderAdminErrorKind::CredentialRefreshRequired).with_public_message(msg)
        } else {
            admin_upstream(msg)
        };
        return Err((failure, kind));
    }
    if parsed.is_null() {
        return Err((
            admin_upstream("Claude OAuth response format is invalid"),
            OAuthRefreshFailureKind::Transient,
        ));
    }
    Ok(parsed)
}

fn oauth_revoked(status: reqwest::StatusCode, code: Option<&str>) -> bool {
    matches!(code, Some("invalid_grant" | "unauthorized_client"))
        || (matches!(status.as_u16(), 401 | 403)
            && matches!(code, Some("authentication_error" | "permission_error" | "invalid_client")))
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
            subject: previous
                .as_ref()
                .map_or_else(String::new, |t| t.subject.clone()),
            email: previous.and_then(|t| t.email),
        }),
    };
    if cred.oauth.as_ref().is_some_and(|token| !token.subject.is_empty()) {
        cred.validate().map_err(|_| admin_upstream("Claude credential validation failed"))?;
    }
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
    _local: OwnedMutexGuard<()>,
    _lease: Box<dyn ProviderLeaseGuard>,
    _capacity: Box<dyn ProviderLeaseGuard>,
}

impl CredentialCommitGuard for RefreshGuard {
    fn finish(self: Box<Self>) {}
}

#[derive(Clone)]
enum RefreshOutcome {
    Updated(ProviderAccount),
    TransientFailure(ProviderAccount),
}

type RefreshKey = (ProviderAccountId, CredentialRevision);
type RefreshFlight = watch::Receiver<Option<Result<RefreshOutcome, ProviderErrorKind>>>;

pub(crate) struct OAuthRefresh {
    kind: ProviderKind,
    ports: ProviderStorePorts,
    locks: Mutex<BTreeMap<ProviderAccountId, Weak<Mutex<()>>>>,
    flights: Mutex<BTreeMap<RefreshKey, RefreshFlight>>,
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
        let mut profile = self.active_request_profile().await.map_err(|_| admin_unavailable())?;
        let existing = match pending.target() {
            AuthorizationMutationTarget::Create { .. } => None,
            AuthorizationMutationTarget::Reauthorize { account_id } => {
                let account = self.account(account_id).await.map_err(|_| admin_invalid())?;
                if let Some(os) = account.os_persona().effective_os() {
                    profile = Some(profile::apply_account_os(profile.as_ref().unwrap_or(&profile::defaults()), os));
                }
                Some(account)
            }
        };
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
            profile.as_ref(),
            CLAUDE_TOKEN_URL,
            None,
            Some(&token_body),
        )
        .await
        .map_err(|(e, _)| e)?;
        let mut credential = parse_tokens(token_resp, None)?;
        let identity = post_oauth_json(
            &client,
            profile.as_ref(),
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
        credential.validate().map_err(|_| admin_upstream("Claude credential validation failed"))?;
        let organization = identity.get("organization");
        let plan_type = if identity.pointer("/account/has_claude_max").and_then(Value::as_bool) == Some(true) {
            Some("max".to_owned())
        } else if identity.pointer("/account/has_claude_pro").and_then(Value::as_bool) == Some(true) {
            Some("pro".to_owned())
        } else {
            organization.and_then(|value| value.get("organization_type")).and_then(Value::as_str).map(str::to_owned)
        };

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
                    plan_type,
                    authentication_kind: "oauth".into(),
                    provider_material: credential.document()?,
                    has_refresh_token: true,
                    access_token_expires_at: Some(token_expires_at),
                    next_refresh_at: Some(token_expires_at - TimeDelta::minutes(5)),
                    enabled: true,
                    credential_state: AdminCredentialState::Ready,
                    credential_observed_at: Utc::now(),
                }))
            }
            AuthorizationMutationTarget::Reauthorize { .. } => {
                let account = existing.ok_or_else(admin_invalid)?;
                if account.upstream_user_id() != Some(token_subject.as_str()) {
                    return Err(ProviderAdminError::new(ProviderAdminErrorKind::Conflict));
                }
                PreparedAuthorizationCredential::Reauthorize(Box::new(build_rotation(
                    &self.kind,
                    &account,
                    credential,
                    plan_type,
                    Box::new(super::admin::NoopCommitGuard),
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
        let lock = self.oauth_refresh.lock_account(&id).await;
        let account = self.account(&id).await.map_err(super::admin::admin_request_error)?;
        if account.revision().get() != command.account.credential_revision.get() {
            return Err(ProviderAdminError::new(ProviderAdminErrorKind::Conflict));
        }
        let (credential, guard) = self.oauth_refresh.exchange(&account, lock).await?;
        build_rotation(&self.kind, &account, credential, None, Box::new(guard))
    }

    pub(crate) async fn fresh_account(
        &self,
        account: ProviderAccount,
    ) -> Result<ProviderAccount, ProviderError> {
        if account.authentication_kind() != "oauth" || !account.has_refresh_token() {
            return Ok(account);
        }
        let Some(expires_at) = account.access_token_expires_at() else {
            return Ok(account);
        };
        let policy = self.ports.runtime_policy().load_refresh_policy().await
            .map_err(|_| super::infrastructure_unavailable())?;
        if expires_at > SystemTime::now() + policy.margin() {
            return Ok(account);
        }
        self.refresh_account(&account, false).await
    }

    pub(crate) async fn refresh_account(
        &self,
        previous: &ProviderAccount,
        force: bool,
    ) -> Result<ProviderAccount, ProviderError> {
        match self.oauth_refresh.refresh(previous).await? {
            RefreshOutcome::Updated(account) => Ok(account),
            RefreshOutcome::TransientFailure(account) if !force && account.access_token_expires_at()
                .is_some_and(|expires| expires > SystemTime::now() + Duration::from_secs(30)) => Ok(account),
            RefreshOutcome::TransientFailure(_) => Err(super::infrastructure_unavailable()),
        }
    }
}

impl OAuthRefresh {
    pub(crate) fn new(kind: ProviderKind, ports: ProviderStorePorts) -> Self {
        Self { kind, ports, locks: Mutex::default(), flights: Mutex::default() }
    }

    async fn exchange(
        &self,
        account: &ProviderAccount,
        local: OwnedMutexGuard<()>,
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
            .map_err(super::admin::admin_request_error)?;
        let current = credential.oauth.ok_or_else(admin_unavailable)?;
        let body = json!({
            "grant_type": "refresh_token",
            "client_id": CLAUDE_CLIENT_ID,
            "refresh_token": current.refresh_token,
        });
        let client = oauth_client(account.outbound_proxy())?;
        let profile = super::load_request_profile(&self.ports, &self.kind).await
            .map_err(|_| admin_unavailable())?;
        let profile = match account.os_persona().effective_os() {
            Some(os) => Some(profile::apply_account_os(profile.as_ref().unwrap_or(&profile::defaults()), os)),
            None => profile,
        };
        match post_oauth_json(&client, profile.as_ref(), CLAUDE_TOKEN_URL, None, Some(&body)).await {
            Ok(resp) => Ok((
                parse_tokens(resp, Some(current))?,
                RefreshGuard {
                    _local: local,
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

    async fn lock_account(&self, id: &ProviderAccountId) -> OwnedMutexGuard<()> {
        let lock = {
            let mut locks = self.locks.lock().await;
            locks.retain(|_, lock| lock.strong_count() != 0);
            if let Some(lock) = locks.get(id).and_then(std::sync::Weak::upgrade) {
                lock
            } else {
                let lock = Arc::new(tokio::sync::Mutex::new(()));
                locks.insert(id.clone(), Arc::downgrade(&lock));
                lock
            }
        };
        lock.lock_owned().await
    }

    async fn refresh(
        self: &Arc<Self>,
        previous: &ProviderAccount,
    ) -> Result<RefreshOutcome, ProviderError> {
        let key = (previous.id().clone(), previous.revision());
        let mut flight = {
            let mut flights = self.flights.lock().await;
            flights.retain(|_, flight| flight.has_changed().is_ok());
            if let Some(flight) = flights.get(&key) {
                flight.clone()
            } else {
                let (result, flight) = watch::channel(None);
                flights.insert(key.clone(), flight.clone());
                let service = Arc::clone(self);
                // A cancelled waiter must not interrupt the exchange or the credential CAS.
                drop(tokio::spawn(async move {
                    let outcome = service.exchange_and_persist(&key).await.map_err(|error| error.kind());
                    let mut flights = service.flights.lock().await;
                    let _ = result.send_replace(Some(outcome));
                    flights.remove(&key);
                }));
                flight
            }
        };
        let result = flight.wait_for(Option::is_some).await
            .map_err(|_| super::infrastructure_unavailable())?;
        result.as_ref().expect("refresh result is available").clone()
            .map_err(|kind| super::err(kind, UpstreamSendState::NotSent))
    }

    async fn exchange_and_persist(&self, key: &RefreshKey) -> Result<RefreshOutcome, ProviderError> {
        let (id, revision) = key;
        let lock = self.lock_account(id).await;
        let account = super::load_account(&self.ports, &self.kind, id).await?;
        let unauthorized = || super::err(ProviderErrorKind::Unauthorized, UpstreamSendState::NotSent);
        if !matches!(account.credential_state(), CredentialState::Unknown | CredentialState::Ready) {
            return Err(unauthorized());
        }
        if !account.enabled() || account.authentication_kind() != "oauth" {
            return Err(super::infrastructure_unavailable());
        }
        if account.revision() != *revision {
            return Ok(RefreshOutcome::Updated(account));
        }
        let (credential, _guard) = match self.exchange(&account, lock).await {
            Ok(refreshed) => refreshed,
            Err(failure) => {
                let latest = super::load_account(&self.ports, &self.kind, id).await?;
                if !matches!(latest.credential_state(), CredentialState::Unknown | CredentialState::Ready) {
                    return Err(unauthorized());
                }
                if !latest.enabled() || latest.authentication_kind() != "oauth" {
                    return Err(super::infrastructure_unavailable());
                }
                if latest.revision() != account.revision() {
                    return Ok(RefreshOutcome::Updated(latest));
                }
                if failure.kind() == ProviderAdminErrorKind::CredentialRefreshRequired {
                    return Err(unauthorized());
                }
                return Ok(RefreshOutcome::TransientFailure(latest));
            }
        };
        let token = credential.oauth.as_ref().ok_or_else(super::infrastructure_unavailable)?;
        let fields = serde_json::to_value(&credential).ok().and_then(|value| value.as_object().cloned())
            .ok_or_else(super::infrastructure_unavailable)?;
        let update = CredentialCasUpdate::new(
            account.id().clone(), account.revision(),
            ProviderAccountUpdate {
                os_persona: None,
                quality_schedule_override: None,
                account_id: account.id().clone(), name: account.name().to_owned(),
                email: account.email().map(str::to_owned), plan_type: account.plan_type().map(str::to_owned),
            },
            ovload_core::account::PlaintextCredential::new(fields), true, Some(token.expires_at.into()),
            Some((token.expires_at - TimeDelta::minutes(5)).into()),
        ).map_err(|_| super::infrastructure_unavailable())?.preserving_profile();
        // Reload the stored revision after either a successful commit or a CAS conflict.
        self.ports.accounts().compare_and_swap_credential(update).await
            .map_err(|_| super::infrastructure_unavailable())?;
        let latest = super::load_account(&self.ports, &self.kind, id).await?;
        if !matches!(latest.credential_state(), CredentialState::Unknown | CredentialState::Ready) {
            return Err(unauthorized());
        }
        if !latest.enabled() || latest.authentication_kind() != "oauth" || latest.revision() == account.revision() {
            return Err(super::infrastructure_unavailable());
        }
        Ok(RefreshOutcome::Updated(latest))
    }
}

fn build_rotation(
    kind: &ProviderKind,
    account: &ProviderAccount,
    credential: ClaudeCredential,
    plan_type: Option<String>,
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
            preserve_profile: plan_type.is_none(),
            plan_type: plan_type.or_else(|| account.plan_type().map(str::to_owned)),
            preserve_credential_state: false,
            provider_material: credential.document()?,
            has_refresh_token: true,
            access_token_expires_at: Some(token.expires_at),
            next_refresh_at: Some(token.expires_at - TimeDelta::minutes(5)),
        },
        guard,
    ))
}

#[cfg(test)]
#[tokio::test]
async fn oauth_html_forbidden_is_transient_and_uses_selected_user_agent() {
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{method, path},
    };
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/oauth/token"))
        .respond_with(ResponseTemplate::new(403).set_body_string("<html>Access denied</html>"))
        .expect(1)
        .mount(&server)
        .await;
    let profile = profile::object(json!({"preset":"linux-x64","versionMode":"fixed","cliVersion":"2.1.100"}));
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let result = post_oauth_json(
        &client,
        Some(&profile),
        &format!("{}/v1/oauth/token", server.uri()),
        None,
        Some(&json!({})),
    )
    .await;
    assert!(matches!(result, Err((_, OAuthRefreshFailureKind::Transient))));
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0].headers["user-agent"],
        "claude-cli/2.1.100 (external, cli)"
    );
    assert!(oauth_revoked(reqwest::StatusCode::BAD_REQUEST, Some("invalid_grant")));
    assert!(!oauth_revoked(reqwest::StatusCode::UNAUTHORIZED, None));
}
