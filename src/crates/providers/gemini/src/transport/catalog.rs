//! Gemini 双通道模型目录、思考等级变体归一化、模型组（`ModelGroupKey`）与准入策略

use std::collections::{BTreeMap, BTreeSet};

use crate::credential::model::GeminiChannelKind;

const THINKING_EFFORT_SUFFIXES: [&str; 6] = [
    "-minimal", "-low", "-medium", "-high", "-xhigh", "-max",
];

/// 识别并剥离 Antigravity 模型 ID 尾部的思考等级后缀（如 `claude-opus-5-5-high` -> `("claude-opus-5-5", Some("high"))`）
#[must_use]
pub fn split_thinking_effort_suffix(model_id: &str) -> (&str, Option<&str>) {
    let lower = model_id.to_ascii_lowercase();
    for suffix in THINKING_EFFORT_SUFFIXES {
        if lower.ends_with(suffix) && model_id.len() > suffix.len() {
            let base = &model_id[..model_id.len() - suffix.len()];
            let effort = &suffix[1..];
            return (base, Some(effort));
        }
    }
    (model_id, None)
}

/// 剥离显示名尾部的思考等级标签（如 `"Claude Opus 5.5 (High)"` / `"Claude Opus 5.5 Medium"` -> `"Claude Opus 5.5"`）
fn normalize_display_name(raw: &str, base_id: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return base_id.to_owned();
    }
    for suffix in [
        " (Minimal)",
        " (Low)",
        " (Medium)",
        " (High)",
        " (XHigh)",
        " (Max)",
        " Minimal",
        " Low",
        " Medium",
        " High",
        " XHigh",
        " Max",
    ] {
        if trimmed.len() > suffix.len()
            && trimmed[trimmed.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
        {
            return trimmed[..trimmed.len() - suffix.len()].trim().to_owned();
        }
    }
    trimmed.to_owned()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeminiCatalogModel {
    pub id: String,
    pub display_name: String,
}

/// 合并思考等级变体后的 Gemini / Antigravity 目录快照，保留 `base_id + effort -> upstream_id` 映射
#[derive(Debug, Clone, Default)]
pub struct GeminiCatalogSnapshot {
    models: Vec<GeminiCatalogModel>,
    exact_ids: BTreeSet<String>,
    variants_by_base: BTreeMap<String, BTreeMap<String, String>>,
}

impl GeminiCatalogSnapshot {
    #[must_use]
    pub fn from_raw_models(entries: &[(String, Option<String>)]) -> Self {
        let mut exact_ids = BTreeSet::new();
        let mut variants_by_base: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
        let mut display_by_base: BTreeMap<String, String> = BTreeMap::new();
        let mut order: Vec<String> = Vec::new();

        for (raw_id, display_name) in entries {
            let trimmed = raw_id.trim();
            if trimmed.is_empty() {
                continue;
            }
            exact_ids.insert(trimmed.to_owned());
            let (base, effort) = split_thinking_effort_suffix(trimmed);
            let base_key = base.to_owned();
            if !display_by_base.contains_key(&base_key) {
                order.push(base_key.clone());
                let label = display_name
                    .as_deref()
                    .map_or_else(|| base_key.clone(), |d| normalize_display_name(d, &base_key));
                display_by_base.insert(base_key.clone(), label);
            }
            if let Some(effort_name) = effort {
                variants_by_base
                    .entry(base_key)
                    .or_default()
                    .insert(effort_name.to_owned(), trimmed.to_owned());
            } else {
                variants_by_base
                    .entry(base_key)
                    .or_default()
                    .insert("base".to_owned(), trimmed.to_owned());
            }
        }

        let models = order
            .into_iter()
            .map(|id| {
                let display_name = display_by_base
                    .remove(&id)
                    .unwrap_or_else(|| id.clone());
                GeminiCatalogModel { id, display_name }
            })
            .collect();

        Self {
            models,
            exact_ids,
            variants_by_base,
        }
    }

    #[must_use]
    pub fn models(&self) -> &[GeminiCatalogModel] {
        &self.models
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.models.is_empty()
    }

    /// 将合并后的模型 ID + 可选思考等级还原为上游真实模型 ID
    #[must_use]
    pub fn resolve_upstream_model(&self, requested_model: &str, effort: Option<&str>) -> String {
        let normalized_effort = effort
            .map(|e| e.trim().to_ascii_lowercase())
            .filter(|e| !e.is_empty() && e != "default");

        let (base, inline_effort) = split_thinking_effort_suffix(requested_model);
        let desired_effort = normalized_effort.as_deref().or(inline_effort);

        if let Some(variants) = self.variants_by_base.get(base) {
            if let Some(target_effort) = desired_effort {
                if target_effort == "none" {
                    if let Some(base_exact) = variants.get("base") {
                        return base_exact.clone();
                    }
                    if let Some(low) = variants.get("low").or_else(|| variants.get("minimal")) {
                        return low.clone();
                    }
                } else if let Some(found) = variants.get(target_effort) {
                    return found.clone();
                } else if target_effort == "xhigh"
                    && let Some(found) = variants.get("max").or_else(|| variants.get("high"))
                {
                    return found.clone();
                } else if target_effort == "max"
                    && let Some(found) = variants.get("xhigh").or_else(|| variants.get("high"))
                {
                    return found.clone();
                }
            }
            if self.exact_ids.contains(requested_model) {
                return requested_model.to_owned();
            }
            for preferred in ["base", "medium", "high", "low", "minimal", "xhigh", "max"] {
                if let Some(found) = variants.get(preferred) {
                    return found.clone();
                }
            }
            if let Some(first) = variants.values().next() {
                return first.clone();
            }
        }
        requested_model.to_owned()
    }
}

/// 归一化模型配额组标识，用于 `ProviderCooldownScope::ModelGroup`
#[must_use]
pub fn resolve_model_group(model: &str) -> &'static str {
    let lower = model.to_ascii_lowercase();
    if lower.contains("claude") {
        "claude-antigravity"
    } else if lower.contains("image") || lower.contains("imagen") {
        "gemini-image"
    } else if lower.contains("flash") {
        "gemini-2.5-flash"
    } else {
        "gemini-2.5-pro"
    }
}

/// 判定某模型是否允许经由指定通道（`antigravity` vs `geminicli`）执行
#[must_use]
pub fn channel_supports_model(channel: GeminiChannelKind, model: &str) -> bool {
    let lower = model.to_ascii_lowercase();
    match channel {
        GeminiChannelKind::Antigravity => true,
        GeminiChannelKind::GeminiCli => !lower.contains("claude") && !lower.contains("imagen"),
    }
}

/// 默认内置 Gemini / Antigravity 目录清单（仅在远端目录未同步且离线降级时使用）
#[must_use]
pub fn default_catalog_models() -> &'static [&'static str] {
    &[
        "gemini-2.5-pro",
        "gemini-2.5-flash",
        "gemini-2.5-flash-lite",
        "gemini-2.5-flash-image",
        "gemini-3-pro-preview",
        "claude-sonnet-4-5",
        "claude-sonnet-4-5-thinking",
        "claude-opus-4-6-thinking",
    ]
}
