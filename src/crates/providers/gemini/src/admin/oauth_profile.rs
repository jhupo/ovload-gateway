use std::time::Duration;

use bytes::Bytes;
use ovload_admin::model::provider_credentials::{ProviderProfileAvatar, ProviderProfileStatistics};
use ovload_core::{
    account::{CredentialRevision, ProviderAccount, ProviderAccountId},
    error::ProviderErrorKind,
};
use reqwest::{Client, header::CONTENT_TYPE};
use url::Url;

use super::{
    GeminiAdminProvider, GoogleUserInfo, ProfileCredentialRevisions, ProviderAdminError,
    ProviderAdminErrorKind, RpcFailure, admin_err, bad_gateway, fetch_google_userinfo, unavailable,
};

const PROFILE_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_AVATAR_BYTES: usize = 2 * 1024 * 1024;

impl GeminiAdminProvider {
    pub(super) async fn oauth_profile_statistics(
        &self,
        account_id: &ProviderAccountId,
    ) -> Result<
        (
            ProviderProfileStatistics,
            Option<ProfileCredentialRevisions>,
        ),
        ProviderAdminError,
    > {
        let (selected, account, _, info) = self.oauth_profile(account_id).await?;
        Ok((
            ProviderProfileStatistics {
                display_name: info.name.filter(|name| !name.trim().is_empty()),
                username: info
                    .email
                    .filter(|email| info.verified_email && !email.trim().is_empty()),
                image_url: info
                    .picture
                    .as_deref()
                    .and_then(avatar_url)
                    .map(|url| url.to_string()),
                plan_type: account.plan_type().map(str::to_owned),
                ..Default::default()
            },
            Some(ProfileCredentialRevisions {
                selected,
                verified: account.revision(),
            }),
        ))
    }

    pub(super) async fn oauth_profile_avatar(
        &self,
        account_id: &ProviderAccountId,
    ) -> Result<ProviderProfileAvatar, ProviderAdminError> {
        let (_, account, client, info) = self.oauth_profile(account_id).await?;
        let url = info
            .picture
            .as_deref()
            .and_then(avatar_url)
            .ok_or_else(|| admin_err(ProviderAdminErrorKind::NotFound))?;
        let avatar = tokio::time::timeout(PROFILE_TIMEOUT, fetch_avatar(&client, url))
            .await
            .unwrap_or_else(|_| Err(RpcFailure::new("profile_avatar", None, "timeout")))
            .map_err(|failure| {
                failure.warn(Some(account_id.as_str()));
                match failure.decision_status() {
                    Some(404) => admin_err(ProviderAdminErrorKind::NotFound),
                    _ => bad_gateway(),
                }
            })?;
        let current = self.load_profile_account(account_id).await?;
        if current.revision() != account.revision() || !same_identity(&current, &account) {
            return Err(admin_err(ProviderAdminErrorKind::Conflict));
        }
        Ok(avatar)
    }

    async fn load_profile_account(
        &self,
        account_id: &ProviderAccountId,
    ) -> Result<ProviderAccount, ProviderAdminError> {
        self.provider
            .repository()
            .get_account(account_id)
            .await
            .map_err(|error| match error.kind() {
                ProviderErrorKind::NoEligibleAccount => admin_err(ProviderAdminErrorKind::NotFound),
                _ => unavailable(),
            })
    }

    async fn oauth_profile(
        &self,
        account_id: &ProviderAccountId,
    ) -> Result<(CredentialRevision, ProviderAccount, Client, GoogleUserInfo), ProviderAdminError>
    {
        let initial = self.load_profile_account(account_id).await?;
        if initial.authentication_kind() != "oauth" {
            return Err(admin_err(ProviderAdminErrorKind::Unsupported));
        }
        let mut account = initial.clone();
        tokio::time::timeout(PROFILE_TIMEOUT, async {
            let result = match self
                .oauth_profile_attempt(account_id, &initial, &mut account, false)
                .await
            {
                Err(ProfileReadError::Upstream(error)) if error.decision_status() == Some(401) => {
                    self.oauth_profile_attempt(account_id, &initial, &mut account, true)
                        .await
                }
                result => result,
            };
            map_profile_read_error(result)
        })
        .await
        .map_err(|_| {
            RpcFailure::new("userinfo", None, "timeout").warn(Some(account_id.as_str()));
            unavailable()
        })?
    }

    async fn oauth_profile_attempt(
        &self,
        account_id: &ProviderAccountId,
        initial: &ProviderAccount,
        account: &mut ProviderAccount,
        force: bool,
    ) -> Result<(CredentialRevision, ProviderAccount, Client, GoogleUserInfo), ProfileReadError> {
        let (latest, envelope) = self
            .provider
            .refresh_profile_credential(account.clone(), force)
            .await
            .map_err(|error| {
                tracing::warn!(provider = "gemini", account_id = %account_id,
                    rpc = "userinfo", diagnostic_stage = "refresh_credential",
                    error_kind = ?error.kind(), "Gemini profile credential refresh failed");
                if error.kind() == ProviderErrorKind::Unauthorized {
                    admin_err(ProviderAdminErrorKind::CredentialRefreshRequired)
                } else {
                    unavailable()
                }
            })?;
        if !same_identity(&latest, initial) {
            return Err(admin_err(ProviderAdminErrorKind::Conflict).into());
        }
        *account = latest;
        let client = self
            .provider
            .transport()
            .build_account_reqwest_client(
                account.outbound_proxy().map(|proxy| proxy.expose_url()),
            )
            .map_err(|error| {
                let failure = RpcFailure::transport("userinfo", error);
                failure.warn(Some(account_id.as_str()));
                failure
            })?;
        let info = fetch_google_userinfo(&client, &envelope.access_token)
            .await
            .inspect_err(|failure| failure.warn(Some(account_id.as_str())))?;
        if account
            .upstream_user_id()
            .is_some_and(|subject| subject != info.id.as_str())
        {
            RpcFailure::new("userinfo", None, "subject_mismatch")
                .warn(Some(account_id.as_str()));
            return Err(admin_err(ProviderAdminErrorKind::Conflict).into());
        }
        Ok((initial.revision(), account.clone(), client, info))
    }
}

fn same_identity(left: &ProviderAccount, right: &ProviderAccount) -> bool {
    left.authentication_kind() == right.authentication_kind()
        && left.upstream_user_id() == right.upstream_user_id()
        && left.upstream_account_id() == right.upstream_account_id()
}

enum ProfileReadError {
    Admin(ProviderAdminError),
    Upstream(RpcFailure),
}

impl From<ProviderAdminError> for ProfileReadError {
    fn from(error: ProviderAdminError) -> Self {
        Self::Admin(error)
    }
}

impl From<RpcFailure> for ProfileReadError {
    fn from(error: RpcFailure) -> Self {
        Self::Upstream(error)
    }
}

fn map_profile_read_error<T>(result: Result<T, ProfileReadError>) -> Result<T, ProviderAdminError> {
    result.map_err(|error| match error {
        ProfileReadError::Admin(error) => error,
        ProfileReadError::Upstream(error) => match error.decision_status() {
            Some(401) => admin_err(ProviderAdminErrorKind::CredentialRefreshRequired),
            Some(403) => admin_err(ProviderAdminErrorKind::UpstreamPermissionDenied),
            _ => bad_gateway(),
        },
    })
}

#[cfg(test)]
async fn retry_userinfo<T>(
    mut attempt: impl AsyncFnMut(bool) -> Result<T, ProfileReadError>,
) -> Result<T, ProviderAdminError> {
    let result = match attempt(false).await {
        Err(ProfileReadError::Upstream(error)) if error.decision_status() == Some(401) => {
            attempt(true).await
        }
        result => result,
    };
    map_profile_read_error(result)
}

fn avatar_url(value: &str) -> Option<Url> {
    if value.len() > 2048
        || value
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace())
    {
        return None;
    }
    let authority = value.strip_prefix("https://")?.split('/').next()?;
    if authority.is_empty() || authority.contains(['@', ':', '\\']) {
        return None;
    }
    let url = Url::parse(value).ok()?;
    (url.query().is_none()
        && url.fragment().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url
            .host_str()?
            .strip_suffix(".googleusercontent.com")
            .is_some_and(|prefix| !prefix.is_empty()))
    .then_some(url)
}

async fn fetch_avatar(client: &Client, url: Url) -> Result<ProviderProfileAvatar, RpcFailure> {
    let rpc = "profile_avatar";
    let mut response = client
        .get(url)
        .send()
        .await
        .map_err(|err| RpcFailure::transport(rpc, err))?;
    let status = response.status();
    let failed = |kind| RpcFailure::new(rpc, Some(status.as_u16()), kind);
    if status != reqwest::StatusCode::OK {
        return Err(failed("http_error"));
    }
    let content_type = response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(avatar_mime)
        .ok_or_else(|| failed("invalid_content_type"))?;
    if response
        .content_length()
        .is_some_and(|length| length > MAX_AVATAR_BYTES as u64)
    {
        return Err(failed("body_too_large"));
    }
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| failed("body_read_failed"))?
    {
        if chunk.len() > MAX_AVATAR_BYTES - body.len() {
            return Err(failed("body_too_large"));
        }
        body.extend_from_slice(&chunk);
    }
    if !matches_avatar_mime(content_type, &body) {
        return Err(failed("invalid_image"));
    }
    let body = Bytes::from(body);
    Ok(ProviderProfileAvatar {
        content_type: Some(content_type.to_owned()),
        content_length: Some(body.len() as u64),
        etag: None,
        body: Box::pin(futures::stream::once(async { Ok(body) })),
    })
}

fn avatar_mime(header: &str) -> Option<&'static str> {
    const ALLOWED: [&str; 4] = ["image/png", "image/jpeg", "image/webp", "image/gif"];
    let mime = header.split(';').next()?.trim();
    ALLOWED
        .into_iter()
        .find(|allowed| allowed.eq_ignore_ascii_case(mime))
}

fn matches_avatar_mime(mime: &str, body: &[u8]) -> bool {
    match mime {
        "image/png" => body.starts_with(b"\x89PNG\r\n\x1a\n"),
        "image/jpeg" => body.starts_with(b"\xff\xd8\xff"),
        "image/webp" => body.starts_with(b"RIFF") && body.get(8..12) == Some(b"WEBP"),
        "image/gif" => body.starts_with(b"GIF87a") || body.starts_with(b"GIF89a"),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn userinfo_refreshes_once_on_unauthorized_and_never_on_forbidden() {
        for (status, refreshed, expected, calls) in [
            (401, true, Ok("fresh profile"), vec![false, true]),
            (
                401,
                false,
                Err(ProviderAdminErrorKind::CredentialRefreshRequired),
                vec![false, true],
            ),
            (
                403,
                false,
                Err(ProviderAdminErrorKind::UpstreamPermissionDenied),
                vec![false],
            ),
        ] {
            let mut attempts = Vec::new();
            let result = retry_userinfo(async |force| {
                attempts.push(force);
                if force && refreshed {
                    Ok("fresh profile")
                } else {
                    Err(RpcFailure::new("userinfo", Some(status), "http_error").into())
                }
            })
            .await;
            assert_eq!(result.map_err(|error| error.kind()), expected);
            assert_eq!(attempts, calls);
        }
    }

    #[test]
    fn avatar_requires_google_cdn_and_supported_image_bytes() {
        assert!(avatar_url("https://lh3.googleusercontent.com/a/example=s96-c").is_some());
        for url in [
            "http://lh3.googleusercontent.com/avatar",
            "https://googleusercontent.com/avatar",
            "https://lh3.googleusercontent.com.example.org/avatar",
            "https://lh3.googleusercontent.com:443/avatar",
            "https://user@lh3.googleusercontent.com/avatar",
            "https://@lh3.googleusercontent.com/avatar",
            "https://lh3.googleusercontent.com/avatar?key=value",
            "https://lh3.googleusercontent.com/avatar#fragment",
        ] {
            assert!(avatar_url(url).is_none(), "{url}");
        }
        assert_eq!(avatar_mime("IMAGE/WebP"), Some("image/webp"));
        assert_eq!(avatar_mime("image/svg+xml"), None);
        assert!(matches_avatar_mime("image/gif", b"GIF89a..."));
        assert!(!matches_avatar_mime("image/png", b"<html>"));
    }
}
