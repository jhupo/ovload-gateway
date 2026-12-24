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
use ovload_core::metering::{CalculatedCost, Usage};
use ovload_core::operation::{Operation, RawJsonPayload};
use ovload_core::routing::UpstreamModelId;
use ovload_core::upstream::{OpaqueUpstreamValue, UpstreamSendState, UpstreamTransport};
use ovload_protocol::claude::codec::{
    ensure_prompt_cache_breakpoints, validate_count_tokens_request, validate_messages_request,
};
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
    normalize_remote_dns_proxy, sha256_hex, status_error,
};
use super::scheduler::SelectedClaudeAccount;
use super::{ClaudeCredential, ClaudeProvider, err, invalid, pricing, protocol_sent};

pub(crate) fn validate_operation(operation: &Operation) -> Result<(), ProviderError> {
    match operation {
        Operation::Generate(generate) => {
            let payload = generate.protocol_payload();
            match payload.protocol() {
                "claude" => validate_messages_request(payload.body()).map_err(|_| invalid()),
                "openai" => responses_to_messages_request(payload.body())
                    .map(|_| ())
                    .map_err(|_| invalid()),
                _ => Err(invalid()),
            }
        }
        Operation::CountTokens(req) => {
            let payload = req.payload();
            if payload.protocol() != "claude" {
                return Err(invalid());
            }
            let body: Map<String, Value> =
                serde_json::from_slice(payload.body()).map_err(|_| invalid())?;
            validate_count_tokens_request(&body).map_err(|_| invalid())
        }
        _ => Err(invalid()),
    }
}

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
        "claude" => {
            validate_messages_request(body).map_err(|_| invalid())?;
            body.clone()
        }
        "openai" => responses_to_messages_request(body).map_err(|_| invalid())?,
        _ => return Err(invalid()),
    };
    native.insert("model".to_owned(), Value::String(model.to_owned()));
    if credential.oauth.is_some() || protocol != "claude" {
        native.insert("stream".to_owned(), Value::Bool(true));
    }

    if let Some(tokens) = &credential.oauth {
        ensure_prompt_cache_breakpoints(&mut native);
        let mut system_blocks = match native.get("system") {
            Some(Value::Array(arr)) => arr.clone(),
            Some(Value::String(s)) if !s.is_empty() => vec![json!({ "type": "text", "text": s })],
            _ => Vec::new(),
        };
        let has_cli_prefix = system_blocks.first().is_some_and(|first| {
            first
                .get("text")
                .and_then(Value::as_str)
                .is_some_and(|t| t.contains("You are Claude Code"))
        });
        if !has_cli_prefix {
            system_blocks.insert(
                0,
                json!({ "type": "text", "text": CLAUDE_CODE_SYSTEM_PROMPT }),
            );
        }
        native.insert("system".to_owned(), Value::Array(system_blocks));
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
            .unwrap_or_else(uuid::Uuid::now_v7);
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
    )));
    let lease = Arc::clone(&selected);
    let feedback = provider.ports.account_feedback();

    let events = async_stream::try_stream! {
        let _capacity = provider.network_capacity.clone().try_acquire_owned().map_err(|_| {
            err(ProviderErrorKind::AccountCapacityUnavailable, UpstreamSendState::NotSent)
        })?;
        let (client_stream, mut body_map) = prepare_claude_generate_body(
            &ingress_protocol,
            &original_body,
            model.as_str(),
            &selected.credential,
        )?;
        let requested_service_tier = body_map
            .get("service_tier")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let endpoint_url = endpoint(&selected.credential, "messages")?;
        let mut outgoing_headers = build_claude_headers(
            &provider.profile,
            context.request_profile(),
            &selected.credential,
        )?;
        apply_claude_request_headers(
            &mut outgoing_headers,
            requested_betas.as_ref().and_then(Value::as_str),
            &middleware_headers,
        )?;
        if passthrough && !client_stream {
            outgoing_headers.insert(reqwest::header::ACCEPT, HeaderValue::from_static("application/json"));
        }
        if let Some(privacy) = context.privacy() {
            let mut body_val = Value::Object(body_map);
            privacy
                .apply(&mut body_val, &mut outgoing_headers, &mut None, &|| {
                    context.cancellation().is_cancelled() || context.deadline().is_elapsed()
                })
                .map_err(|_| invalid())?;
            body_map = body_val.as_object().cloned().ok_or_else(invalid)?;
        }

        let bytes = serde_json::to_vec(&body_map).map(Bytes::from).map_err(|_| invalid())?;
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
            selected.account.id().clone(),
        ) {
            prepared = pipeline.prepare(prepared).await?;
        }
        let final_headers = prepared.header_map()?;
        let OutboundTarget::Http { method, uri } = prepared.target else {
            Err(invalid())?;
            unreachable!();
        };
        let url = Url::parse(&uri.to_string()).map_err(|_| invalid())?;
        if url.origin() != endpoint_url.origin() {
            Err(err(ProviderErrorKind::RequestPolicyDenied, UpstreamSendState::NotSent)
                .with_retry_prohibited())?;
        }
        let client = account_client(&selected.account, &url).await?;
        let mut req = reqwest::Request::new(method, url);
        *req.headers_mut() = final_headers;
        *req.body_mut() = Some(prepared.body.into());

        context.revalidate_model_key().await?;
        if context.cancellation().is_cancelled() {
            Err(err(ProviderErrorKind::Cancelled, UpstreamSendState::NotSent))?;
        }
        let response = tokio::select! {
            biased;
            _ = context.cancellation().cancelled() => Err(err(ProviderErrorKind::Cancelled, UpstreamSendState::Ambiguous)),
            _ = context.deadline().wait() => Err(err(ProviderErrorKind::Timeout, UpstreamSendState::Ambiguous)),
            resp = client.execute(req) => resp.map_err(|f| err(
                if f.is_timeout() { ProviderErrorKind::Timeout } else { ProviderErrorKind::Transport },
                if f.is_connect() { UpstreamSendState::NotSent } else { UpstreamSendState::Ambiguous },
            )),
        }?;
        let mut observation = build_claude_observation(
            &response,
            elapsed_ms(context.timing_started_at()),
            requested_service_tier.as_deref(),
        )?;
        yield ProviderEvent::observation(observation.clone());
        if !response.status().is_success() {
            let failure = status_error(response).await;
            provider.record_failure(&selected.account, &failure).await;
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
            )?;
            if observe_claude_timings(&mut observation, event.canonical_facts(), context.timing_started_at()) {
                yield ProviderEvent::observation(observation.clone());
            }
            provider.record_success(&selected.account, context.is_diagnostic_required_account()).await;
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
        let mut responses_sse = SseEventDecoder::default();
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
                    );
                }

                if observe_claude_timings(&mut observation, &facts, context.timing_started_at()) {
                    yield ProviderEvent::observation(observation.clone());
                }

                if let Some(wire) = wire {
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
                                    &selected.account,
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
                                    &selected.account,
                                    context.is_diagnostic_required_account(),
                                )
                                .await;
                        }
                        yield ProviderEvent::canonical_with_wire(facts, wire);
                        if ev.is_terminal {
                            break;
                        }
                    }
                } else if let Some(ref mut translator) = responses_translator {
                    let wire_bytes = translator.push(&ev).map_err(|_| protocol_sent())?;
                    let frames = responses_sse.push(&wire_bytes).map_err(|_| protocol_sent())?;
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
                            yield ProviderEvent::canonical_with_wire(facts.clone(), wire);
                        } else {
                            yield ProviderEvent::wire(wire);
                        }
                    }
                    if ev.is_terminal {
                        provider
                            .record_success(
                                &selected.account,
                                context.is_diagnostic_required_account(),
                            )
                            .await;
                        break;
                    }
                }
            }
            if passthrough && (claude_decoder.is_finished() || chunk.is_none()) {
                claude_decoder.finish().map_err(|_| protocol_sent())?;
                provider.record_success(&selected.account, context.is_diagnostic_required_account()).await;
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
            && let Some(cost) = pricing::evaluate(model, &usage, service_tier, explicit_pricing)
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
    )));
    let lease = Arc::clone(&selected);
    let feedback = provider.ports.account_feedback();
    let events = async_stream::try_stream! {
        let _capacity = provider.network_capacity.clone().try_acquire_owned().map_err(|_| {
            err(ProviderErrorKind::AccountCapacityUnavailable, UpstreamSendState::NotSent)
        })?;
        let mut body: Map<String, Value> =
            serde_json::from_slice(payload.body()).map_err(|_| invalid())?;
        validate_count_tokens_request(&body).map_err(|_| invalid())?;
        body.insert("model".to_owned(), Value::String(model.as_str().to_owned()));
        let endpoint_url = endpoint(&selected.credential, "messages/count_tokens")?;
        let mut outgoing_headers = build_claude_headers(
            &provider.profile,
            context.request_profile(),
            &selected.credential,
        )?;
        outgoing_headers.insert(reqwest::header::ACCEPT, HeaderValue::from_static("application/json"));
        apply_claude_request_headers(
            &mut outgoing_headers,
            payload.context().get(ANTHROPIC_BETA_HEADER).and_then(Value::as_str),
            &middleware_headers,
        )?;
        let client = account_client(&selected.account, &endpoint_url).await?;
        let final_bytes = serde_json::to_vec(&body).map_err(|_| invalid())?;
        let mut req = reqwest::Request::new(reqwest::Method::POST, endpoint_url);
        *req.headers_mut() = outgoing_headers;
        *req.body_mut() = Some(final_bytes.into());
        context.revalidate_model_key().await?;
        let response = client.execute(req).await.map_err(|f| err(
            ProviderErrorKind::Transport,
            if f.is_connect() { UpstreamSendState::NotSent } else { UpstreamSendState::Ambiguous },
        ))?;
        let observation =
            build_claude_observation(&response, elapsed_ms(context.timing_started_at()), None)?;
        yield ProviderEvent::observation(observation);
        if !response.status().is_success() {
            let failure = status_error(response).await;
            provider.record_failure(&selected.account, &failure).await;
            Err(failure)?;
            return;
        }
        let bytes = bounded_body(response, 512 * 1024).await?;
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
            .record_success(&selected.account, context.is_diagnostic_required_account())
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
        project: None,
        subject: "test-subject".into(),
        email: None,
    });
    let (client_stream, oauth) =
        prepare_claude_generate_body("claude", body, "claude-test", &credential).unwrap();
    assert!(!client_stream);
    assert_eq!(oauth["stream"], true);
    assert_eq!(oauth["system"][1]["text"], "Instructions");
    assert_eq!(oauth["system"][1]["cache_control"]["type"], "ephemeral");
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
    let event = native_message_event(raw.clone(), model, None, None).unwrap();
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
        let _ = normalize_remote_dns_proxy;
        self.selected.account.outbound_proxy()
    }
    fn authorization(&self) -> Result<Vec<MiddlewareHeader>, ProviderError> {
        let headers = build_claude_headers(
            &self.provider.profile,
            self.context.request_profile(),
            &self.selected.credential,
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
        )
        .map(|b| b.calculated_cost())
    }
    fn record_failure(&self, failure: ProviderError) -> BoxFuture<'_, ProviderError> {
        Box::pin(async move {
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
    )));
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
