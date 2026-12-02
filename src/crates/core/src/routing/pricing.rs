//! Resolve each eligible candidate's exact tariff before the first upstream attempt.

use std::{collections::BTreeMap, sync::Arc};

use crate::{
    account::FastMode,
    metering::{ModelPriceOverride, PricingOverrides, merge_model_price_override},
    operation::Operation,
    validation::RoutingError,
};

use super::{FrozenAccountScope, ProviderCandidate, ProviderKind, RoutingPlan};

pub(super) type PricingParents = BTreeMap<ProviderKind, BTreeMap<String, String>>;

pub(super) struct ProviderTariffs<'a> {
    defaults: Option<&'a BTreeMap<String, ModelPriceOverride>>,
    configured: Option<&'a BTreeMap<String, ModelPriceOverride>>,
    parents: Option<&'a BTreeMap<String, String>>,
}

impl RoutingPlan {
    pub fn require_model_pricing(
        mut self,
        operation: &Operation,
        defaults: &PricingOverrides,
    ) -> Result<Self, RoutingError> {
        let operation_fee = match operation {
            Operation::Search(_) => Some("search"),
            Operation::ProviderHttp(request) if request.endpoint() == "realtime-calls" => {
                Some("realtime")
            }
            _ => None,
        };
        // Images keep their model in the JSON body. Skip embedded image data when reading it.
        #[derive(serde::Deserialize)]
        struct EndpointModel {
            model: Option<String>,
        }
        let native_body = match operation {
            Operation::GenerateImage(request) => Some(request.payload().body()),
            _ => None,
        };
        let native_model = match operation {
            Operation::Search(search) => search.pricing_model(),
            _ => native_body
                .and_then(|body| serde_json::from_slice::<EndpointModel>(body).ok()?.model),
        };
        let mut candidates = Vec::new();
        let mut prices = PricingOverrides::new();
        for candidate in self.candidates.iter() {
            let bound_model = candidate.upstream_model().map(|model| model.as_str());
            let Some(model) = bound_model.or(native_model.as_deref()) else {
                if operation_fee.is_some()
                    || matches!(
                        operation,
                        Operation::Generate(_) | Operation::GenerateImage(_)
                    )
                {
                    continue;
                }
                candidates.push(candidate.clone());
                continue;
            };
            let provider = candidate.provider().as_str();
            let band = required_band(operation, candidate, self.fast_mode());
            let tariffs = ProviderTariffs::new(
                candidate.provider(),
                defaults,
                &self.configured_prices,
                &self.pricing_parents,
            );
            let Some(mut price) = tariffs.resolve(
                &self.account_scope,
                self.pricing_model.as_deref(),
                model,
                operation_fee,
                band,
            ) else {
                continue;
            };
            if bound_model.is_some()
                && self.account_scope.group_pricing().is_some()
                && let Some(frozen) = self
                    .pricing
                    .get(provider)
                    .and_then(|models| models.get(model))
            {
                price.multiplier_bps = frozen.multiplier_bps;
            }
            prices
                .entry(provider.to_owned())
                .or_default()
                .insert(model.to_owned(), price);
            candidates.push(candidate.clone());
        }
        if candidates.is_empty() {
            return Err(RoutingError::ModelPricingUnavailable);
        }
        self.candidates = Arc::from(candidates);
        self.pricing = Arc::new(prices);
        Ok(self)
    }
}

impl<'a> ProviderTariffs<'a> {
    pub(super) fn new(
        provider: &ProviderKind,
        defaults: &'a PricingOverrides,
        configured: &'a PricingOverrides,
        parents: &'a PricingParents,
    ) -> Self {
        Self {
            defaults: defaults.get(provider.as_str()),
            configured: configured.get(provider.as_str()),
            parents: parents.get(provider),
        }
    }

    fn catalog_price(&self, model: &str) -> Option<ModelPriceOverride> {
        let base = self.defaults.and_then(|entries| entries.get(model));
        let configured = self.configured.and_then(|entries| entries.get(model));
        merge_model_price_override(base.cloned(), configured)
    }

    /// A parent is usable only when the provider explicitly declared the relationship.
    pub(super) fn resolve(
        &self,
        scope: &FrozenAccountScope,
        public_model: Option<&str>,
        upstream_model: &str,
        operation_fee: Option<&str>,
        band: &str,
    ) -> Option<ModelPriceOverride> {
        let exact_override = self
            .configured
            .and_then(|entries| entries.get(upstream_model));
        if exact_override.is_some_and(|entry| entry.deleted) {
            return None;
        }
        let parent = self.parents.and_then(|parents| parents.get(upstream_model));
        let parent = parent.filter(|id| {
            !self
                .configured
                .and_then(|entries| entries.get(*id))
                .is_some_and(|price| price.deleted)
        });
        let inherited = parent.and_then(|id| self.catalog_price(id));
        let exact_default = self
            .defaults
            .and_then(|entries| entries.get(upstream_model));
        let default = merge_model_price_override(inherited, exact_default);
        let mut resolved = merge_model_price_override(default, exact_override);
        if let Some((multiplier, group)) = scope.group_pricing() {
            let patches = [
                parent.map(String::as_str),
                Some(upstream_model),
                public_model,
            ]
            .into_iter()
            .flatten()
            .filter_map(|id| group.model_prices.get(id));
            let patch = patches.fold(None, |lower, higher| {
                let lower: crate::metering::GroupTokenPrices = lower.unwrap_or_default();
                Some(crate::metering::GroupTokenPrices {
                    input: higher.input.or(lower.input),
                    output: higher.output.or(lower.output),
                    cache_read: higher.cache_read.or(lower.cache_read),
                    cache_write: higher.cache_write.or(lower.cache_write),
                })
            });
            if let Some(patch) = patch.filter(|_| operation_fee.is_none()) {
                let rates =
                    patch.resolve(resolved.as_ref().and_then(|p| p.bands.get("standard")))?;
                let entry = resolved.get_or_insert_with(|| ModelPriceOverride {
                    search_call_usd: None,
                    realtime_session_usd: None,
                    deleted: false,
                    multiplier_bps: 10_000,
                    bands: Default::default(),
                });
                entry.bands.insert("standard".into(), rates);
            }
            if let Some(price) = &mut resolved {
                price.multiplier_bps = group.multiplier_at(*multiplier, chrono::Utc::now());
            }
        }
        let price = resolved?;
        let available = match operation_fee {
            Some(kind) => price.operation_cost(kind).is_some(),
            None => price.bands.contains_key("standard") && price.bands.contains_key(band),
        };
        available.then_some(price)
    }
}

fn required_band(
    operation: &Operation,
    candidate: &ProviderCandidate,
    fast_mode: FastMode,
) -> &'static str {
    let request = match operation {
        Operation::GenerateImage(_) => return "image",
        Operation::Generate(request) => request,
        _ => return "standard",
    };
    let tier = request
        .protocol_payload()
        .body()
        .get("service_tier")
        .and_then(serde_json::Value::as_str)
        .map(str::trim);
    if candidate.provider().as_str() == "openai"
        && request.protocol_payload().protocol() == "openai"
    {
        match (fast_mode, tier) {
            (FastMode::Disabled, Some("fast" | "priority")) => return "standard",
            (FastMode::Enabled, None | Some("default"))
                if candidate.model_presentation().is_some_and(|model| {
                    model
                        .service_tiers()
                        .iter()
                        .any(|tier| tier.id() == "priority")
                }) =>
            {
                return "fast";
            }
            _ => {}
        }
    }
    match (candidate.provider().as_str(), tier) {
        (_, None | Some("standard" | "default"))
        | ("openai" | "openai_api" | "claude", Some("auto")) => "standard",
        (_, Some("priority")) => "fast",
        ("openai" | "openai_api" | "claude" | "gemini", Some("fast")) => "fast",
        ("openai" | "openai_api" | "claude" | "gemini", Some("flex"))
        | ("claude", Some("batch")) => "flex",
        ("openai" | "openai_api", Some("ultrafast")) => "ultrafast",
        _ => "",
    }
}
