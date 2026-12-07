//! Shared Realtime WebSocket transport for the public API Key providers.

use std::cmp::Reverse;
use std::time::{Duration, SystemTime};

use futures::{
    SinkExt, StreamExt,
    future::BoxFuture,
    stream::{SplitSink, SplitStream},
};
use ovload_core::{
    account::{AccountStatus, LoadedCredential},
    engine::authentication::{ModelKeyAuthorityError, ModelKeyExecutionGuard},
    lifecycle::Deadline,
    live::{
        DirectRealtimeRequest, LiveClose, LiveFrame, LiveGatewayError, LiveGatewayErrorKind,
        LiveRelay, LiveRelayGuard, LiveRelaySink, LiveRelayStream, is_realtime_subprotocol,
    },
    provider_ports::{
        ProviderConcurrencyPool, ProviderLeaseAcquisition, ProviderLeaseGuard,
        ProviderLeaseRequest, ProviderSchedulingLeaseRequest, ProviderStorePorts,
    },
    routing::ProviderKind,
};
use reqwest::{
    Client, StatusCode, Url, Version,
    header::{self, HeaderMap, HeaderValue},
};
use tokio_tungstenite::{
    WebSocketStream,
    tungstenite::{
        Message,
        handshake::{client::generate_key, derive_accept_key},
        protocol::{CloseFrame, Role},
    },
};

pub struct RealtimeLease {
    _lease: Box<dyn ProviderLeaseGuard>,
}

impl LiveRelayGuard for RealtimeLease {}

pub async fn select_account(
    ports: &ProviderStorePorts,
    provider: &ProviderKind,
    request: &DirectRealtimeRequest<'_>,
    upstream_model: &str,
) -> Result<(LoadedCredential, RealtimeLease), LiveGatewayError> {
    revalidate(&request.model_key_execution_guard).await?;
    let scope = request.account_scope;
    let model = request.model.as_str();
    let ids: Vec<_> = scope
        .account_ids_for_model(provider, model)
        .filter(|id| scope.allows_model(id, upstream_model))
        .cloned()
        .collect();
    if ids.is_empty() {
        return Err(LiveGatewayError::new(
            LiveGatewayErrorKind::OwnerMismatch,
            "The Realtime model is outside the account scope",
        ));
    }
    let mut accounts = ports
        .accounts()
        .list_for_provider(provider, Some(&ids))
        .await
        .map_err(|_| credential_unavailable())?;
    accounts.retain(|account| {
        scope.allows_model(account.id(), model)
            && account.authentication_kind() == "api_key"
            && account.model_access().allows(model)
            && account.model_access().allows(upstream_model)
    });
    let state = ports
        .leases()
        .load_state(
            &request.model_key_execution_guard.identity().key_id,
            provider,
            &ids,
            ProviderConcurrencyPool::Shared,
        )
        .await
        .map_err(|_| credential_unavailable())?;
    accounts.sort_by_key(|account| {
        let signals = state.signals().get(account.id());
        (
            Reverse(account.weight()),
            signals.map_or(0, |value| value.in_flight),
            signals.and_then(|value| value.last_started_at),
        )
    });
    for account in accounts {
        let cooldown = ports
            .cooldowns()
            .read(account.id())
            .await
            .map_err(|_| credential_unavailable())?
            .filter(|value| value.credential_revision() == account.revision())
            .map(|value| value.scheduling_state());
        if account
            .status_projection(SystemTime::now(), cooldown)
            .status
            != AccountStatus::Normal
        {
            continue;
        }
        let lease = ProviderSchedulingLeaseRequest::new(
            provider.clone(),
            account.id().clone(),
            account.revision(),
            account.effective_concurrency(request.account_concurrency),
            Deadline::default(),
        );
        let ProviderLeaseAcquisition::Acquired(lease) = ports
            .leases()
            .try_acquire(ProviderLeaseRequest::Scheduling(lease))
            .await
            .map_err(|_| credential_unavailable())?
        else {
            continue;
        };
        let loaded = ports
            .accounts()
            .load_credential(account.id(), account.revision())
            .await
            .map_err(|_| credential_unavailable())?;
        return Ok((loaded, RealtimeLease { _lease: lease }));
    }
    Err(credential_unavailable())
}

pub fn credential_unavailable() -> LiveGatewayError {
    LiveGatewayError::new(
        LiveGatewayErrorKind::UpstreamUnavailable,
        "No eligible Realtime API account is available",
    )
}

async fn revalidate(guard: &ModelKeyExecutionGuard) -> Result<(), LiveGatewayError> {
    guard.revalidate().await.map_err(|error| {
        let kind = match error {
            ModelKeyAuthorityError::InvalidKey => LiveGatewayErrorKind::OwnerMismatch,
            ModelKeyAuthorityError::Unavailable => LiveGatewayErrorKind::AuthorizationUnavailable,
        };
        LiveGatewayError::new(kind, "Realtime model key authorization failed")
    })
}

/// Derive the WebSocket URL from the account's versioned public API base.
pub fn websocket_url(
    mut base: Url,
    model: Option<&str>,
    query: &[(String, String)],
) -> Result<Url, LiveGatewayError> {
    let scheme = match base.scheme() {
        "https" => "wss",
        "http" => "ws",
        _ => return Err(credential_unavailable()),
    };
    base.set_scheme(scheme)
        .map_err(|_| credential_unavailable())?;
    base.path_segments_mut()
        .map_err(|_| credential_unavailable())?
        .pop_if_empty()
        .push("realtime");
    base.set_query(None);
    base.set_fragment(None);
    if model.is_some() || !query.is_empty() {
        let mut pairs = base.query_pairs_mut();
        if let Some(model) = model {
            pairs.append_pair("model", model);
        }
        pairs.extend_pairs(
            query
                .iter()
                .filter(|(name, _)| {
                    matches!(
                        name.as_str(),
                        "voice" | "language" | "sample_rate" | "audio_format"
                    )
                })
                .map(|(name, value)| (name.as_str(), value.as_str())),
        );
    }
    Ok(base)
}

/// Reqwest performs the HTTP/1.1 upgrade using the provider's existing account egress.
pub async fn connect(
    client: Client,
    mut url: Url,
    api_key: &str,
    beta: Option<&[u8]>,
    request: DirectRealtimeRequest<'_>,
    lease: RealtimeLease,
) -> Result<LiveRelay, LiveGatewayError> {
    let scheme = match url.scheme() {
        "wss" => "https",
        "ws" => "http",
        _ => return Err(credential_unavailable()),
    };
    url.set_scheme(scheme)
        .map_err(|_| credential_unavailable())?;
    let protocols: Vec<_> = request
        .subprotocols
        .iter()
        .map(String::as_str)
        .filter(|value| is_realtime_subprotocol(value))
        .collect();
    let key = generate_key();
    let headers = handshake_headers(api_key, &key, beta, &protocols)?;
    let guard = request.model_key_execution_guard;
    revalidate(&guard).await?;
    let response = client
        .get(url)
        .version(Version::HTTP_11)
        .headers(headers)
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .map_err(|_| handshake_failed())?;
    let selected = validate_handshake(response.status(), response.headers(), &key, &protocols)?;
    let stream = response.upgrade().await.map_err(|_| handshake_failed())?;
    revalidate(&guard).await?;
    let socket = WebSocketStream::from_raw_socket(stream, Role::Client, None).await;
    let (writer, reader) = socket.split();
    let mut relay = LiveRelay::new(
        selected,
        Box::new(Reader(reader)),
        Box::new(Writer(writer)),
        guard,
    );
    relay.with_guard(Box::new(lease));
    Ok(relay)
}

fn handshake_headers(
    api_key: &str,
    key: &str,
    beta: Option<&[u8]>,
    protocols: &[&str],
) -> Result<HeaderMap, LiveGatewayError> {
    let mut headers = HeaderMap::new();
    let mut auth = HeaderValue::from_str(&format!("Bearer {api_key}"))
        .map_err(|_| credential_unavailable())?;
    auth.set_sensitive(true);
    headers.insert(header::AUTHORIZATION, auth);
    headers.insert(header::CONNECTION, HeaderValue::from_static("upgrade"));
    headers.insert(header::UPGRADE, HeaderValue::from_static("websocket"));
    headers.insert(
        header::SEC_WEBSOCKET_VERSION,
        HeaderValue::from_static("13"),
    );
    headers.insert(
        header::SEC_WEBSOCKET_KEY,
        HeaderValue::from_str(key).map_err(|_| handshake_failed())?,
    );
    if let Some(beta) = beta {
        headers.insert(
            "openai-beta",
            HeaderValue::from_bytes(beta).map_err(|_| handshake_failed())?,
        );
    }
    if !protocols.is_empty() {
        headers.insert(
            header::SEC_WEBSOCKET_PROTOCOL,
            HeaderValue::from_str(&protocols.join(", ")).map_err(|_| handshake_failed())?,
        );
    }
    Ok(headers)
}

fn validate_handshake(
    status: StatusCode,
    headers: &HeaderMap,
    key: &str,
    protocols: &[&str],
) -> Result<Option<String>, LiveGatewayError> {
    let has_token = |name, expected: &str| {
        headers.get_all(name).iter().any(|value| {
            value.to_str().is_ok_and(|value| {
                value
                    .split(',')
                    .any(|token| token.trim().eq_ignore_ascii_case(expected))
            })
        })
    };
    if status != StatusCode::SWITCHING_PROTOCOLS
        || !has_token(header::UPGRADE, "websocket")
        || !has_token(header::CONNECTION, "upgrade")
        || headers
            .get(header::SEC_WEBSOCKET_ACCEPT)
            .map(HeaderValue::as_bytes)
            != Some(derive_accept_key(key.as_bytes()).as_bytes())
        || headers.contains_key(header::SEC_WEBSOCKET_EXTENSIONS)
    {
        return Err(handshake_failed());
    }
    let offers = headers.get_all(header::SEC_WEBSOCKET_PROTOCOL);
    let mut values = offers.iter();
    let selected = values
        .next()
        .map(|value| {
            let value = value.to_str().map_err(|_| handshake_failed())?;
            if protocols.contains(&value) {
                Ok(value.to_owned())
            } else {
                Err(handshake_failed())
            }
        })
        .transpose()?;
    if values.next().is_some() {
        return Err(handshake_failed());
    }
    Ok(selected)
}

fn handshake_failed() -> LiveGatewayError {
    LiveGatewayError::new(
        LiveGatewayErrorKind::UpstreamUnavailable,
        "Realtime WebSocket upstream handshake failed",
    )
}

type Socket = WebSocketStream<reqwest::Upgraded>;
struct Reader(SplitStream<Socket>);
struct Writer(SplitSink<Socket, Message>);

impl LiveRelayStream for Reader {
    fn next_frame(&mut self) -> BoxFuture<'_, Option<LiveFrame>> {
        Box::pin(async {
            while let Some(Ok(message)) = self.0.next().await {
                return Some(match message {
                    Message::Text(text) => LiveFrame::Text(text.as_bytes().to_vec().into()),
                    Message::Binary(bytes) => LiveFrame::Binary(bytes),
                    Message::Ping(bytes) => LiveFrame::Ping(bytes),
                    Message::Pong(bytes) => LiveFrame::Pong(bytes),
                    Message::Close(close) => LiveFrame::Close(close.map(|close| LiveClose {
                        code: close.code.into(),
                        reason: close.reason.to_string(),
                    })),
                    Message::Frame(_) => continue,
                });
            }
            None
        })
    }
}

impl LiveRelaySink for Writer {
    fn send_frame(&mut self, frame: LiveFrame) -> BoxFuture<'_, Result<(), LiveGatewayError>> {
        Box::pin(async move {
            let message = match frame {
                LiveFrame::Text(bytes) => Message::Text(
                    std::str::from_utf8(&bytes)
                        .map_err(|_| handshake_failed())?
                        .to_owned()
                        .into(),
                ),
                LiveFrame::Binary(bytes) => Message::Binary(bytes),
                LiveFrame::Ping(bytes) => Message::Ping(bytes),
                LiveFrame::Pong(bytes) => Message::Pong(bytes),
                LiveFrame::Close(close) => close_message(close),
            };
            self.0.send(message).await.map_err(|_| handshake_failed())
        })
    }

    fn close(&mut self, close: Option<LiveClose>) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            let _ = self.0.send(close_message(close)).await;
        })
    }
}

fn close_message(close: Option<LiveClose>) -> Message {
    Message::Close(close.map(|close| CloseFrame {
        code: close.code.into(),
        reason: close.reason.into(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derives_openai_websocket_url_with_an_encoded_model() {
        let base = Url::parse("https://api.openai.com/v1/").unwrap();
        let url = websocket_url(base, Some("gpt-realtime+test"), &[]).unwrap();
        assert_eq!(
            url.as_str(),
            "wss://api.openai.com/v1/realtime?model=gpt-realtime%2Btest"
        );
    }

    #[test]
    fn derives_xai_websocket_url_without_model_or_credentials() {
        let base = Url::parse("https://api.x.ai/v1").unwrap();
        assert_eq!(
            websocket_url(base.clone(), None, &[]).unwrap().as_str(),
            "wss://api.x.ai/v1/realtime"
        );
        let query = [
            ("voice".to_owned(), "Ara".to_owned()),
            ("model".to_owned(), "grok-voice".to_owned()),
            ("api_key".to_owned(), "gateway-fixture".to_owned()),
        ];
        assert_eq!(
            websocket_url(base, None, &query).unwrap().as_str(),
            "wss://api.x.ai/v1/realtime?voice=Ara"
        );
        let local = Url::parse("http://localhost:8080/v1/").unwrap();
        assert_eq!(
            websocket_url(local, None, &[]).unwrap().as_str(),
            "ws://localhost:8080/v1/realtime"
        );
    }

    #[test]
    fn handshake_sends_a_sensitive_account_bearer_and_validates_the_selected_protocol() {
        let key = generate_key();
        let headers =
            handshake_headers("account-fixture", &key, Some(b"realtime=v1"), &["realtime"])
                .unwrap();
        assert_eq!(headers[header::AUTHORIZATION], "Bearer account-fixture");
        assert!(headers[header::AUTHORIZATION].is_sensitive());
        assert_eq!(headers[header::SEC_WEBSOCKET_PROTOCOL], "realtime");
        assert_eq!(headers["openai-beta"], "realtime=v1");
        for unexpected in ["api-key", "x-api-key", "cookie"] {
            assert!(!headers.contains_key(unexpected));
        }

        let mut response = HeaderMap::new();
        response.insert(header::UPGRADE, HeaderValue::from_static("websocket"));
        response.insert(
            header::CONNECTION,
            HeaderValue::from_static("keep-alive, Upgrade"),
        );
        response.insert(
            header::SEC_WEBSOCKET_ACCEPT,
            HeaderValue::from_str(&derive_accept_key(key.as_bytes())).unwrap(),
        );
        response.insert(
            header::SEC_WEBSOCKET_PROTOCOL,
            HeaderValue::from_static("realtime"),
        );
        assert_eq!(
            validate_handshake(
                StatusCode::SWITCHING_PROTOCOLS,
                &response,
                &key,
                &["realtime"]
            )
            .unwrap(),
            Some("realtime".to_owned())
        );
        response.insert(
            header::SEC_WEBSOCKET_PROTOCOL,
            HeaderValue::from_static("openai-insecure-api-key.gateway-fixture"),
        );
        assert!(
            validate_handshake(
                StatusCode::SWITCHING_PROTOCOLS,
                &response,
                &key,
                &["realtime"]
            )
            .is_err()
        );
    }
}
