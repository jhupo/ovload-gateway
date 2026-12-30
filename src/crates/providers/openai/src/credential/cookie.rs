//! Codex Cookie 的接收、作用域校验、过期解析与回放限制

use std::collections::HashSet;

use chrono::{DateTime, TimeDelta, Utc};
use cookie::Cookie;
use ovload_core::account::{CredentialRevision, ProviderAccount};
use secrecy::{ExposeSecret, SecretString};
use url::Url;

use super::repository::{CodexCredentialRepository, CredentialRepositoryError};
use super::types::{
    CODEX_AUTHENTICATION_KIND_OAUTH, CodexCookie, CodexCookieCaptureOutcome, UpsertCodexCookie,
};

const MAX_SET_COOKIE_HEADERS: usize = 32;
const MAX_SET_COOKIE_HEADER_BYTES: usize = 16 * 1024;
const MAX_SET_COOKIE_TOTAL_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug)]
pub struct CodexCookiePolicy {
    allowed_names: HashSet<String>,
    allowed_domains: HashSet<String>,
}

impl CodexCookiePolicy {
    pub fn new(
        allowed_names: impl IntoIterator<Item = impl Into<String>>,
        allowed_domains: impl IntoIterator<Item = impl Into<String>>,
    ) -> Result<Self, CookiePolicyError> {
        let allowed_names = allowed_names
            .into_iter()
            .map(Into::into)
            .collect::<HashSet<_>>();
        let allowed_domains = allowed_domains
            .into_iter()
            .map(Into::into)
            .map(|domain| normalize_domain(&domain))
            .collect::<Result<HashSet<_>, _>>()?;
        if allowed_names.is_empty() || allowed_domains.is_empty() {
            return Err(CookiePolicyError::EmptyAllowlist);
        }
        Ok(Self {
            allowed_names,
            allowed_domains,
        })
    }

    pub fn official() -> Result<Self, CookiePolicyError> {
        Self::new(
            [
                "__Secure-next-auth.session-token",
                "__Secure-authjs.session-token",
                "oai-did",
                "__oailb",
                "cf_clearance",
                "__cf_bm",
                "__cflb",
                "_cfuvid",
            ],
            ["chatgpt.com", "openai.com"],
        )
    }

    pub fn validate_capture(
        &self,
        origin: &Url,
        domain_attribute: Option<&str>,
        name: &str,
        path: &str,
    ) -> Result<ValidatedCookieScope, CookiePolicyError> {
        if !self.allowed_names.contains(name) {
            return Err(CookiePolicyError::NameNotAllowed);
        }
        if name.len() > 256 || path.is_empty() || path.len() > 1_024 || !path.starts_with('/') {
            return Err(CookiePolicyError::InvalidScope);
        }
        let origin_host = origin
            .host_str()
            .map(normalize_domain)
            .transpose()?
            .ok_or(CookiePolicyError::InvalidOrigin)?;
        if !matches!(origin.scheme(), "https" | "http") || !self.is_allowed_domain(&origin_host) {
            return Err(CookiePolicyError::InvalidOrigin);
        }

        match domain_attribute {
            Some(domain_attribute) => {
                let domain = normalize_domain(domain_attribute)?;
                if !self.is_allowed_domain(&domain) || !domain_matches(&origin_host, &domain) {
                    return Err(CookiePolicyError::InvalidScope);
                }
                Ok(ValidatedCookieScope {
                    domain,
                    host_only: false,
                })
            }
            None => Ok(ValidatedCookieScope {
                domain: origin_host,
                host_only: true,
            }),
        }
    }

    pub fn may_replay(
        &self,
        target: &Url,
        domain: &str,
        path: &str,
        host_only: bool,
        secure: bool,
    ) -> bool {
        let Some(target_host) = target.host_str() else {
            return false;
        };
        let Ok(target_host) = normalize_domain(target_host) else {
            return false;
        };
        if !self.is_allowed_domain(&target_host)
            || (secure && target.scheme() != "https")
            || !cookie_path_matches(target.path(), path)
        {
            return false;
        }
        if host_only {
            target_host == domain
        } else {
            domain_matches(&target_host, domain)
        }
    }

    fn parse_response_headers(
        &self,
        account_id: &str,
        expected_credential_revision: u64,
        response_origin: &Url,
        headers: &[String],
        observed_at: DateTime<Utc>,
    ) -> ParsedCookieBatch {
        let total_bytes = headers
            .iter()
            .try_fold(0_usize, |total, header| total.checked_add(header.len()));
        if headers.len() > MAX_SET_COOKIE_HEADERS
            || total_bytes.is_none_or(|total| total > MAX_SET_COOKIE_TOTAL_BYTES)
        {
            return ParsedCookieBatch {
                inputs: Vec::new(),
                rejected: headers.len(),
            };
        }

        let mut inputs = Vec::with_capacity(headers.len());
        let mut rejected = 0;
        for header in headers {
            let Some(input) = self.parse_response_header(
                account_id,
                expected_credential_revision,
                response_origin,
                header,
                observed_at,
            ) else {
                rejected += 1;
                continue;
            };
            inputs.push(input);
        }
        ParsedCookieBatch { inputs, rejected }
    }

    fn parse_response_header(
        &self,
        account_id: &str,
        expected_credential_revision: u64,
        response_origin: &Url,
        header: &str,
        observed_at: DateTime<Utc>,
    ) -> Option<(UpsertCodexCookie, ValidatedCookieScope)> {
        if header.is_empty() || header.len() > MAX_SET_COOKIE_HEADER_BYTES {
            return None;
        }
        let cookie = Cookie::parse(header.to_owned()).ok()?;
        if !is_infrastructure_cookie(cookie.name()) {
            return None;
        }
        let path = cookie
            .path()
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| default_cookie_path(response_origin.path()));
        let scope = self
            .validate_capture(response_origin, cookie.domain(), cookie.name(), &path)
            .ok()?;
        let expires_at = cookie_expiry(&cookie, observed_at)?;
        let delete = expires_at.is_some_and(|expires_at| expires_at <= observed_at);
        if cookie.value().is_empty() && !delete {
            return None;
        }
        let input = UpsertCodexCookie {
            account_id: account_id.to_owned(),
            expected_credential_revision,
            response_origin: response_origin.clone(),
            domain_attribute: cookie.domain().map(ToOwned::to_owned),
            name: cookie.name().to_owned(),
            value: SecretString::new(cookie.value().to_owned().into()),
            path,
            secure: cookie.secure().unwrap_or(false),
            expires_at,
            delete,
        };
        Some((input, scope))
    }

    fn is_allowed_domain(&self, domain: &str) -> bool {
        self.allowed_domains
            .iter()
            .any(|allowed| domain_matches(domain, allowed))
    }
}

struct ParsedCookieBatch {
    inputs: Vec<(UpsertCodexCookie, ValidatedCookieScope)>,
    rejected: usize,
}

impl UpsertCodexCookie {
    fn matches_key(&self, scope: &ValidatedCookieScope, cookie: &CodexCookie) -> bool {
        cookie.name == self.name && cookie.domain == scope.domain && cookie.path == self.path
    }
}

impl CodexCredentialRepository {
    // Only a direct write can advance the revision used for facts about this request.
    pub(super) async fn capture_account_response_cookies<'a>(
        &self,
        account: &ProviderAccount,
        responses: impl IntoIterator<Item = (&'a Url, &'a [String])>,
    ) -> Result<(CodexCookieCaptureOutcome, Option<CredentialRevision>), CredentialRepositoryError> {
        let mut outcome = CodexCookieCaptureOutcome {
            credential_revision: None,
            rejected: 0,
        };
        let observed_at = Utc::now();
        let mut updates = Vec::new();
        for (origin, headers) in responses {
            if account.authentication_kind() != CODEX_AUTHENTICATION_KIND_OAUTH {
                outcome.rejected += headers.len();
                continue;
            }
            let parsed = self.cookie_policy.parse_response_headers(
                account.id().as_str(),
                account.revision().get(),
                origin,
                headers,
                observed_at,
            );
            outcome.rejected += parsed.rejected;
            updates.extend(parsed.inputs);
        }
        if updates.is_empty() {
            return Ok((outcome, None));
        }

        // If the first load itself conflicts, conservatively preserve all existing keys.
        let mut original = Vec::new();
        let mut persist = async |current: &ProviderAccount, retry: bool| {
            let mut data = self.load_complete_data(current).await?;
            let cookies = data
                .cookies_mut()
                .ok_or(CredentialRepositoryError::InvalidCredentialData(None))?;
            if retry {
                updates.retain(|(input, scope)| {
                    let matches = |cookie: &&CodexCookie| input.matches_key(scope, cookie);
                    original.iter().find(matches) == cookies.iter().find(matches)
                });
                if updates.is_empty() {
                    return Ok(None);
                }
            } else {
                original.clone_from(cookies);
            }
            for (input, scope) in &updates {
                cookies.retain(|cookie| !input.matches_key(scope, cookie));
                if !input.delete {
                    cookies.push(CodexCookie {
                        name: input.name.clone(),
                        value: input.value.expose_secret().to_owned(),
                        domain: scope.domain.clone(),
                        path: input.path.clone(),
                        host_only: scope.host_only,
                        secure: input.secure,
                        expires_at: input.expires_at,
                    });
                }
            }
            self.compare_and_swap_data(current, data).await.map(Some)
        };
        let (revision, retried) = match persist(account, false).await {
            Err(conflict @ CredentialRepositoryError::RevisionConflict(_)) => {
                let latest = self
                    .store()
                    .get_account(account.id())
                    .await?
                    .filter(|latest| {
                        latest.authentication_kind() == CODEX_AUTHENTICATION_KIND_OAUTH
                            && latest.upstream_account_id() == account.upstream_account_id()
                            && latest.upstream_user_id() == account.upstream_user_id()
                    })
                    .ok_or(conflict)?;
                (persist(&latest, true).await?, true)
            }
            result => (result?, false),
        };
        outcome.credential_revision = revision.map(CredentialRevision::get);
        let direct_revision = if retried { None } else { revision };
        Ok((outcome, direct_revision))
    }

    pub(crate) async fn capture_auxiliary_cookies(
        &self,
        account: &ProviderAccount,
        responses: &[(Url, Vec<String>)],
    ) -> Option<CredentialRevision> {
        let batches = responses
            .iter()
            .map(|(url, headers)| (url, headers.as_slice()));
        match self.capture_account_response_cookies(account, batches).await {
            Ok((_, direct_revision)) => direct_revision,
            Err(error) => {
                tracing::debug!(%error, "Could not persist Codex auxiliary cookies");
                None
            }
        }
    }
}

fn is_infrastructure_cookie(name: &str) -> bool {
    matches!(
        name,
        "__cf_bm"
            | "__cflb"
            | "__cfruid"
            | "__cfseq"
            | "__cfwaitingroom"
            | "__oailb"
            | "_cfuvid"
            | "cf_clearance"
            | "cf_ob_info"
            | "cf_use_ob"
    ) || name.starts_with("cf_chl_")
}

fn cookie_expiry(cookie: &Cookie<'_>, observed_at: DateTime<Utc>) -> Option<Option<DateTime<Utc>>> {
    if let Some(max_age) = cookie.max_age() {
        let seconds = max_age.whole_seconds();
        return observed_at
            .checked_add_signed(TimeDelta::try_seconds(seconds)?)
            .map(Some);
    }
    let Some(expires) = cookie.expires_datetime() else {
        return Some(None);
    };
    DateTime::from_timestamp(expires.unix_timestamp(), expires.nanosecond()).map(Some)
}

fn default_cookie_path(request_path: &str) -> String {
    if !request_path.starts_with('/') || request_path == "/" {
        return "/".to_owned();
    }
    let Some(last_slash) = request_path.rfind('/') else {
        return "/".to_owned();
    };
    if last_slash == 0 {
        "/".to_owned()
    } else {
        request_path[..last_slash].to_owned()
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum CookiePolicyError {
    #[error("cookie allowlist must contain at least one name and domain")]
    EmptyAllowlist,
    #[error("cookie name is not allowed by the Codex provider")]
    NameNotAllowed,
    #[error("cookie response origin is not allowed by the Codex provider")]
    InvalidOrigin,
    #[error("cookie scope is invalid for its response origin")]
    InvalidScope,
}

pub struct ValidatedCookieScope {
    pub(crate) domain: String,
    pub(crate) host_only: bool,
}

fn normalize_domain(domain: &str) -> Result<String, CookiePolicyError> {
    let domain = domain
        .trim()
        .trim_start_matches('.')
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if domain.is_empty()
        || domain.len() > 253
        || domain.contains('/')
        || domain.contains(':')
        || domain.split('.').any(|label| {
            label.is_empty()
                || label.len() > 63
                || label.starts_with('-')
                || label.ends_with('-')
                || !label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
    {
        return Err(CookiePolicyError::InvalidScope);
    }
    Ok(domain)
}

fn domain_matches(host: &str, cookie_domain: &str) -> bool {
    host == cookie_domain
        || host
            .strip_suffix(cookie_domain)
            .is_some_and(|prefix| prefix.ends_with('.'))
}

fn cookie_path_matches(request_path: &str, cookie_path: &str) -> bool {
    request_path == cookie_path
        || request_path
            .strip_prefix(cookie_path)
            .is_some_and(|suffix| cookie_path.ends_with('/') || suffix.starts_with('/'))
}
