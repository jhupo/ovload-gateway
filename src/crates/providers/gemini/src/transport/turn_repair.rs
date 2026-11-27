//! 对话轮次自愈：修复孤立 `functionCall`/`functionResponse`、合并连续同角色与清理尾随 `thought`

use std::collections::HashSet;

use ovload_protocol::gemini::{GeminiContent, GenerateContentPayload};

/// 纯函数：确保发往 `v1internal` 的 `contents` 满足角色交替与工具配对不变量
#[must_use]
pub fn repair_conversation_turns(mut payload: GenerateContentPayload) -> GenerateContentPayload {
    // 1. 收集全部已配对的工具调用名称/ID，剔除孤立 functionResponse
    let mut declared_calls: HashSet<String> = HashSet::new();
    for content in &payload.contents {
        for part in &content.parts {
            if let Some(fc) = &part.function_call {
                if let Some(id) = &fc.id {
                    declared_calls.insert(id.clone());
                }
                declared_calls.insert(fc.name.clone());
            }
        }
    }

    let mut filtered: Vec<GeminiContent> = Vec::with_capacity(payload.contents.len());
    for mut content in payload.contents {
        content.parts.retain(|part| {
            if let Some(fr) = &part.function_response {
                let id_ok = fr
                    .id
                    .as_ref()
                    .is_some_and(|id| declared_calls.contains(id));
                let name_ok = declared_calls.contains(&fr.name);
                return id_ok || name_ok;
            }
            true
        });
        if !content.parts.is_empty() {
            filtered.push(content);
        }
    }

    // 2. 合并连续同角色轮次
    let mut merged: Vec<GeminiContent> = Vec::with_capacity(filtered.len());
    for content in filtered {
        let same_role = merged
            .last()
            .is_some_and(|prev| prev.role == content.role);
        if same_role && let Some(prev) = merged.last_mut() {
            prev.parts.extend(content.parts);
        } else {
            merged.push(content);
        }
    }

    // 3. 清理最后一个 model 轮次中悬空未闭合的尾随 thought part
    if let Some(last) = merged.last_mut()
        && last.role.as_deref() == Some("model")
    {
        while last
            .parts
            .last()
            .is_some_and(|p| p.thought == Some(true) && p.function_call.is_none())
        {
            last.parts.pop();
        }
    }
    merged.retain(|c| !c.parts.is_empty());

    payload.contents = merged;
    payload
}
