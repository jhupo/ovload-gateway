// Modified for Ovload on 2026-10-27: workspace integration.

//! Converts Grok Responses SSE to canonical gateway events.

use std::collections::{BTreeMap, BTreeSet};

use ovload_core::engine::provider::NativeResponseTranslator;
use ovload_core::error::{
    ClientVisibleUpstreamError, OpaqueUpstreamValue, ProviderError, ProviderErrorKind,
};
use ovload_core::event::{
    ContentItem, ContentKind, FinishReason, GatewayEvent, ProtocolWireEvent, ProviderEvent,
    ReasoningDelta, ResponseMeta, TextDelta, ToolCallDelta,
};
use ovload_core::metering::{
    CalculatedCost, CalculatedCostAmounts, CalculatedCostBreakdown, CalculatedCostRates,
    CurrencyCode, Decimal, ModelPriceOverride, Money, ProviderReportedCost, TokenPrice,
    TokenPriceOverride, Usage,
};
use ovload_core::upstream::UpstreamSendState;
use ovload_protocol::openai::events::{TokenUsage, billable_usage_is_complete, extract_usage};
use ovload_protocol::openai::sse::{SseEvent, SseEventDecoder};
use serde_json::Value;

use super::request::{GrokResponseTransform, GrokResponsesRequest};
use super::{classify_grok_quota_failure, scrub_account_fingerprints};

const CONTENTS_PER_OUTPUT: u32 = 1_024;
const LONG_CONTEXT_THRESHOLD: u64 = 200_000;
const GROK_PING_SSE_COMMENT: &[u8] = b": ping\n\n";
const XAI_RESPONSE_PROTOCOL: &str = "xai";
const OPENAI_RESPONSE_PROTOCOL: &str = "openai";

pub(crate) struct GrokDecodedResponseBatch {
    pub(crate) source_events: Vec<ProviderEvent>,
    pub(crate) projected_events: Vec<ProviderEvent>,
}

struct ProjectedWireEvent {
    event_type: String,
    wire: ProtocolWireEvent,
}

/// Native response translation state for one xAI stream.
pub(crate) struct GrokNativeResponseTranslator {
    response_transform: GrokResponseTransform,
}

#[derive(Clone, Copy)]
struct TokenRates {
    input_ticks: u128,
    cached_input_ticks: u128,
    output_ticks: u128,
}

#[derive(Clone, Copy)]
struct ModelPricing {
    short: TokenRates,
    long: TokenRates,
}

// Built-in rates follow the xAI developer pricing table.
const GROK_46_PRICING: ModelPricing = ModelPricing {
    short: TokenRates {
        input_ticks: 20_000,
        cached_input_ticks: 5_000,
        output_ticks: 60_000,
    },
    long: TokenRates {
        input_ticks: 40_000,
        cached_input_ticks: 10_000,
        output_ticks: 120_000,
    },
};

const GROK_45_PRICING: ModelPricing = ModelPricing {
    short: TokenRates {
        input_ticks: 20_000,
        cached_input_ticks: 3_000,
        output_ticks: 60_000,
    },
    long: TokenRates {
        input_ticks: 40_000,
        cached_input_ticks: 6_000,
        output_ticks: 120_000,
    },
};

const GROK_BUILD_PRICING: ModelPricing = ModelPricing {
    short: TokenRates {
        input_ticks: 10_000,
        cached_input_ticks: 2_000,
        output_ticks: 20_000,
    },
    long: TokenRates {
        input_ticks: 20_000,
        cached_input_ticks: 4_000,
        output_ticks: 40_000,
    },
};

const GROK_43_PRICING: ModelPricing = ModelPricing {
    short: TokenRates {
        input_ticks: 12_500,
        cached_input_ticks: 2_000,
        output_ticks: 25_000,
    },
    long: TokenRates {
        input_ticks: 25_000,
        cached_input_ticks: 4_000,
        output_ticks: 50_000,
    },
};

/// Calculates xAI token costs from the confirmed service tier.
#[must_use]
pub fn grok_billing_breakdown_with_tier(
    model: &str,
    input_tokens: u64,
    output_tokens: u64,
    cached_input_tokens: u64,
    service_tier: Option<&str>,
) -> Option<CalculatedCostBreakdown> {
    grok_billing_breakdown_with_override(
        model, input_tokens, output_tokens, cached_input_tokens, 0, service_tier, None,
    )
}

#[must_use]
pub fn grok_billing_breakdown_with_override(
    model: &str,
    input_tokens: u64,
    output_tokens: u64,
    cached_input_tokens: u64,
    cache_write_input_tokens: u64,
    service_tier: Option<&str>,
    custom: Option<&ModelPriceOverride>,
) -> Option<CalculatedCostBreakdown> {
    let tier = match service_tier.map(str::trim) {
        None | Some("default" | "standard") => "default",
        Some("priority") => "priority",
        Some(_) => return None,
    };
    if custom.is_some_and(|price| price.deleted) {
        return None;
    }
    let override_rates = custom.and_then(|price| price.bands.get("standard"));
    let long = input_tokens >= LONG_CONTEXT_THRESHOLD;
    let rates = if let Some(rates) = override_rates {
        // Routing also supplies the built-in short-context rates through this band.
        let context_multiplier = if long { 2 } else { 1 };
        [rates.input, rates.output, rates.cache_read, rates.cache_write]
            .map(|rate| rate.ticks_per_token() * context_multiplier)
    } else {
        let pricing = model_pricing(model)?;
        let rates = if long { pricing.long } else { pricing.short };
        [rates.input_ticks, rates.output_ticks, rates.cached_input_ticks, rates.input_ticks]
    };
    let uncached = input_tokens.checked_sub(cached_input_tokens.checked_add(cache_write_input_tokens)?)?;
    let tokens = [uncached, output_tokens, cached_input_tokens, cache_write_input_tokens];
    let [input, output, read, write] = std::array::from_fn(|i| u128::from(tokens[i]) * rates[i]);
    let base = input.checked_add(output)?.checked_add(read)?.checked_add(write)?;
    let multiplier = if tier == "priority" { 2 } else { 1 };
    let amount = |ticks: u128| usd_money(ticks.checked_mul(multiplier)?);
    let rate = |ticks: u128| usd_price_per_million(ticks.checked_mul(multiplier)?);
    CalculatedCostBreakdown::new(
        CalculatedCostAmounts::new(amount(input)?, amount(output)?, amount(read)?, amount(write)?, usd_money(base)?, amount(base)?),
        CalculatedCostRates::new(rate(rates[0])?, rate(rates[1])?, rate(rates[2])?, rate(rates[3])?),
        Some(tier.to_owned()),
        if base == 0 { 100 } else { u32::try_from(multiplier * 100).ok()? },
    )
    .with_long_context_billing(long)
    .with_custom_multiplier(custom.map_or(10_000, |price| price.multiplier_bps))
}

fn usd_money(ticks: u128) -> Option<Money> {
    Some(Money::new(
        Decimal::from_scaled(ticks).ok()?,
        CurrencyCode::new("USD").ok()?,
    ))
}

fn usd_price_per_million(per_token_ticks: u128) -> Option<Money> {
    usd_money(per_token_ticks.checked_mul(1_000_000)?)
}

/// Incremental decoder for one Grok Responses attempt.
///
/// Preserves the wire event and attaches canonical facts when available.
pub struct GrokCanonicalDecoder {
    pricing: Option<ovload_core::metering::ModelPriceOverride>,
    decoder: SseEventDecoder,
    response_transform: GrokResponseTransform,
    upstream_model: String,
    response_id: Option<String>,
    started: bool,
    completed: bool,
    content: BTreeMap<u32, ContentKind>,
    tool_call_ids: BTreeMap<u32, String>,
    tool_arguments_seen: BTreeSet<u32>,
    usage_emitted: bool,
    response_service_tier: Option<String>,
    requires_provider_cost: bool,
}

impl GrokNativeResponseTranslator {
    #[must_use]
    pub(crate) fn for_request(request: &GrokResponsesRequest) -> Self {
        Self {
            response_transform: request.response_transform(),
        }
    }
}

impl NativeResponseTranslator for GrokNativeResponseTranslator {
    fn source_protocol(&self) -> &str {
        XAI_RESPONSE_PROTOCOL
    }

    fn target_protocol(&self) -> &str {
        OPENAI_RESPONSE_PROTOCOL
    }

    fn translate(
        &mut self,
        event: &ProtocolWireEvent,
    ) -> Result<Vec<ProtocolWireEvent>, ProviderError> {
        if event.protocol() != XAI_RESPONSE_PROTOCOL {
            return Err(protocol_error_marker());
        }
        if event.has_json_data() {
            let value = event.data().clone();
            let event_type = value
                .get("type")
                .and_then(Value::as_str)
                .or_else(|| event.event_type())
                .unwrap_or_default()
                .to_owned();
            return project_response_event(
                &mut self.response_transform,
                &event_type,
                value,
                event.event_type(),
                event.sse_id(),
                event.sse_retry(),
            )
            .map(|events| events.into_iter().map(|event| event.wire).collect());
        }
        if event
            .raw_sse_frame()
            .is_some_and(|frame| frame.as_ref() == GROK_PING_SSE_COMMENT)
        {
            return ProtocolWireEvent::raw_sse(
                OPENAI_RESPONSE_PROTOCOL,
                bytes::Bytes::from_static(GROK_PING_SSE_COMMENT),
            )
            .map(|wire| vec![wire])
            .map_err(protocol_error);
        }
        Err(protocol_error_marker())
    }
}

impl GrokCanonicalDecoder {
    /// Prices the routed upstream model and uses it if the response omits its model.
    pub fn new(upstream_model: impl Into<String>) -> Self {
        Self {
            decoder: SseEventDecoder::default(),
            pricing: None,
            response_transform: GrokResponseTransform::default(),
            upstream_model: upstream_model.into(),
            response_id: None,
            started: false,
            completed: false,
            content: BTreeMap::new(),
            tool_call_ids: BTreeMap::new(),
            tool_arguments_seen: BTreeSet::new(),
            usage_emitted: false,
            response_service_tier: None,
            requires_provider_cost: false,
        }
    }

    #[must_use]
    pub fn with_pricing(
        mut self,
        pricing: Option<ovload_core::metering::ModelPriceOverride>,
    ) -> Self {
        self.pricing = pricing;
        self
    }

    /// Restores request-scoped tool aliases before interpreting or projecting events.
    #[must_use]
    pub fn for_request(upstream_model: impl Into<String>, request: &GrokResponsesRequest) -> Self {
        Self {
            response_transform: request.response_transform(),
            ..Self::for_responses_body(upstream_model, request.body())
        }
    }

    pub(crate) fn for_responses_body(
        upstream_model: impl Into<String>,
        body: &serde_json::Map<String, Value>,
    ) -> Self {
        Self {
            response_service_tier: body
                .get("service_tier")
                .and_then(Value::as_str)
                .map(|tier| tier.trim().to_owned())
                .filter(|tier| !tier.is_empty()),
            requires_provider_cost: body.get("tool_choice").and_then(Value::as_str) != Some("none")
                && body
                    .get("tools")
                    .and_then(Value::as_array)
                    .is_some_and(|tools| {
                        tools.iter().any(|tool| {
                            !matches!(
                                tool.get("type").and_then(Value::as_str),
                                Some("function" | "custom" | "mcp")
                            )
                        })
                    }),
            ..Self::new(upstream_model)
        }
    }

    /// Returns the actual upstream tier for billing and observations.
    #[must_use]
    pub fn response_service_tier(&self) -> Option<&str> {
        self.response_service_tier.as_deref()
    }

    pub(crate) const fn is_completed(&self) -> bool {
        self.completed
    }

    pub fn push(&mut self, chunk: &[u8]) -> Result<Vec<ProviderEvent>, ProviderError> {
        let events = self.decoder.push(chunk).map_err(protocol_error)?;
        self.decode(events).map(|batch| batch.projected_events)
    }

    /// Returns the same batch as both source xAI wire and projected OpenAI events.
    pub(crate) fn push_before_translation(
        &mut self,
        chunk: &[u8],
    ) -> Result<GrokDecodedResponseBatch, ProviderError> {
        let events = self.decoder.push(chunk).map_err(protocol_error)?;
        self.decode(events)
    }

    pub fn finish(&mut self) -> Result<Vec<ProviderEvent>, ProviderError> {
        let events = self.decoder.finish().map_err(protocol_error)?;
        let output = self.decode(events)?.projected_events;
        if !self.completed {
            return Err(protocol_error_marker());
        }
        Ok(output)
    }

    pub(crate) fn finish_before_translation(
        &mut self,
    ) -> Result<GrokDecodedResponseBatch, ProviderError> {
        let events = self.decoder.finish().map_err(protocol_error)?;
        let output = self.decode(events)?;
        if !self.completed {
            return Err(protocol_error_marker());
        }
        Ok(output)
    }

    pub(crate) fn finish_without_terminal(&mut self) -> Result<Vec<ProviderEvent>, ProviderError> {
        let events = self.decoder.finish().map_err(protocol_error)?;
        self.decode(events).map(|batch| batch.projected_events)
    }

    fn decode(&mut self, events: Vec<SseEvent>) -> Result<GrokDecodedResponseBatch, ProviderError> {
        let mut source_events = Vec::new();
        let mut projected_events = Vec::new();
        for event in events {
            if event
                .event
                .as_deref()
                .is_some_and(|event_type| event_type.trim() == "response.doom_loop_check")
            {
                continue;
            }
            if event.data.trim() == "[DONE]" {
                if !self.completed {
                    return Err(protocol_error_marker());
                }
                continue;
            }
            let parsed = serde_json::from_str::<Value>(&event.data);
            if event
                .event
                .as_deref()
                .is_some_and(|event_type| event_type.trim() == "ping")
                && parsed
                    .as_ref()
                    .ok()
                    .and_then(|value| value.get("type").and_then(Value::as_str))
                    .is_none_or(|event_type| event_type == "ping")
            {
                let source_wire = ProtocolWireEvent::raw_sse(
                    XAI_RESPONSE_PROTOCOL,
                    bytes::Bytes::from_static(GROK_PING_SSE_COMMENT),
                )
                .map_err(|_| protocol_error_marker())?;
                let projected_wire = ProtocolWireEvent::raw_sse(
                    OPENAI_RESPONSE_PROTOCOL,
                    bytes::Bytes::from_static(GROK_PING_SSE_COMMENT),
                )
                .map_err(|_| protocol_error_marker())?;
                source_events.push(ProviderEvent::wire(source_wire));
                projected_events.push(ProviderEvent::wire(projected_wire));
                continue;
            }
            let Ok(value) = parsed else {
                continue;
            };
            let body_type = value.get("type").and_then(Value::as_str);
            if body_type == Some("response.doom_loop_check") {
                continue;
            }
            let event_type = body_type
                .or(event.event.as_deref())
                .unwrap_or_default()
                .to_owned();
            let source_wire = ProtocolWireEvent::json_with_sse_metadata(
                XAI_RESPONSE_PROTOCOL,
                event.event.clone(),
                value.clone(),
                event.id.clone(),
                event.retry,
            )
            .map_err(|_| protocol_error_marker())?;
            // Read billing facts before tool translation can hide injected calls.
            if let Some(response) = value.get("response") {
                if let Some(tier) = response.get("service_tier").and_then(Value::as_str) {
                    self.response_service_tier = Some(tier.trim().to_owned());
                }
                self.requires_provider_cost |= !token_only_response(response);
            }
            if let Some(item) = value.get("item") {
                self.requires_provider_cost |= !token_only_output(item);
            }
            // Fail the stream rather than discard tool arguments and report success.
            let projected = project_response_event(
                &mut self.response_transform,
                &event_type,
                value,
                event.event.as_deref(),
                event.id.as_deref(),
                event.retry,
            )?;
            let mut source_canonical = Vec::new();
            for projected in projected {
                let transformed_type = projected.event_type;
                let value = projected.wire.data();
                let mut canonical = Vec::new();
                // Reject terminal events with invalid usage or billing data.
                // Nonterminal content can include legitimate variants such as empty deltas or duplicate indices.
                // For those events preserve the wire and omit unvalidated canonical facts.
                // Propagate actual upstream errors as terminal failures.
                let terminal_event = matches!(
                    transformed_type.as_str(),
                    "response.completed" | "response.incomplete"
                );
                match self.decode_event(&transformed_type, value, &mut canonical) {
                    Ok(()) => {}
                    Err(error)
                        if !terminal_event && error.kind() == ProviderErrorKind::Protocol =>
                    {
                        canonical.clear();
                    }
                    Err(error) => return Err(error),
                }
                source_canonical.extend(canonical.iter().cloned());
                projected_events.push(if canonical.is_empty() {
                    ProviderEvent::wire(projected.wire)
                } else {
                    ProviderEvent::canonical_with_wire(canonical, projected.wire)
                });
            }
            source_events.push(if source_canonical.is_empty() {
                ProviderEvent::wire(source_wire)
            } else {
                ProviderEvent::canonical_with_wire(source_canonical, source_wire)
            });
        }
        Ok(GrokDecodedResponseBatch {
            source_events,
            projected_events,
        })
    }

    pub(crate) fn observe_native(
        &mut self,
        observations: impl IntoIterator<Item = ovload_protocol::openai::chat::NativeObservation>,
    ) -> Result<Vec<GatewayEvent>, ProviderError> {
        let mut facts = Vec::new();
        for (kind, value) in observations {
            if matches!(kind.as_str(), "response.failed" | "error") {
                return Err(upstream_event_error(&value).with_retry_prohibited());
            }
            if self.completed {
                continue;
            }
            if let Some(response) = response_object(&value) {
                if let Some(tier) = response.get("service_tier").and_then(Value::as_str) {
                    self.response_service_tier = Some(tier.trim().to_owned());
                }
                self.requires_provider_cost |= !token_only_response(response);
            }
            if let Some(item) = value.get("item") {
                self.requires_provider_cost |= !token_only_output(item);
            }
            if matches!(kind.as_str(), "response.completed" | "response.incomplete") {
                self.start(&value, &mut facts)?;
                self.complete(&kind, &value, &mut facts)?;
            } else {
                let _ = self.decode_event(&kind, &value, &mut facts);
            }
        }
        Ok(facts)
    }

    fn decode_event(
        &mut self,
        event_type: &str,
        value: &Value,
        output: &mut Vec<GatewayEvent>,
    ) -> Result<(), ProviderError> {
        if self.completed {
            return Err(protocol_error_marker());
        }

        match event_type {
            "response.queued" => Ok(()),
            "response.created" | "response.in_progress" => self.start(value, output),
            "response.output_item.added" => self.output_item_added(value, output),
            "response.output_item.done" => self.output_item_done(value, output),
            "response.content_part.added"
            | "response.reasoning_summary_part.added"
            | "response.reasoning_part.added" => self.content_part_added(value, output),
            "response.output_text.delta" | "response.refusal.delta" => {
                self.text_delta(value, output)
            }
            "response.reasoning_summary_text.delta" | "response.reasoning_text.delta" => {
                self.reasoning_delta(value, output)
            }
            "response.function_call_arguments.delta" | "response.custom_tool_call_input.delta" => {
                self.tool_delta(value, output)
            }
            "response.completed" | "response.incomplete" => {
                self.complete(event_type, value, output)
            }
            "response.failed" | "error" => Err(upstream_event_error(value)),
            "response.output_text.done"
            | "response.refusal.done"
            | "response.reasoning_summary_text.done"
            | "response.reasoning_text.done"
            | "response.function_call_arguments.done"
            | "response.custom_tool_call_input.done"
            | "response.content_part.done"
            | "response.reasoning_summary_part.done"
            | "response.reasoning_part.done"
            | "response.rate_limits.updated"
            | "rate_limits.updated" => Ok(()),
            _ => Ok(()),
        }
    }

    fn start(
        &mut self,
        value: &Value,
        output: &mut Vec<GatewayEvent>,
    ) -> Result<(), ProviderError> {
        if self.started {
            return self.confirm_response_id(value);
        }
        let response = response_object(value).ok_or_else(protocol_error_marker)?;
        let response_id = required_text(response, "id")?;
        let model = response
            .get("model")
            .and_then(Value::as_str)
            .filter(|model| !model.is_empty())
            .unwrap_or(&self.upstream_model)
            .to_owned();
        self.response_id = Some(response_id.clone());
        self.started = true;
        output.push(GatewayEvent::Started(ResponseMeta::new(response_id, model)));
        Ok(())
    }

    fn confirm_response_id(&self, value: &Value) -> Result<(), ProviderError> {
        let response = response_object(value).ok_or_else(protocol_error_marker)?;
        let response_id = required_text(response, "id")?;
        if self.response_id.as_deref() == Some(response_id.as_str()) {
            Ok(())
        } else {
            Err(protocol_error_marker())
        }
    }

    fn output_item_added(
        &mut self,
        value: &Value,
        output: &mut Vec<GatewayEvent>,
    ) -> Result<(), ProviderError> {
        self.require_started()?;
        let item = value.get("item").ok_or_else(protocol_error_marker)?;
        let output_index = event_index(value, "output_index")?;
        match item.get("type").and_then(Value::as_str) {
            Some(
                "function_call" | "custom_tool_call" | "tool_search_call" | "apply_patch_call",
            ) => {
                let index = content_index(output_index, 0)?;
                self.add_content(index, ContentKind::ToolCall, output)?;
                let call_id = item
                    .get("call_id")
                    .or_else(|| item.get("id"))
                    .and_then(Value::as_str)
                    .filter(|value| !value.is_empty())
                    .ok_or_else(protocol_error_marker)?;
                let name = item
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|value| !value.is_empty())
                    .map(ToOwned::to_owned);
                self.tool_call_ids.insert(index, call_id.to_owned());
                output.push(GatewayEvent::ToolCallDelta(ToolCallDelta {
                    content_index: index,
                    call_id: call_id.to_owned(),
                    name,
                    arguments_delta: String::new(),
                }));
                Ok(())
            }
            Some("reasoning") => self.add_content(
                content_index(output_index, 0)?,
                ContentKind::Reasoning,
                output,
            ),
            _ => Ok(()),
        }
    }

    fn output_item_done(
        &mut self,
        value: &Value,
        output: &mut Vec<GatewayEvent>,
    ) -> Result<(), ProviderError> {
        self.require_started()?;
        let item = value.get("item").ok_or_else(protocol_error_marker)?;
        match item.get("type").and_then(Value::as_str) {
            Some("message" | "reasoning") => return Ok(()),
            Some(
                "function_call" | "custom_tool_call" | "tool_search_call" | "apply_patch_call",
            ) => {}
            Some(_) | None => return Ok(()),
        }
        let output_index = event_index(value, "output_index")?;
        let index = content_index(output_index, 0)?;
        if self.tool_arguments_seen.contains(&index) {
            return Ok(());
        }
        let Some(arguments) = item
            .get("arguments")
            .or_else(|| item.get("input"))
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
        else {
            return Ok(());
        };
        let call_id = item
            .get("call_id")
            .or_else(|| item.get("id"))
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .ok_or_else(protocol_error_marker)?;
        self.ensure_content(index, ContentKind::ToolCall, output)?;
        self.tool_arguments_seen.insert(index);
        output.push(GatewayEvent::ToolCallDelta(ToolCallDelta {
            content_index: index,
            call_id: call_id.to_owned(),
            name: item
                .get("name")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .map(ToOwned::to_owned),
            arguments_delta: arguments.to_owned(),
        }));
        Ok(())
    }

    fn content_part_added(
        &mut self,
        value: &Value,
        output: &mut Vec<GatewayEvent>,
    ) -> Result<(), ProviderError> {
        self.require_started()?;
        let output_index = event_index(value, "output_index")?;
        let part_index = optional_event_index(value, "content_index")?
            .or(optional_event_index(value, "summary_index")?)
            .unwrap_or_default();
        let part = value
            .get("part")
            .or_else(|| value.get("summary_part"))
            .ok_or_else(protocol_error_marker)?;
        let kind = match part.get("type").and_then(Value::as_str) {
            Some("output_text" | "refusal") => ContentKind::Text,
            Some("summary_text" | "reasoning_text") => ContentKind::Reasoning,
            Some(_) | None => return Ok(()),
        };
        self.ensure_content(content_index(output_index, part_index)?, kind, output)
    }

    fn text_delta(
        &mut self,
        value: &Value,
        output: &mut Vec<GatewayEvent>,
    ) -> Result<(), ProviderError> {
        self.require_started()?;
        let index = event_content_index(value)?;
        self.ensure_content(index, ContentKind::Text, output)?;
        output.push(GatewayEvent::TextDelta(TextDelta {
            content_index: index,
            text: required_text(value, "delta")?,
        }));
        Ok(())
    }

    fn reasoning_delta(
        &mut self,
        value: &Value,
        output: &mut Vec<GatewayEvent>,
    ) -> Result<(), ProviderError> {
        self.require_started()?;
        let index = event_reasoning_content_index(value)?;
        self.ensure_content(index, ContentKind::Reasoning, output)?;
        output.push(GatewayEvent::ReasoningDelta(ReasoningDelta {
            content_index: index,
            text: required_text(value, "delta")?,
        }));
        Ok(())
    }

    fn tool_delta(
        &mut self,
        value: &Value,
        output: &mut Vec<GatewayEvent>,
    ) -> Result<(), ProviderError> {
        self.require_started()?;
        let index = content_index(event_index(value, "output_index")?, 0)?;
        self.ensure_content(index, ContentKind::ToolCall, output)?;
        let call_id = value
            .get("call_id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .or_else(|| self.tool_call_ids.get(&index).map(String::as_str))
            .or_else(|| value.get("item_id").and_then(Value::as_str))
            .filter(|id| !id.is_empty())
            .ok_or_else(protocol_error_marker)?;
        self.tool_arguments_seen.insert(index);
        output.push(GatewayEvent::ToolCallDelta(ToolCallDelta {
            content_index: index,
            call_id: call_id.to_owned(),
            name: None,
            arguments_delta: required_text(value, "delta")?,
        }));
        Ok(())
    }

    fn complete(
        &mut self,
        event_type: &str,
        value: &Value,
        output: &mut Vec<GatewayEvent>,
    ) -> Result<(), ProviderError> {
        self.require_started()?;
        let response = response_object(value).ok_or_else(protocol_error_marker)?;
        let response_id = required_text(response, "id")?;
        if self.response_id.as_deref() != Some(response_id.as_str()) {
            return Err(protocol_error_marker());
        }
        let usage = extract_usage(response);
        if !self.usage_emitted
            && let Some(usage) = usage
        {
            output.push(GatewayEvent::Usage(core_usage(usage)));
            self.usage_emitted = true;
        }
        let model = response
            .get("model")
            .and_then(Value::as_str)
            .filter(|model| !model.is_empty())
            .unwrap_or(&self.upstream_model)
            .to_owned();
        if let Some(cost) = provider_reported_cost(response)? {
            output.push(GatewayEvent::ProviderCost(cost));
        } else if !self.requires_provider_cost
            && let Some(cost) = usage.and_then(|usage| {
                // Prefer reported amounts. Local estimates use the routed model, not the observed response model.
                calculated_cost(
                    response,
                    &self.upstream_model,
                    usage,
                    self.response_service_tier(),
                    self.pricing.as_ref(),
                )
            })
        {
            output.push(GatewayEvent::CalculatedCost(cost));
        }
        let incomplete = event_type == "response.incomplete"
            || response.get("status").and_then(Value::as_str) == Some("incomplete");
        let finish_reason = if incomplete {
            incomplete_finish_reason(response)
        } else if matches!(
            value.get("chat_finish_reason").and_then(Value::as_str),
            Some("tool_calls" | "function_call")
        ) || self
            .content
            .values()
            .any(|kind| *kind == ContentKind::ToolCall)
        {
            FinishReason::ToolCall
        } else {
            FinishReason::Stop
        };
        output.push(GatewayEvent::Completed(
            ResponseMeta::new(response_id, model).with_finish_reason(finish_reason),
        ));
        self.completed = true;
        Ok(())
    }

    fn add_content(
        &mut self,
        index: u32,
        kind: ContentKind,
        output: &mut Vec<GatewayEvent>,
    ) -> Result<(), ProviderError> {
        if self.content.insert(index, kind).is_some() {
            return Err(protocol_error_marker());
        }
        output.push(GatewayEvent::ContentAdded(ContentItem::new(index, kind)));
        Ok(())
    }

    fn ensure_content(
        &mut self,
        index: u32,
        kind: ContentKind,
        output: &mut Vec<GatewayEvent>,
    ) -> Result<(), ProviderError> {
        match self.content.get(&index) {
            Some(current) if *current == kind => Ok(()),
            Some(_) => Err(protocol_error_marker()),
            None => self.add_content(index, kind, output),
        }
    }

    fn require_started(&self) -> Result<(), ProviderError> {
        if self.started {
            Ok(())
        } else {
            Err(protocol_error_marker())
        }
    }
}

fn project_response_event(
    response_transform: &mut GrokResponseTransform,
    event_type: &str,
    value: Value,
    source_event_type: Option<&str>,
    sse_id: Option<&str>,
    sse_retry: Option<u64>,
) -> Result<Vec<ProjectedWireEvent>, ProviderError> {
    let transformed = response_transform
        .rewrite_stream_event(event_type, value)
        .map_err(protocol_error)?;
    let mut projected = Vec::with_capacity(transformed.len());
    for (index, transformed) in transformed.into_iter().enumerate() {
        let transformed_type = transformed.event_type().to_owned();
        if !event_type.is_empty() && !client_visible_event(&transformed_type) {
            continue;
        }
        let mut value = transformed.into_value();
        response_transform.resequence_stream_value(&mut value);
        let wire_event = if transformed_type == event_type {
            source_event_type.map(str::to_owned)
        } else {
            Some(transformed_type.clone())
        };
        let wire = ProtocolWireEvent::json_with_sse_metadata(
            OPENAI_RESPONSE_PROTOCOL,
            wire_event,
            value,
            (index == 0).then(|| sse_id.map(str::to_owned)).flatten(),
            (index == 0).then_some(sse_retry).flatten(),
        )
        .map_err(protocol_error)?;
        projected.push(ProjectedWireEvent {
            event_type: transformed_type,
            wire,
        });
    }
    Ok(projected)
}

fn client_visible_event(event_type: &str) -> bool {
    event_type == "error"
        || (event_type.starts_with("response.") && event_type != "response.doom_loop_check")
}

fn response_object(value: &Value) -> Option<&Value> {
    value
        .get("response")
        .filter(|response| response.is_object())
}

fn required_text(value: &Value, field: &str) -> Result<String, ProviderError> {
    value
        .get(field)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
        .ok_or_else(protocol_error_marker)
}

fn optional_event_index(value: &Value, field: &str) -> Result<Option<u32>, ProviderError> {
    value
        .get(field)
        .map(|index| {
            index
                .as_u64()
                .and_then(|index| u32::try_from(index).ok())
                .ok_or_else(protocol_error_marker)
        })
        .transpose()
}

fn event_index(value: &Value, field: &str) -> Result<u32, ProviderError> {
    optional_event_index(value, field)?.ok_or_else(protocol_error_marker)
}

fn event_content_index(value: &Value) -> Result<u32, ProviderError> {
    content_index(
        event_index(value, "output_index")?,
        optional_event_index(value, "content_index")?.unwrap_or_default(),
    )
}

fn event_reasoning_content_index(value: &Value) -> Result<u32, ProviderError> {
    content_index(
        event_index(value, "output_index")?,
        optional_event_index(value, "content_index")?
            .or(optional_event_index(value, "summary_index")?)
            .unwrap_or_default(),
    )
}

fn content_index(output_index: u32, part_index: u32) -> Result<u32, ProviderError> {
    if part_index >= CONTENTS_PER_OUTPUT {
        return Err(protocol_error_marker());
    }
    output_index
        .checked_mul(CONTENTS_PER_OUTPUT)
        .and_then(|base| base.checked_add(part_index))
        .ok_or_else(protocol_error_marker)
}

fn core_usage(usage: TokenUsage) -> Usage {
    let mut normalized = Usage::new();
    normalized.input_tokens = Some(usage.input_tokens);
    normalized.output_tokens = Some(usage.output_tokens);
    normalized.cached_input_tokens = Some(usage.cached_input_tokens);
    normalized.cache_write_input_tokens = Some(usage.cache_write_input_tokens);
    normalized.reasoning_output_tokens = Some(usage.reasoning_output_tokens);
    normalized.image_input_tokens = Some(usage.image_input_tokens);
    normalized.image_output_tokens = Some(usage.image_output_tokens);
    normalized.total_tokens = Some(usage.total_tokens);
    normalized
}

fn provider_reported_cost(response: &Value) -> Result<Option<ProviderReportedCost>, ProviderError> {
    let Some(value) = response.pointer("/usage/cost_in_usd_ticks") else {
        return Ok(None);
    };
    let ticks = value.as_u64().ok_or_else(protocol_error_marker)?;
    // Grok REST uses zero for unreported costs; only a positive amount is a reported bill.
    if ticks == 0 {
        return Ok(None);
    }
    ProviderReportedCost::from_usd_ticks(u128::from(ticks))
        .map(Some)
        .map_err(protocol_error)
}

// Provider-reported cost includes server-side tools.
// Without it, estimate only responses that can be priced from token usage alone.
fn token_only_output(item: &Value) -> bool {
    matches!(
        item.get("type").and_then(Value::as_str),
        Some(
            "message"
                | "reasoning"
                | "function_call"
                | "custom_tool_call"
                | "mcp_call"
                | "mcp_list_tools"
                | "mcp_approval_request"
                | "compaction"
        )
    )
}

fn token_only_response(response: &Value) -> bool {
    let empty = |value: &Value| value.as_object().is_some_and(serde_json::Map::is_empty);
    response.get("tool_usage").is_none_or(empty)
        && response
            .pointer("/usage/server_side_tool_usage")
            .is_none_or(empty)
        && response
            .pointer("/usage/num_server_side_tool_calls")
            .is_none_or(|value| value.as_u64() == Some(0))
        && response.get("output").is_none_or(|value| {
            value
                .as_array()
                .is_some_and(|items| items.iter().all(token_only_output))
        })
}

fn calculated_cost(
    response: &Value,
    model: &str,
    usage: TokenUsage,
    service_tier: Option<&str>,
    pricing: Option<&ovload_core::metering::ModelPriceOverride>,
) -> Option<CalculatedCost> {
    if !billable_usage_is_complete(response, usage)
        || usage.image_input_tokens > 0
        || usage.image_output_tokens > 0
    {
        return None;
    }
    let breakdown = grok_billing_breakdown_with_override(
        model,
        usage.input_tokens,
        usage.output_tokens,
        usage.cached_input_tokens,
        usage.cache_write_input_tokens,
        service_tier,
        pricing,
    )?;
    Some(breakdown.calculated_cost())
}

const fn tiered_price(input: u128, cached: u128, output: u128) -> ModelPricing {
    ModelPricing {
        short: TokenRates { input_ticks: input, cached_input_ticks: cached, output_ticks: output },
        long: TokenRates { input_ticks: 2 * input, cached_input_ticks: 2 * cached, output_ticks: 2 * output },
    }
}

const PRICING_RULES: &[(&[&str], ModelPricing)] = &[
    (&["grok-4.6"], GROK_46_PRICING),
    (&["grok-4", "grok-4-0709"], tiered_price(30_000, 7_500, 150_000)),
    (&["grok-4-fast", "grok-4-fast-reasoning", "grok-4-fast-non-reasoning"], tiered_price(2_000, 500, 5_000)),
    (&["grok-3"], tiered_price(30_000, 7_500, 150_000)),
    (&["grok-3-fast"], tiered_price(50_000, 12_500, 250_000)),
    (&["grok-3-mini"], tiered_price(3_000, 750, 5_000)),
    (&["grok-3-mini-fast"], tiered_price(6_000, 1_500, 40_000)),
    (&["grok-4.5", "grok-4.5-build-free"], GROK_45_PRICING),
    (&["grok-4.7"], tiered_price(20_000, 5_000, 60_000)),
    (
        &[
            "grok-build-0.1",
            "grok-code-fast-1",
            "grok-code-fast-1-0825",
        ],
        GROK_BUILD_PRICING,
    ),
    (
        &[
            "grok-4.3",
            "grok-4.20-multi-agent-0309",
            "grok-4.20-multi-agent",
            "grok-4.20-multi-agent-experimental-beta-0304",
            "grok-4.20-multi-agent-beta-0309",
            "grok-4.20-0309-reasoning",
            "grok-4.20",
            "grok-4.20-reasoning",
            "grok-4.20-0309",
            "grok-4.20-beta-0309-reasoning",
            "grok-4.20-beta-0309",
            "grok-4.20-experimental-beta-0304-reasoning",
            "grok-4.20-experimental-beta-0304",
            "grok-4.20-0309-non-reasoning",
            "grok-4.20-non-reasoning",
            "grok-4.20-experimental-beta-0304-non-reasoning",
            "grok-4.20-beta-0309-non-reasoning",
        ],
        GROK_43_PRICING,
    ),
];

fn model_pricing(model: &str) -> Option<ModelPricing> {
    PRICING_RULES
        .iter()
        .find(|(models, _)| models.contains(&model))
        .map(|(_, price)| *price)
}

fn standard_price(rates: TokenRates) -> ModelPriceOverride {
    let price = |ticks| -> TokenPrice {
        usd_price_per_million(ticks)
            .expect("built-in Grok USD price is representable")
            .amount()
            .canonical()
            .try_into()
            .expect("built-in Grok token price is representable")
    };
    ModelPriceOverride {
        search_call_usd: None,
        realtime_session_usd: None,
        deleted: false,
        multiplier_bps: 10_000,
        bands: BTreeMap::from([(
            "standard".into(),
            TokenPriceOverride {
                input: price(rates.input_ticks),
                output: price(rates.output_ticks),
                cache_read: price(rates.cached_input_ticks),
                cache_write: price(rates.input_ticks),
            },
        )]),
    }
}

pub(crate) fn pricing_catalog() -> ovload_admin::model::pricing::ProviderPricingCatalog {
    PRICING_RULES
        .iter()
        .flat_map(|(models, pricing)| {
            models
                .iter()
                .map(|model| ((*model).to_owned(), standard_price(pricing.short)))
        })
        .collect()
}

fn incomplete_finish_reason(response: &Value) -> FinishReason {
    match response
        .pointer("/incomplete_details/reason")
        .and_then(Value::as_str)
    {
        Some("max_output_tokens" | "max_tokens" | "max_prompt_tokens" | "max_time_limit") => {
            FinishReason::Length
        }
        Some("content_filter") => FinishReason::ContentFilter,
        _ => FinishReason::Other,
    }
}

fn upstream_event_error(value: &Value) -> ProviderError {
    let code = upstream_error_field(value, "code");
    let error_type = upstream_error_field(value, "type");
    let message = upstream_error_field(value, "message");
    let kind = if classify_grok_quota_failure(code, error_type, message).is_some() {
        ProviderErrorKind::QuotaExhausted
    } else {
        match code {
            Some("invalid_request" | "invalid_prompt") => ProviderErrorKind::InvalidRequest,
            Some("unsupported" | "unsupported_feature") => ProviderErrorKind::Unsupported,
            Some("unauthorized" | "invalid_token") => ProviderErrorKind::Unauthorized,
            Some("permission_denied") => ProviderErrorKind::PermissionDenied,
            Some("rate_limit_exceeded") => ProviderErrorKind::RateLimited,
            _ => ProviderErrorKind::Unavailable,
        }
    };
    let mut error = ProviderError::new(kind, UpstreamSendState::Sent)
        .with_raw_upstream_error(ovload_core::error::RawUpstreamError::new(value.to_string()));
    if let Some(code) = code {
        error = error.with_upstream_code(OpaqueUpstreamValue::new(code.to_owned()));
    }
    // Structured errors provide client-visible details and retry classification.
    // Scrub account identifiers from messages and do not expose unstructured text to clients.
    if let Some(message) = message {
        error = error.with_client_visible_upstream_error(ClientVisibleUpstreamError::new(
            scrub_account_fingerprints(message),
            code.map(str::to_owned),
            error_type.map(str::to_owned),
        ));
    }
    error
}

fn upstream_error_field<'a>(value: &'a Value, field: &str) -> Option<&'a str> {
    value
        .pointer(&format!("/error/{field}"))
        .or_else(|| value.pointer(&format!("/response/error/{field}")))
        .or_else(|| value.get(field))
        .and_then(Value::as_str)
}

fn protocol_error(error: impl std::error::Error + Send + Sync + 'static) -> ProviderError {
    protocol_error_marker().with_source(error)
}

fn protocol_error_marker() -> ProviderError {
    ProviderError::new(ProviderErrorKind::Protocol, UpstreamSendState::Sent)
        .redact_sensitive_context("invalid upstream event")
}
