//! Gemini model catalogs, thinking variants, and model-group admission.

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
    fn base_model_routes_by_thinking_effort_with_deterministic_default() {
        let catalog = GeminiCatalogSnapshot::from_catalog_entries([
            ("alpha-low".into(), None, Some("alpha".into())),
            ("alpha-medium".into(), None, Some("alpha".into())),
            ("alpha-high".into(), None, Some("alpha".into())),
            ("alpha-xhigh".into(), None, Some("alpha".into())),
            ("plain".into(), None, None),
            ("independent-high".into(), None, None),
        ]);
        // Public catalog collapses thinking variants into one unified base model.
        let public_ids: Vec<String> = catalog.public_models().into_iter().map(|m| m.id).collect();
        assert_eq!(public_ids, vec!["alpha", "independent-high", "plain"]);
        // Unified base model resolves by effort (defaulting to medium).
        assert_eq!(
            catalog.resolve_upstream_model("alpha", None),
            Some("alpha-medium")
        );
        assert_eq!(
            catalog.resolve_upstream_model("alpha", Some("high")),
            Some("alpha-high")
        );
        assert_eq!(
            catalog.resolve_upstream_model("alpha", Some("extra_high")),
            Some("alpha-xhigh")
        );
        assert_eq!(catalog.resolve_upstream_model("alpha", Some("max")), None);
        // Exact variant ID still resolves when matching or switching within the same family.
        assert_eq!(
            catalog.resolve_upstream_model("alpha-high", None),
            Some("alpha-high")
        );
        assert_eq!(
            catalog.resolve_upstream_model("alpha-high", Some("high")),
            Some("alpha-high")
        );
        assert_eq!(
            catalog.resolve_upstream_model("alpha-high", Some("low")),
            Some("alpha-low")
        );
        assert_eq!(catalog.resolve_upstream_model("plain", None), Some("plain"));
        assert_eq!(catalog.resolve_upstream_model("plain", Some("low")), None);
        assert_eq!(
            catalog.resolve_upstream_model("independent-high", Some("high")),
            None
        );
    }
}

/// Split a recognized thinking suffix from an Antigravity model ID.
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
    pub family_display_name: Option<String>,
    pub pricing_parent: Option<String>,
    pub thinking_level: Option<String>,
    pub quota_group: Option<String>,
    pub text_generation: bool,
    pub count_tokens: bool,
    pub image_generation: bool,
    pub model_enum: Option<String>,
    pub supports_thinking: bool,
    pub max_output_tokens: Option<u32>,
}

impl GeminiCatalogModel {
    pub(crate) fn supports(&self, operation: ovload_core::operation::OperationKind) -> bool {
        use ovload_core::operation::OperationKind;
        match operation {
            OperationKind::Generate => self.text_generation,
            OperationKind::CountTokens => self.count_tokens,
            OperationKind::GenerateImage => self.image_generation,
            _ => false,
        }
    }
}

/// Public unified model entry (collapsing thinking-level variants under their base model ID).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeminiPublicCatalogModel {
    pub id: String,
    pub display_name: String,
    pub operations: std::collections::BTreeSet<ovload_core::operation::OperationKind>,
    pub max_output_tokens: Option<u32>,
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
                    family_display_name: None,
                    pricing_parent,
                    thinking_level,
                    quota_group: None,
                    text_generation: true,
                    count_tokens: true,
                    image_generation: false,
                    model_enum: None,
                    supports_thinking: false,
                    max_output_tokens: None,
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

    /// Collapse thinking-level variants into unified base models for public/admin lists.
    #[must_use]
    pub fn public_models(&self) -> Vec<GeminiPublicCatalogModel> {
        use ovload_core::operation::OperationKind;
        let mut grouped = std::collections::BTreeMap::new();
        for model in &self.models {
            let mut publish = |id: &str, label: &str, operation| {
                let entry = grouped.entry(id.to_owned()).or_insert_with(|| GeminiPublicCatalogModel {
                    id: id.to_owned(),
                    display_name: label.to_owned(),
                    operations: Default::default(),
                    max_output_tokens: model.max_output_tokens,
                });
                entry.operations.insert(operation);
                entry.max_output_tokens = entry.max_output_tokens.zip(model.max_output_tokens)
                    .map(|(current, limit)| current.min(limit));
            };
            if model.text_generation {
                if let (Some(parent), Some(_)) = (&model.pricing_parent, &model.thinking_level) {
                    let label = model.family_display_name.as_deref().unwrap_or(parent);
                    publish(parent, label, OperationKind::Generate);
                    if model.count_tokens {
                        publish(parent, label, OperationKind::CountTokens);
                    }
                } else {
                    publish(&model.id, &model.display_name, OperationKind::Generate);
                    if model.count_tokens {
                        publish(&model.id, &model.display_name, OperationKind::CountTokens);
                    }
                }
            }
            if model.image_generation {
                publish(&model.id, &model.display_name, OperationKind::GenerateImage);
            }
        }
        grouped.into_values().collect()
    }

    pub(crate) fn model(&self, id: &str) -> Option<&GeminiCatalogModel> {
        let index = self
            .models
            .binary_search_by(|model| model.id.as_str().cmp(id))
            .ok()?;
        self.models.get(index)
    }

    pub(crate) fn image_model(&self, id: &str) -> Option<&GeminiCatalogModel> {
        self.model(id).filter(|model| model.image_generation)
    }

    pub(crate) fn resolve_for_operation(
        &self,
        requested_model: &str,
        effort: Option<&str>,
        operation: ovload_core::operation::OperationKind,
    ) -> Option<&GeminiCatalogModel> {
        use ovload_core::operation::OperationKind;
        match operation {
            OperationKind::GenerateImage => self.image_model(requested_model),
            OperationKind::Generate | OperationKind::CountTokens => {
                let id = self.resolve_upstream_model(requested_model, effort)?;
                self.model(id).filter(|model| model.supports(operation))
            }
            _ => None,
        }
    }

    #[must_use]
    pub fn resolve_upstream_model(
        &self,
        requested_model: &str,
        effort: Option<&str>,
    ) -> Option<&str> {
        let normalized_effort = effort.map(|level| {
            if level == "extra_high" {
                "xhigh"
            } else {
                level
            }
        });
        if let Ok(index) = self
            .models
            .binary_search_by(|m| m.id.as_str().cmp(requested_model))
            && self.models[index].text_generation
        {
            let entry = &self.models[index];
            let Some(level) = normalized_effort else {
                return Some(entry.id.as_str());
            };
            if entry.thinking_level.as_deref() == Some(level) {
                return Some(entry.id.as_str());
            }
            if let Some(parent) = entry.pricing_parent.as_deref() {
                return self
                    .models
                    .iter()
                    .find(|m| {
                        m.text_generation
                            && m.pricing_parent.as_deref() == Some(parent)
                            && m.thinking_level.as_deref() == Some(level)
                    })
                    .map(|m| m.id.as_str());
            }
            return None;
        }

        let family_variants: Vec<&GeminiCatalogModel> = self
            .models
            .iter()
            .filter(|m| {
                m.text_generation
                    && m.pricing_parent.as_deref() == Some(requested_model)
                    && m.thinking_level.is_some()
            })
            .collect();
        if family_variants.is_empty() {
            return None;
        }
        if let Some(level) = normalized_effort {
            return family_variants
                .into_iter()
                .find(|m| m.thinking_level.as_deref() == Some(level))
                .map(|m| m.id.as_str());
        }
        for preferred in ["medium", "high", "low", "xhigh", "minimal", "max"] {
            if let Some(found) = family_variants
                .iter()
                .find(|m| m.thinking_level.as_deref() == Some(preferred))
            {
                return Some(found.id.as_str());
            }
        }
        family_variants.first().map(|m| m.id.as_str())
    }
}
