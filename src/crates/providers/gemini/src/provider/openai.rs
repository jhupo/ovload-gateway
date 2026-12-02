//! Project Gemini generation facts onto the Responses wire used by both OpenAI endpoints.
use ovload_core::{
    error::{ProviderError, ProviderErrorKind},
    event::{FinishReason, GatewayEvent, ProtocolWireEvent, ProviderEvent},
    upstream::UpstreamSendState,
};
use serde_json::{Value, json};

#[derive(Default)]
pub(super) struct OpenAiOutput {
    sequence: u64,
    summarize: bool,
    summary: String,
    summary_index: Option<usize>,
    summary_closed: bool,
    response: Value,
    text: String,
    text_index: Option<usize>,
    items: Vec<Value>,
    grounding: Option<Value>,
}

pub(super) fn invalid_stream() -> ProviderError {
    ProviderError::new(ProviderErrorKind::Protocol, UpstreamSendState::Sent)
}

impl OpenAiOutput {
    pub(super) fn new(summarize: bool) -> Self {
        Self {
            summarize,
            ..Self::default()
        }
    }

    pub(super) fn observe_grounding(&mut self, payload: Option<&Value>) {
        if let Some(meta) = payload.and_then(|v| v.pointer("/candidates/0/groundingMetadata"))
            && meta
                .get("groundingChunks")
                .and_then(Value::as_array)
                .is_some_and(|v| !v.is_empty())
        {
            self.grounding = Some(meta.clone());
        }
    }

    pub(super) fn project(
        &mut self,
        facts: Vec<GatewayEvent>,
    ) -> Result<Vec<ProviderEvent>, ProviderError> {
        let mut frames = Vec::new();
        for fact in &facts {
            match fact {
                GatewayEvent::Started(meta) => {
                    self.response = json!({"id":meta.response_id(),"object":"response","model":meta.model(),
                        "created_at":chrono::Utc::now().timestamp(),"status":"in_progress","output":[]});
                    frames.push(json!({"type":"response.created","response":self.response}));
                }
                GatewayEvent::ReasoningDelta(delta) if self.summarize && !self.summary_closed => {
                    if self.summary.len().saturating_add(delta.text.len()) > 8 * 1024 * 1024 {
                        return Err(invalid_stream());
                    }
                    let id = format!(
                        "rs_{}",
                        self.response["id"].as_str().ok_or_else(invalid_stream)?
                    );
                    let idx = match self.summary_index {
                        Some(idx) => idx,
                        None => {
                            let idx = self.items.len();
                            self.add_item(json!({"type":"reasoning","id":id,"status":"in_progress","summary":[]}), &mut frames)?;
                            frames.push(json!({"type":"response.reasoning_summary_part.added","output_index":idx,"summary_index":0,"item_id":id,"part":{"type":"summary_text","text":""}}));
                            self.summary_index = Some(idx);
                            idx
                        }
                    };
                    self.summary.push_str(&delta.text);
                    frames.push(json!({"type":"response.reasoning_summary_text.delta","output_index":idx,"summary_index":0,"item_id":id,"delta":delta.text}));
                }
                GatewayEvent::TextDelta(delta) => {
                    self.close_summary(&mut frames);
                    if self.text.len().saturating_add(delta.text.len()) > 8 * 1024 * 1024 {
                        return Err(invalid_stream());
                    }
                    let id = format!(
                        "msg_{}",
                        self.response["id"].as_str().ok_or_else(invalid_stream)?
                    );
                    let part = json!({"type":"output_text","text":"","annotations":[]});
                    let idx = match self.text_index {
                        Some(idx) => idx,
                        None => {
                            let idx = self.items.len();
                            let item = json!({"type":"message","id":id,"status":"in_progress","role":"assistant","content":[]});
                            self.add_item(item, &mut frames)?;
                            frames.push(json!({"type":"response.content_part.added","output_index":idx,"content_index":0,"item_id":id,"part":part}));
                            self.text_index = Some(idx);
                            idx
                        }
                    };
                    self.text.push_str(&delta.text);
                    frames.push(json!({"type":"response.output_text.delta","output_index":idx,"content_index":0,"item_id":id,"delta":delta.text}));
                }
                GatewayEvent::ToolCallDelta(call) => {
                    self.close_summary(&mut frames);
                    let idx = self.items.len();
                    let id = format!("fc_{idx}");
                    let item = json!({"id":id,"type":"function_call","status":"in_progress","call_id":call.call_id,"name":call.name,"arguments":""});
                    self.add_item(item, &mut frames)?;
                    frames.push(json!({"type":"response.function_call_arguments.delta","output_index":idx,"item_id":id,"delta":call.arguments_delta}));
                    self.items[idx]["arguments"] = json!(call.arguments_delta);
                }
                GatewayEvent::Usage(u) => {
                    if let (Some(input), Some(total)) = (u.input_tokens, u.total_tokens)
                        && let Some(output) = total.checked_sub(input)
                    {
                        let mut usage = json!({"input_tokens":input,"output_tokens":output,"total_tokens":total});
                        if let Some(n) = u.reasoning_output_tokens {
                            usage["output_tokens_details"] = json!({"reasoning_tokens":n});
                        }
                        if let Some(n) = u.cached_input_tokens {
                            usage["input_tokens_details"] = json!({"cached_tokens":n});
                        }
                        self.response["usage"] = usage;
                    }
                }
                GatewayEvent::Completed(meta) => {
                    self.close_summary(&mut frames);
                    let mut annotations = Vec::new();
                    let mut search_index = None;
                    if let Some(meta) = self.grounding.take() {
                        let (sources, citations) = search_evidence(&meta, &self.text);
                        annotations = citations;
                        if !sources.is_empty() {
                            let idx = self.items.len();
                            let query = meta
                                .pointer("/webSearchQueries/0")
                                .and_then(Value::as_str)
                                .unwrap_or_default();
                            let item = json!({"id":format!("ws_{}",self.response["id"].as_str().ok_or_else(invalid_stream)?),
                                "type":"web_search_call","status":"in_progress","action":{"type":"search","query":query,"sources":sources}});
                            self.add_item(item, &mut frames)?;
                            search_index = Some(idx);
                        }
                    }
                    for (idx, item) in self.items.iter_mut().enumerate() {
                        if Some(idx) == self.summary_index {
                            continue;
                        }
                        item["status"] = json!("completed");
                        if Some(idx) == self.text_index {
                            for (i, citation) in annotations.iter().enumerate() {
                                frames.push(json!({"type":"response.output_text.annotation.added","output_index":idx,"content_index":0,"item_id":item["id"],"annotation_index":i,"annotation":citation}));
                            }
                            let part = json!({"type":"output_text","text":self.text,"annotations":annotations});
                            frames.push(json!({"type":"response.output_text.done","output_index":idx,"item_id":item["id"],"content_index":0,"text":self.text}));
                            frames.push(json!({"type":"response.content_part.done","output_index":idx,"item_id":item["id"],"content_index":0,"part":part}));
                            item["content"] = json!([part]);
                        } else if search_index != Some(idx) {
                            frames.push(json!({"type":"response.function_call_arguments.done","output_index":idx,"item_id":item["id"],"name":item["name"],"arguments":item["arguments"]}));
                        }
                        frames.push(json!({"type":"response.output_item.done","output_index":idx,"item":item}));
                    }
                    let reason = match meta.finish_reason() {
                        Some(FinishReason::Length) => Some("max_output_tokens"),
                        Some(FinishReason::ContentFilter) => Some("content_filter"),
                        _ => None,
                    };
                    let status = if reason.is_some() {
                        "incomplete"
                    } else {
                        "completed"
                    };
                    self.response["output"] = Value::Array(std::mem::take(&mut self.items));
                    self.response["status"] = json!(status);
                    if let Some(reason) = reason {
                        self.response["incomplete_details"] = json!({"reason":reason});
                    }
                    frames.push(
                        json!({"type":format!("response.{status}"),"response":self.response}),
                    );
                }
                _ => {}
            }
        }
        let mut events = Vec::new();
        for mut frame in frames {
            frame["sequence_number"] = json!(self.sequence);
            self.sequence += 1;
            let kind = frame["type"].as_str().map(str::to_owned);
            let wire =
                ProtocolWireEvent::json("openai", kind, frame).map_err(|_| invalid_stream())?;
            events.push(ProviderEvent::wire(wire));
        }
        if let Some(last) = events.pop() {
            events.push(facts.into_iter().fold(last, ProviderEvent::with_fact));
        } else if let Some(event) = super::dispatch::canonical_batch(facts) {
            events.push(event);
        }
        Ok(events)
    }

    fn close_summary(&mut self, frames: &mut Vec<Value>) {
        if self.summary_closed {
            return;
        }
        self.summary_closed = true;
        if let Some(idx) = self.summary_index {
            let item = &mut self.items[idx];
            let part = json!({"type":"summary_text","text":self.summary});
            frames.push(json!({"type":"response.reasoning_summary_text.done","output_index":idx,"item_id":item["id"],"summary_index":0,"text":self.summary}));
            frames.push(json!({"type":"response.reasoning_summary_part.done","output_index":idx,"item_id":item["id"],"summary_index":0,"part":part}));
            item["status"] = json!("completed");
            item["summary"] = json!([part]);
            frames.push(json!({"type":"response.output_item.done","output_index":idx,"item":item}));
        }
    }

    fn add_item(&mut self, item: Value, frames: &mut Vec<Value>) -> Result<(), ProviderError> {
        if self.items.len() >= 128 {
            return Err(invalid_stream());
        }
        frames.push(json!({"type":"response.output_item.added","output_index":self.items.len(),"item":item}));
        self.items.push(item);
        Ok(())
    }
}

// Gemini segments use UTF-8 byte offsets. Responses citations use character indexes.
fn search_evidence(meta: &Value, text: &str) -> (Vec<Value>, Vec<Value>) {
    let Some(chunks) = meta["groundingChunks"].as_array() else {
        return (vec![], vec![]);
    };
    let web_source = |chunk: &Value| -> Option<(String, String)> {
        let web = chunk.get("web")?;
        let url = web["uri"].as_str()?.trim();
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            return None;
        }
        Some((
            url.to_owned(),
            web["title"].as_str().unwrap_or(url).to_owned(),
        ))
    };
    let sources = chunks
        .iter()
        .take(256)
        .filter_map(web_source)
        .map(|(url, _)| json!({"type":"url","url":url}))
        .collect();
    let mut annotations = Vec::new();
    for support in meta["groundingSupports"]
        .as_array()
        .into_iter()
        .flatten()
        .take(256)
    {
        let segment = &support["segment"];
        let Some(end) = segment["endIndex"]
            .as_u64()
            .and_then(|v| usize::try_from(v).ok())
        else {
            continue;
        };
        let start = segment["startIndex"]
            .as_u64()
            .and_then(|v| usize::try_from(v).ok())
            .unwrap_or(0);
        let Some(span) = text.get(start..end) else {
            continue;
        };
        if span.is_empty() || segment["text"].as_str().is_some_and(|s| s != span) {
            continue;
        }
        let start_index = text[..start].chars().count();
        let end_index = start_index + span.chars().count();
        for index in support["groundingChunkIndices"]
            .as_array()
            .into_iter()
            .flatten()
        {
            if annotations.len() >= 256 {
                break;
            }
            if let Some((url, title)) = index
                .as_u64()
                .and_then(|i| usize::try_from(i).ok())
                .filter(|i| *i < 256)
                .and_then(|i| chunks.get(i))
                .and_then(web_source)
            {
                annotations.push(json!({"type":"url_citation","url":url,"title":title,"start_index":start_index,"end_index":end_index}));
            }
        }
    }
    (sources, annotations)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ovload_core::event::{ResponseMeta, TextDelta};

    #[test]
    fn cherry_chat_stream_finishes_with_usage_after_thinking() {
        use ovload_core::event::ReasoningDelta;
        use ovload_protocol::openai::chat::ChatStreamConverter;
        let mut out = OpenAiOutput::default();
        let mut chat = ChatStreamConverter::new("gemini".into(), true);
        let meta = ResponseMeta::new("r1", "gemini");
        let usage = crate::transport::billing::usage_from_metadata(
            &ovload_protocol::gemini::GeminiUsageMetadata {
                prompt_token_count: Some(3),
                candidates_token_count: Some(2),
                total_token_count: Some(6),
                thoughts_token_count: Some(1),
                ..Default::default()
            },
        );
        let mut frames = Vec::new();
        for facts in [
            vec![
                GatewayEvent::Started(meta.clone()),
                GatewayEvent::ReasoningDelta(ReasoningDelta {
                    content_index: 0,
                    text: "thought".into(),
                }),
            ],
            vec![GatewayEvent::TextDelta(TextDelta {
                content_index: 1,
                text: "hello".into(),
            })],
            vec![
                GatewayEvent::Usage(usage),
                GatewayEvent::Completed(meta.with_finish_reason(FinishReason::Stop)),
            ],
        ] {
            for event in out.project(facts).unwrap() {
                if let Some(wire) = event.wire_event() {
                    frames.extend(
                        chat.push(format!("data: {}\n\n", wire.data()).as_bytes())
                            .unwrap(),
                    );
                }
            }
        }
        frames.extend(chat.push(b"data: [DONE]\n\n").unwrap());
        chat.finish().unwrap();
        let output = String::from_utf8(frames.concat()).unwrap();
        let mut data: Vec<_> = output
            .lines()
            .filter_map(|line| line.strip_prefix("data: "))
            .collect();
        assert_eq!(data.pop(), Some("[DONE]"));
        let chunks: Vec<Value> = data
            .iter()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        let (last, preceding) = chunks.split_last().unwrap();
        assert_eq!(last["choices"], json!([]));
        assert_eq!(last["usage"]["prompt_tokens"], 3);
        assert_eq!(last["usage"]["completion_tokens"], 3);
        assert_eq!(
            last["usage"]["completion_tokens_details"]["reasoning_tokens"],
            1
        );
        assert_eq!(last["usage"]["total_tokens"], 6);
        let (finish, deltas) = preceding.split_last().unwrap();
        assert_eq!(finish["choices"][0]["finish_reason"], "stop");
        assert!(
            deltas
                .iter()
                .all(|chunk| chunk["choices"][0]["finish_reason"].is_null())
        );
        let text: String = deltas
            .iter()
            .filter_map(|chunk| chunk["choices"][0]["delta"]["content"].as_str())
            .collect();
        assert_eq!(text, "hello");
    }

    #[test]
    fn requested_summary_is_separate_from_assistant_text() {
        let mut out = OpenAiOutput::new(true);
        let meta = ResponseMeta::new("r1", "gemini");
        let first = out
            .project(vec![
                GatewayEvent::Started(meta.clone()),
                GatewayEvent::ReasoningDelta(ovload_core::event::ReasoningDelta {
                    content_index: 0,
                    text: "outline".into(),
                }),
                GatewayEvent::TextDelta(TextDelta {
                    content_index: 1,
                    text: "answer".into(),
                }),
            ])
            .unwrap();
        let kinds: Vec<_> = first
            .iter()
            .filter_map(|e| e.wire_event()?.event_type())
            .collect();
        assert_eq!(
            kinds,
            [
                "response.created",
                "response.output_item.added",
                "response.reasoning_summary_part.added",
                "response.reasoning_summary_text.delta",
                "response.reasoning_summary_text.done",
                "response.reasoning_summary_part.done",
                "response.output_item.done",
                "response.output_item.added",
                "response.content_part.added",
                "response.output_text.delta",
            ]
        );
        let late_thought = out
            .project(vec![GatewayEvent::ReasoningDelta(
                ovload_core::event::ReasoningDelta {
                    content_index: 2,
                    text: "late outline".into(),
                },
            )])
            .unwrap();
        assert!(
            late_thought
                .iter()
                .all(|event| event.wire_event().is_none())
        );
        let end = out
            .project(vec![GatewayEvent::Completed(
                meta.with_finish_reason(FinishReason::Stop),
            )])
            .unwrap();
        let response = &end.last().unwrap().wire_event().unwrap().data()["response"];
        assert_eq!(response["output"][0]["summary"][0]["text"], "outline");
        assert_eq!(response["output"][1]["content"][0]["text"], "answer");
    }

    #[test]
    fn citations_use_character_offsets_and_skip_invalid_segments() {
        let meta = json!({"groundingChunks":[{"web":{"uri":"https://example.org","title":"Example"}}],
            "groundingSupports":[{"segment":{"startIndex":3,"endIndex":6,"text":"界"},"groundingChunkIndices":[0]},
            {"segment":{"startIndex":1,"endIndex":3},"groundingChunkIndices":[0]}]});
        let (sources, citations) = search_evidence(&meta, "世界");
        assert_eq!(sources.len(), 1);
        assert_eq!(citations.len(), 1);
        assert_eq!(citations[0]["start_index"], 1);
        assert_eq!(citations[0]["end_index"], 2);
    }

    #[test]
    fn first_text_and_finish_have_openai_wire_and_single_terminal_fact() {
        let mut out = OpenAiOutput::default();
        let meta = ResponseMeta::new("r1", "gemini");
        let first = out
            .project(vec![
                GatewayEvent::Started(meta.clone()),
                GatewayEvent::TextDelta(TextDelta {
                    content_index: 1,
                    text: "hello".into(),
                }),
            ])
            .unwrap();
        let kinds: Vec<_> = first
            .iter()
            .filter_map(|e| e.wire_event())
            .map(|w| (w.protocol(), w.event_type()))
            .collect();
        assert_eq!(
            kinds,
            vec![
                ("openai", Some("response.created")),
                ("openai", Some("response.output_item.added")),
                ("openai", Some("response.content_part.added")),
                ("openai", Some("response.output_text.delta"))
            ]
        );
        let end = out
            .project(vec![GatewayEvent::Completed(
                meta.with_finish_reason(FinishReason::Length),
            )])
            .unwrap();
        let last = end.last().unwrap();
        let wire = last.wire_event().unwrap();
        assert_eq!(wire.event_type(), Some("response.incomplete"));
        assert_eq!(
            wire.data().pointer("/response/output/0/content/0/text"),
            Some(&json!("hello"))
        );
        assert!(matches!(
            last.canonical_facts(),
            [GatewayEvent::Completed(_)]
        ));
    }
}
