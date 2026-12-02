//! Gemini 双通道模型目录、思考等级变体归一化、模型组（`ModelGroupKey`）与准入策略

use crate::credential::model::GeminiChannelKind;

const THINKING_EFFORT_SUFFIXES: [&str; 6] =
    ["-minimal", "-low", "-medium", "-high", "-xhigh", "-max"];

/// Gemini's native enum spelling differs from the OpenAI effort value.
pub(crate) fn native_thinking_level(effort: &str) -> Option<&'static str> {
    match effort {
        "minimal" => Some("MINIMAL"),
        "low" => Some("LOW"),
        "medium" => Some("MEDIUM"),
        "high" => Some("HIGH"),
        "xhigh" | "extra_high" => Some("EXTRA_HIGH"),
        _ => None,
    }
}

#[cfg(test)]
mod level_tests {
    use super::*;
    #[test]
    fn extra_high_uses_native_enum_spelling() {
        assert_eq!(native_thinking_level("xhigh"), Some("EXTRA_HIGH"));
        assert_eq!(native_thinking_level("high"), Some("HIGH"));
    }

    #[test]
    fn exact_models_never_substitute_another_effort() {
        let catalog = GeminiCatalogSnapshot::from_catalog_entries([
            ("alpha-high".into(), None, Some("alpha".into())),
            ("alpha-xhigh".into(), None, Some("alpha".into())),
            ("plain".into(), None, None),
            ("independent-high".into(), None, None),
        ]);
        assert_eq!(
            catalog.resolve_upstream_model("alpha-high", Some("high")),
            Some("alpha-high")
        );
        assert_eq!(
            catalog.resolve_upstream_model("alpha-xhigh", Some("extra_high")),
            Some("alpha-xhigh")
        );
        assert_eq!(catalog.resolve_upstream_model("plain", None), Some("plain"));
        for (id, effort) in [
            ("alpha", None),
            ("alpha", Some("high")),
            ("alpha-low", None),
            ("alpha-high", Some("low")),
            ("alpha-xhigh", Some("max")),
            ("plain", Some("low")),
            ("independent-high", Some("high")),
        ] {
            assert_eq!(catalog.resolve_upstream_model(id, effort), None);
        }
    }
}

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeminiCatalogModel {
    pub id: String,
    pub display_name: String,
    pub pricing_parent: Option<String>,
    pub thinking_level: Option<String>,
    pub quota_group: Option<String>,
}

/// Exact model IDs the account's selection catalog actually exposes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GeminiCatalogSnapshot {
    models: Vec<GeminiCatalogModel>,
}

impl GeminiCatalogSnapshot {
    #[must_use]
    pub fn from_selectable_models(entries: Vec<(String, Option<String>)>) -> Self {
        Self::from_catalog_entries(entries.into_iter().map(|(id, label)| (id, label, None)))
    }

    pub(crate) fn from_catalog_entries(
        entries: impl IntoIterator<Item = (String, Option<String>, Option<String>)>,
    ) -> Self {
        let models = entries
            .into_iter()
            .filter_map(|(id, label, pricing_parent)| {
                if id.is_empty() || id.trim() != id {
                    return None;
                }
                let display_name = label
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| id.clone());
                let thinking_level = pricing_parent.as_ref().and_then(|parent| {
                    id.strip_prefix(parent.as_str())?
                        .strip_prefix('-')
                        .map(str::to_owned)
                });
                Some(GeminiCatalogModel {
                    id,
                    display_name,
                    pricing_parent,
                    thinking_level,
                    quota_group: None,
                })
            })
            .collect();
        Self::from_qualified_models(models)
    }

    pub(crate) fn from_qualified_models(mut models: Vec<GeminiCatalogModel>) -> Self {
        models.sort_by(|a, b| a.id.cmp(&b.id));
        models.dedup_by(|a, b| a.id == b.id);
        Self { models }
    }

    #[must_use]
    pub fn models(&self) -> &[GeminiCatalogModel] {
        &self.models
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.models.is_empty()
    }

    #[must_use]
    pub fn resolve_upstream_model(
        &self,
        requested_model: &str,
        effort: Option<&str>,
    ) -> Option<&str> {
        let index = self
            .models
            .binary_search_by(|m| m.id.as_str().cmp(requested_model))
            .ok()?;
        if let Some(level) = effort {
            let level = if level == "extra_high" {
                "xhigh"
            } else {
                level
            };
            if self.models[index].thinking_level.as_deref() != Some(level) {
                return None;
            }
        }
        Some(self.models[index].id.as_str())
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
