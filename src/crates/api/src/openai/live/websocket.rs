// Modified for Ovload on 2026-10-27: workspace integration.

//! Live sideband 的 WebSocket 中继 adapter。
//!
//! 上游连接由 [`ovload_core::live::LiveGateway`] 用钉住账号的凭据建立；
//! 本模块只做帧形态映射（Text/Binary 双向、Ping 本地应答、Close 投影），
//! 不解释帧内容。

use std::{sync::Arc, time::Duration};

use axum::{
    extract::{
        State, WebSocketUpgrade,
        ws::{CloseFrame, Message, WebSocket, rejection::WebSocketUpgradeRejection},
    },
    http::{HeaderMap, StatusCode, Uri, header},
    response::{IntoResponse, Response},
};
use bytes::Bytes;
use ovload_core::lifecycle::{CancellationToken, ConnectionGuard};
use ovload_core::{
    live::{
        DirectRealtimeRequest, LiveClose, LiveFrame, LiveRelay, LiveSidebandRequest,
        LiveSidebandStyle, is_realtime_subprotocol,
    },
    routing::{ProviderKind, UpstreamModelId},
};

use super::LiveErrorShape;
use crate::{
    ApiState,
    openai::{
        auth::{authenticate_client, client_access_error_response},
        error::runtime_unavailable_response,
        live::{
            filter_protocol_headers, live_error_response, offered_subprotocols,
            realtime_unsupported_response,
        },
    },
};

const SIDEBAND_CLOSE_TIMEOUT: Duration = Duration::from_secs(5);
const SIDEBAND_AUTHORITY_TIMEOUT: Duration = Duration::from_secs(5);
const SIDEBAND_AUTHORITY_RECHECK_INTERVAL: Duration = Duration::from_secs(5);

pub(crate) async fn sideband(
    State(state): State<ApiState>,
    axum::extract::Path(call_id): axum::extract::Path<String>,
    uri: Uri,
    headers: HeaderMap,
    upgrade: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Response {
    let style = if uri.path().contains("/realtime/calls/") {
        LiveSidebandStyle::RealtimeCalls
    } else {
        LiveSidebandStyle::Live
    };
    open_sideband(state, call_id, style, headers, upgrade).await
}

/// Open an existing call sideband or a public API Realtime WebSocket.
pub(crate) async fn realtime_get(
    State(state): State<ApiState>,
    uri: Uri,
    headers: HeaderMap,
    upgrade: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Response {
    let call_id = uri
        .query()
        .and_then(|query| {
            query
                .split('&')
                .find_map(|pair| pair.strip_prefix("call_id="))
        })
        .map(percent_decode);
    match call_id.filter(|call_id| !call_id.is_empty()) {
        Some(call_id) => {
            open_sideband(
                state,
                call_id,
                LiveSidebandStyle::RealtimeQuery,
                headers,
                upgrade,
            )
            .await
        }
        None => open_realtime(state, uri, headers, upgrade).await,
    }
}

async fn open_realtime(
    state: ApiState,
    uri: Uri,
    mut headers: HeaderMap,
    upgrade: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Response {
    let service = state.openai();
    let mut subprotocols = offered_subprotocols(&headers);
    if !headers.contains_key(header::AUTHORIZATION)
        && !headers.contains_key("x-api-key")
        && let Some(key) = subprotocols
            .iter()
            .find_map(|value| value.strip_prefix("openai-insecure-api-key."))
        && let Ok(mut authorization) = header::HeaderValue::from_str(&format!("Bearer {key}"))
    {
        authorization.set_sensitive(true);
        headers.insert(header::AUTHORIZATION, authorization);
    }
    subprotocols.retain(|value| is_realtime_subprotocol(value));
    let client = match authenticate_client(service, &headers).await {
        Ok(client) => client,
        Err(error) => return client_access_error_response(error),
    };
    let identity = client.identity();
    let scope = client
        .policy()
        .account_scope()
        .for_user(identity.tenant_id, identity.user_id);
    if !scope.allows_live() {
        return live_error_response(
            LiveErrorShape::Realtime,
            StatusCode::FORBIDDEN,
            "Live calls are disabled for this group",
            "live_disabled",
        );
    }
    let mut query =
        url::form_urlencoded::parse(uri.query().unwrap_or_default().as_bytes()).collect::<Vec<_>>();
    let model = query
        .iter()
        .find(|(name, _)| name == "model")
        .map(|(_, value)| value.as_ref());
    let openai = ProviderKind::new("openai_api").expect("static provider identifier");
    let xai = ProviderKind::new("xai_api").expect("static provider identifier");
    let xai_model = model.is_some_and(|model| {
        model.starts_with("grok-") || model.starts_with("xai-") || model.starts_with("xai/")
    });
    let use_xai = xai_model
        || (model.is_none()
            && !scope.provider_kinds().contains(&openai)
            && scope.provider_kinds().contains(&xai));
    let provider = if use_xai { &xai } else { &openai };
    let Some(gateway) = scope
        .provider_kinds()
        .contains(provider)
        .then(|| service.execution().realtime_gateway(provider))
        .flatten()
    else {
        return realtime_unsupported_response("Direct Realtime WebSocket connections");
    };
    let Ok(model) = UpstreamModelId::new(
        model
            .unwrap_or(if use_xai { "grok-voice" } else { "" })
            .trim(),
    ) else {
        return live_error_response(
            LiveErrorShape::Realtime,
            StatusCode::BAD_REQUEST,
            "A valid Realtime model is required",
            "invalid_request_error",
        );
    };
    if !scope.allows_public_model(model.as_str())
        || !scope.allows_provider_model(provider, model.as_str())
        || scope
            .model_target(model.as_str())
            .is_some_and(|target| target != model.as_str())
    {
        return live_error_response(
            LiveErrorShape::Realtime,
            StatusCode::FORBIDDEN,
            "The Realtime model is outside the account scope",
            "realtime_model_scope_mismatch",
        );
    }
    let Ok(upgrade) = upgrade else {
        return upgrade_required_response();
    };
    let connection_guard = match service.try_register_connection() {
        Ok(guard) => guard,
        Err(_) => return runtime_unavailable_response().into_response(),
    };
    // Forward only supported routing options. Inbound URL parameters may contain credentials.
    query.retain(|(name, _)| {
        use_xai
            && matches!(
                name.as_ref(),
                "voice" | "language" | "sample_rate" | "audio_format"
            )
    });
    let cancellation = service.lifecycle().cancellation();
    let opening = gateway.open_realtime(DirectRealtimeRequest {
        model: &model,
        account_scope: &scope,
        model_key_execution_guard: client.model_key_execution_guard(),
        account_concurrency: client.snapshot().account_concurrency(),
        query: query
            .into_iter()
            .map(|(key, value)| (key.into_owned(), value.into_owned()))
            .collect(),
        openai_beta: (!use_xai)
            .then(|| {
                headers
                    .get("openai-beta")
                    .map(|value| Bytes::copy_from_slice(value.as_bytes()))
            })
            .flatten(),
        subprotocols: subprotocols.clone(),
    });
    let mut relay = match tokio::select! {
        biased;
        _ = cancellation.cancelled() => return runtime_unavailable_response().into_response(),
        result = tokio::time::timeout(Duration::from_secs(30), opening) => result,
    } {
        Ok(Ok(relay)) => relay,
        Ok(Err(error)) => {
            return super::http::live_gateway_error_response(LiveErrorShape::Realtime, &error);
        }
        Err(_) => {
            return live_error_response(
                LiveErrorShape::Realtime,
                StatusCode::GATEWAY_TIMEOUT,
                "Realtime WebSocket upstream timed out",
                "realtime_upstream_timeout",
            );
        }
    };
    relay.subprotocol = relay
        .subprotocol
        .filter(|value| subprotocols.contains(value));
    serve_sideband(upgrade, relay, connection_guard, cancellation)
}

fn percent_decode(value: &str) -> String {
    let mut output = Vec::with_capacity(value.len());
    let bytes = value.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && let Some(byte) = bytes
                .get(index + 1..index + 3)
                .and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok())
        {
            output.push(byte);
            index += 3;
        } else {
            output.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8_lossy_owned(output)
}

async fn open_sideband(
    state: ApiState,
    call_id: String,
    style: LiveSidebandStyle,
    headers: HeaderMap,
    upgrade: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Response {
    let Ok(upgrade) = upgrade else {
        return upgrade_required_response();
    };
    let service = state.openai();
    let client = match authenticate_client(service, &headers).await {
        Ok(client) => client,
        Err(error) => return client_access_error_response(error),
    };
    if !client.policy().account_scope().allows_live() {
        return live_error_response(
            LiveErrorShape::Realtime,
            StatusCode::FORBIDDEN,
            "Live calls are disabled for this group",
            "live_disabled",
        );
    }
    let Some(gateway) = service.live_gateway() else {
        return realtime_unsupported_response("Codex live sideband");
    };
    // sideband 是长连接：在拨号前注册连接 guard，drain 才能统计并等待它关闭。
    let connection_guard = match service.try_register_connection() {
        Ok(guard) => guard,
        Err(_) => return runtime_unavailable_response().into_response(),
    };
    let cancellation = service.lifecycle().cancellation();
    let opening = gateway.open_sideband(LiveSidebandRequest {
        call_id: &call_id,
        model_key_execution_guard: client.model_key_execution_guard(),
        account_scope: client.policy().account_scope(),
        style,
        protocol_headers: filter_protocol_headers(&headers),
        subprotocols: offered_subprotocols(&headers),
    });
    let result = tokio::select! {
        biased;
        _ = cancellation.cancelled() => return runtime_unavailable_response().into_response(),
        result = opening => result,
    };
    let relay = match result {
        Ok(relay) => relay,
        Err(error) => {
            return super::http::live_gateway_error_response(LiveErrorShape::Realtime, &error);
        }
    };
    serve_sideband(upgrade, relay, connection_guard, cancellation)
}

fn upgrade_required_response() -> Response {
    let mut response = live_error_response(
        LiveErrorShape::Realtime,
        StatusCode::UPGRADE_REQUIRED,
        "WebSocket upgrade required",
        "websocket_upgrade_required",
    );
    response.headers_mut().insert(
        header::UPGRADE,
        header::HeaderValue::from_static("websocket"),
    );
    response
}

fn serve_sideband(
    mut upgrade: WebSocketUpgrade,
    relay: LiveRelay,
    connection_guard: Box<dyn ConnectionGuard>,
    cancellation: CancellationToken,
) -> Response {
    // 上游已按客户端 offer 协商子协议；只有客户端确实 offer 过才会命中。
    if let Some(subprotocol) = relay.subprotocol.clone() {
        upgrade = upgrade.protocols([subprotocol]);
    }
    upgrade
        .max_message_size(usize::MAX)
        .max_frame_size(usize::MAX)
        .on_upgrade(move |socket| async move {
            relay_sideband(socket, relay, connection_guard, cancellation).await;
        })
}

/// 双向帧中继；任一侧结束即投影关闭。
///
/// 传输中断只结束中继：call 绑定的释放由中继携带的 guard 完成，绑定本身
/// 保留到会话 TTL，官方 FramelessBidi 客户端会重连同一 call。
async fn relay_sideband(
    mut client: WebSocket,
    mut relay: LiveRelay,
    connection_guard: Box<dyn ConnectionGuard>,
    cancellation: CancellationToken,
) {
    // guard 覆盖整个中继生命周期，drain 等待其释放。
    let _connection_guard = connection_guard;
    let authorization = SidebandAuthorization::new(relay.model_key_execution_guard());
    let authorization_failure = tokio::select! {
        biased;
        _ = cancellation.cancelled() => None,
        failure = monitor_sideband_authority(authorization.clone()) => Some(failure),
        () = relay_frames(&mut client, &mut relay, authorization) => None,
    };
    if let Some(failure) = authorization_failure {
        close_for_authority_failure(&mut client, &mut relay, failure).await;
    }
    // 写入或关闭被取消时直接丢弃传输端，避免清理再次阻塞 guard 释放
    drop(relay);
    drop(_connection_guard);
}

async fn relay_frames(
    client: &mut WebSocket,
    relay: &mut LiveRelay,
    authorization: SidebandAuthorization,
) {
    let mut close_forwarded = false;
    loop {
        tokio::select! {
            client_message = client.recv() => match client_message {
                Some(Ok(message)) => {
                    match message {
                        Message::Text(text) => {
                            if let Err(error) = authorization.revalidate_if_stale().await {
                                close_for_authority_failure(client, relay, error).await;
                                return;
                            }
                            let frame = LiveFrame::Text(Bytes::copy_from_slice(text.as_bytes()));
                            if relay.send_frame(frame).await.is_err() {
                                break;
                            }
                        }
                        Message::Binary(binary) => {
                            if let Err(error) = authorization.revalidate_if_stale().await {
                                close_for_authority_failure(client, relay, error).await;
                                return;
                            }
                            if relay.send_frame(LiveFrame::Binary(binary)).await.is_err() {
                                break;
                            }
                        }
                        // Ping 由本端应答（上游 Ping 同理），不进入对端。
                        Message::Ping(payload) => {
                            if client
                                .send(Message::Pong(payload))
                                .await
                                .is_err()
                            {
                                break;
                            }
                        }
                        Message::Pong(_) => {}
                        Message::Close(close) => {
                            let close = close.map(|frame| LiveClose {
                                code: frame.code,
                                reason: frame.reason.to_string(),
                            });
                            let _ = tokio::time::timeout(SIDEBAND_CLOSE_TIMEOUT, relay.close(close)).await;
                            return;
                        }
                    }
                }
                Some(Err(_)) | None => break,
            },
            upstream_frame = relay.next_frame() => match upstream_frame {
                Some(LiveFrame::Text(payload)) => {
                    if let Err(error) = authorization.revalidate_if_stale().await {
                        close_for_authority_failure(client, relay, error).await;
                        return;
                    }
                    if client
                        .send(Message::Text(String::from_utf8_lossy(&payload).into_owned().into()))
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
                Some(LiveFrame::Binary(payload)) => {
                    if let Err(error) = authorization.revalidate_if_stale().await {
                        close_for_authority_failure(client, relay, error).await;
                        return;
                    }
                    if client.send(Message::Binary(payload)).await.is_err() {
                        break;
                    }
                }
                Some(LiveFrame::Ping(payload)) => {
                    if let Err(error) = authorization.revalidate_if_stale().await {
                        close_for_authority_failure(client, relay, error).await;
                        return;
                    }
                    if relay.send_frame(LiveFrame::Pong(payload)).await.is_err() {
                        break;
                    }
                }
                Some(LiveFrame::Pong(_)) => {}
                Some(LiveFrame::Close(close)) => {
                    if let Err(error) = authorization.revalidate_if_stale().await {
                        close_for_authority_failure(client, relay, error).await;
                        return;
                    }
                    let _ = tokio::time::timeout(SIDEBAND_CLOSE_TIMEOUT, client.send(Message::Close(close.map(|close| CloseFrame {
                        code: close.code,
                        reason: close.reason.into(),
                    })))).await;
                    close_forwarded = true;
                    break;
                }
                None => break,
            },
        }
    }
    if !close_forwarded {
        // 异常中断按观测到的方向投影为正常关闭；原因不透出给客户端。
        let _ = tokio::time::timeout(
            SIDEBAND_CLOSE_TIMEOUT,
            client.send(Message::Close(Some(CloseFrame {
                code: 1000,
                reason: "".into(),
            }))),
        )
        .await;
    }
    let _ = tokio::time::timeout(SIDEBAND_CLOSE_TIMEOUT, relay.close(None)).await;
}

#[derive(Clone, Copy)]
enum SidebandAuthorityFailure {
    Revoked,
    Unavailable,
}

#[derive(Clone)]
struct SidebandAuthorization {
    guard: ovload_core::engine::authentication::ModelKeyExecutionGuard,
    last_checked: Arc<tokio::sync::Mutex<Option<tokio::time::Instant>>>,
}

impl SidebandAuthorization {
    fn new(guard: ovload_core::engine::authentication::ModelKeyExecutionGuard) -> Self {
        Self {
            guard,
            last_checked: Arc::new(tokio::sync::Mutex::new(None)),
        }
    }

    async fn revalidate_if_stale(&self) -> Result<(), SidebandAuthorityFailure> {
        let mut last_checked = self.last_checked.lock().await;
        if last_checked
            .is_some_and(|checked| checked.elapsed() < SIDEBAND_AUTHORITY_RECHECK_INTERVAL)
        {
            return Ok(());
        }
        match tokio::time::timeout(SIDEBAND_AUTHORITY_TIMEOUT, self.guard.revalidate()).await {
            Ok(Ok(())) => {
                *last_checked = Some(tokio::time::Instant::now());
                Ok(())
            }
            Ok(Err(ovload_core::engine::authentication::ModelKeyAuthorityError::InvalidKey)) => {
                Err(SidebandAuthorityFailure::Revoked)
            }
            Ok(Err(ovload_core::engine::authentication::ModelKeyAuthorityError::Unavailable))
            | Err(_) => Err(SidebandAuthorityFailure::Unavailable),
        }
    }

    async fn until_recheck(&self) -> Duration {
        let last_checked = *self.last_checked.lock().await;
        last_checked.map_or(Duration::ZERO, |checked| {
            SIDEBAND_AUTHORITY_RECHECK_INTERVAL.saturating_sub(checked.elapsed())
        })
    }
}

async fn monitor_sideband_authority(
    authorization: SidebandAuthorization,
) -> SidebandAuthorityFailure {
    loop {
        tokio::time::sleep(authorization.until_recheck().await).await;
        if let Err(failure) = authorization.revalidate_if_stale().await {
            return failure;
        }
    }
}

async fn close_for_authority_failure(
    client: &mut WebSocket,
    relay: &mut LiveRelay,
    failure: SidebandAuthorityFailure,
) {
    let close = match failure {
        SidebandAuthorityFailure::Revoked => LiveClose {
            code: 1008,
            reason: "model key authorization expired".to_owned(),
        },
        SidebandAuthorityFailure::Unavailable => LiveClose {
            code: 1011,
            reason: "model key authority unavailable".to_owned(),
        },
    };
    let client_close = Message::Close(Some(CloseFrame {
        code: close.code,
        reason: close.reason.clone().into(),
    }));
    let (upstream, downstream) = tokio::join!(
        tokio::time::timeout(SIDEBAND_CLOSE_TIMEOUT, relay.close(Some(close))),
        tokio::time::timeout(SIDEBAND_CLOSE_TIMEOUT, client.send(client_close)),
    );
    let _ = (upstream, downstream);
}
