//! 冷流 `ProviderStream` 执行器：直连真 H2 指纹池 / 代理出口隔离、Tier A 沙箱回退、Tier B 模型组冷却与 403 CAS 落库

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use bytes::Bytes;
use futures::StreamExt;
use ovload_core::{
    account::AccountHistorySnapshot,
    engine::{
        AttemptContext,
        middleware::MiddlewareHeader,
        provider::{ProviderCallMetadata, ProviderStream},
    },
    error::{ProviderError, ProviderErrorKind},
    event::{
        ContentItem, ContentKind, FinishReason, GatewayEvent, ProtocolWireEvent, ProviderEvent,
        ProviderResponseObservation, ProviderResponseTimings, ReasoningDelta, ResponseMeta,
        TextDelta, ToolCallDelta, UpstreamHttpVersion,
    },
    operation::Operation,
    provider_ports::{
        GeminiAccountMetadataRecord, ProviderCooldownScope, ProviderScopedCooldown,
    },
    routing::UpstreamModelId,
    upstream::{OpaqueUpstreamValue, UpstreamSendState, UpstreamTransport},
};
use ovload_protocol::gemini::{
    BoundedGenerateContentStreamDecoder, DecodedGeminiChunk, GenerateContentPayload,
    StreamTerminalUsage, chat_completions, messages, responses,
};

use crate::credential::onboarding::resolve_or_onboard_project;
use crate::credential::scheduler::SelectedGeminiAccount;
use crate::telemetry::queue::TelemetrySample;
use crate::transport::billing::{billing_breakdown_with_override, usage_from_metadata};
use crate::transport::catalog::resolve_model_group;
use crate::transport::envelope::{build_transient_send_headers, rewrite_request};
use crate::transport::error_classification::{
    GeminiFailureDisposition, classify_upstream_failure,
};
use crate::transport::h2_fingerprint::{EndpointOrigin, H2PoolKey};
use crate::transport::signature::compute_session_text_digest;
use secrecy::ExposeSecret;

use super::GeminiProvider;

enum UpstreamBodyStream {
    H2(h2::RecvStream),
    Reqwest(std::pin::Pin<Box<dyn futures::Stream<Item = Result<Bytes, reqwest::Error>> + Send>>),
}

impl UpstreamBodyStream {
    async fn next_chunk(&mut self) -> Option<Result<Bytes, ProviderError>> {
        match self {
            Self::H2(recv) => match recv.data().await {
                Some(Ok(chunk)) => {
                    let _ = recv.flow_control().release_capacity(chunk.len());
                    Some(Ok(chunk))
                }
                Some(Err(_)) => Some(Err(ProviderError::new(
                    ProviderErrorKind::Transport,
                    UpstreamSendState::Sent,
                ))),
                None => None,
            },
            Self::Reqwest(stream) => match stream.next().await {
                Some(Ok(chunk)) => Some(Ok(chunk)),
                Some(Err(_)) => Some(Err(ProviderError::new(
                    ProviderErrorKind::Transport,
                    UpstreamSendState::Sent,
                ))),
                None => None,
            },
        }
    }

    async fn collect_error_bytes(&mut self) -> Vec<u8> {
        let mut buf = Vec::new();
        while let Some(Ok(chunk)) = self.next_chunk().await {
            if buf.len().saturating_add(chunk.len()) > 65_536 {
                break;
            }
            buf.extend_from_slice(&chunk);
        }
        buf
    }
}

/// 构造惰性冷流：在 `AttemptCoordinator` 首次 `poll_next` 前零网络 I/O、零后台 spawn
pub fn stream_attempt(
    provider: Arc<GeminiProvider>,
    selected: Arc<SelectedGeminiAccount>,
    model: UpstreamModelId,
    context: AttemptContext,
    operation: Operation,
    middleware_headers: Vec<MiddlewareHeader>,
) -> Result<ProviderStream, ProviderError> {
    let metadata = ProviderCallMetadata::new(
        provider.kind().clone(),
        model.clone(),
        selected.account.id().clone(),
        UpstreamTransport::new("http").map_err(|_| {
            ProviderError::new(ProviderErrorKind::Protocol, UpstreamSendState::NotSent)
        })?,
    )
    .with_account_snapshot(Some(AccountHistorySnapshot::from_account(
        &selected.account,
    )));

    let lease = Arc::clone(&selected);
    let feedback = provider.ports().account_feedback();
    let events = async_stream::try_stream! {
        let started_at = Instant::now();
        let requested_effort = extract_requested_effort(&operation);
        let resolved_model = provider.resolve_upstream_model(
            selected.account.id(),
            model.as_str(),
            requested_effort.as_deref(),
        );
        let payload = operation_to_generate_content(&operation, &resolved_model)?;
        let (mut active_account, mut active_envelope) = match provider
            .refresh_oauth_if_needed(selected.account.clone(), false)
            .await
        {
            Ok(pair) => pair,
            Err(err) if err.kind() == ProviderErrorKind::Unauthorized => {
                Err(err)?;
                unreachable!();
            }
            Err(_) => (selected.account.clone(), selected.envelope.clone()),
        };
        let access_secret = active_envelope.access_secret();
        let proxy_url = active_account
            .outbound_proxy()
            .map(|p| p.expose_url().to_owned());
        let client = provider
            .transport()
            .build_account_reqwest_client(proxy_url.as_deref())
            .map_err(|_| ProviderError::new(ProviderErrorKind::Transport, UpstreamSendState::NotSent))?;

        let project_id = resolve_or_onboard_project(
            &client,
            &provider.config().sandbox_origin,
            active_envelope.channel_kind,
            &access_secret,
            active_envelope.cloudaicompanion_project.as_deref(),
        )
        .await
        .map_err(|_| {
            ProviderError::new(
                ProviderErrorKind::ProviderInfrastructureUnavailable,
                UpstreamSendState::NotSent,
            )
        })?;

        if let Some(meta_port) = provider.ports().gemini_metadata() {
            let _ = meta_port
                .upsert_fenced(
                    GeminiAccountMetadataRecord {
                        account_id: active_account.id().clone(),
                        channel_kind: active_envelope.channel_kind.as_str().to_owned(),
                        cloudaicompanion_project: Some(project_id.clone()),
                        onboarding_state: "active".to_owned(),
                        google_one_ai_credits_available: active_envelope.google_one_ai_credits_available,
                        google_one_ai_credit_balance: None,
                        action_required_verify_url: None,
                    },
                    active_account.revision(),
                )
                .await;
        }

        let session_id = context.request_id().to_owned();
        let enable_credits = provider.config().enable_google_one_ai_credits
            && active_envelope.google_one_ai_credits_available;
        let sig_port = provider.ports().thought_signatures();
        let wire_req = rewrite_request(
            payload,
            active_envelope.channel_kind,
            &project_id,
            session_id.as_str(),
            true,
            enable_credits,
            sig_port.as_deref(),
        )
        .await
        .map_err(|_| ProviderError::new(ProviderErrorKind::InvalidRequest, UpstreamSendState::NotSent))?;

        let mut headers = build_transient_send_headers(
            active_envelope.channel_kind,
            &access_secret,
            &resolved_model,
        )
        .map_err(|_| ProviderError::new(ProviderErrorKind::Unauthorized, UpstreamSendState::NotSent))?;
        for extra in &middleware_headers {
            if let (Ok(name), Ok(val)) = (
                http::header::HeaderName::from_bytes(extra.name().as_bytes()),
                http::header::HeaderValue::from_bytes(extra.value()),
            ) {
                headers.insert(name, val);
            }
        }
        let mut final_body = wire_req.body_bytes.clone();
        if let Some(privacy) = context.privacy()
            && let Ok(mut body_json) = serde_json::from_slice::<serde_json::Value>(&final_body)
        {
            privacy
                .apply(&mut body_json, &mut headers, &mut None, &|| {
                    context.cancellation().is_cancelled() || context.deadline().is_elapsed()
                })
                .map_err(|_| ProviderError::new(ProviderErrorKind::RequestPolicyDenied, UpstreamSendState::NotSent))?;
            if let Ok(re_encoded) = serde_json::to_vec(&body_json) {
                final_body = Bytes::from(re_encoded);
            }
        }

        let (status, http_version, upstream_request_id, mut body_stream) = {
            let mut attempt = 0u8;
            loop {
                context.revalidate_model_key().await?;
                let (mut st, mut ver, mut req_id, mut stream) = dispatch_single_origin(
                    &provider,
                    &active_account,
                    active_envelope.channel_kind,
                    &client,
                    proxy_url.as_deref(),
                    EndpointOrigin::SandboxCloudCodePa,
                    &provider.config().sandbox_origin,
                    wire_req.endpoint_path,
                    headers.clone(),
                    final_body.clone(),
                )
                .await?;

                // Tier A: 502/503/504 auto-fallback to production cloudcode-pa.googleapis.com
                if matches!(st, 502..=504) {
                    context.revalidate_model_key().await?;
                    (st, ver, req_id, stream) = dispatch_single_origin(
                        &provider,
                        &active_account,
                        active_envelope.channel_kind,
                        &client,
                        proxy_url.as_deref(),
                        EndpointOrigin::ProdCloudCodePa,
                        &provider.config().production_origin,
                        wire_req.endpoint_path,
                        headers.clone(),
                        final_body.clone(),
                    )
                    .await?;
                }

                if st == 401 && attempt == 0 && active_account.authentication_kind() == "oauth" {
                    let err_bytes = stream.collect_error_bytes().await;
                    if matches!(
                        classify_upstream_failure(st, &err_bytes),
                        GeminiFailureDisposition::RefreshOAuthOnce
                    ) {
                        let (refreshed_account, refreshed_env) = provider
                            .refresh_oauth_if_needed(active_account.clone(), true)
                            .await?;
                        active_account = refreshed_account;
                        active_envelope = refreshed_env;
                        let bearer = format!(
                            "Bearer {}",
                            active_envelope.access_secret().expose_secret()
                        );
                        let auth_val = http::header::HeaderValue::from_str(&bearer).map_err(|_| {
                            ProviderError::new(
                                ProviderErrorKind::Unauthorized,
                                UpstreamSendState::NotSent,
                            )
                        })?;
                        headers.insert(http::header::AUTHORIZATION, auth_val);
                        attempt = 1;
                        continue;
                    }
                    Err(ProviderError::new(
                        ProviderErrorKind::Unauthorized,
                        UpstreamSendState::NotSent,
                    ))?;
                }

                break (st, ver, req_id, stream);
            }
        };

        let headers_ms = elapsed_ms(context.timing_started_at());
        let transport = UpstreamTransport::new("http").map_err(|_| {
            ProviderError::new(ProviderErrorKind::Protocol, UpstreamSendState::Sent)
        })?;
        let mut observation = ProviderResponseObservation::new(transport)
            .with_status_code(status)
            .with_http_version(http_version)
            .with_timings(ProviderResponseTimings {
                headers_ms: Some(headers_ms),
                ..ProviderResponseTimings::default()
            });
        if let Some(request_id) = upstream_request_id {
            observation = observation.with_request_id(OpaqueUpstreamValue::new(request_id));
        }
        yield ProviderEvent::observation(observation.clone());

        if !(200..300).contains(&status) {
            let err_bytes = body_stream.collect_error_bytes().await;
            let disposition = classify_upstream_failure(status, &err_bytes);
            match disposition {
                GeminiFailureDisposition::ModelGroupRateLimited { cooldown, .. } => {
                    let scope = ProviderCooldownScope::model_group(resolve_model_group(model.as_str()));
                    let until = SystemTime::now() + cooldown;
                    let _ = provider
                        .ports()
                        .cooldowns()
                        .put_scoped_if_later(ProviderScopedCooldown::new(
                            active_account.id().clone(),
                            active_account.revision(),
                            scope,
                            until,
                        ))
                        .await;
                    Err(ProviderError::new(ProviderErrorKind::RateLimited, UpstreamSendState::NotSent))?;
                }
                GeminiFailureDisposition::ThoughtSignatureCorrupted => {
                    if let Some(port) = sig_port.as_deref() {
                        let _ = port.evict_corrupted_signatures(&wire_req.injected_signature_keys).await;
                    }
                    Err(ProviderError::new(ProviderErrorKind::InvalidRequest, UpstreamSendState::NotSent))?;
                }
                GeminiFailureDisposition::RefreshOAuthOnce => {
                    Err(ProviderError::new(ProviderErrorKind::Unauthorized, UpstreamSendState::NotSent))?;
                }
                GeminiFailureDisposition::AccountActionRequired { verify_url } => {
                    if let Some(meta_port) = provider.ports().gemini_metadata() {
                        let _ = meta_port
                            .record_action_required(
                                active_account.id(),
                                active_account.revision(),
                                verify_url.as_deref(),
                            )
                            .await;
                    }
                    Err(ProviderError::new(ProviderErrorKind::PermissionDenied, UpstreamSendState::NotSent))?;
                }
                GeminiFailureDisposition::SameAccountProdFallback => {
                    Err(ProviderError::new(ProviderErrorKind::Unavailable, UpstreamSendState::NotSent))?;
                }
                GeminiFailureDisposition::TerminalUpstreamError { .. } => {
                    Err(ProviderError::new(ProviderErrorKind::Protocol, UpstreamSendState::NotSent))?;
                }
            }
        }

        let explicit_pricing = context
            .pricing()
            .get(provider.kind().as_str())
            .and_then(|models| {
                models
                    .get(model.as_str())
                    .or_else(|| models.get(resolved_model.as_str()))
            });
        let mut decoder = BoundedGenerateContentStreamDecoder::default();
        let mut canonical_state = GeminiCanonicalState::new(model.as_str(), &resolved_model);
        let mut response_bytes_total: u64 = 0;
        let mut first_byte_ms: Option<u64> = None;

        while let Some(next_chunk) = body_stream.next_chunk().await {
            let chunk = next_chunk?;
            if first_byte_ms.is_none() {
                first_byte_ms = Some(started_at.elapsed().as_millis() as u64);
            }
            response_bytes_total = response_bytes_total.saturating_add(chunk.len() as u64);
            let decoded_frames = decoder.push(&chunk).map_err(|_| {
                ProviderError::new(ProviderErrorKind::Protocol, UpstreamSendState::Sent)
            })?;
            for frame in decoded_frames {
                if let Some(port) = sig_port.as_deref() {
                    let ttl = Duration::from_secs(provider.config().thought_signature_ttl_seconds);
                    for sig in &frame.captured_signatures {
                        let digest = sig
                            .thought_text
                            .as_deref()
                            .map(|t| compute_session_text_digest(session_id.as_str(), t));
                        let _ = port
                            .store_signature(
                                sig.tool_call_id.as_deref(),
                                digest.as_deref(),
                                &sig.signature,
                                ttl,
                            )
                            .await;
                    }
                }
                let facts = canonical_state.project_frame(&frame);
                if observe_gemini_timings(&mut observation, &facts, context.timing_started_at()) {
                    yield ProviderEvent::observation(observation.clone());
                }
                if let Some(raw_payload) = frame.raw_payload
                    && let Ok(wire) = ProtocolWireEvent::json("gemini", None, raw_payload)
                {
                    if facts.is_empty() {
                        yield ProviderEvent::wire(wire);
                    } else {
                        yield ProviderEvent::canonical_with_wire(facts, wire);
                    }
                } else if let Some(event) = canonical_batch(facts) {
                    yield event;
                }
            }
        }

        let (trailing, terminal_usage) = decoder.finish().map_err(|_| {
            ProviderError::new(ProviderErrorKind::Protocol, UpstreamSendState::Sent)
        })?;
        if let Some(frame) = trailing {
            let facts = canonical_state.project_frame(&frame);
            if observe_gemini_timings(&mut observation, &facts, context.timing_started_at()) {
                yield ProviderEvent::observation(observation.clone());
            }
            if let Some(raw_payload) = frame.raw_payload
                && let Ok(wire) = ProtocolWireEvent::json("gemini", None, raw_payload)
            {
                if facts.is_empty() {
                    yield ProviderEvent::wire(wire);
                } else {
                    yield ProviderEvent::canonical_with_wire(facts, wire);
                }
            } else if let Some(event) = canonical_batch(facts) {
                yield event;
            }
        }

        let mut final_timings = observation.timings();
        final_timings.upstream_response_ms = Some(elapsed_ms(started_at));
        observation = observation.with_timings(final_timings);
        yield ProviderEvent::observation(observation);

        let terminal_facts = canonical_state.finish(&terminal_usage, explicit_pricing);
        if let Some(event) = canonical_batch(terminal_facts) {
            yield event;
        }

        if provider.config().enable_telemetry {
            provider.telemetry_queue().try_record(TelemetrySample {
                account_id: active_account.id().clone(),
                account_revision: active_account.revision(),
                channel_kind: active_envelope.channel_kind,
                ephemeral_session_uuid: uuid::Uuid::now_v7(),
                model_id: model.as_str().to_owned(),
                http_status: status,
                request_body_bytes: wire_req.redacted.body_bytes_len as u64,
                response_body_bytes: response_bytes_total,
                ttfb_ms: first_byte_ms.unwrap_or(0),
                total_duration_ms: started_at.elapsed().as_millis() as u64,
                observed_at_ms: chrono::Utc::now().timestamp_millis(),
            });
        }
    };

    Ok(ProviderStream::new(metadata, events, lease).with_account_feedback(feedback))
}

#[expect(clippy::too_many_arguments)]
async fn dispatch_single_origin(
    provider: &GeminiProvider,
    account: &ovload_core::account::ProviderAccount,
    channel_kind: crate::credential::model::GeminiChannelKind,
    reqwest_client: &reqwest::Client,
    proxy_url: Option<&str>,
    origin_kind: EndpointOrigin,
    origin_url: &str,
    path_and_query: &str,
    headers: http::HeaderMap,
    body: Bytes,
) -> Result<(u16, UpstreamHttpVersion, Option<String>, UpstreamBodyStream), ProviderError> {
    if proxy_url.is_none() {
        let pool_key = H2PoolKey::new(account.id().clone(), None, channel_kind, origin_kind);
        let resp = provider
            .transport()
            .send_direct_h2_post(pool_key, origin_url, path_and_query, headers, body)
            .await
            .map_err(|_| {
                ProviderError::new(ProviderErrorKind::Transport, UpstreamSendState::NotSent)
            })?;
        let status = resp.status().as_u16();
        let request_id = extract_request_id(resp.headers());
        return Ok((
            status,
            UpstreamHttpVersion::Http2,
            request_id,
            UpstreamBodyStream::H2(resp.into_body()),
        ));
    }

    let full_url = format!("{origin_url}{path_and_query}");
    let resp = reqwest_client
        .post(&full_url)
        .headers(headers)
        .body(body)
        .send()
        .await
        .map_err(|_| {
            ProviderError::new(ProviderErrorKind::Transport, UpstreamSendState::NotSent)
        })?;
    let status = resp.status().as_u16();
    let http_version = map_http_version(resp.version());
    let request_id = extract_request_id(resp.headers());
    Ok((
        status,
        http_version,
        request_id,
        UpstreamBodyStream::Reqwest(Box::pin(resp.bytes_stream())),
    ))
}

struct GeminiCanonicalState {
    model: String,
    resolved_model: String,
    response_id: String,
    started: bool,
    added_contents: BTreeSet<u32>,
    finish_reason: FinishReason,
    next_tool_index: u32,
}

impl GeminiCanonicalState {
    fn new(model: &str, resolved_model: &str) -> Self {
        Self {
            model: model.to_owned(),
            resolved_model: resolved_model.to_owned(),
            response_id: format!("gem_{}", uuid::Uuid::now_v7().simple()),
            started: false,
            added_contents: BTreeSet::new(),
            finish_reason: FinishReason::Stop,
            next_tool_index: 2,
        }
    }

    fn ensure_started(&mut self, facts: &mut Vec<GatewayEvent>) {
        if !self.started {
            self.started = true;
            facts.push(GatewayEvent::Started(ResponseMeta::new(
                &self.response_id,
                &self.model,
            )));
        }
    }

    fn ensure_content(&mut self, index: u32, kind: ContentKind, facts: &mut Vec<GatewayEvent>) {
        if self.added_contents.insert(index) {
            facts.push(GatewayEvent::ContentAdded(ContentItem::new(index, kind)));
        }
    }

    fn project_frame(&mut self, frame: &DecodedGeminiChunk) -> Vec<GatewayEvent> {
        let mut facts = Vec::new();
        if !self.started
            && let Some(id) = frame
                .raw_payload
                .as_ref()
                .and_then(|v| v.get("responseId"))
                .and_then(serde_json::Value::as_str)
                .filter(|s| !s.is_empty())
        {
            self.response_id = id.to_owned();
        }
        if let Some(reason) = frame.finish_reason.as_deref() {
            self.finish_reason = match reason {
                "MAX_TOKENS" => FinishReason::Length,
                "SAFETY" | "RECITATION" | "BLOCKLIST" | "PROHIBITED_CONTENT" | "SPII" => {
                    FinishReason::ContentFilter
                }
                _ => FinishReason::Stop,
            };
        }
        for thought in &frame.thinking_deltas {
            if thought.is_empty() {
                continue;
            }
            self.ensure_started(&mut facts);
            self.ensure_content(0, ContentKind::Reasoning, &mut facts);
            facts.push(GatewayEvent::ReasoningDelta(ReasoningDelta {
                content_index: 0,
                text: thought.clone(),
            }));
        }
        for text in &frame.text_deltas {
            if text.is_empty() {
                continue;
            }
            self.ensure_started(&mut facts);
            self.ensure_content(1, ContentKind::Text, &mut facts);
            facts.push(GatewayEvent::TextDelta(TextDelta {
                content_index: 1,
                text: text.clone(),
            }));
        }
        for call in &frame.function_calls {
            self.ensure_started(&mut facts);
            let idx = self.next_tool_index;
            self.next_tool_index = self.next_tool_index.saturating_add(1);
            self.ensure_content(idx, ContentKind::ToolCall, &mut facts);
            let call_id = call
                .id
                .clone()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("call_{}", uuid::Uuid::now_v7().simple()));
            let args = serde_json::to_string(&call.args).unwrap_or_else(|_| "{}".to_owned());
            self.finish_reason = FinishReason::ToolCall;
            facts.push(GatewayEvent::ToolCallDelta(ToolCallDelta {
                content_index: idx,
                call_id,
                name: Some(call.name.clone()),
                arguments_delta: args,
            }));
        }
        facts
    }

    fn finish(
        &mut self,
        terminal_usage: &StreamTerminalUsage,
        explicit_pricing: Option<&ovload_core::metering::ModelPriceOverride>,
    ) -> Vec<GatewayEvent> {
        let mut facts = Vec::new();
        self.ensure_started(&mut facts);
        if let StreamTerminalUsage::Observed(metadata) = terminal_usage {
            let usage = usage_from_metadata(metadata);
            if let Some(cost) =
                billing_breakdown_with_override(&self.model, &usage, None, explicit_pricing)
                    .or_else(|| {
                        billing_breakdown_with_override(
                            &self.resolved_model,
                            &usage,
                            None,
                            explicit_pricing,
                        )
                    })
            {
                facts.push(GatewayEvent::CalculatedCost(cost.calculated_cost()));
            }
            facts.push(GatewayEvent::Usage(usage));
        }
        facts.push(GatewayEvent::Completed(
            ResponseMeta::new(&self.response_id, &self.model)
                .with_finish_reason(self.finish_reason),
        ));
        facts
    }
}

fn canonical_batch(facts: Vec<GatewayEvent>) -> Option<ProviderEvent> {
    let mut iter = facts.into_iter();
    let first = iter.next()?;
    Some(iter.fold(ProviderEvent::canonical(first), ProviderEvent::with_fact))
}

fn elapsed_ms(started_at: Instant) -> u64 {
    u64::try_from(started_at.elapsed().as_millis()).unwrap_or(u64::MAX)
}

fn observe_gemini_timings(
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

fn extract_request_id(headers: &http::HeaderMap) -> Option<String> {
    ["x-request-id", "x-guploader-uploadid", "x-goog-request-id"]
        .into_iter()
        .find_map(|name| {
            headers
                .get(name)
                .and_then(|v| v.to_str().ok())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        })
}

fn map_http_version(version: http::Version) -> UpstreamHttpVersion {
    match version {
        http::Version::HTTP_09 => UpstreamHttpVersion::Http09,
        http::Version::HTTP_10 => UpstreamHttpVersion::Http10,
        http::Version::HTTP_11 => UpstreamHttpVersion::Http11,
        http::Version::HTTP_2 => UpstreamHttpVersion::Http2,
        http::Version::HTTP_3 => UpstreamHttpVersion::Http3,
        _ => UpstreamHttpVersion::Unknown,
    }
}

fn extract_requested_effort(operation: &Operation) -> Option<String> {
    let Operation::Generate(req) = operation else {
        return None;
    };
    let body = req.protocol_payload().body();
    body.get("reasoning")
        .and_then(|r| r.get("effort"))
        .and_then(serde_json::Value::as_str)
        .or_else(|| {
            body.get("generationConfig")
                .and_then(|g| g.get("thinkingConfig"))
                .and_then(|t| t.get("thinkingLevel"))
                .and_then(serde_json::Value::as_str)
        })
        .or_else(|| body.get("reasoning_effort").and_then(serde_json::Value::as_str))
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
}

fn operation_to_generate_content(
    operation: &Operation,
    model: &str,
) -> Result<GenerateContentPayload, ProviderError> {
    let Operation::Generate(req) = operation else {
        return Err(ProviderError::new(
            ProviderErrorKind::InvalidRequest,
            UpstreamSendState::NotSent,
        ));
    };
    let raw_value = serde_json::Value::Object(req.protocol_payload().body().clone());
    let mut payload = if raw_value.get("contents").is_some() {
        serde_json::from_value::<GenerateContentPayload>(raw_value).map_err(|_| {
            ProviderError::new(ProviderErrorKind::InvalidRequest, UpstreamSendState::NotSent)
        })?
    } else if raw_value.get("input").is_some() {
        responses::request_to_generate_content(&raw_value).map_err(|_| {
            ProviderError::new(ProviderErrorKind::InvalidRequest, UpstreamSendState::NotSent)
        })?
    } else if raw_value.get("system").is_some() || raw_value.get("anthropic_version").is_some() {
        messages::request_to_generate_content(&raw_value).map_err(|_| {
            ProviderError::new(ProviderErrorKind::InvalidRequest, UpstreamSendState::NotSent)
        })?
    } else {
        chat_completions::request_to_generate_content(&raw_value).map_err(|_| {
            ProviderError::new(ProviderErrorKind::InvalidRequest, UpstreamSendState::NotSent)
        })?
    };
    payload.model = model.to_owned();
    Ok(payload)
}
