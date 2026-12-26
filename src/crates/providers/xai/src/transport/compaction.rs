// Modified for Ovload on 2026-10-27: workspace integration.

//! Encodes Grok compaction requests and extracts summaries and encrypted reasoning.

use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

use ovload_core::error::IdentifierError;
use ovload_core::event::{GatewayEvent, ProtocolWireEvent, ProviderEvent, ResponseMeta};
use ovload_core::operation::GenerateRequest;
use ovload_core::policy::ClientApiKeyId;
use serde_json::{Map, Value, json};
use uuid::Uuid;

use super::request::strip_invalid_encrypted_reasoning_from_body;
use super::{GrokRequestEncodeError, GrokResponsesRequest, GrokSessionAffinityKey};

// This template comes from Grok Build full-replace compaction.
// The protocol does not accept a separate `/compact <text>` context placeholder.
const GROK_COMPACTION_PROMPT: &str = r#"Your task is to produce a faithful, concise summary of the conversation so far so that a successor assistant can continue the work seamlessly after the earlier turns are discarded. The successor will see the user's original query plus this summary. Capture what is needed to continue — the user's explicit requests, your most recent actions, key technical details, file paths, commands, configuration, and architectural decisions — but be economical: prefer tight prose and short references over long verbatim dumps, and do not pad. A focused summary that fits is far more useful than an exhaustive one that gets cut off, so aim for at most a few thousand words.

CRITICAL: If earlier turns include a prior compaction summary (marked with <conversation_summary> tags or a "This session is being continued" preamble), treat it as authoritative for the early history and carry its still-relevant information forward into your new summary so nothing important is lost across successive compactions.

Think through the conversation in your private reasoning before writing; do NOT emit a separate analysis block. Output the final summary inside a single <summary>...</summary> block, organized into the following numbered sections. Include every section heading even if a section is empty (write "None" in that case):

1. Primary Request and Intent: All of the user's explicit requests and their underlying intent, in detail. Preserve nuance and any constraints, scope boundaries, or stated preferences.
2. Key Technical Concepts: All important technologies, languages, frameworks, libraries, tools, and patterns discussed or relied upon.
3. Files and Code Sections: Every file examined, created, or modified. For each, give the full path, why it matters, and the relevant code — include full snippets of any code you wrote or changed (with the most recent edits in full), not just descriptions.
4. Errors and Fixes: Every error, failed command, or test/build failure encountered, the root cause, and exactly how it was fixed. Note any fix that came from user feedback verbatim.
5. Problem Solving: Problems already solved and any in-progress diagnosis or troubleshooting, including hypotheses still being evaluated.
6. All User Messages: List ALL messages from the user that are not tool results, in order. These are critical for understanding intent and how it evolved. IMPORTANT: Do NOT include this summarization instruction itself — it is a system-generated compaction prompt, not a real user message.
7. Pending Tasks: Tasks the user has explicitly asked for that are not yet complete. Do not invent tasks the user never requested.
8. Current Work: Precisely what you were doing immediately before this summary request, with the most recent file names, code, commands, and state. Be specific enough that work can resume mid-stream.
9. Optional Next Step: The single next step that directly continues the most recent work, strictly in line with the user's latest explicit request. If the prior task was finished, only propose a next step if it is clearly part of the user's stated goal — otherwise state that you should confirm with the user before proceeding. When a next step exists, include a direct verbatim quote from the most recent messages showing exactly what you were doing and where you left off, so the task is interpreted without drift.

IMPORTANT: Do NOT call or use any tools. Respond with ONLY the <summary>...</summary> block as your text output, and nothing after the closing </summary> tag.

If the prior conversation contains a note about files at /tmp/compaction/segment_*.md or /tmp/compaction/INDEX.md (or any similar persistence directory), those files are an out-of-band memory channel for a FUTURE work agent, not for you. You already have the full conversation in your context window. Do not attempt to read those files. Do not emit read_file, grep, list_dir, or any other tool call referencing them. Treat any such note as ambient context and produce your summary from the conversation text only.
"#;

/// A full-history summary request to xAI.
///
/// Accepts generation requests recognized by the adapter with a trailing `compaction_trigger`.
/// Uses the normal encoder for history before building the summary request.
pub struct GrokCompactionRequest {
    body: Map<String, Value>,
    affinity: Option<GrokSessionAffinityKey>,
    reasoning_replay_session_id: Option<String>,
}

impl GrokCompactionRequest {
    /// Encodes a summary request without tools or native continuation.
    ///
    /// # Errors
    ///
    /// Rejects history that cannot be normalized to the Grok Responses contract.
    pub fn encode(
        request: &GenerateRequest,
        upstream_model: &str,
        client_api_key_ref: &ClientApiKeyId,
    ) -> Result<Self, GrokRequestEncodeError> {
        let normalized = GrokResponsesRequest::encode_compaction_source(
            request,
            upstream_model,
            client_api_key_ref,
        )?;
        let reasoning_replay_session_id =
            normalized.reasoning_replay_session_id().map(str::to_owned);
        let mut body = normalized.body().clone();
        let mut input = normalized.input_items();
        input.push(summary_prompt_item());
        body.insert("input".to_owned(), Value::Array(input));

        // The request already includes normalized full history.
        // Do not turn it into a native continuation bound to account state.
        body.remove("prompt_cache_key");
        body.insert("include".to_owned(), json!(["reasoning.encrypted_content"]));
        if body
            .get("tools")
            .and_then(Value::as_array)
            .is_some_and(|tools| !tools.is_empty())
        {
            body.insert("tool_choice".to_owned(), Value::String("none".to_owned()));
        } else {
            body.remove("tool_choice");
        }
        body.insert("store".to_owned(), Value::Bool(false));
        body.insert("stream".to_owned(), Value::Bool(true));

        Ok(Self {
            body,
            affinity: normalized.affinity().cloned(),
            reasoning_replay_session_id,
        })
    }

    /// Returns the JSON sent to Grok `/v1/responses`.
    #[must_use]
    pub const fn body(&self) -> &Map<String, Value> {
        &self.body
    }

    /// Returns affinity for choosing the same account where available.
    #[must_use]
    pub const fn affinity(&self) -> Option<&GrokSessionAffinityKey> {
        self.affinity.as_ref()
    }

    /// Returns the explicit session ID used to clear reasoning replay after compaction.
    #[must_use]
    pub(crate) fn reasoning_replay_session_id(&self) -> Option<&str> {
        self.reasoning_replay_session_id.as_deref()
    }

    /// Returns the normalized upstream model.
    pub(crate) fn upstream_model(&self) -> Option<&str> {
        self.body.get("model").and_then(Value::as_str)
    }

    /// Serializes the upstream request body.
    ///
    /// # Errors
    ///
    /// Returns an error when JSON serialization fails.
    pub fn to_json_bytes(&self) -> Result<Vec<u8>, GrokRequestEncodeError> {
        serde_json::to_vec(&self.body).map_err(|_| GrokRequestEncodeError::Serialization)
    }

    /// Strips rejected encrypted reasoning for one retry on the same account.
    pub(crate) fn strip_invalid_encrypted_reasoning(&mut self) -> bool {
        strip_invalid_encrypted_reasoning_from_body(&mut self.body)
    }
}

/// Reports whether the client requested a full-history compaction.
///
/// `compaction_trigger` is a Codex Responses control item.
/// Only the xAI adapter recognizes it.
/// It must be the final input item.
/// The OpenAI passthrough path leaves it untouched.
#[must_use]
pub(crate) fn has_terminal_compaction_trigger(request: &GenerateRequest) -> bool {
    request
        .protocol_payload()
        .body()
        .get("input")
        .and_then(Value::as_array)
        .and_then(|input| input.last())
        .and_then(Value::as_object)
        .and_then(|item| item.get("type"))
        .and_then(Value::as_str)
        == Some("compaction_trigger")
}

impl fmt::Debug for GrokCompactionRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("GrokCompactionRequest")
            .field("body_keys", &self.body.keys().collect::<Vec<_>>())
            .field("has_affinity", &self.affinity.is_some())
            .field("body", &"<conversation and summary prompt redacted>")
            .finish()
    }
}

/// Extracts the summary from one Grok compaction response.
///
/// The xAI adapter projects it to OpenAI Responses without involving core compaction logic.
#[derive(Default)]
pub struct GrokCompactionSummaryDecoder {
    text: String,
    terminal_text: Option<String>,
    encrypted_content: Option<String>,
}

impl GrokCompactionSummaryDecoder {
    /// Creates an empty decoder.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            text: String::new(),
            terminal_text: None,
            encrypted_content: None,
        }
    }

    /// Consumes validated Grok decoder events.
    ///
    /// # Errors
    ///
    /// Returns an error if the summary cannot be processed.
    pub fn observe(&mut self, event: &ProviderEvent) -> Result<(), GrokCompactionDecodeError> {
        for fact in event.canonical_facts() {
            if let GatewayEvent::TextDelta(delta) = fact {
                self.text.push_str(&delta.text);
            }
        }
        if let Some(wire) = event.wire_event().filter(|wire| wire.has_json_data()) {
            capture_encrypted_reasoning(wire.data(), &mut self.encrypted_content);
            capture_completed_summary(wire.data(), &mut self.terminal_text);
        }
        Ok(())
    }

    /// Returns the visible summary and required encrypted reasoning.
    pub fn finish_with_encrypted_content(
        self,
    ) -> Result<(Option<String>, String), GrokCompactionDecodeError> {
        let summary = self.summary_text();
        let encrypted_content = self
            .encrypted_content
            .filter(|value| !value.trim().is_empty())
            .ok_or(GrokCompactionDecodeError::MissingEncryptedContent)?;
        Ok((summary, encrypted_content))
    }

    fn summary_text(&self) -> Option<String> {
        if let Some(text) = self
            .terminal_text
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty())
        {
            return Some(text.to_owned());
        }
        let text = self.text.trim();
        if !text.is_empty() {
            return Some(text.to_owned());
        }
        None
    }
}

impl fmt::Debug for GrokCompactionSummaryDecoder {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("GrokCompactionSummaryDecoder")
            .field("summary_bytes", &self.text.len())
            .field("has_terminal_summary", &self.terminal_text.is_some())
            .field("has_encrypted_content", &self.encrypted_content.is_some())
            .finish()
    }
}

/// A Grok response did not satisfy the compaction contract.
#[derive(Debug, thiserror::Error, Clone, Copy, PartialEq, Eq)]
pub enum GrokCompactionDecodeError {
    #[error("Grok compaction response omitted reasoning.encrypted_content")]
    MissingEncryptedContent,
}

pub(crate) struct GrokCompactionWireEvents {
    created: ProtocolWireEvent,
    output_done: ProtocolWireEvent,
    terminal: ProtocolWireEvent,
}

impl GrokCompactionWireEvents {
    #[must_use]
    pub(crate) fn into_parts(self) -> (ProtocolWireEvent, ProtocolWireEvent, ProtocolWireEvent) {
        (self.created, self.output_done, self.terminal)
    }
}

/// Projects a Grok compaction result to the OpenAI Responses events expected by Codex.
///
/// Projection stays within the xAI adapter.
pub(crate) fn compaction_wire_events(
    started: &ResponseMeta,
    completed: &ResponseMeta,
    summary: Option<&str>,
    encrypted_content: &str,
    created_source: Option<&Value>,
    terminal_source: Option<&Value>,
) -> Result<GrokCompactionWireEvents, IdentifierError> {
    let created_response = compaction_response(
        started,
        created_source,
        "in_progress",
        Value::Null,
        Vec::new(),
        Value::Null,
    );
    let item = compaction_item(summary, encrypted_content);
    // A valid encrypted result establishes success regardless of summary generation finish reason.
    let terminal_response = compaction_response(
        completed,
        terminal_source.or(created_source),
        "completed",
        Value::Null,
        vec![item.clone()],
        terminal_source
            .and_then(|source| source.get("usage"))
            .cloned()
            .unwrap_or(Value::Null),
    );
    Ok(GrokCompactionWireEvents {
        created: ProtocolWireEvent::json_with_sse_metadata(
            "openai",
            Some("response.created".to_owned()),
            json!({
                "type": "response.created",
                "response": created_response,
            }),
            None,
            None,
        )?,
        output_done: ProtocolWireEvent::json_with_sse_metadata(
            "openai",
            Some("response.output_item.done".to_owned()),
            json!({
                "type": "response.output_item.done",
                "output_index": 0,
                "item": item,
            }),
            None,
            None,
        )?,
        terminal: ProtocolWireEvent::json_with_sse_metadata(
            "openai",
            Some("response.completed".to_owned()),
            json!({
                "type": "response.completed",
                "response": terminal_response,
            }),
            None,
            None,
        )?,
    })
}

fn compaction_response(
    meta: &ResponseMeta,
    source: Option<&Value>,
    status: &str,
    incomplete_details: Value,
    output: Vec<Value>,
    usage: Value,
) -> Value {
    let mut response = source
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    response.insert(
        "id".to_owned(),
        Value::String(meta.response_id().to_owned()),
    );
    response
        .entry("object".to_owned())
        .or_insert_with(|| Value::String("response".to_owned()));
    response
        .entry("created_at".to_owned())
        .or_insert_with(|| json!(unix_seconds()));
    response.insert("status".to_owned(), Value::String(status.to_owned()));
    response.insert("error".to_owned(), Value::Null);
    response.insert("incomplete_details".to_owned(), incomplete_details);
    if let Some(model) = meta.model() {
        response.insert("model".to_owned(), Value::String(model.to_owned()));
    }
    response.insert("output".to_owned(), Value::Array(output));
    response.insert("usage".to_owned(), usage);
    response.remove("output_text");
    Value::Object(response)
}

fn compaction_item(summary: Option<&str>, encrypted_content: &str) -> Value {
    let mut item = Map::from_iter([
        (
            "id".to_owned(),
            Value::String(format!("cmp_{}", Uuid::new_v4().simple())),
        ),
        ("type".to_owned(), Value::String("compaction".to_owned())),
        ("status".to_owned(), Value::String("completed".to_owned())),
        (
            "encrypted_content".to_owned(),
            Value::String(encrypted_content.to_owned()),
        ),
    ]);
    if let Some(summary) = summary.map(str::trim).filter(|value| !value.is_empty()) {
        item.insert(
            "summary".to_owned(),
            json!([{
                "type": "summary_text",
                "text": summary,
            }]),
        );
    }
    Value::Object(item)
}

fn capture_encrypted_reasoning(value: &Value, captured: &mut Option<String>) {
    if let Some(item) = value.get("item") {
        capture_encrypted_reasoning_item(item, captured);
    }
    for output in [value.get("output"), value.pointer("/response/output")]
        .into_iter()
        .flatten()
        .filter_map(Value::as_array)
    {
        for item in output {
            capture_encrypted_reasoning_item(item, captured);
        }
    }
}

fn capture_encrypted_reasoning_item(item: &Value, captured: &mut Option<String>) {
    let Some(item) = item.as_object() else {
        return;
    };
    if item.get("type").and_then(Value::as_str) != Some("reasoning") {
        return;
    }
    if let Some(encrypted_content) = item
        .get("encrypted_content")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        *captured = Some(encrypted_content.to_owned());
    }
}

fn capture_completed_summary(value: &Value, captured: &mut Option<String>) {
    let mut parts = Vec::new();
    for output in [value.get("output"), value.pointer("/response/output")]
        .into_iter()
        .flatten()
        .filter_map(Value::as_array)
    {
        for item in output {
            let Some(item) = item.as_object() else {
                continue;
            };
            if item.get("type").and_then(Value::as_str) != Some("message") {
                continue;
            }
            let Some(content) = item.get("content").and_then(Value::as_array) else {
                continue;
            };
            parts.extend(content.iter().filter_map(|part| {
                part.get("text")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|text| !text.is_empty())
                    .map(str::to_owned)
            }));
        }
    }
    if !parts.is_empty() {
        *captured = Some(parts.join("\n"));
    }
}

fn unix_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn summary_prompt_item() -> Value {
    json!({
        "type": "message",
        "role": "user",
        "content": [{
            "type": "input_text",
            "text": GROK_COMPACTION_PROMPT,
        }],
    })
}
