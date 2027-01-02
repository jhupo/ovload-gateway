//! Cold HTTP SSE execution for Claude native `/v1/messages`, `/v1/messages/count_tokens`,
//! and translated OpenAI Responses requests, emitting valid `EventSequenceValidator` canonical streams.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::Bytes;
use futures::StreamExt;
use futures::future::BoxFuture;
use ovload_core::account::{
    AccountHistorySnapshot, CredentialRevision, OutboundProxy, ProviderAccountId,
};
use ovload_core::engine::AttemptContext;
use ovload_core::engine::middleware::MiddlewareHeader;
use ovload_core::engine::middleware::outbound::{
    Request as OutboundRequest, Target as OutboundTarget,
};
use ovload_core::engine::provider::{ProviderCallMetadata, ProviderStream};
use ovload_core::engine::upstream_adapter::{
    UpstreamAccountConnection, UpstreamAdapter, UpstreamAdapterInvocation,
};
use ovload_core::error::{ProviderError, ProviderErrorKind};
use ovload_core::event::{
    ContentItem, ContentKind, FinishReason, GatewayEvent, ProtocolWireEvent, ProviderEvent,
    ProviderResponseObservation, ProviderResponseTimings, ReasoningDelta, ResponseMeta, TextDelta,
    ToolCallDelta, UpstreamHttpVersion,
};
use ovload_core::metering::{BillingSurchargePolicy, CalculatedCost, Usage};
use ovload_core::operation::{Operation, RawJsonPayload};
use ovload_core::routing::UpstreamModelId;
use ovload_core::upstream::{OpaqueUpstreamValue, UpstreamSendState, UpstreamTransport};
use ovload_protocol::claude::codec::ensure_prompt_cache_breakpoints;
use ovload_protocol::claude::converter::responses_to_messages_request;
use ovload_protocol::claude::stream_decoder::{
    ClaudeBlockEvent, ClaudeNativeSseDecoder, ClaudeToResponsesTranslator, ClaudeTokenUsage,
    MAX_CLAUDE_STREAM_BYTES,
};
use ovload_protocol::claude::{ANTHROPIC_BETA_HEADER, CLAUDE_CODE_SYSTEM_PROMPT};
use ovload_protocol::openai::sse::SseEventDecoder;
use reqwest::Url;
use reqwest::header::HeaderValue;
use serde_json::{Map, Value, json};

use super::network::{
    account_client, apply_claude_request_headers, bounded_body, build_claude_headers, endpoint,
    sha256_hex, status_error, stream_error,
};
use super::scheduler::SelectedClaudeAccount;
use super::{ClaudeCredential, ClaudeProvider, err, invalid, pricing, protocol_sent};

fn prepare_claude_generate_body(
    protocol: &str,
    body: &Map<String, Value>,
    model: &str,
    credential: &ClaudeCredential,
) -> Result<(bool, Map<String, Value>), ProviderError> {
    let default_stream = protocol != "claude";
    let client_stream = body
        .get("stream")
        .and_then(Value::as_bool)
        .unwrap_or(default_stream);
    let mut native = match protocol {
        "claude" => body.clone(),
        "openai" => responses_to_messages_request(body).map_err(|_| invalid())?,
        _ => return Err(invalid()),
    };
    native.insert("model".to_owned(), Value::String(model.to_owned()));
    if credential.oauth.is_some() || protocol != "claude" {
        native.insert("stream".to_owned(), Value::Bool(true));
    }

    if let Some(tokens) = &credential.oauth {
        let mut system_blocks = match native.get("system") {
            Some(Value::Array(arr)) => arr.clone(),
            Some(Value::String(s)) if !s.is_empty() => vec![json!({ "type": "text", "text": s })],
            _ => Vec::new(),
        };
        let has_cli_prefix = system_blocks.iter().any(|first| {
            first
                .get("text")
                .and_then(Value::as_str)
                .is_some_and(|t| t.contains("You are Claude Code"))
        });
        if !has_cli_prefix {
            let position = usize::from(system_blocks.first().and_then(|block| block.get("text"))
                .and_then(Value::as_str).is_some_and(|text| text.starts_with("x-anthropic-billing-header:")));
            system_blocks.insert(
                position,
                json!({ "type": "text", "text": CLAUDE_CODE_SYSTEM_PROMPT }),
            );
        }
        native.insert("system".to_owned(), Value::Array(system_blocks));
        ensure_prompt_cache_breakpoints(&mut native);
        let mut metadata = native
            .get("metadata")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let session_id = metadata
            .get("user_id")
            .and_then(Value::as_str)
            .and_then(|value| {
                if let Ok(identity) = serde_json::from_str::<Value>(value) {
                    let session = identity
                        .get("session_id")
                        .or_else(|| identity.get("sessionId"))?;
                    return uuid::Uuid::parse_str(session.as_str()?).ok();
                }
                let (_, session) = value.rsplit_once("_session_")?;
                uuid::Uuid::parse_str(session).ok()
            })
            .unwrap_or_else(uuid::Uuid::new_v4);
        let user_id_payload = json!({
            "device_id": sha256_hex(format!("ovload-device:{}", tokens.subject).as_bytes()),
            "account_uuid": tokens.subject,
            "session_id": session_id.to_string(),
        });
        let user_id = serde_json::to_string(&user_id_payload).map_err(|_| invalid())?;
        metadata.insert("user_id".into(), Value::String(user_id));
        native.insert("metadata".to_owned(), Value::Object(metadata));
    }
    Ok((client_stream, native))
}

fn serialize_request_body(
    context: &AttemptContext,
    headers: &mut reqwest::header::HeaderMap,
    body: Map<String, Value>,
) -> Result<Bytes, ProviderError> {
    let mut body = Value::Object(body);
    if let Some(privacy) = context.privacy() {
        let outcomes = privacy
            .apply(&mut body, headers, &mut None, &|| {
                context.cancellation().is_cancelled() || context.deadline().is_elapsed()
            })
            .map_err(|_| invalid())?;
        if outcomes.iter().any(|outcome| outcome.status == "skipped") || !body.is_object() {
            return Err(invalid());
        }
    }
    serde_json::to_vec(&body).map(Bytes::from).map_err(|_| invalid())
}

async fn prepare_request(
    provider: &ClaudeProvider,
    account: &ovload_core::account::ProviderAccount,
    model: &UpstreamModelId,
    context: &AttemptContext,
    endpoint_url: Url,
    mut outgoing_headers: reqwest::header::HeaderMap,
    body: Map<String, Value>,
) -> Result<(reqwest::Client, reqwest::Request), ProviderError> {
    let bytes = serialize_request_body(context, &mut outgoing_headers, body)?;
    let mut prepared = OutboundRequest {
        target: OutboundTarget::Http {
            method: reqwest::Method::POST,
            uri: endpoint_url.as_str().parse().map_err(|_| invalid())?,
        },
        headers: outgoing_headers
            .iter()
            .map(|(n, v)| MiddlewareHeader::new(n.as_str(), Bytes::copy_from_slice(v.as_bytes())))
            .collect(),
        body: bytes,
    };
    if let Some(pipeline) = context.outbound_middleware(
        provider.kind.clone(),
        Some(model.as_str().to_owned()),
        account.id().clone(),
    ) {
        prepared = pipeline.prepare(prepared).await?;
    }
    let final_headers = prepared.header_map()?;
    let OutboundTarget::Http { method, uri } = prepared.target else {
        return Err(invalid());
    };
    let url = Url::parse(&uri.to_string()).map_err(|_| invalid())?;
    if url.origin() != endpoint_url.origin() {
        return Err(err(ProviderErrorKind::RequestPolicyDenied, UpstreamSendState::NotSent)
            .with_retry_prohibited());
    }
    let client = account_client(account, &url).await?;
    let mut req = reqwest::Request::new(method, url);
    *req.headers_mut() = final_headers;
    *req.body_mut() = Some(prepared.body.into());

    context.revalidate_model_key().await?;
    if context.cancellation().is_cancelled() {
        return Err(err(ProviderErrorKind::Cancelled, UpstreamSendState::NotSent));
    }
    Ok((client, req))
}

async fn http_phase<T>(
    cancellation: &ovload_core::lifecycle::CancellationToken,
    deadline: ovload_core::lifecycle::Deadline,
    timeout_at: Option<tokio::time::Instant>,
    send_state: UpstreamSendState,
    work: impl std::future::Future<Output = Result<T, ProviderError>>,
) -> Result<T, ProviderError> {
    tokio::select! {
        biased;
        _ = cancellation.cancelled() => Err(err(ProviderErrorKind::Cancelled, send_state)),
        _ = deadline.wait() => Err(err(ProviderErrorKind::Timeout, send_state)),
        _ = async {
            if let Some(at) = timeout_at {
                tokio::time::sleep_until(at).await;
            } else {
                std::future::pending::<()>().await;
            }
        } => Err(err(ProviderErrorKind::Timeout, send_state)),
        result = work => result,
    }
}

#[cfg(test)]
#[test]
fn token_count_privacy_redacts_or_rejects_before_serialization() {
    use ovload_core::account::{AccountConcurrency, AccountSelectionPolicy};
    use ovload_core::engine::{ModelRequestId, RequestAttemptContext};
    use ovload_core::lifecycle::{CancellationToken, Deadline};
    use ovload_core::policy::ClientApiKeyId;
    use ovload_core::settings::privacy::{CompiledPrivacyPolicy, PrivacyError, PrivacyRuleOutcome};

    #[derive(Debug)]
    struct Redaction(bool);
    impl CompiledPrivacyPolicy for Redaction {
        fn apply(
            &self, body: &mut Value, headers: &mut reqwest::header::HeaderMap,
            _: &mut Option<String>, _: &dyn Fn() -> bool,
        ) -> Result<Vec<PrivacyRuleOutcome>, PrivacyError> {
            if self.0 {
                return Err(PrivacyError { rule_index: 0, reason: "test rejection" });
            }
            body["messages"][0]["content"] = json!("redacted");
            headers.remove("x-sensitive");
            Ok(Vec::new())
        }
    }
    let body = json!({"model":"test","messages":[{"role":"user","content":"redact me"}]});
    for reject in [false, true] {
        let request = RequestAttemptContext::new(ModelRequestId::new("req_privacy_test").unwrap(),
            ClientApiKeyId::new("test-key").unwrap()).with_privacy(Some(Arc::new(Redaction(reject))));
        let context = AttemptContext::new(request, std::num::NonZeroU32::MIN,
            Deadline::from_timeout(std::time::SystemTime::now(), None).unwrap(),
            AccountSelectionPolicy::new(AccountConcurrency::Unlimited),
            Default::default(), None, CancellationToken::new());
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert("x-sensitive", HeaderValue::from_static("test"));
        let result = serialize_request_body(&context, &mut headers, body.as_object().unwrap().clone());
        if reject {
            assert!(result.is_err());
        } else {
            let redacted: Value = serde_json::from_slice(&result.unwrap()).unwrap();
            assert_eq!(redacted["messages"][0]["content"], "redacted");
            assert!(!headers.contains_key("x-sensitive"));
        }
    }
}

struct NativeRequestDispatch<'a> {
    provider: &'a ClaudeProvider,
    selected: &'a SelectedClaudeAccount,
    model: &'a UpstreamModelId,
    context: &'a AttemptContext,
    suffix: &'a str,
    json_response: bool,
    requested_betas: Option<&'a str>,
    middleware_headers: &'a [MiddlewareHeader],
    timeout_at: Option<tokio::time::Instant>,
}

async fn send_native_request(
    dispatch: NativeRequestDispatch<'_>,
    body: Map<String, Value>,
) -> Result<(reqwest::Response, ovload_core::account::ProviderAccount), ProviderError> {
    let NativeRequestDispatch {
        provider, selected, model, context, suffix, json_response,
        requested_betas, middleware_headers, timeout_at,
    } = dispatch;
    let mut account = selected.account.clone();
    let mut refreshed = None;
    let mut original_body = Some(body);
    loop {
        let credential = refreshed.as_ref().unwrap_or(&selected.credential);
        let endpoint_url = endpoint(credential, suffix)?;
        let mut headers = build_claude_headers(
            context.effective_oauth_os(account.os_persona().effective_os()),
            context.request_profile(),
            credential,
            true,
        )?;
        if json_response {
            headers.insert(reqwest::header::ACCEPT, HeaderValue::from_static("application/json"));
        }
        apply_claude_request_headers(&mut headers, requested_betas, middleware_headers)?;
        let body = if selected.credential.oauth.is_some() && refreshed.is_none() {
            original_body.as_ref().cloned()
        } else {
            original_body.take()
        }.ok_or_else(invalid)?;
        let (client, request) = http_phase(
            context.cancellation(), context.deadline(), timeout_at, UpstreamSendState::NotSent,
            prepare_request(provider, &account, model, context, endpoint_url, headers, body),
        ).await?;
        let response = http_phase(
            context.cancellation(), context.deadline(), timeout_at, UpstreamSendState::Ambiguous,
            async {
                client.execute(request).await.map_err(|failure| err(
                    if failure.is_timeout() { ProviderErrorKind::Timeout } else { ProviderErrorKind::Transport },
                    if failure.is_connect() { UpstreamSendState::NotSent } else { UpstreamSendState::Ambiguous },
                ))
            },
        ).await?;
        if response.status() != reqwest::StatusCode::UNAUTHORIZED
            || selected.credential.oauth.is_none() || refreshed.is_some()
        {
            return Ok((response, account));
        }
        drop(response);
        let refresh = async {
            let latest = provider.refresh_account(&account, true).await?;
            let loaded = provider.ports.accounts().load_credential(latest.id(), latest.revision()).await
                .map_err(|_| super::infrastructure_unavailable())?;
            let credential = ClaudeCredential::decode(loaded.credential.expose_to_provider())?;
            Ok::<_, ProviderError>((loaded.account, credential))
        };
        let (latest, credential) = http_phase(
            context.cancellation(), context.deadline(), timeout_at, UpstreamSendState::NotSent, refresh,
        ).await?;
        account = latest;
        refreshed = Some(credential);
    }
}

pub(crate) fn stream_operation(
    provider: Arc<ClaudeProvider>,
    selected: Arc<SelectedClaudeAccount>,
    model: UpstreamModelId,
    context: AttemptContext,
    operation: Operation,
    middleware_headers: Vec<MiddlewareHeader>,
) -> Result<ProviderStream, ProviderError> {
    if let Operation::CountTokens(req) = operation {
        return count_tokens_stream(
            provider,
            selected,
            model,
            context,
            req.payload().clone(),
            middleware_headers,
        );
    }
    let Operation::Generate(generate) = operation else {
        return Err(invalid());
    };
    let payload = generate.protocol_payload();
    let ingress_protocol = payload.protocol().to_owned();
    let original_body = payload.body().clone();
    let native_claude_ingress = ingress_protocol == "claude";
    let passthrough = native_claude_ingress && selected.credential.oauth.is_none();
    let requested_betas = payload.context().get(ANTHROPIC_BETA_HEADER).cloned();

    let metadata = ProviderCallMetadata::new(
        provider.kind.clone(),
        model.clone(),
        selected.account.id().clone(),
        UpstreamTransport::new("http")
            .map_err(|_| err(ProviderErrorKind::Protocol, UpstreamSendState::NotSent))?,
    )
    .with_account_snapshot(Some(AccountHistorySnapshot::from_account(
        &selected.account,
    )))
    .with_selection_observation(selected.observation);
    let lease = Arc::clone(&selected);
    let feedback = provider.ports.account_feedback();

    let events = async_stream::try_stream! {
        let _capacity = provider.network_capacity.clone().try_acquire_owned().map_err(|_| {
            err(ProviderErrorKind::AccountCapacityUnavailable, UpstreamSendState::NotSent)
        })?;
        let (client_stream, body_map) = prepare_claude_generate_body(
            &ingress_protocol,
            &original_body,
            model.as_str(),
            &selected.credential,
        )?;
        let requested_service_tier = body_map
            .get("service_tier")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let (response, account) = send_native_request(
            NativeRequestDispatch {
                provider: &provider, selected: &selected, model: &model, context: &context,
                suffix: "messages", json_response: passthrough && !client_stream,
                requested_betas: requested_betas.as_ref().and_then(Value::as_str),
                middleware_headers: &middleware_headers, timeout_at: None,
            },
            body_map,
        ).await?;
        let mut observation = build_claude_observation(
            &response,
            elapsed_ms(context.timing_started_at()),
            requested_service_tier.as_deref(),
        )?;
        yield ProviderEvent::observation(observation.clone());
        if !response.status().is_success() {
            let mut failure = http_phase(
                context.cancellation(), context.deadline(), None, UpstreamSendState::Sent,
                async { Ok(status_error(response).await) },
            ).await?;
            if account.authentication_kind() == "api_key" {
                failure = account.effective_api_retry_policy().apply_retry_intent(failure);
            }
            provider.record_failure(&account, &failure).await;
            Err(failure)?;
            return;
        }

        let explicit_pricing = context
            .pricing()
            .get(provider.kind.as_str())
            .and_then(|models| models.get(model.as_str()));

        if passthrough && !client_stream {
            let bytes = tokio::select! {
                biased;
                _ = context.cancellation().cancelled() => Err(err(ProviderErrorKind::Cancelled, UpstreamSendState::Sent)),
                _ = context.deadline().wait() => Err(err(ProviderErrorKind::Timeout, UpstreamSendState::Sent)),
                bytes = bounded_body(response, MAX_CLAUDE_STREAM_BYTES) => bytes,
            }?;
            let event = native_message_event(
                Bytes::from(bytes), model.as_str(), requested_service_tier.as_deref(), explicit_pricing,
                BillingSurchargePolicy::for_attempt(&context),
            )?;
            if observe_claude_timings(&mut observation, event.canonical_facts(), context.timing_started_at()) {
                yield ProviderEvent::observation(observation.clone());
            }
            provider.record_success(&account, context.is_diagnostic_required_account()).await;
            yield event;
            return;
        }

        let mut claude_decoder = ClaudeNativeSseDecoder::new(model.as_str());
        let mut native_sse = passthrough.then(SseEventDecoder::default);
        let mut responses_translator = (!native_claude_ingress).then(|| {
            ClaudeToResponsesTranslator::new(
                model.as_str(),
                chrono::Utc::now().timestamp().max(0) as u64,
            )
        });
        let mut responses_sse = (!native_claude_ingress).then(SseEventDecoder::default);
        let response_headers = response.headers().clone();
        let mut canonical_started = false;
        let mut added_contents: BTreeSet<u32> = BTreeSet::new();
        let mut tool_calls: std::collections::BTreeMap<u32, String> = std::collections::BTreeMap::new();
        let mut message_id = format!("msg_{}", uuid::Uuid::now_v7().simple());
        let mut stream = response.bytes_stream();

        loop {
            let next = tokio::select! {
                biased;
                _ = context.cancellation().cancelled() => Err(err(ProviderErrorKind::Cancelled, UpstreamSendState::Sent)),
                _ = context.deadline().wait() => Err(err(ProviderErrorKind::Timeout, UpstreamSendState::Sent)),
                next = tokio::time::timeout(Duration::from_secs(300), stream.next()) => {
                    next.map_err(|_| err(ProviderErrorKind::Timeout, UpstreamSendState::Sent))
                }
            }?;
            let chunk = next.transpose().map_err(|_| err(ProviderErrorKind::Transport, UpstreamSendState::Sent))?;
            let decoded_events = if let Some(sse) = native_sse.as_mut() {
                let frames = match &chunk {
                    Some(chunk) => sse.push_frames(chunk),
                    None => sse.finish_frames(),
                };
                let mut events = Vec::new();
                for frame in frames {
                    let (raw, mut parsed) = frame.into_parts();
                    let wire = ProtocolWireEvent::raw_sse("claude", Bytes::from(raw)).map_err(|_| protocol_sent())?;
                    let decoded = parsed.pop().map(|event| claude_decoder.observe_native_event(event)).transpose();
                    events.push((decoded.map(Option::flatten), Some(wire)));
                }
                events
            } else if let Some(chunk) = &chunk {
                claude_decoder.push(chunk).map_err(|_| protocol_sent())?.into_iter()
                    .map(|event| (Ok(Some(event)), None)).collect()
            } else {
                claude_decoder.finish().map_err(|_| protocol_sent())?;
                break;
            };

            for (decoded, wire) in decoded_events {
                let ev = match decoded {
                    Ok(Some(event)) => event,
                    Ok(None) => {
                        if let Some(wire) = wire { yield ProviderEvent::wire(wire); }
                        continue;
                    }
                    Err(_) => {
                        if let Some(wire) = wire { yield ProviderEvent::wire(wire); }
                        Err(protocol_sent())?;
                        unreachable!();
                    }
                };
                if ev.event_type == "error" {
                    let failure = stream_error(&ev.raw_json, &response_headers);
                    provider.record_failure(&account, &failure).await;
                    Err(failure)?;
                    return;
                }
                let mut facts = Vec::new();
                if let Some(ref block) = ev.block_event {
                    match block {
                        ClaudeBlockEvent::MessageStarted { id, .. } => {
                            message_id = id.clone();
                            if !canonical_started {
                                canonical_started = true;
                                facts.push(GatewayEvent::Started(ResponseMeta::new(
                                    &message_id,
                                    model.as_str(),
                                )));
                            }
                        }
                        ClaudeBlockEvent::TextStarted { index, initial } => {
                            if !canonical_started {
                                canonical_started = true;
                                facts.push(GatewayEvent::Started(ResponseMeta::new(
                                    &message_id,
                                    model.as_str(),
                                )));
                            }
                            if added_contents.insert(*index) {
                                facts.push(GatewayEvent::ContentAdded(ContentItem::new(
                                    *index,
                                    ContentKind::Text,
                                )));
                            }
                            if !initial.is_empty() {
                                facts.push(GatewayEvent::TextDelta(TextDelta {
                                    content_index: *index,
                                    text: initial.clone(),
                                }));
                            }
                        }
                        ClaudeBlockEvent::ThinkingStarted { index, initial } => {
                            if !canonical_started {
                                canonical_started = true;
                                facts.push(GatewayEvent::Started(ResponseMeta::new(
                                    &message_id,
                                    model.as_str(),
                                )));
                            }
                            if added_contents.insert(*index) {
                                facts.push(GatewayEvent::ContentAdded(ContentItem::new(
                                    *index,
                                    ContentKind::Reasoning,
                                )));
                            }
                            if !initial.is_empty() {
                                facts.push(GatewayEvent::ReasoningDelta(ReasoningDelta {
                                    content_index: *index,
                                    text: initial.clone(),
                                }));
                            }
                        }
                        ClaudeBlockEvent::RedactedThinking { index, .. } => {
                            if !canonical_started {
                                canonical_started = true;
                                facts.push(GatewayEvent::Started(ResponseMeta::new(
                                    &message_id,
                                    model.as_str(),
                                )));
                            }
                            if added_contents.insert(*index) {
                                facts.push(GatewayEvent::ContentAdded(ContentItem::new(
                                    *index,
                                    ContentKind::Reasoning,
                                )));
                            }
                        }
                        ClaudeBlockEvent::ToolUseStarted { index, id, name } => {
                            if !canonical_started {
                                canonical_started = true;
                                facts.push(GatewayEvent::Started(ResponseMeta::new(
                                    &message_id,
                                    model.as_str(),
                                )));
                            }
                            tool_calls.insert(*index, id.clone());
                            if added_contents.insert(*index) {
                                facts.push(GatewayEvent::ContentAdded(ContentItem::new(
                                    *index,
                                    ContentKind::ToolCall,
                                )));
                            }
                            facts.push(GatewayEvent::ToolCallDelta(ToolCallDelta {
                                content_index: *index,
                                call_id: id.clone(),
                                name: Some(name.clone()),
                                arguments_delta: String::new(),
                            }));
                        }
                        ClaudeBlockEvent::TextDelta { index, text } => {
                            facts.push(GatewayEvent::TextDelta(TextDelta {
                                content_index: *index,
                                text: text.clone(),
                            }));
                        }
                        ClaudeBlockEvent::ThinkingDelta { index, thinking } => {
                            facts.push(GatewayEvent::ReasoningDelta(ReasoningDelta {
                                content_index: *index,
                                text: thinking.clone(),
                            }));
                        }
                        ClaudeBlockEvent::ToolArgumentsDelta { index, partial_json } => {
                            let call_id = tool_calls.get(index).cloned().unwrap_or_default();
                            facts.push(GatewayEvent::ToolCallDelta(ToolCallDelta {
                                content_index: *index,
                                call_id,
                                name: None,
                                arguments_delta: partial_json.clone(),
                            }));
                        }
                        ClaudeBlockEvent::SignatureDelta { .. }
                        | ClaudeBlockEvent::BlockStopped { .. } => {}
                    }
                }

                if ev.is_terminal {
                    if !canonical_started {
                        canonical_started = true;
                        facts.push(GatewayEvent::Started(ResponseMeta::new(
                            &message_id,
                            model.as_str(),
                        )));
                    }
                    append_message_terminal(
                        &mut facts,
                        ResponseMeta::new(&message_id, model.as_str()),
                        claude_decoder.stop_reason(),
                        if passthrough { claude_decoder.native_usage() } else { Some(claude_decoder.usage()) },
                        requested_service_tier.as_deref(),
                        explicit_pricing,
                        BillingSurchargePolicy::for_attempt(&context),
                    );
                }

                if observe_claude_timings(&mut observation, &facts, context.timing_started_at()) {
                    yield ProviderEvent::observation(observation.clone());
                }

                if let Some(wire) = wire {
                    if ev.is_terminal {
                        provider.record_success(&account, context.is_diagnostic_required_account()).await;
                    }
                    yield ProviderEvent::canonical_with_wire(facts, wire);
                } else if native_claude_ingress {
                    if !client_stream {
                        if ev.is_terminal {
                            let full_msg = claude_decoder.into_non_streaming_message();
                            let raw_bytes = Bytes::from(
                                serde_json::to_vec(&full_msg).map_err(|_| protocol_sent())?,
                            );
                            let wire = ProtocolWireEvent::raw_json("claude", raw_bytes)
                                .map_err(|_| protocol_sent())?;
                            provider
                                .record_success(
                                    &account,
                                    context.is_diagnostic_required_account(),
                                )
                                .await;
                            yield ProviderEvent::canonical_with_wire(facts, wire);
                            break;
                        } else if !facts.is_empty() {
                            let mut iter = facts.into_iter();
                            let first = iter.next().expect("non-empty facts");
                            let event = iter.fold(
                                ProviderEvent::canonical(first),
                                ProviderEvent::with_fact,
                            );
                            yield event;
                        }
                    } else {
                        let wire = ProtocolWireEvent::json(
                            "claude",
                            Some(ev.event_type),
                            ev.raw_json,
                        )
                        .map_err(|_| protocol_sent())?;
                        if ev.is_terminal {
                            provider
                                .record_success(
                                    &account,
                                    context.is_diagnostic_required_account(),
                                )
                                .await;
                        }
                        yield ProviderEvent::canonical_with_wire(facts, wire);
                        if ev.is_terminal {
                            break;
                        }
                    }
                } else if let (Some(translator), Some(responses_sse)) = (&mut responses_translator, &mut responses_sse) {
                    let wire_bytes = translator.push(&ev).map_err(|_| protocol_sent())?;
                    let frames = responses_sse.push(&wire_bytes).map_err(|_| protocol_sent())?;
                    if ev.is_terminal {
                        provider.record_success(&account, context.is_diagnostic_required_account()).await;
                    }
                    if frames.is_empty() && !facts.is_empty() {
                        let mut iter = std::mem::take(&mut facts).into_iter();
                        let first = iter.next().expect("non-empty facts");
                        yield iter.fold(ProviderEvent::canonical(first), ProviderEvent::with_fact);
                    }
                    let frame_count = frames.len();
                    for (idx, frame) in frames.into_iter().enumerate() {
                        let data: Value =
                            serde_json::from_str(&frame.data).map_err(|_| protocol_sent())?;
                        let wire = ProtocolWireEvent::json(
                            "openai",
                            frame.event,
                            data,
                        )
                        .map_err(|_| protocol_sent())?;
                        if idx + 1 == frame_count && !facts.is_empty() {
                            yield ProviderEvent::canonical_with_wire(std::mem::take(&mut facts), wire);
                        } else {
                            yield ProviderEvent::wire(wire);
                        }
                    }
                    if ev.is_terminal {
                        break;
                    }
                }
            }
            if passthrough && (claude_decoder.is_finished() || chunk.is_none()) {
                claude_decoder.finish().map_err(|_| protocol_sent())?;
                break;
            }
            if !passthrough && claude_decoder.is_finished() {
                break;
            }
        }
    };
    Ok(ProviderStream::new(metadata, events, lease).with_account_feedback(feedback))
}

fn native_message_event(
    bytes: Bytes,
    model: &str,
    service_tier: Option<&str>,
    pricing: Option<&ovload_core::metering::ModelPriceOverride>,
    policy: BillingSurchargePolicy,
) -> Result<ProviderEvent, ProviderError> {
    let message: Value = serde_json::from_slice(&bytes).map_err(|_| protocol_sent())?;
    if message.get("type").and_then(Value::as_str) != Some("message")
        || message.get("error").is_some()
    {
        return Err(protocol_sent());
    }
    let id = message
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .ok_or_else(protocol_sent)?;
    let content = message
        .get("content")
        .and_then(Value::as_array)
        .ok_or_else(protocol_sent)?;
    let meta = ResponseMeta::new(id, model);
    let mut facts = vec![GatewayEvent::Started(meta.clone())];
    for (index, block) in content.iter().enumerate() {
        if block.get("type").and_then(Value::as_str) == Some("text")
            && let Some(text) = block
                .get("text")
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty())
        {
            let index = u32::try_from(index).map_err(|_| protocol_sent())?;
            facts.push(GatewayEvent::ContentAdded(ContentItem::new(
                index,
                ContentKind::Text,
            )));
            facts.push(GatewayEvent::TextDelta(TextDelta {
                content_index: index,
                text: text.to_owned(),
            }));
        }
    }
    append_message_terminal(
        &mut facts,
        meta,
        message.get("stop_reason").and_then(Value::as_str),
        message
            .get("usage")
            .and_then(ClaudeTokenUsage::from_message),
        service_tier,
        pricing,
        policy,
    );
    let wire = ProtocolWireEvent::raw_json("claude", bytes).map_err(|_| protocol_sent())?;
    Ok(ProviderEvent::canonical_with_wire(facts, wire))
}

fn append_message_terminal(
    facts: &mut Vec<GatewayEvent>,
    meta: ResponseMeta,
    stop_reason: Option<&str>,
    usage: Option<ClaudeTokenUsage>,
    service_tier: Option<&str>,
    explicit_pricing: Option<&ovload_core::metering::ModelPriceOverride>,
    policy: BillingSurchargePolicy,
) {
    if let Some(u) = usage
        && let (Some(total_in), Some(total)) = (u.total_input_tokens(), u.total_tokens())
    {
        let usage = Usage {
            input_tokens: Some(total_in),
            output_tokens: Some(u.output_tokens),
            cached_input_tokens: Some(u.cache_read_input_tokens),
            cache_write_input_tokens: Some(u.cache_creation_input_tokens),
            total_tokens: Some(total),
            image_input_tokens: Some(0),
            image_output_tokens: Some(0),
            ..Usage::default()
        };
        if let Some(model) = meta.model()
            && let Some(cost) = pricing::evaluate_with_cache_ttl(
                model, &usage, service_tier, explicit_pricing,
                u.cache_creation_by_ttl.map_or(0, |(_, hour)| hour),
                policy,
            )
        {
            facts.push(GatewayEvent::CalculatedCost(cost.calculated_cost()));
        }
        facts.push(GatewayEvent::Usage(usage));
    }
    let reason = match stop_reason {
        Some("max_tokens") => FinishReason::Length,
        Some("tool_use") => FinishReason::ToolCall,
        _ => FinishReason::Stop,
    };
    facts.push(GatewayEvent::Completed(meta.with_finish_reason(reason)));
}

fn count_tokens_stream(
    provider: Arc<ClaudeProvider>,
    selected: Arc<SelectedClaudeAccount>,
    model: UpstreamModelId,
    context: AttemptContext,
    payload: RawJsonPayload,
    middleware_headers: Vec<MiddlewareHeader>,
) -> Result<ProviderStream, ProviderError> {
    let metadata = ProviderCallMetadata::new(
        provider.kind.clone(),
        model.clone(),
        selected.account.id().clone(),
        UpstreamTransport::new("http")
            .map_err(|_| err(ProviderErrorKind::Protocol, UpstreamSendState::NotSent))?,
    )
    .with_account_snapshot(Some(AccountHistorySnapshot::from_account(
        &selected.account,
    )))
    .with_selection_observation(selected.observation);
    let lease = Arc::clone(&selected);
    let feedback = provider.ports.account_feedback();
    let events = async_stream::try_stream! {
        let _capacity = provider.network_capacity.clone().try_acquire_owned().map_err(|_| {
            err(ProviderErrorKind::AccountCapacityUnavailable, UpstreamSendState::NotSent)
        })?;
        let mut body: Map<String, Value> =
            serde_json::from_slice(payload.body()).map_err(|_| invalid())?;
        if payload.protocol() != "claude" {
            Err(invalid())?;
        }
        body.insert("model".to_owned(), Value::String(model.as_str().to_owned()));
        let timeout_at = tokio::time::Instant::now() + Duration::from_secs(30);
        let (response, account) = send_native_request(
            NativeRequestDispatch {
                provider: &provider, selected: &selected, model: &model, context: &context,
                suffix: "messages/count_tokens", json_response: true,
                requested_betas: payload.context().get(ANTHROPIC_BETA_HEADER).and_then(Value::as_str),
                middleware_headers: &middleware_headers, timeout_at: Some(timeout_at),
            },
            body,
        ).await?;
        let observation =
            build_claude_observation(&response, elapsed_ms(context.timing_started_at()), None)?;
        yield ProviderEvent::observation(observation);
        if !response.status().is_success() {
            let mut failure = http_phase(
                context.cancellation(), context.deadline(), Some(timeout_at), UpstreamSendState::Sent,
                async { Ok(status_error(response).await) },
            ).await?;
            if account.authentication_kind() == "api_key" {
                failure = account.effective_api_retry_policy().apply_retry_intent(failure);
            }
            provider.record_failure(&account, &failure).await;
            Err(failure)?;
            return;
        }
        let bytes = http_phase(
            context.cancellation(), context.deadline(), Some(timeout_at), UpstreamSendState::Sent,
            bounded_body(response, 512 * 1024),
        ).await?;
        let tokens = count_tokens_input_tokens(&bytes)?;
        let wire = ProtocolWireEvent::raw_json("claude", Bytes::from(bytes)).map_err(|_| protocol_sent())?;
        let id = format!("ct_{}", uuid::Uuid::now_v7().simple());
        let facts = vec![
            GatewayEvent::Started(ResponseMeta::new(&id, model.as_str())),
            GatewayEvent::Usage(Usage {
                input_tokens: Some(tokens),
                output_tokens: Some(0),
                cached_input_tokens: Some(0),
                cache_write_input_tokens: Some(0),
                reasoning_output_tokens: None,
                image_input_tokens: Some(0),
                image_output_tokens: Some(0),
                total_tokens: Some(tokens),
            }),
            GatewayEvent::Completed(
                ResponseMeta::new(&id, model.as_str()).with_finish_reason(FinishReason::Stop),
            ),
        ];
        provider
            .record_success(&account, context.is_diagnostic_required_account())
            .await;
        yield ProviderEvent::canonical_with_wire(facts, wire);
    };
    Ok(ProviderStream::new(metadata, events, lease).with_account_feedback(feedback))
}

fn count_tokens_input_tokens(bytes: &[u8]) -> Result<u64, ProviderError> {
    let doc: Value = serde_json::from_slice(bytes).map_err(|_| protocol_sent())?;
    if doc.get("error").is_some_and(Value::is_object) {
        return Err(protocol_sent());
    }
    doc.get("input_tokens")
        .and_then(Value::as_u64)
        .ok_or_else(protocol_sent)
}

#[cfg(test)]
#[test]
fn prompt_cache_breakpoints_are_only_added_for_oauth() {
    let body = json!({
        "model": "public", "max_tokens": 32, "system": "Instructions",
        "stream": false, "future_option": {"enabled": true},
        "messages": [{"role": "user", "content": [
            {"type": "text", "text": "Test", "cache_control": {"type": "ephemeral"}}
        ]}]
    });
    let body = body.as_object().unwrap();
    let mut credential = ClaudeCredential {
        schema_version: 1,
        api_key: "test-key".into(),
        base_url: "https://relay.example/v1".into(),
        oauth: None,
    };
    let (stream, api_key) =
        prepare_claude_generate_body("claude", body, "claude-test", &credential).unwrap();
    assert!(!stream);
    let mut expected = body.clone();
    expected.insert("model".to_owned(), json!("claude-test"));
    assert_eq!(api_key, expected);
    credential.oauth = Some(crate::oauth::Tokens {
        refresh_token: "test-refresh".into(),
        expires_at: chrono::Utc::now(),
        subject: "test-subject".into(),
        email: None,
    });
    let (client_stream, oauth) =
        prepare_claude_generate_body("claude", body, "claude-test", &credential).unwrap();
    assert!(!client_stream);
    assert_eq!(oauth["stream"], true);
    assert_eq!(oauth["system"][1]["text"], "Instructions");
    assert_eq!(oauth["system"][1]["cache_control"]["type"], "ephemeral");

    let billing_header = json!({"type":"text","text":"x-anthropic-billing-header: cc_version=test"});
    for existing in [false, true] {
        let mut body = body.clone();
        let mut system = vec![billing_header.clone()];
        if existing { system.push(json!({"type":"text","text":CLAUDE_CODE_SYSTEM_PROMPT})); }
        system.push(json!({"type":"text","text":"Instructions"}));
        body.insert("system".to_owned(), json!(system));
        let (_, prepared) = prepare_claude_generate_body("claude", &body, "claude-test", &credential).unwrap();
        assert_eq!(prepared["system"][0], billing_header);
        assert_eq!(prepared["system"][1]["text"], CLAUDE_CODE_SYSTEM_PROMPT);
        assert_eq!(prepared["system"].as_array().unwrap().len(), 3);
    }
}

#[cfg(test)]
#[test]
fn malformed_native_metering_event_prevents_billing() {
    use ovload_protocol::openai::sse::SseEvent;

    let model = "claude-sonnet-4-6";
    for delta in ["message_delta", "relay.future"] {
        let mut decoder = ClaudeNativeSseDecoder::new(model);
        for (kind, data) in [
            (
                "message_start",
                json!({"message":{"id":"msg_test","model":model,
                "usage":{"input_tokens":100,"output_tokens":1}}}),
            ),
            (delta, json!({"usage":{"output_tokens":"invalid"}})),
            ("message_stop", json!({})),
        ] {
            decoder
                .observe_native_event(SseEvent {
                    event: Some(kind.into()),
                    data: data.to_string(),
                    id: None,
                    retry: None,
                })
                .unwrap();
        }
        assert!(decoder.is_finished());
        let mut facts = Vec::new();
        append_message_terminal(
            &mut facts,
            ResponseMeta::new("msg_test", model),
            None,
            decoder.native_usage(),
            None,
            None,
            Default::default(),
        );
        assert_eq!(
            facts
                .iter()
                .any(|fact| matches!(fact, GatewayEvent::CalculatedCost(_))),
            delta == "relay.future"
        );
    }
}

#[cfg(test)]
#[test]
fn native_message_preserves_json_and_charges_cache_read_and_write_tokens() {
    let raw = Bytes::from_static(br#"{
      "type":"message", "id":"msg_test", "stop_reason":"end_turn",
      "content":[{"type":"text","text":"Hi","future_field":true}], "relay_extension":[],
      "usage":{"input_tokens":100,"output_tokens":10,"cache_read_input_tokens":20,"cache_creation_input_tokens":30}
    }"#);
    let model = "claude-sonnet-4-6";
    let event = native_message_event(raw.clone(), model, None, None, Default::default()).unwrap();
    assert_eq!(event.wire_event().unwrap().raw_json_body(), Some(&raw));
    let facts = event.canonical_facts();
    assert!(
        facts
            .iter()
            .any(|fact| matches!(fact, GatewayEvent::Usage(usage)
        if usage.input_tokens == Some(150) && usage.output_tokens == Some(10)
            && usage.cached_input_tokens == Some(20) && usage.cache_write_input_tokens == Some(30)
            && usage.total_tokens == Some(160)))
    );
    assert!(
        facts
            .iter()
            .any(|fact| matches!(fact, GatewayEvent::CalculatedCost(_)))
    );
    assert!(
        facts
            .iter()
            .any(|fact| matches!(fact, GatewayEvent::TextDelta(delta) if delta.text == "Hi"))
    );
    assert!(matches!(facts.last(), Some(GatewayEvent::Completed(_))));

    let error = native_message_event(
        Bytes::from_static(br#"{"type":"error","error":{}}"#),
        model,
        None,
        None,
        Default::default(),
    )
    .unwrap_err();
    assert_eq!(error.kind(), ProviderErrorKind::Protocol);
    assert!(!error.replay_is_safe());
}

#[cfg(test)]
#[test]
fn count_tokens_success_requires_a_nonnegative_integer_and_no_error() {
    assert_eq!(
        count_tokens_input_tokens(br#"{"input_tokens":42}"#).unwrap(),
        42
    );
    assert_eq!(
        count_tokens_input_tokens(br#"{"input_tokens":0}"#).unwrap(),
        0
    );
    for body in [
        r#"{"error":{"message":"quota exhausted"}}"#,
        r#"{"input_tokens":42,"error":{}}"#,
        r#"{"input_tokens":-1}"#,
        r#"{"input_tokens":1.5}"#,
        r#"{"input_tokens":"42"}"#,
        r#"{"input_tokens":null}"#,
        r#"{"input_tokens":18446744073709551616}"#,
        "{}",
    ] {
        let error = count_tokens_input_tokens(body.as_bytes()).unwrap_err();
        assert_eq!(error.kind(), ProviderErrorKind::Protocol);
        assert_eq!(error.send_state(), UpstreamSendState::Sent);
        assert!(!error.replay_is_safe());
    }
}

struct ManagedClaudeConnection {
    provider: Arc<ClaudeProvider>,
    selected: Arc<SelectedClaudeAccount>,
    context: AttemptContext,
    model: UpstreamModelId,
    requested_service_tier: Option<String>,
}

impl UpstreamAccountConnection for ManagedClaudeConnection {
    fn account_id(&self) -> &ProviderAccountId {
        self.selected.account.id()
    }
    fn credential_revision(&self) -> CredentialRevision {
        self.selected.account.revision()
    }
    fn authentication_kind(&self) -> &str {
        self.selected.account.authentication_kind()
    }
    fn outbound_proxy(&self) -> Option<&OutboundProxy> {
        self.selected.account.outbound_proxy()
    }
    fn authorization(&self) -> Result<Vec<MiddlewareHeader>, ProviderError> {
        let headers = build_claude_headers(
            self.context.effective_oauth_os(self.selected.account.os_persona().effective_os()),
            self.context.request_profile(),
            &self.selected.credential,
            true,
        )?;
        Ok(headers
            .iter()
            .map(|(n, v)| MiddlewareHeader::new(n.as_str(), Bytes::copy_from_slice(v.as_bytes())))
            .collect())
    }
    fn calculate_cost(&self, service_tier: Option<&str>, usage: &Usage) -> Option<CalculatedCost> {
        pricing::evaluate(
            self.model.as_str(),
            usage,
            service_tier.or(self.requested_service_tier.as_deref()),
            self.context
                .pricing()
                .get(self.provider.kind.as_str())
                .and_then(|models| models.get(self.model.as_str())),
            ovload_core::metering::BillingSurchargePolicy::for_attempt(&self.context),
        )
        .map(|b| b.calculated_cost())
    }
    fn record_failure(&self, mut failure: ProviderError) -> BoxFuture<'_, ProviderError> {
        Box::pin(async move {
            if self.selected.account.authentication_kind() == "api_key" {
                failure = self
                    .selected
                    .account
                    .effective_api_retry_policy()
                    .apply_retry_intent(failure);
            }
            self.provider
                .record_failure(&self.selected.account, &failure)
                .await;
            failure
        })
    }
}

pub(crate) fn run_managed_adapter(
    provider: Arc<ClaudeProvider>,
    selected: Arc<SelectedClaudeAccount>,
    model: UpstreamModelId,
    context: AttemptContext,
    operation: Operation,
    headers: Vec<MiddlewareHeader>,
    adapter: Arc<dyn UpstreamAdapter>,
) -> Result<ProviderStream, ProviderError> {
    if !adapter.supports_authentication(selected.account.authentication_kind()) {
        return Err(
            err(ProviderErrorKind::Unsupported, UpstreamSendState::NotSent).with_retry_prohibited(),
        );
    }
    let metadata = ProviderCallMetadata::new(
        provider.kind.clone(),
        model.clone(),
        selected.account.id().clone(),
        UpstreamTransport::new(adapter.transport())
            .map_err(|_| err(ProviderErrorKind::Protocol, UpstreamSendState::NotSent))?,
    )
    .with_account_snapshot(Some(AccountHistorySnapshot::from_account(
        &selected.account,
    )))
    .with_selection_observation(selected.observation);
    let requested_service_tier = match &operation {
        Operation::Generate(generate) => generate
            .protocol_payload()
            .body()
            .get("service_tier")
            .and_then(Value::as_str)
            .map(str::to_owned),
        _ => None,
    };
    let connection = Arc::new(ManagedClaudeConnection {
        provider: Arc::clone(&provider),
        selected: Arc::clone(&selected),
        context: context.clone(),
        model,
        requested_service_tier,
    });
    let mut upstream = adapter.execute(UpstreamAdapterInvocation {
        operation,
        headers,
        context: context.clone(),
        metadata: metadata.clone(),
        account: connection,
    });
    let feedback = provider.ports.account_feedback();
    let lease = Arc::clone(&selected);
    let events = async_stream::try_stream! {
        loop {
            let next = tokio::select! {
                biased;
                _ = context.cancellation().cancelled() => Err(err(ProviderErrorKind::Cancelled, UpstreamSendState::Ambiguous)),
                _ = context.deadline().wait() => Err(err(ProviderErrorKind::Timeout, UpstreamSendState::Ambiguous)),
                next = upstream.next() => Ok(next),
            }?;
            let Some(event) = next else { break; };
            let event = event?;
            let completed = event
                .canonical_facts()
                .iter()
                .any(|f| matches!(f, GatewayEvent::Completed(_)));
            if completed {
                provider
                    .record_success(&selected.account, context.is_diagnostic_required_account())
                    .await;
            }
            yield event;
            if completed {
                break;
            }
        }
    };
    Ok(ProviderStream::new(metadata, events, lease).with_account_feedback(feedback))
}

fn elapsed_ms(started_at: Instant) -> u64 {
    u64::try_from(started_at.elapsed().as_millis()).unwrap_or(u64::MAX)
}

fn build_claude_observation(
    response: &reqwest::Response,
    headers_ms: u64,
    service_tier: Option<&str>,
) -> Result<ProviderResponseObservation, ProviderError> {
    let transport = UpstreamTransport::new("http")
        .map_err(|_| err(ProviderErrorKind::Protocol, UpstreamSendState::Sent))?;
    let version = match response.version() {
        reqwest::Version::HTTP_09 => UpstreamHttpVersion::Http09,
        reqwest::Version::HTTP_10 => UpstreamHttpVersion::Http10,
        reqwest::Version::HTTP_11 => UpstreamHttpVersion::Http11,
        reqwest::Version::HTTP_2 => UpstreamHttpVersion::Http2,
        reqwest::Version::HTTP_3 => UpstreamHttpVersion::Http3,
        _ => UpstreamHttpVersion::Unknown,
    };
    let mut observation = ProviderResponseObservation::new(transport)
        .with_status_code(response.status().as_u16())
        .with_http_version(version)
        .with_timings(ProviderResponseTimings {
            headers_ms: Some(headers_ms),
            ..ProviderResponseTimings::default()
        });
    if let Some(request_id) = ["request-id", "x-request-id"].into_iter().find_map(|name| {
        response
            .headers()
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    }) {
        observation = observation.with_request_id(OpaqueUpstreamValue::new(request_id));
    }
    if let Some(tier) = service_tier {
        observation = observation.with_service_tier_if_valid(tier.to_owned());
    }
    Ok(observation)
}

fn observe_claude_timings(
    observation: &mut ProviderResponseObservation,
    facts: &[GatewayEvent],
    started_at: Instant,
) -> bool {
    if facts.is_empty() {
        return false;
    }
    let previous = observation.timings();
    let mut timings = previous;
    let ms = elapsed_ms(started_at);
    timings.first_event_ms.get_or_insert(ms);
    for fact in facts {
        match fact {
            GatewayEvent::ReasoningDelta(delta) if !delta.text.is_empty() => {
                timings.first_reasoning_ms.get_or_insert(ms);
                timings.first_token_ms.get_or_insert(ms);
            }
            GatewayEvent::TextDelta(delta) if !delta.text.is_empty() => {
                timings.first_text_ms.get_or_insert(ms);
                timings.first_token_ms.get_or_insert(ms);
            }
            GatewayEvent::ToolCallDelta(delta) if !delta.arguments_delta.is_empty() => {
                timings.first_token_ms.get_or_insert(ms);
            }
            _ => {}
        }
    }
    if timings == previous {
        return false;
    }
    *observation = observation.clone().with_timings(timings);
    true
}

#[cfg(test)]
#[tokio::test(start_paused = true)]
async fn token_count_http_phases_enforce_cancel_and_timeout() {
    use ovload_core::lifecycle::{CancellationToken, Deadline};
    let deadline = Deadline::from_timeout(std::time::SystemTime::now(), None).unwrap();
    for state in [UpstreamSendState::Ambiguous, UpstreamSendState::Sent] {
        let cancellation = CancellationToken::new();
        let timeout_at = tokio::time::Instant::now() + Duration::from_secs(30);
        let result = http_phase(&cancellation, deadline, Some(timeout_at), state,
            std::future::pending::<Result<(), ProviderError>>()).await.unwrap_err();
        assert_eq!(result.kind(), ProviderErrorKind::Timeout);
        assert_eq!(result.send_state(), state);

        cancellation.cancel();
        let result = http_phase(&cancellation, deadline, Some(timeout_at), state,
            std::future::ready(Ok(()))).await.unwrap_err();
        assert_eq!(result.kind(), ProviderErrorKind::Cancelled);
        assert_eq!(result.send_state(), state);
    }
}
