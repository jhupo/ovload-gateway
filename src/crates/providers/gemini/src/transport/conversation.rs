//! Validate tool history before sending a generation request or refreshing its credentials.

use std::collections::{HashMap, HashSet};

use ovload_protocol::gemini::{GeminiContent, GenerateContentPayload, ProtocolGeminiError};

pub fn normalize(
    mut payload: GenerateContentPayload,
) -> Result<GenerateContentPayload, ProtocolGeminiError> {
    let mut pending_by_id = HashMap::new();
    let mut pending_by_name = HashMap::new();
    let mut seen_ids = HashSet::new();
    let mut merged: Vec<GeminiContent> = Vec::with_capacity(payload.contents.len());
    for mut content in payload.contents {
        let role = content.role.get_or_insert_with(|| "user".to_owned());
        if !matches!(role.as_str(), "user" | "model") || content.parts.is_empty() {
            return Err(ProtocolGeminiError::InvalidRequest(
                "invalid conversation turn",
            ));
        }
        for part in &mut content.parts {
            if let Some(call) = &mut part.function_call {
                if call.args.is_null() {
                    call.args = serde_json::json!({});
                }
                if role != "model" || call.name.is_empty() || !call.args.is_object() {
                    return Err(ProtocolGeminiError::InvalidRequest("invalid function call"));
                }
                if let Some(id) = &call.id {
                    if id.is_empty() || !seen_ids.insert(id.clone()) {
                        return Err(ProtocolGeminiError::InvalidRequest(
                            "invalid function call ID",
                        ));
                    }
                    pending_by_id.insert(id.clone(), call.name.clone());
                } else {
                    *pending_by_name.entry(call.name.clone()).or_insert(0usize) += 1;
                }
            }
            if let Some(result) = &part.function_response {
                if role != "user" || !result.response.is_object() {
                    return Err(ProtocolGeminiError::InvalidRequest(
                        "invalid function result",
                    ));
                }
                let matched = if let Some(id) = &result.id {
                    pending_by_id.remove(id).as_deref() == Some(result.name.as_str())
                } else if let Some(count) = pending_by_name.get_mut(&result.name) {
                    let pending = *count > 0;
                    *count = count.saturating_sub(1);
                    pending
                } else {
                    false
                };
                if !matched {
                    return Err(ProtocolGeminiError::InvalidRequest(
                        "function result must match a preceding call",
                    ));
                }
            }
        }
        if let Some(previous) = merged.last_mut().filter(|turn| turn.role == content.role) {
            previous.parts.extend(content.parts);
        } else {
            merged.push(content);
        }
    }
    payload.contents = merged;
    Ok(payload)
}
