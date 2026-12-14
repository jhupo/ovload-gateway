//! Protocol-independent audit boundary shared by HTTP, SSE and WebSocket execution.
use crate::{
    engine::{
        CommitRequirement, CoordinatedEvent, EngineError,
        authentication::ModelKeyIdentity,
        execution::{ExecutionSession, ResponseCommit},
    },
    error::GatewayError,
    event::{GatewayEvent, ProviderEvent, ProviderResponseHeader},
};
use futures::future::BoxFuture;
use serde_json::Value;
use std::sync::Arc;

#[derive(Clone)]
pub struct AuditContext {
    pub request_id: String,
    pub identity: ModelKeyIdentity,
    pub groups: Vec<String>,
    pub endpoint: String,
    pub model: String,
    pub key_name: String,
}
#[derive(Clone)]
pub struct AuditPlan {
    pub context: AuditContext,
    pub config: Value,
}
pub trait ContentAudit: Send + Sync {
    fn prepare(
        &self,
        context: AuditContext,
        input: String,
    ) -> BoxFuture<'_, Result<Option<AuditPlan>, GatewayError>>;
    fn evaluate<'a>(
        &'a self,
        plan: &'a AuditPlan,
        stage: &'a str,
        text: &'a str,
        overflow: bool,
    ) -> BoxFuture<'a, Result<(), GatewayError>>;
}

/// Extract only the latest user input text from a client request, excluding
/// system/developer prompts, assistant/model history, tool calls/results, and inline media.
pub fn append_user_input_text(value: &Value, output: &mut String, maximum: usize) {
    let mut count = output.chars().count();
    let Some(object) = value.as_object() else {
        return;
    };
    if let Some(messages) = object.get("messages").and_then(Value::as_array) {
        if let Some(last_user) = messages
            .iter()
            .rev()
            .find(|item| item.get("role").and_then(Value::as_str) == Some("user"))
        {
            append_user_message_content(last_user, output, &mut count, maximum);
        }
        return;
    }
    if let Some(contents) = object.get("contents").and_then(Value::as_array) {
        if let Some(last_user) = contents.iter().rev().find(|item| {
            matches!(
                item.get("role").and_then(Value::as_str),
                None | Some("user")
            )
        }) {
            append_gemini_user_parts(last_user, output, &mut count, maximum);
        }
        return;
    }
    if let Some(input) = object.get("input") {
        match input {
            Value::String(s) => {
                append_piece(s, output, &mut count, maximum);
                append_piece("\n", output, &mut count, maximum);
            }
            Value::Array(items) => {
                // Skip pure tool-output continuation turns and compaction triggers (no new user message).
                if matches!(
                    items
                        .last()
                        .and_then(|item| item.get("type"))
                        .and_then(Value::as_str),
                    Some(
                        "function_call_output"
                            | "custom_tool_call_output"
                            | "local_shell_call_output"
                            | "compaction_trigger"
                    )
                ) {
                    return;
                }
                if let Some(last_user) = items.iter().rev().find(|item| {
                    item.get("role").and_then(Value::as_str) == Some("user")
                        && matches!(
                            item.get("type").and_then(Value::as_str),
                            None | Some("message")
                        )
                }) {
                    append_user_message_content(last_user, output, &mut count, maximum);
                }
            }
            Value::Object(_) => {
                if input.get("role").and_then(Value::as_str) == Some("user") {
                    append_user_message_content(input, output, &mut count, maximum);
                }
            }
            _ => {}
        }
        return;
    }
    for key in ["prompt", "query"] {
        if let Some(text) = object.get(key).and_then(Value::as_str) {
            append_piece(text, output, &mut count, maximum);
            append_piece("\n", output, &mut count, maximum);
        }
    }
}

fn append_user_message_content(
    message: &Value,
    output: &mut String,
    count: &mut usize,
    maximum: usize,
) {
    if *count > maximum {
        return;
    }
    let Some(content) = message.get("content") else {
        return;
    };
    match content {
        Value::String(s) => {
            append_piece(s, output, count, maximum);
            append_piece("\n", output, count, maximum);
        }
        Value::Array(parts) => {
            for part in parts {
                if *count > maximum {
                    break;
                }
                match part {
                    Value::String(s) => {
                        append_piece(s, output, count, maximum);
                        append_piece("\n", output, count, maximum);
                    }
                    Value::Object(obj) => {
                        let part_type = obj.get("type").and_then(Value::as_str);
                        if matches!(part_type, None | Some("text" | "input_text"))
                            && let Some(text) = obj.get("text").and_then(Value::as_str)
                        {
                            append_piece(text, output, count, maximum);
                            append_piece("\n", output, count, maximum);
                        }
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

fn append_gemini_user_parts(
    content: &Value,
    output: &mut String,
    count: &mut usize,
    maximum: usize,
) {
    if *count > maximum {
        return;
    }
    let Some(parts) = content.get("parts").and_then(Value::as_array) else {
        return;
    };
    for part in parts {
        if *count > maximum {
            break;
        }
        if let Some(text) = part.get("text").and_then(Value::as_str) {
            append_piece(text, output, count, maximum);
            append_piece("\n", output, count, maximum);
        }
    }
}

/// Extract human text while excluding inline images, URLs and credentials.
pub fn append_text(value: &Value, output: &mut String, maximum: usize) {
    let mut count = output.chars().count();
    append_text_counted(value, output, &mut count, maximum);
}
fn append_piece(piece: &str, output: &mut String, count: &mut usize, maximum: usize) {
    for character in piece
        .chars()
        .take(maximum.saturating_add(1).saturating_sub(*count))
    {
        output.push(character);
        *count += 1;
    }
}
fn append_text_counted(value: &Value, output: &mut String, count: &mut usize, maximum: usize) {
    if *count > maximum {
        return;
    }
    match value {
        Value::String(s) => {
            append_piece(s, output, count, maximum);
            append_piece("\n", output, count, maximum);
        }
        Value::Array(a) => {
            for v in a {
                append_text_counted(v, output, count, maximum);
            }
        }
        Value::Object(o) => {
            for (key, v) in o {
                if [
                    "messages",
                    "input",
                    "instructions",
                    "content",
                    "contents",
                    "parts",
                    "candidates",
                    "systemInstruction",
                    "system_instruction",
                    "text",
                    "output_text",
                    "delta",
                    "output",
                    "choices",
                    "message",
                    "arguments",
                    "prompt",
                    "query",
                    "system",
                ]
                .contains(&key.as_str())
                {
                    append_text_counted(v, output, count, maximum);
                }
            }
        }
        _ => {}
    }
}
fn append_events(events: &[ProviderEvent], text: &mut String, count: &mut usize, max: usize) {
    for event in events {
        if *count > max {
            break;
        }
        let mut canonical = false;
        for fact in event.canonical_facts() {
            let piece = match fact {
                GatewayEvent::TextDelta(d) => Some(d.text.as_str()),
                GatewayEvent::ReasoningDelta(d) => Some(d.text.as_str()),
                GatewayEvent::ToolCallDelta(d) => Some(d.arguments_delta.as_str()),
                _ => None,
            };
            if let Some(piece) = piece {
                canonical = true;
                append_piece(piece, text, count, max);
            }
        }
        if !canonical && let Some(wire) = event.wire_event() {
            if wire.has_json_data() {
                append_text_counted(wire.data(), text, count, max);
            } else if let Some(bytes) = wire.raw_json_body().or(wire.raw_http_body_bytes()) {
                if let Ok(value) = serde_json::from_slice::<Value>(bytes) {
                    append_text_counted(&value, text, count, max);
                } else if let Ok(value) = std::str::from_utf8(bytes) {
                    append_piece(value, text, count, max);
                }
            }
        }
    }
}

pub struct AuditedSession {
    inner: Box<dyn ExecutionSession>,
    port: Arc<dyn ContentAudit>,
    plan: AuditPlan,
    checked: bool,
    text: String,
    text_chars: usize,
    buffered: Option<Vec<ProviderEvent>>,
}
impl AuditedSession {
    pub fn new(
        inner: Box<dyn ExecutionSession>,
        port: Arc<dyn ContentAudit>,
        plan: AuditPlan,
    ) -> Self {
        Self {
            inner,
            port,
            plan,
            checked: false,
            text: String::new(),
            text_chars: 0,
            buffered: None,
        }
    }
    fn limit(&self) -> usize {
        self.plan.config["content"]["maxOutputChars"]
            .as_str()
            .and_then(|s| s.parse().ok())
            .unwrap_or(100000)
    }
    async fn inspect(&mut self, overflow: bool) -> Result<(), EngineError> {
        if self.checked {
            return Ok(());
        }
        self.checked = true;
        if let Err(error) = self
            .port
            .evaluate(&self.plan, "output", &self.text, overflow)
            .await
        {
            let _ = self.inner.discard_pending_delivery();
            let status = self.plan.config["content"]["blockStatus"]
                .as_str()
                .and_then(|s| s.parse().ok())
                .unwrap_or(403);
            let _ = self.inner.record_client_status(status).await;
            self.inner.cancel();
            return Err(EngineError::ContentAudit(error));
        }
        Ok(())
    }
    async fn buffer(&mut self) -> Result<Vec<ProviderEvent>, EngineError> {
        let max = self.limit();
        let events = match self
            .inner
            .collect_uncommitted_bounded(max.saturating_mul(32).saturating_add(1048576))
            .await
        {
            Ok(events) => events,
            Err(EngineError::AuditBufferExceeded) => {
                self.inspect(true).await?;
                return Err(EngineError::AuditBufferExceeded);
            }
            Err(e) => return Err(e),
        };
        append_events(&events, &mut self.text, &mut self.text_chars, max);
        self.inspect(self.text_chars > max).await?;
        Ok(events)
    }
}
impl ExecutionSession for AuditedSession {
    fn response_commit(&self) -> ResponseCommit {
        self.inner.response_commit()
    }
    fn trace(&self) -> crate::diagnostics::TraceContext {
        self.inner.trace()
    }
    fn next_event(&mut self) -> BoxFuture<'_, Result<Option<CoordinatedEvent>, EngineError>> {
        Box::pin(async move {
            if self.plan.config["content"]["delivery"] == "buffered" {
                if !self.checked {
                    self.buffered = Some(self.buffer().await?);
                }
                if let Some(events) = self.buffered.take() {
                    return CoordinatedEvent::try_batch(
                        events,
                        CommitRequirement::CommitBeforeDelivery,
                    )
                    .map(Some);
                }
                return self.inner.next_event().await;
            }
            let event = self.inner.next_event().await?;
            if let Some(event) = event {
                let requirement = event.commit_requirement();
                let events = event.into_provider_events();
                let max = self.limit();
                append_events(&events, &mut self.text, &mut self.text_chars, max);
                Ok(Some(CoordinatedEvent::try_batch(events, requirement)?))
            } else {
                self.inspect(self.text_chars > self.limit()).await?;
                Ok(None)
            }
        })
    }
    fn collect_uncommitted(&mut self) -> BoxFuture<'_, Result<Vec<ProviderEvent>, EngineError>> {
        Box::pin(async move { self.buffer().await })
    }
    fn response_headers(&self) -> &[ProviderResponseHeader] {
        self.inner.response_headers()
    }
    fn response_status_code(&self) -> Option<u16> {
        self.inner.response_status_code()
    }
    fn discard_pending_delivery(&mut self) -> Result<(), EngineError> {
        self.buffered = None;
        self.inner.discard_pending_delivery()
    }
    fn commit_downstream(&mut self, status: Option<u16>) -> BoxFuture<'_, Result<(), EngineError>> {
        self.inner.commit_downstream(status)
    }
    fn record_client_status(&mut self, status: u16) -> BoxFuture<'_, Result<(), EngineError>> {
        self.inner.record_client_status(status)
    }
    fn is_finalized(&self) -> bool {
        self.checked && self.inner.is_finalized()
    }
    fn cancel(&self) {
        self.inner.cancel();
    }
    fn detach_finalize(mut self: Box<Self>) -> BoxFuture<'static, ()> {
        Box::pin(async move {
            if !self.checked && !self.text.is_empty() {
                let overflow = self.text_chars > self.limit();
                let _ = self.inspect(overflow).await;
            }
            self.inner.detach_finalize().await;
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        access::{TenantId, UserId},
        error::GatewayErrorKind,
        event::TextDelta,
        policy::ClientApiKeyId,
    };
    use serde_json::json;
    use std::sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    };
    struct Audit {
        seen: Mutex<Vec<(String, bool)>>,
    }
    impl ContentAudit for Audit {
        fn prepare(
            &self,
            _: AuditContext,
            _: String,
        ) -> BoxFuture<'_, Result<Option<AuditPlan>, GatewayError>> {
            Box::pin(async { Ok(None) })
        }
        fn evaluate<'a>(
            &'a self,
            _: &'a AuditPlan,
            _: &'a str,
            text: &'a str,
            overflow: bool,
        ) -> BoxFuture<'a, Result<(), GatewayError>> {
            Box::pin(async move {
                self.seen.lock().unwrap().push((text.to_owned(), overflow));
                if text.contains("secret") || overflow {
                    Err(GatewayError::new(GatewayErrorKind::PolicyDenied, "blocked"))
                } else {
                    Ok(())
                }
            })
        }
    }
    struct Session {
        events: Vec<ProviderEvent>,
        committed: Arc<AtomicUsize>,
        cancelled: Arc<AtomicUsize>,
    }
    impl ExecutionSession for Session {
        fn next_event(&mut self) -> BoxFuture<'_, Result<Option<CoordinatedEvent>, EngineError>> {
            Box::pin(async move {
                if self.events.is_empty() {
                    Ok(None)
                } else {
                    Ok(Some(CoordinatedEvent::try_batch(
                        std::mem::take(&mut self.events),
                        CommitRequirement::CommitBeforeDelivery,
                    )?))
                }
            })
        }
        fn collect_uncommitted(
            &mut self,
        ) -> BoxFuture<'_, Result<Vec<ProviderEvent>, EngineError>> {
            Box::pin(async move { Ok(std::mem::take(&mut self.events)) })
        }
        fn response_headers(&self) -> &[ProviderResponseHeader] {
            &[]
        }
        fn discard_pending_delivery(&mut self) -> Result<(), EngineError> {
            Ok(())
        }
        fn commit_downstream(&mut self, _: Option<u16>) -> BoxFuture<'_, Result<(), EngineError>> {
            Box::pin(async move {
                self.committed.fetch_add(1, Ordering::SeqCst);
                Ok(())
            })
        }
        fn record_client_status(&mut self, _: u16) -> BoxFuture<'_, Result<(), EngineError>> {
            Box::pin(async { Ok(()) })
        }
        fn is_finalized(&self) -> bool {
            self.events.is_empty()
        }
        fn cancel(&self) {
            self.cancelled.fetch_add(1, Ordering::SeqCst);
        }
        fn detach_finalize(self: Box<Self>) -> BoxFuture<'static, ()> {
            Box::pin(async {})
        }
    }
    fn session(
        text: &str,
        delivery: &str,
    ) -> (
        AuditedSession,
        Arc<Audit>,
        Arc<AtomicUsize>,
        Arc<AtomicUsize>,
    ) {
        let audit = Arc::new(Audit {
            seen: Mutex::new(vec![]),
        });
        let committed = Arc::new(AtomicUsize::new(0));
        let cancelled = Arc::new(AtomicUsize::new(0));
        let plan = AuditPlan {
            context: AuditContext {
                request_id: "audit-test".into(),
                identity: ModelKeyIdentity {
                    key_id: ClientApiKeyId::new("audit-test").unwrap(),
                    tenant_id: TenantId::new(uuid::Uuid::now_v7()),
                    user_id: UserId::new(uuid::Uuid::now_v7()),
                    key_generation: 1,
                    user_generation: 1,
                    tenant_generation: 1,
                },
                groups: vec![],
                endpoint: "test".into(),
                model: "test".into(),
                key_name: "test".into(),
            },
            config: json!({"content":{"delivery":delivery,"maxOutputChars":"128","blockStatus":"403"}}),
        };
        let inner = Session {
            events: vec![ProviderEvent::canonical(GatewayEvent::TextDelta(
                TextDelta {
                    content_index: 0,
                    text: text.into(),
                },
            ))],
            committed: committed.clone(),
            cancelled: cancelled.clone(),
        };
        (
            AuditedSession::new(Box::new(inner), audit.clone(), plan),
            audit,
            committed,
            cancelled,
        )
    }
    #[test]
    fn unicode_limits_exclude_image_urls_and_credentials() {
        let value = json!({"messages":[{"content":[{"text":"中文"},{"image_url":{"url":"secret-image-url"}}]}],"api_key":"private-key"});
        let mut text = String::new();
        append_text(&value, &mut text, 128);
        assert_eq!(text, "中文\n");
        let mut text = String::new();
        append_text(&json!({"input":"你好世界"}), &mut text, 2);
        assert_eq!(text, "你好世");
    }
    #[test]
    fn buffered_block_checks_before_any_delivery_or_commit() {
        futures::executor::block_on(async {
            let (mut s, audit, committed, cancelled) = session("a secret response", "buffered");
            assert!(matches!(
                s.next_event().await,
                Err(EngineError::ContentAudit(_))
            ));
            assert_eq!(committed.load(Ordering::SeqCst), 0);
            assert_eq!(cancelled.load(Ordering::SeqCst), 1);
            assert_eq!(audit.seen.lock().unwrap()[0].0, "a secret response");
        });
    }
    #[test]
    fn approved_stream_retains_commit_barrier_and_exact_events() {
        futures::executor::block_on(async {
            let (mut s, audit, committed, _) = session("hello", "buffered");
            let batch = s.next_event().await.unwrap().unwrap();
            assert_eq!(
                batch.commit_requirement(),
                CommitRequirement::CommitBeforeDelivery
            );
            let facts = batch.into_provider_events();
            assert!(
                matches!(&facts[0].canonical_facts()[0],GatewayEvent::TextDelta(d) if d.text=="hello")
            );
            s.commit_downstream(Some(200)).await.unwrap();
            assert!(s.next_event().await.unwrap().is_none());
            assert_eq!(committed.load(Ordering::SeqCst), 1);
            assert_eq!(audit.seen.lock().unwrap().len(), 1);
        });
    }
    #[test]
    fn json_delivery_and_overflow_use_the_same_policy_gate() {
        futures::executor::block_on(async {
            let (mut s, _, committed, _) = session("secret", "buffered");
            assert!(matches!(
                s.collect_uncommitted().await,
                Err(EngineError::ContentAudit(_))
            ));
            assert_eq!(committed.load(Ordering::SeqCst), 0);
            let (mut s, audit, _, _) = session(&"a".repeat(200), "buffered");
            assert!(s.collect_uncommitted().await.is_err());
            assert!(audit.seen.lock().unwrap()[0].1);
        });
    }
    #[test]
    fn observe_stream_is_delivered_then_evaluated_once() {
        futures::executor::block_on(async {
            let (mut s, audit, _, _) = session("hello", "observe");
            assert!(s.next_event().await.unwrap().is_some());
            assert!(audit.seen.lock().unwrap().is_empty());
            assert!(!s.is_finalized());
            s.commit_downstream(Some(200)).await.unwrap();
            assert!(s.next_event().await.unwrap().is_none());
            assert_eq!(audit.seen.lock().unwrap().len(), 1);
            assert!(s.is_finalized());
        });
    }
    #[test]
    fn gemini_native_request_and_response_text_are_extracted_without_inline_media() {
        let request = serde_json::json!({
            "systemInstruction": {"parts": [{"text": "be safe"}]},
            "contents": [{
                "role": "user",
                "parts": [
                    {"text": "check this prompt"},
                    {"inlineData": {"mimeType": "audio/wav", "data": "UklGRg=="}}
                ]
            }]
        });
        let mut req_text = String::new();
        append_text(&request, &mut req_text, 1024);
        assert!(req_text.contains("be safe"));
        assert!(req_text.contains("check this prompt"));
        assert!(!req_text.contains("UklGRg=="));

        let response = serde_json::json!({
            "candidates": [{
                "content": {"role": "model", "parts": [{"text": "safe reply"}]}
            }]
        });
        let mut resp_text = String::new();
        append_text(&response, &mut resp_text, 1024);
        assert!(resp_text.contains("safe reply"));
    }
    #[test]
    fn user_input_audit_extracts_only_latest_user_turn_across_protocols() {
        // OpenAI Chat Completions: ignores system, earlier user, and assistant history
        let chat = serde_json::json!({
            "messages": [
                {"role": "system", "content": "secret system prompt"},
                {"role": "user", "content": "first user turn"},
                {"role": "assistant", "content": "assistant reply"},
                {"role": "user", "content": [
                    {"type": "text", "text": "latest chat turn"},
                    {"type": "image_url", "image_url": {"url": "data:image/png;base64,AAA"}}
                ]}
            ]
        });
        let mut out = String::new();
        append_user_input_text(&chat, &mut out, 1024);
        assert_eq!(out.trim(), "latest chat turn");

        // OpenAI Responses array: ignores instructions, developer, tool calls/outputs, and older user turns
        let responses = serde_json::json!({
            "instructions": "long codex instructions",
            "input": [
                {"type": "message", "role": "developer", "content": "dev rules"},
                {"type": "message", "role": "user", "content": [{"type": "input_text", "text": "old turn"}]},
                {"type": "function_call", "name": "shell", "arguments": "{\"cmd\":\"ls\"}"},
                {"type": "function_call_output", "call_id": "c1", "output": "file list"},
                {"type": "message", "role": "user", "content": [{"type": "input_text", "text": "latest responses turn"}]}
            ]
        });
        out.clear();
        append_user_input_text(&responses, &mut out, 1024);
        assert_eq!(out.trim(), "latest responses turn");

        // OpenAI Responses string input: ignores instructions
        let responses_str = serde_json::json!({
            "instructions": "system instructions",
            "input": "single string input"
        });
        out.clear();
        append_user_input_text(&responses_str, &mut out, 1024);
        assert_eq!(out.trim(), "single string input");

        // Claude Messages: ignores system, assistant, and tool_result blocks
        let claude = serde_json::json!({
            "system": "claude system prompt",
            "messages": [
                {"role": "user", "content": "old claude turn"},
                {"role": "assistant", "content": [{"type": "text", "text": "claude reply"}]},
                {"role": "user", "content": [
                    {"type": "tool_result", "tool_use_id": "t1", "content": "tool stdout"},
                    {"type": "text", "text": "latest claude turn"}
                ]}
            ]
        });
        out.clear();
        append_user_input_text(&claude, &mut out, 1024);
        assert_eq!(out.trim(), "latest claude turn");

        // Gemini Native: ignores systemInstruction, model turns, and inlineData
        let gemini = serde_json::json!({
            "systemInstruction": {"parts": [{"text": "gemini system"}]},
            "contents": [
                {"role": "user", "parts": [{"text": "old gemini turn"}]},
                {"role": "model", "parts": [{"text": "model reply"}]},
                {"role": "user", "parts": [
                    {"text": "latest gemini turn"},
                    {"inlineData": {"mimeType": "audio/wav", "data": "UklGRg=="}}
                ]}
            ]
        });
        out.clear();
        append_user_input_text(&gemini, &mut out, 1024);
        assert_eq!(out.trim(), "latest gemini turn");

        // Pure tool_result continuation yields empty string (no new user prompt)
        let tool_only = serde_json::json!({
            "messages": [
                {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "t1", "content": "ok"}]}
            ]
        });
        out.clear();
        append_user_input_text(&tool_only, &mut out, 1024);
        assert!(out.trim().is_empty());

        // Compaction trigger yields empty string (context compression, no new user prompt)
        let compaction = serde_json::json!({
            "input": [
                {"type": "message", "role": "user", "content": [{"type": "input_text", "text": "older history"}]},
                {"type": "compaction_trigger"}
            ]
        });
        out.clear();
        append_user_input_text(&compaction, &mut out, 1024);
        assert!(out.trim().is_empty());
    }
}
