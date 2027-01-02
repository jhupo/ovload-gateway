//! Isolated Rustls HTTP client pooling, SSRF IP filtering, and `socks5h://` proxy normalization.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use futures::StreamExt;
use ovload_core::account::{ProviderAccount, ProviderAccountId};
use ovload_core::engine::middleware::MiddlewareHeader;
use ovload_core::error::{ProviderError, ProviderErrorKind};
use ovload_core::routing::UpstreamModelId;
use ovload_core::upstream::UpstreamSendState;
use ovload_protocol::claude::ANTHROPIC_BETA_HEADER;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use reqwest::{Client, Url};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::profile;
use super::{ClaudeCredential, MAX_MODELS, err, invalid, protocol_sent};

const MAX_CACHED_CLIENTS: usize = 1_024;
const CLIENT_CACHE_TTL: Duration = Duration::from_secs(300);
type ClientKey = (ProviderAccountId, String, u16, String);
type ClientPool = Mutex<HashMap<ClientKey, (Instant, Instant, Client)>>;
static CLIENTS: OnceLock<ClientPool> = OnceLock::new();

pub(crate) fn evict_account_clients(account_id: &ProviderAccountId) {
    if let Some(pool) = CLIENTS.get() {
        pool.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
            .retain(|(id, ..), _| id != account_id);
    }
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

pub(crate) fn normalize_remote_dns_proxy(raw: &str) -> Cow<'_, str> {
    if raw.get(..9).is_some_and(|prefix| prefix.eq_ignore_ascii_case("socks5://")) {
        Cow::Owned(format!("socks5h://{}", &raw[9..]))
    } else {
        Cow::Borrowed(raw)
    }
}

pub(crate) fn egress_fingerprint(account: &ProviderAccount) -> String {
    account.outbound_proxy().map_or_else(
        || sha256_hex(b""),
        |proxy| {
            sha256_hex(format!("{}\0{}", proxy.expose_url(), proxy.ip_family().as_str()).as_bytes())
        },
    )
}

pub(crate) fn base_url(raw: &str) -> Result<Url, ()> {
    if raw.len() > 2_048 || raw.trim() != raw || raw.chars().any(char::is_control) {
        return Err(());
    }
    let mut url = Url::parse(raw).map_err(|_| ())?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(());
    }
    let host = url.host_str().ok_or(())?;
    if host.is_empty() || host.eq_ignore_ascii_case("localhost") || host.ends_with(".localhost") {
        return Err(());
    }
    if let Ok(ip) = host.trim_matches(['[', ']']).parse::<IpAddr>()
        && !is_public_ip(ip)
    {
        return Err(());
    }
    ovload_core::upstream::normalize_api_base_path(
        &mut url,
        "/v1",
        &["/messages/count_tokens", "/messages", "/models"],
    );
    Ok(url)
}

pub(crate) fn endpoint(credential: &ClaudeCredential, suffix: &str) -> Result<Url, ProviderError> {
    let base = base_url(&credential.base_url).map_err(|_| invalid())?;
    let trimmed = base.as_str().trim_end_matches('/');
    Url::parse(&format!("{trimmed}/{suffix}")).map_err(|_| invalid())
}

fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_v4(v4),
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_public_v4(mapped);
            }
            !v6.is_loopback()
                && !v6.is_unspecified()
                && !v6.is_multicast()
                && !v6.is_unique_local()
                && !v6.is_unicast_link_local()
                && (v6.segments()[0] & 0xffc0) != 0xfe80
                && !matches!(v6.segments(), [0x2001, 0x0db8, ..])
        }
    }
}

const fn is_public_v4(v4: Ipv4Addr) -> bool {
    let o = v4.octets();
    !v4.is_private()
        && !v4.is_loopback()
        && !v4.is_link_local()
        && !v4.is_broadcast()
        && !v4.is_documentation()
        && !v4.is_unspecified()
        && !v4.is_multicast()
        && !(o[0] == 100 && (o[1] & 0xc0) == 64)
        && !(o[0] == 198 && (o[1] == 18 || o[1] == 19))
        && o[0] < 224
}

pub(crate) fn build_custom_ca_client(
    mut builder: reqwest::ClientBuilder,
) -> Result<Client, ProviderError> {
    if let Ok(path) = std::env::var("OVLOAD_SSL_CERT_FILE")
        && !path.trim().is_empty()
    {
        let pem = std::fs::read(&path).map_err(|_| {
            err(
                ProviderErrorKind::ProviderInfrastructureUnavailable,
                UpstreamSendState::NotSent,
            )
        })?;
        let certs = reqwest::Certificate::from_pem_bundle(&pem).map_err(|_| {
            err(
                ProviderErrorKind::ProviderInfrastructureUnavailable,
                UpstreamSendState::NotSent,
            )
        })?;
        for cert in certs {
            builder = builder.add_root_certificate(cert);
        }
    }
    builder.build().map_err(|_| {
        err(
            ProviderErrorKind::ProviderInfrastructureUnavailable,
            UpstreamSendState::NotSent,
        )
    })
}

pub(crate) async fn account_client(
    account: &ProviderAccount,
    url: &Url,
) -> Result<Client, ProviderError> {
    let host = url.host_str().ok_or_else(invalid)?;
    let port = url.port_or_known_default().ok_or_else(invalid)?;
    let pool = CLIENTS.get_or_init(|| Mutex::new(HashMap::new()));
    let key = (account.id().clone(), host.to_owned(), port, egress_fingerprint(account));
    let now = Instant::now();
    {
        let mut guard = pool.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((expires_at, last_used, client)) = guard.get_mut(&key)
            && *expires_at > now
        {
            *last_used = now;
            return Ok(client.clone());
        }
    }

    let mut builder = Client::builder()
        .use_rustls_tls()
        .no_proxy()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .connect_timeout(Duration::from_secs(10))
        .pool_max_idle_per_host(4)
        .pool_idle_timeout(Duration::from_secs(90))
        .http2_adaptive_window(true)
        .http2_keep_alive_interval(Duration::from_secs(15))
        .http2_keep_alive_timeout(Duration::from_secs(5))
        .http2_keep_alive_while_idle(true)
        .tcp_nodelay(true);

    if account.outbound_proxy().is_none() {
        let mut addresses: Vec<SocketAddr> =
            if let Ok(ip) = host.trim_matches(['[', ']']).parse::<IpAddr>() {
                vec![SocketAddr::new(ip, port)]
            } else {
                tokio::time::timeout(
                    Duration::from_secs(10),
                    tokio::net::lookup_host((host, port)),
                )
                .await
                .map_err(|_| err(ProviderErrorKind::Timeout, UpstreamSendState::NotSent))?
                .map_err(|_| err(ProviderErrorKind::Transport, UpstreamSendState::NotSent))?
                .take(65)
                .collect()
            };
        if addresses.is_empty()
            || addresses.len() > 64
            || addresses.iter().any(|addr| !is_public_ip(addr.ip()))
        {
            return Err(err(
                ProviderErrorKind::RequestPolicyDenied,
                UpstreamSendState::NotSent,
            )
            .with_retry_prohibited());
        }
        addresses.sort_unstable();
        addresses.dedup();
        builder = builder.resolve_to_addrs(host, &addresses);
    }

    if let Some(proxy) = account.outbound_proxy() {
        let normalized = normalize_remote_dns_proxy(proxy.expose_url());
        builder = builder.local_address(proxy.ip_family().local_address());
        builder = builder.proxy(reqwest::Proxy::all(normalized.as_ref()).map_err(|_| {
            err(
                ProviderErrorKind::ProviderInfrastructureUnavailable,
                UpstreamSendState::NotSent,
            )
        })?);
    }

    let client = build_custom_ca_client(builder)?;
    let mut guard = pool
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((expires_at, last_used, cached)) = guard.get_mut(&key)
        && *expires_at > Instant::now()
    {
        *last_used = Instant::now();
        return Ok(cached.clone());
    }
    guard.retain(|_, (expires_at, _, _)| *expires_at > now);
    if guard.len() >= MAX_CACHED_CLIENTS
        && let Some(oldest) = guard
            .iter()
            .min_by_key(|(_, (_, last_used, _))| *last_used)
            .map(|(k, _)| k.clone())
    {
        guard.remove(&oldest);
    }
    guard.insert(key, (now + CLIENT_CACHE_TTL, now, client.clone()));
    Ok(client)
}

pub(crate) async fn status_error(response: reqwest::Response) -> ProviderError {
    let status = response.status();
    let headers = response.headers().clone();
    let body = tokio::time::timeout(
        Duration::from_secs(2),
        bounded_body(response, ovload_protocol::http::MAX_RELAY_ERROR_BODY_BYTES),
    ).await.ok().and_then(Result::ok).unwrap_or_default();
    classify_error(status, &headers, body, true)
}

pub(crate) fn stream_error(value: &Value, headers: &HeaderMap) -> ProviderError {
    let status = match value.pointer("/error/type").and_then(Value::as_str) {
        Some("overloaded_error") => 529,
        Some("rate_limit_error") => 429,
        Some("authentication_error") => 401,
        Some("permission_error") => 403,
        Some("invalid_request_error" | "credit_balance_too_low") => 400,
        _ => 502,
    };
    let body = serde_json::to_vec(value).unwrap_or_default();
    let body = if body.len() <= ovload_protocol::http::MAX_RELAY_ERROR_BODY_BYTES { body } else { Vec::new() };
    classify_error(reqwest::StatusCode::from_u16(status).expect("valid HTTP status"), headers, body, false)
}

fn classify_error(
    status: reqwest::StatusCode,
    headers: &HeaderMap,
    body: Vec<u8>,
    http_rejection: bool,
) -> ProviderError {
    use ovload_core::error::{ClientVisibleUpstreamError, ClientVisibleUpstreamResponse, RawUpstreamError};
    use ovload_core::upstream::OpaqueUpstreamValue;

    let parsed: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let code = parsed.pointer("/error/type").and_then(Value::as_str);
    let message = parsed.pointer("/error/message").and_then(Value::as_str);
    let hard_quota = matches!(status.as_u16(), 400 | 402 | 403 | 429)
        && (ovload_protocol::http::relay_has_hard_quota(&body)
            || (status.as_u16() == 400 && message.is_some_and(|text| text.contains("Your credit balance is too low"))));
    let retry_after = ovload_protocol::http::relay_retry_after(headers);
    let reset_delay = headers.get("anthropic-ratelimit-unified-reset")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok())
        .and_then(|timestamp| std::time::UNIX_EPOCH.checked_add(Duration::from_secs(timestamp)))
        .and_then(|reset| reset.duration_since(std::time::SystemTime::now()).ok());
    let mut failure = if status.as_u16() == 529 || code == Some("overloaded_error") {
        let failure = err(ProviderErrorKind::UpstreamCapacityUnavailable, UpstreamSendState::Sent)
            .with_status(529)
            .with_retry_after(Duration::from_secs(10));
        if http_rejection && matches!(status.as_u16(), 401 | 403 | 429 | 529) {
            failure.with_replay_safe()
        } else {
            failure
        }
    } else {
        let delay = if status.as_u16() == 429 {
            Some(reset_delay.max(retry_after).filter(|delay| !delay.is_zero())
                .unwrap_or(Duration::from_secs(60)))
        } else {
            retry_after
        };
        if http_rejection {
            ProviderError::from_relay_http_status(status, hard_quota, delay)
        } else {
            let mut failure = if hard_quota {
                err(ProviderErrorKind::QuotaExhausted, UpstreamSendState::Sent).with_status(status.as_u16())
            } else {
                ProviderError::from_relay_status(status.as_u16())
            };
            if let Some(delay) = delay {
                failure = failure.with_retry_after(delay);
            }
            failure
        }
    };
    if http_rejection && matches!(failure.kind(), ProviderErrorKind::RateLimited
        | ProviderErrorKind::QuotaExhausted | ProviderErrorKind::UpstreamCapacityUnavailable)
    {
        failure = failure.with_pre_delivery_retry();
    }
    if let Some(code) = code {
        failure = failure.with_upstream_code(OpaqueUpstreamValue::new(code));
    }
    if let Some(id) = headers.get("request-id").and_then(|value| value.to_str().ok()) {
        failure = failure.with_upstream_request_id(OpaqueUpstreamValue::new(id));
    }
    if !body.is_empty() {
        failure = failure.with_raw_upstream_error(RawUpstreamError::new(String::from_utf8_lossy(&body).into_owned()));
    }
    if let (Some(code), Some(message)) = (code, message) {
        failure = failure.with_client_visible_upstream_error(ClientVisibleUpstreamError::new(
            message, None, Some(code.to_owned()),
        )).with_client_visible_upstream_response(ClientVisibleUpstreamResponse::new(
            if code == "overloaded_error" { 529 } else { status.as_u16() },
            Some(b"application/json".to_vec()), bytes::Bytes::from(body),
        ));
    }
    failure
}

pub(crate) async fn bounded_body(
    response: reqwest::Response,
    limit: usize,
) -> Result<Vec<u8>, ProviderError> {
    if response
        .content_length()
        .is_some_and(|len| len > limit as u64)
    {
        return Err(protocol_sent());
    }
    let mut stream = response.bytes_stream();
    let mut out = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|failure| err(
            if failure.is_timeout() { ProviderErrorKind::Timeout } else { ProviderErrorKind::Transport },
            UpstreamSendState::Sent,
        ))?;
        if chunk.len() > limit.saturating_sub(out.len()) {
            return Err(protocol_sent());
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

/// Builds isolated outbound headers (`OAuth Bearer + CLI fingerprint` vs pure `x-api-key`).
pub(crate) fn build_claude_headers(
    os: Option<ovload_core::account::ClientOsFamily>,
    request_profile: Option<&ovload_core::account::OpaqueProviderData>,
    credential: &ClaudeCredential,
    messages: bool,
) -> Result<HeaderMap, ProviderError> {
    let mut headers = HeaderMap::new();
    if messages {
        headers.insert("content-type", HeaderValue::from_static("application/json"));
    }
    headers.insert("accept", HeaderValue::from_static(if messages { "text/event-stream" } else { "application/json" }));
    headers.insert(
        "anthropic-version",
        HeaderValue::from_static(ovload_protocol::claude::ANTHROPIC_VERSION),
    );
    if credential.oauth.is_some() {
        let mut auth = HeaderValue::from_str(&format!("Bearer {}", credential.api_key))
            .map_err(|_| invalid())?;
        auth.set_sensitive(true);
        headers.insert("authorization", auth);
        let effective = os.map(|os| {
            profile::apply_account_os(request_profile.unwrap_or(&profile::defaults()), os)
        });
        profile::apply_cli_headers(effective.as_ref().or(request_profile), &mut headers, messages)?;
    } else {
        let mut key = HeaderValue::from_str(&credential.api_key).map_err(|_| invalid())?;
        key.set_sensitive(true);
        headers.insert("x-api-key", key);
    }
    Ok(headers)
}

pub(crate) fn apply_claude_request_headers(
    headers: &mut HeaderMap,
    requested_betas: Option<&str>,
    middleware_headers: &[MiddlewareHeader],
) -> Result<(), ProviderError> {
    if let Some(betas) = requested_betas {
        headers.append(
            ANTHROPIC_BETA_HEADER,
            HeaderValue::from_str(betas).map_err(|_| invalid())?,
        );
    }
    for header in middleware_headers {
        let name = HeaderName::from_bytes(header.name().as_bytes()).map_err(|_| invalid())?;
        let value = HeaderValue::from_bytes(header.value()).map_err(|_| invalid())?;
        if name == ANTHROPIC_BETA_HEADER {
            headers.append(name, value);
        } else {
            headers.insert(name, value);
        }
    }
    let mut betas = Vec::new();
    let beta_headers = headers.get_all(ANTHROPIC_BETA_HEADER);
    for value in beta_headers.iter() {
        let value = value.to_str().map_err(|_| invalid())?;
        for beta in value
            .split(',')
            .map(str::trim)
            .filter(|beta| !beta.is_empty())
        {
            if !betas.contains(&beta) {
                betas.push(beta);
            }
        }
    }
    let merged = betas.join(",");
    headers.remove(ANTHROPIC_BETA_HEADER);
    if !merged.is_empty() {
        headers.insert(
            ANTHROPIC_BETA_HEADER,
            HeaderValue::from_str(&merged).map_err(|_| invalid())?,
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn relay_http_errors_classify_replay_quota_and_retry_after() {
        use wiremock::{Mock, MockServer, ResponseTemplate, matchers::path};

        let server = MockServer::start().await;
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        for (index, (status, body, retry_after, kind, delay, cooldown)) in [
            (401, "", "", ProviderErrorKind::Unauthorized, None, None),
            (403, "", "", ProviderErrorKind::PermissionDenied, None, None),
            (
                429,
                r#"{"error":{"code":"insufficient_quota"}}"#,
                "7",
                ProviderErrorKind::QuotaExhausted,
                Some(7),
                Some(3_600),
            ),
            (
                429,
                r#"{"error":{"type":"rate_limit_exceeded"}}"#,
                "Sun, 06 Nov 1994 08:49:37 GMT",
                ProviderErrorKind::RateLimited,
                Some(60),
                Some(60),
            ),
            (500, "", "", ProviderErrorKind::Unavailable, None, None),
            (502, "", "", ProviderErrorKind::Unavailable, None, None),
            (503, "", "", ProviderErrorKind::Unavailable, None, None),
            (504, "", "", ProviderErrorKind::Unavailable, None, None),
            (
                529,
                r#"{"error":{"type":"overloaded_error","message":"Overloaded"}}"#,
                "",
                ProviderErrorKind::UpstreamCapacityUnavailable,
                Some(10),
                None,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let route = format!("/{index}");
            let mut template = ResponseTemplate::new(status).set_body_string(body);
            if !retry_after.is_empty() {
                template = template.insert_header("retry-after", retry_after);
            }
            Mock::given(path(route.as_str()))
                .respond_with(template)
                .mount(&server)
                .await;
            let response = client
                .get(format!("{}{route}", server.uri()))
                .send()
                .await
                .unwrap();
            assert_eq!(response.status().as_u16(), status);
            let error = status_error(response).await;
            assert_eq!(error.send_state(), UpstreamSendState::Sent);
            assert_eq!(error.replay_is_safe(), matches!(status, 401 | 403 | 429 | 529));
            assert_eq!(error.kind(), kind);
            assert_eq!(error.retry_after(), delay.map(Duration::from_secs));
            assert_eq!(error.relay_cooldown(), cooldown.map(Duration::from_secs));
        }
    }

    #[test]
    fn in_band_stream_rejections_are_not_replay_safe() {
        for code in [
            "authentication_error",
            "permission_error",
            "rate_limit_error",
            "overloaded_error",
        ] {
            let event = serde_json::json!({"type":"error","error":{"type":code}});
            assert!(!stream_error(&event, &HeaderMap::new()).replay_is_safe());
        }
    }

    #[test]
    fn messages_endpoints_preserve_the_normalized_base_path() {
        for (path, expected) in [
            ("", "/v1"),
            ("/", "/v1"),
            ("/v1", "/v1"),
            ("/v1beta/", "/v1beta"),
            ("/custom/proxy///", "/custom/proxy"),
            ("/messages/", "/v1"),
            ("/v1/messages/", "/v1"),
            ("/custom/proxy/messages/count_tokens/", "/custom/proxy"),
        ] {
            let credential = ClaudeCredential {
                schema_version: 1,
                api_key: "test-key".into(),
                base_url: format!("https://relay.example{path}"),
                oauth: None,
            };
            for suffix in ["messages", "messages/count_tokens"] {
                assert_eq!(
                    endpoint(&credential, suffix).unwrap().path(),
                    format!("{expected}/{suffix}"),
                );
            }
        }
    }

    #[test]
    fn combines_client_and_middleware_betas_with_provider_defaults() {
        for default in [None, Some("oauth,common")] {
            let mut headers = HeaderMap::new();
            if let Some(default) = default {
                headers.insert(ANTHROPIC_BETA_HEADER, HeaderValue::from_static(default));
            }
            apply_claude_request_headers(
                &mut headers,
                Some("common, client"),
                &[MiddlewareHeader::new(
                    ANTHROPIC_BETA_HEADER,
                    bytes::Bytes::from_static(b"client,middleware"),
                )],
            )
            .unwrap();
            let expected = if default.is_some() {
                "oauth,common,client,middleware"
            } else {
                "common,client,middleware"
            };
            assert_eq!(headers[ANTHROPIC_BETA_HEADER], expected);
        }
    }
}

pub(crate) async fn fetch_models(
    request_profile: Option<&ovload_core::account::OpaqueProviderData>,
    account: &ProviderAccount,
    credential: &ClaudeCredential,
) -> Result<Vec<UpstreamModelId>, ProviderError> {
    let mut result = BTreeSet::new();
    let mut page: Option<String> = None;
    for _ in 0..32 {
        let mut url = endpoint(credential, "models")?;
        if let Some(after_id) = &page {
            url.query_pairs_mut().append_pair("after_id", after_id);
        }
        let client = account_client(account, &url).await?;
        let headers = build_claude_headers(
            account.os_persona().effective_os(), request_profile, credential, false,
        )?;
        let response = client
            .get(url)
            .headers(headers)
            .send()
            .await
            .map_err(|failure| {
                err(
                    if failure.is_timeout() {
                        ProviderErrorKind::Timeout
                    } else {
                        ProviderErrorKind::Transport
                    },
                    if failure.is_connect() {
                        UpstreamSendState::NotSent
                    } else {
                        UpstreamSendState::Ambiguous
                    },
                )
            })?;
        if !response.status().is_success() {
            return Err(status_error(response).await);
        }
        let document: Value =
            serde_json::from_slice(&bounded_body(response, 2 * 1024 * 1024).await?)
                .map_err(|_| protocol_sent())?;
        let rows = document
            .get("data")
            .and_then(Value::as_array)
            .ok_or_else(protocol_sent)?;
        for row in rows {
            let id = row
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(protocol_sent)?;
            result.insert(UpstreamModelId::new(id).map_err(|_| protocol_sent())?);
        }
        if result.len() > MAX_MODELS {
            return Err(protocol_sent());
        }
        if document.get("has_more") == Some(&Value::Bool(true)) {
            page = Some(
                document
                    .get("last_id")
                    .and_then(Value::as_str)
                    .ok_or_else(protocol_sent)?
                    .to_owned(),
            );
        } else {
            return Ok(result.into_iter().collect());
        }
    }
    Err(protocol_sent())
}

#[cfg(test)]
#[tokio::test]
async fn proxied_relay_client_does_not_resolve_target_locally() {
    use ovload_core::{account::{CredentialRevision, OutboundProxy}, routing::ProviderKind};
    let account = ProviderAccount::new(ProviderAccountId::new("acct_proxy_test").unwrap(),
        ProviderKind::new("claude").unwrap(), "test".into(), None, "api_key".into(),
        CredentialRevision::new(1).unwrap(), None)
        .with_outbound_proxy(Some(OutboundProxy::parse("socks5://127.0.0.1:1080").unwrap()));
    assert_eq!(normalize_remote_dns_proxy("SoCkS5://proxy.test:1080"), "socks5h://proxy.test:1080");
    assert!(account_client(&account, &Url::parse("https://unresolvable.invalid/v1").unwrap()).await.is_ok());
}

#[cfg(test)]
#[test]
fn classifies_anthropic_rejections_and_preserves_long_rate_limit_resets() {
    let mut headers = HeaderMap::new();
    headers.insert("request-id", HeaderValue::from_static("req_test"));
    headers.insert("retry-after", HeaderValue::from_static("604800"));
    let failure = classify_error(reqwest::StatusCode::TOO_MANY_REQUESTS, &headers, Vec::new(), true);
    assert_eq!(failure.retry_after(), Some(Duration::from_secs(604800)));
    for (status, payload, kind) in [
        (529, br#"{"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#.as_slice(), ProviderErrorKind::UpstreamCapacityUnavailable),
        (400, br#"{"type":"error","error":{"type":"invalid_request_error","message":"Your credit balance is too low"}}"#.as_slice(), ProviderErrorKind::QuotaExhausted),
    ] {
        let failure = classify_error(reqwest::StatusCode::from_u16(status).unwrap(), &headers, payload.to_vec(), true);
        assert_eq!(failure.kind(), kind);
        assert_eq!(failure.upstream_status(), Some(status));
        assert_eq!(failure.upstream_request_id().unwrap().as_str(), "req_test");
        assert_eq!(failure.client_visible_upstream_response().unwrap().body().as_ref(), payload);
    }
}

#[cfg(test)]
#[test]
fn in_band_rate_limit_has_no_http_rejection_replay_proof() {
    let value = serde_json::json!({"type":"error", "error": {
        "type":"rate_limit_error", "message":"Rate limited"
    }});
    let error = stream_error(&value, &HeaderMap::new());
    assert_eq!(error.kind(), ProviderErrorKind::RateLimited);
    assert_eq!(error.send_state(), UpstreamSendState::Sent);
    assert!(!error.replay_is_safe());
    assert!(!error.allows_pre_delivery_retry());
}
