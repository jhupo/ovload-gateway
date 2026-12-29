//! xAI inference and compaction stream execution and completion validation.

use super::*;

pub(super) struct GrokStreamAttempt {
    pub(super) wire_profile: XaiWireProfileState,
    pub(super) credential_recovery: Arc<dyn GrokCredentialRecovery>,
    pub(super) responses_url: Url,
    pub(super) request: GrokResponsesRequest,
    pub(super) middleware_headers: Vec<MiddlewareHeader>,
    pub(super) upstream_model: UpstreamModelId,
    pub(super) context: AttemptContext,
    pub(super) session: Arc<SelectedGrokSession>,
    pub(super) session_capture: Option<GrokSessionCapture>,
    pub(super) reasoning_replay_capture: Option<GrokReasoningReplayCapture>,
}

pub(super) struct GrokCompactionStreamAttempt {
    pub(super) wire_profile: XaiWireProfileState,
    pub(super) credential_recovery: Arc<dyn GrokCredentialRecovery>,
    pub(super) responses_url: Url,
    pub(super) request: GrokCompactionRequest,
    pub(super) middleware_headers: Vec<MiddlewareHeader>,
    pub(super) upstream_model: UpstreamModelId,
    pub(super) upstream_session_id: Option<String>,
    pub(super) context: AttemptContext,
    pub(super) session: Arc<SelectedGrokSession>,
    pub(super) reasoning_replay: GrokReasoningReplay,
    pub(super) reasoning_replay_key: Option<GrokReasoningReplayKey>,
}

// Structural events mark first event time but do not count as first semantic output.
pub(crate) fn observe_output_timings(
    observation: &mut ProviderResponseObservation,
    events: &[ProviderEvent],
    started_at: Instant,
) -> bool {
    if events.is_empty() {
        return false;
    }
    let previous = observation.timings();
    let mut timings = previous;
    let elapsed_ms = crate::transport::network::elapsed_millis(started_at.elapsed());
    timings.first_event_ms.get_or_insert(elapsed_ms);
    for event in events.iter().flat_map(ProviderEvent::canonical_facts) {
        match event {
            GatewayEvent::ReasoningDelta(delta) if !delta.text.is_empty() => {
                timings.first_reasoning_ms.get_or_insert(elapsed_ms);
                timings.first_token_ms.get_or_insert(elapsed_ms);
            }
            GatewayEvent::TextDelta(delta) if !delta.text.is_empty() => {
                timings.first_text_ms.get_or_insert(elapsed_ms);
                timings.first_token_ms.get_or_insert(elapsed_ms);
            }
            GatewayEvent::ToolCallDelta(delta) if !delta.arguments_delta.is_empty() => {
                timings.first_token_ms.get_or_insert(elapsed_ms);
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

fn append_middleware_grok_headers(
    target: &mut Vec<crate::transport::GrokHeader>,
    headers: &[MiddlewareHeader],
) -> Result<(), ProviderError> {
    let mut replaced = std::collections::HashSet::new();
    for header in headers {
        if replaced.insert(header.name().to_ascii_lowercase()) {
            target.retain(|existing| !existing.name().eq_ignore_ascii_case(header.name()));
        }
        let value = std::str::from_utf8(header.value())
            .map_err(|_| provider_error(ProviderErrorKind::Protocol, UpstreamSendState::NotSent))?;
        // Middleware can set arbitrary headers; redact values from debug output.
        target.push(crate::transport::GrokHeader::sensitive(
            header.name().to_owned(),
            crate::SecretValue::new(value),
        ));
    }
    Ok(())
}

struct GrokRequestEgress<'a> {
    profile: &'a XaiWireProfileState,
    credential_recovery: &'a dyn GrokCredentialRecovery,
    url: &'a Url,
    middleware_headers: &'a [MiddlewareHeader],
    model: &'a UpstreamModelId,
    session_id: Option<&'a str>,
    context: &'a AttemptContext,
    session: &'a SelectedGrokSession,
}

enum GrokRetryRequest<'a> {
    Responses(&'a mut GrokResponsesRequest),
    Compaction(&'a mut GrokCompactionRequest),
}

/// Count user messages in the final Responses input, including the appended compaction prompt.
fn user_turn_index(body: &serde_json::Map<String, serde_json::Value>) -> u32 {
    let turns = body
        .get("input")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter(|item| {
            item.get("role").and_then(serde_json::Value::as_str) == Some("user")
                && item.get("type").is_none_or(|kind| kind.as_str() == Some("message"))
        })
        .count();
    u32::try_from(turns).unwrap_or(u32::MAX).max(1)
}

#[cfg(test)]
#[test]
fn user_turn_index_does_not_advance_for_a_tool_callback() {
    let mut body = serde_json::json!({"input": [
        {"type": "message", "role": "user"},
        {"type": "function_call"},
        {"type": "function_call_output"}
    ]});
    assert_eq!(user_turn_index(body.as_object().unwrap()), 1);
    body["input"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({"role": "user"}));
    assert_eq!(user_turn_index(body.as_object().unwrap()), 2);
}

struct GrokExecutionError {
    error: ProviderError,
    observation: Option<ProviderResponseObservation>,
}

impl From<ProviderError> for Box<GrokExecutionError> {
    fn from(error: ProviderError) -> Self {
        Box::new(GrokExecutionError {
            error,
            observation: None,
        })
    }
}

async fn execute_grok_request(
    selector: &dyn GrokSessionSelector,
    transport: &dyn GrokInferenceTransport,
    egress: GrokRequestEgress<'_>,
    mut request: GrokRetryRequest<'_>,
) -> Result<(GrokInferenceResponse, bool), Box<GrokExecutionError>> {
    let GrokRequestEgress { profile, credential_recovery, url, middleware_headers, model,
        session_id, context, session } = egress;
    let mut retried = false;
    loop {
        context.revalidate_model_key().await?;
        if context.cancellation().is_cancelled() {
            return Err(provider_error(ProviderErrorKind::Cancelled, UpstreamSendState::NotSent).into());
        }
        let (session_id, body) = match &request {
            GrokRetryRequest::Responses(request) => (request.session_id(), request.body()),
            GrokRetryRequest::Compaction(request) => (session_id, request.body()),
        };
        let mut headers =
            build_grok_headers(profile, session, session_id, model, user_turn_index(body));
        append_middleware_grok_headers(&mut headers, middleware_headers)?;
        let body = match &request {
            GrokRetryRequest::Responses(request) => request.to_json_bytes(),
            GrokRetryRequest::Compaction(request) => request.to_json_bytes(),
        }.map_err(map_request_error)?;
        let mut inference = GrokInferenceRequest::new(url.clone(), headers, body, session.binding().clone())
            .with_trace(context.trace());
        if session.allows_account_state_mutation()
            && matches!(&request, GrokRetryRequest::Responses(_))
        {
            inference = inference.with_companion(
                crate::credential::companion::CompanionRequest::new(session, profile),
            );
        }
        let inference = super::outbound::prepare_request(inference, context, session, model).await?;
        if context.deadline().is_elapsed() {
            return Err(provider_error(ProviderErrorKind::Timeout, UpstreamSendState::NotSent).into());
        }
        let response = tokio::select! {
            biased;
            _ = context.cancellation().cancelled() => return Err(provider_error(ProviderErrorKind::Cancelled, UpstreamSendState::Ambiguous).into()),
            _ = context.deadline().wait() => return Err(provider_error(ProviderErrorKind::Timeout, UpstreamSendState::Ambiguous).into()),
            response = transport.execute(inference) => response,
        };
        let error = match response {
            Ok(response) => return Ok((response, retried)),
            Err(error) => error,
        };
        if !retried && is_invalid_encrypted_content_failure(&error) {
            let stripped = match &mut request {
                GrokRetryRequest::Responses(request) => request.strip_invalid_encrypted_reasoning(),
                GrokRetryRequest::Compaction(request) => request.strip_invalid_encrypted_reasoning(),
            };
            if stripped {
                retried = true;
                continue;
            }
        }
        let observation = xai_error_observation(&error).ok();
        let credential_failure = transport_credential_failure(&error, model);
        let error = map_continuation_failure(context, map_transport_error_for_context(error, context));
        let error = recover_or_record_failure(selector, credential_recovery, session, error,
            credential_failure, context.credential_recovery_attempted()).await;
        return Err(Box::new(GrokExecutionError { error, observation }));
    }
}

async fn next_grok_chunk(
    body: &mut GrokInferenceChunkStream,
    selector: &dyn GrokSessionSelector,
    session: &SelectedGrokSession,
    upstream_model: &UpstreamModelId,
    context: &AttemptContext,
) -> Result<Option<bytes::Bytes>, ProviderError> {
    if context.deadline().is_elapsed() {
        return Err(provider_error(
            ProviderErrorKind::Timeout,
            UpstreamSendState::Sent,
        ));
    };
    let cancellation = context.cancellation().clone();
    tokio::select! {
        biased;
        _ = cancellation.cancelled() => Err(provider_error(
            ProviderErrorKind::Cancelled,
            UpstreamSendState::Sent,
        )),
        _ = context.deadline().wait() => Err(provider_error(
            ProviderErrorKind::Timeout,
            UpstreamSendState::Sent,
        )),
        chunk = body.next() => match chunk {
            Some(Ok(chunk)) => Ok(Some(chunk)),
            Some(Err(error)) => Err(map_and_record_stream_transport_failure(
                selector,
                session,
                error,
                upstream_model,
            ).await),
            None => Ok(None),
        },
    }
}

pub(super) fn cold_compaction_http_sse_stream(
    selector: Arc<dyn GrokSessionSelector>,
    transport: Arc<dyn GrokInferenceTransport>,
    attempt: GrokCompactionStreamAttempt,
) -> EventStream {
    let GrokCompactionStreamAttempt {
        wire_profile,
        credential_recovery,
        responses_url,
        mut request,
        middleware_headers,
        upstream_model,
        upstream_session_id,
        context,
        session,
        reasoning_replay,
        reasoning_replay_key,
    } = attempt;
    Box::pin(async_stream::try_stream! {
        let (response, _) = match execute_grok_request(
            selector.as_ref(), transport.as_ref(),
            GrokRequestEgress {
                profile: &wire_profile, credential_recovery: credential_recovery.as_ref(),
                url: &responses_url, middleware_headers: &middleware_headers,
                model: &upstream_model, session_id: upstream_session_id.as_deref(),
                context: &context, session: &session,
            },
            GrokRetryRequest::Compaction(&mut request),
        ).await {
            Ok(accepted) => accepted,
            Err(failure) => {
                let GrokExecutionError { error, observation } = *failure;
                if let Some(observation) = observation {
                    yield ProviderEvent::observation(observation);
                }
                Err(mark_transient_compaction_failure(error))?;
                return;
            }
        };
        let mut observation = xai_response_observation(&response).map_err(mark_transient_compaction_failure)?;
        yield ProviderEvent::observation(observation.clone());

        let mut body = response.into_body();
        let mut canonical = GrokCanonicalDecoder::new(upstream_model.as_str())
            .with_pricing(context.pricing().get("xai").and_then(|p| p.get(upstream_model.as_str())).cloned())
            .with_billing_policy(&context);
        let mut summary = GrokCompactionSummaryDecoder::new();
        let mut facts = CompactionFacts::default();

        'stream: while let Some(chunk) = next_grok_chunk(
            &mut body,
            selector.as_ref(),
            &session,
            &upstream_model,
            &context,
        )
        .await
        .map_err(mark_transient_compaction_failure)?
        {
            let events = match canonical.push(&chunk) {
                Ok(events) => events,
                Err(error) => {
                    let error = map_continuation_failure(&context, error);
                    let error = record_stream_failure(
                        selector.as_ref(),
                        &session,
                        error,
                        &upstream_model,
                    )
                    .await;
                    Err(mark_transient_compaction_failure(error))?;
                    return;
                }
            };
            if observe_output_timings(&mut observation, &events, context.timing_started_at()) {
                yield ProviderEvent::observation(observation.clone());
            }
            for event in events {
                summary.observe(&event).map_err(map_compaction_decode_error)?;
                facts.observe(&event);
                if facts.completed.is_some() {
                    break 'stream;
                }
            }
        }

        if facts.completed.is_none() {
            let events = match canonical.finish_without_terminal() {
                Ok(events) => events,
                Err(error) => {
                    let error = map_continuation_failure(&context, error);
                    let error = record_stream_failure(
                        selector.as_ref(),
                        &session,
                        error,
                        &upstream_model,
                    )
                    .await;
                    Err(mark_transient_compaction_failure(error))?;
                    return;
                }
            };
            if observe_output_timings(&mut observation, &events, context.timing_started_at()) {
                yield ProviderEvent::observation(observation.clone());
            }
            for event in events {
                summary.observe(&event).map_err(map_compaction_decode_error)?;
                facts.observe(&event);
                if facts.completed.is_some() {
                    break;
                }
            }
        }

        if let Some(tier) = canonical.response_service_tier() {
            observation = observation.with_service_tier_if_valid(tier.to_owned());
            yield ProviderEvent::observation(observation);
        }
        let started = facts
            .started
            .ok_or_else(|| mark_transient_compaction_failure(protocol_sent()))?;
        let completed = facts
            .completed
            .ok_or_else(|| mark_transient_compaction_failure(protocol_sent()))?;
        let (summary, encrypted_content) = summary
            .finish_with_encrypted_content()
            .map_err(map_compaction_decode_error)?;
        let (created, output_done, terminal) = crate::transport::compaction::compaction_wire_events(
            &started,
            &completed,
            summary.as_deref(),
            &encrypted_content,
            facts.created_response.as_ref(),
            facts.terminal_response.as_ref(),
        )
        .map_err(|_| mark_transient_compaction_failure(protocol_sent()))?
        .into_parts();
        ensure_sent_context(&context)?;
        if session.allows_account_state_mutation() {
            selector.record_success(&session).await;
        }
        if let Some(key) = reasoning_replay_key.as_ref() {
            reasoning_replay.clear(key);
        }
        yield ProviderEvent::canonical_with_wire(vec![GatewayEvent::Started(started)], created);
        yield ProviderEvent::wire(output_done);
        let mut terminal_facts = facts.metering;
        terminal_facts.push(GatewayEvent::Completed(completed));
        yield ProviderEvent::canonical_with_wire(terminal_facts, terminal);
    })
}

#[derive(Default)]
pub(super) struct CompactionFacts {
    started: Option<ResponseMeta>,
    completed: Option<ResponseMeta>,
    metering: Vec<GatewayEvent>,
    created_response: Option<Value>,
    terminal_response: Option<Value>,
}

impl CompactionFacts {
    fn observe(&mut self, event: &ProviderEvent) {
        self.capture_wire_response(event);
        for fact in event.canonical_facts() {
            match fact {
                GatewayEvent::Started(meta) if self.started.is_none() => {
                    self.started = Some(meta.clone());
                }
                GatewayEvent::Completed(meta) if self.completed.is_none() => {
                    self.completed = Some(meta.clone());
                }
                GatewayEvent::Usage(_)
                | GatewayEvent::CalculatedCost(_)
                | GatewayEvent::ProviderCost(_) => self.metering.push(fact.clone()),
                _ => {}
            }
        }
    }

    fn capture_wire_response(&mut self, event: &ProviderEvent) {
        let Some(wire) = event.wire_event().filter(|wire| wire.has_json_data()) else {
            return;
        };
        let event_type = wire
            .event_type()
            .or_else(|| wire.data().get("type").and_then(Value::as_str));
        let response = wire.data().get("response").cloned();
        match event_type {
            Some("response.created" | "response.in_progress")
                if self.created_response.is_none() =>
            {
                self.created_response = response;
            }
            Some("response.completed" | "response.incomplete")
                if self.terminal_response.is_none() =>
            {
                self.terminal_response = response;
            }
            _ => {}
        }
    }
}

pub(super) fn map_compaction_decode_error(error: GrokCompactionDecodeError) -> ProviderError {
    match error {
        GrokCompactionDecodeError::MissingEncryptedContent => {
            mark_transient_compaction_failure(protocol_sent())
        }
    }
}

pub(super) fn mark_transient_compaction_failure(error: ProviderError) -> ProviderError {
    if matches!(
        error.kind(),
        ProviderErrorKind::RateLimited
            | ProviderErrorKind::Timeout
            | ProviderErrorKind::Transport
            | ProviderErrorKind::Protocol
            | ProviderErrorKind::Unavailable
    ) {
        error.with_pre_delivery_retry()
    } else {
        error
    }
}

pub(super) fn cold_http_sse_stream(
    selector: Arc<dyn GrokSessionSelector>,
    transport: Arc<dyn GrokInferenceTransport>,
    attempt: GrokStreamAttempt,
) -> EventStream {
    let GrokStreamAttempt {
        wire_profile,
        credential_recovery,
        responses_url,
        mut request,
        middleware_headers,
        upstream_model,
        context,
        session,
        mut session_capture,
        mut reasoning_replay_capture,
    } = attempt;
    Box::pin(async_stream::try_stream! {
        let (response, retried) = match execute_grok_request(
            selector.as_ref(), transport.as_ref(),
            GrokRequestEgress {
                profile: &wire_profile, credential_recovery: credential_recovery.as_ref(),
                url: &responses_url, middleware_headers: &middleware_headers,
                model: &upstream_model, session_id: None,
                context: &context, session: &session,
            },
            GrokRetryRequest::Responses(&mut request),
        ).await {
            Ok(accepted) => accepted,
            Err(failure) => {
                let GrokExecutionError { error, observation } = *failure;
                if let Some(observation) = observation {
                    yield ProviderEvent::observation(observation);
                }
                Err(error)?;
                return;
            }
        };
        if retried && let Some(capture) = session_capture.as_mut() {
            capture.request_input = request.input_items();
        }
        let mut observation = xai_response_observation(&response)?;
        yield ProviderEvent::observation(observation.clone());

        let mut body = response.into_body();
        let mut decoder = GrokCanonicalDecoder::for_request(upstream_model.as_str(), &request)
            .with_pricing(context.pricing().get("xai").and_then(|p| p.get(upstream_model.as_str())).cloned())
            .with_billing_policy(&context);
        while let Some(chunk) = next_grok_chunk(
            &mut body, selector.as_ref(), &session, &upstream_model, &context,
        ).await? {
            let (mut events, mut projected_events) = match decoder.push_before_translation(&chunk).map(|batch| (batch.source_events, batch.projected_events)) {
                Ok(events) => events,
                Err(error) => {
                    let error = map_continuation_failure(&context, error);
                    let error = record_stream_failure(
                        selector.as_ref(),
                        &session,
                        error,
                        &upstream_model,
                    )
                    .await;
                    Err(error)?;
                    return;
                }
            };
            if observe_output_timings(&mut observation, &events, context.timing_started_at()) {
                yield ProviderEvent::observation(observation.clone());
            }
            if let Some(tier) = decoder.response_service_tier()
                && observation.service_tier() != Some(tier)
            {
                observation = observation.with_service_tier_if_valid(tier.to_owned());
                yield ProviderEvent::observation(observation.clone());
            }
            let completed = events
                .iter()
                .flat_map(ProviderEvent::canonical_facts)
                .any(|event| matches!(event, GatewayEvent::Completed(_)));
            attach_grok_response_state(
                &mut events,
                &mut projected_events,
                &mut session_capture,
                &mut reasoning_replay_capture,
            )?;
            if completed && session.allows_account_state_mutation() {
                selector.record_success(&session).await;
            }
            for event in events {
                ensure_sent_context(&context)?;
                yield event;
            }
            if completed {
                return;
            }
        }
        let (mut final_events, mut projected_events) = match decoder.finish_before_translation().map(|batch| (batch.source_events, batch.projected_events)) {
            Ok(events) => events,
            Err(error) => {
                let error = map_continuation_failure(&context, error);
                let error = record_stream_failure(
                    selector.as_ref(),
                    &session,
                    error,
                    &upstream_model,
                )
                .await;
                Err(error)?;
                return;
            }
        };
        if observe_output_timings(&mut observation, &final_events, context.timing_started_at()) {
            yield ProviderEvent::observation(observation.clone());
        }
        let completed = final_events
            .iter()
            .flat_map(ProviderEvent::canonical_facts)
            .any(|event| matches!(event, GatewayEvent::Completed(_)));
        if let Some(tier) = decoder.response_service_tier()
            && observation.service_tier() != Some(tier)
        {
            observation = observation.with_service_tier_if_valid(tier.to_owned());
            yield ProviderEvent::observation(observation.clone());
        }
        attach_grok_response_state(
            &mut final_events,
            &mut projected_events,
            &mut session_capture,
            &mut reasoning_replay_capture,
        )?;
        if completed && session.allows_account_state_mutation() {
            selector.record_success(&session).await;
        }
        for event in final_events {
            ensure_sent_context(&context)?;
            yield event;
        }
    })
}

fn attach_grok_response_state(
    delivery_events: &mut [ProviderEvent],
    projected_events: &mut [ProviderEvent],
    session_capture: &mut Option<GrokSessionCapture>,
    reasoning_replay_capture: &mut Option<GrokReasoningReplayCapture>,
) -> Result<(), ProviderError> {
    attach_xai_session_update(projected_events, session_capture)?;
    if let Some(capture) = reasoning_replay_capture.as_mut() {
        capture.observe(projected_events);
    }
    let Some(state) = projected_events
        .iter_mut()
        .find_map(ProviderEvent::take_session_update)
    else {
        return Ok(());
    };
    let terminal = delivery_events
        .iter_mut()
        .find(|event| {
            event
                .canonical_facts()
                .iter()
                .any(|fact| matches!(fact, GatewayEvent::Completed(_)))
        })
        .ok_or_else(protocol_sent)?;
    terminal.attach_session_update(state);
    Ok(())
}
