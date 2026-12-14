//! Resolve each eligible candidate's exact tariff before the first upstream attempt.

use std::{collections::BTreeMap, sync::Arc};

use crate::{
    metering::{
        ModelPriceOverride, OperationFee, PricingOverrides, canonical_pricing_provider,
        merge_model_price_override, pricing_model_for_provider,
    },
    operation::Operation,
    validation::RoutingError,
};

use super::{FrozenAccountScope, ProviderKind, RoutingPlan};

pub(super) type PricingParents = BTreeMap<String, BTreeMap<String, String>>;

pub(super) struct ProviderTariffs<'a> {
    provider: &'a str,
    defaults: &'a PricingOverrides,
    configured: &'a PricingOverrides,
    parents: &'a PricingParents,
}

impl RoutingPlan {
    pub fn require_model_pricing(
        self,
        operation: &Operation,
        defaults: &PricingOverrides,
    ) -> Result<Self, RoutingError> {
        let plan = self.resolve_model_pricing(operation, defaults, true);
        if plan.candidates.is_empty() {
            return Err(RoutingError::ModelPricingUnavailable);
        }
        Ok(plan)
    }

    pub(crate) fn resolve_optional_model_pricing(
        self,
        operation: &Operation,
        defaults: &PricingOverrides,
    ) -> Self {
        self.resolve_model_pricing(operation, defaults, false)
    }

    fn resolve_model_pricing(
        mut self,
        operation: &Operation,
        defaults: &PricingOverrides,
        required: bool,
    ) -> Self {
        let operation_fee = match operation {
            Operation::Search(_) => Some("search"),
            Operation::ProviderHttp(request) if request.endpoint() == "realtime-calls" => {
                Some("realtime-calls")
            }
            _ => None,
        };
        let required = required
            && !matches!(operation, Operation::ProviderHttp(request) if request.is_audio() || request.is_realtime_credential());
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
                if required
                    && (operation_fee.is_some()
                        || matches!(
                            operation,
                            Operation::Generate(_) | Operation::GenerateImage(_)
                        ))
                {
                    continue;
                }
                candidates.push(candidate.clone());
                continue;
            };
            let provider = canonical_pricing_provider(candidate.provider().as_str());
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
            ) else {
                if !required {
                    if let Some(deleted) = self
                        .configured_prices
                        .get(provider)
                        .and_then(|entries| entries.get(model))
                        .filter(|price| price.deleted)
                    {
                        prices
                            .entry(provider.to_owned())
                            .or_default()
                            .insert(model.to_owned(), deleted.clone());
                    }
                    candidates.push(candidate.clone());
                }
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
        self.candidates = Arc::from(candidates);
        self.pricing = Arc::new(prices);
        self
    }
}

impl<'a> ProviderTariffs<'a> {
    pub(super) fn new(
        provider: &'a ProviderKind,
        defaults: &'a PricingOverrides,
        configured: &'a PricingOverrides,
        parents: &'a PricingParents,
    ) -> Self {
        Self {
            provider: provider.as_str(),
            defaults,
            configured,
            parents,
        }
    }

    fn catalog_price(&self, model: &str) -> Option<ModelPriceOverride> {
        let base = pricing_model_for_provider(self.defaults, self.provider, model);
        let configured = pricing_model_for_provider(self.configured, self.provider, model);
        merge_model_price_override(base.cloned(), configured)
    }

    /// Inheritance requires an explicit parent in the provider family's catalog.
    pub(super) fn resolve(
        &self,
        scope: &FrozenAccountScope,
        public_model: Option<&str>,
        upstream_model: &str,
        operation_fee: Option<&str>,
    ) -> Option<ModelPriceOverride> {
        let realtime_calls = operation_fee == Some("realtime-calls");
        let operation_fee = if realtime_calls {
            Some("realtime")
        } else {
            operation_fee
        };
        let exact_override =
            pricing_model_for_provider(self.configured, self.provider, upstream_model);
        if exact_override.is_some_and(|entry| entry.deleted) {
            return None;
        }
        let parent = pricing_model_for_provider(self.parents, self.provider, upstream_model)
            .filter(|id| {
                !pricing_model_for_provider(self.configured, self.provider, id)
                    .is_some_and(|price| price.deleted)
            });
        let inherited = parent.and_then(|id| self.catalog_price(id));
        let exact_default =
            pricing_model_for_provider(self.defaults, self.provider, upstream_model);
        let default = merge_model_price_override(inherited, exact_default);
        let mut resolved = merge_model_price_override(default, exact_override);
        if realtime_calls && self.provider == "openai" && upstream_model == "gpt-live-1-codex" {
            let price = resolved.get_or_insert_with(|| ModelPriceOverride {
                deleted: false,
                multiplier_bps: 10_000,
                search_call_usd: None,
                realtime_session_usd: None,
                bands: BTreeMap::new(),
            });
            price.realtime_session_usd.get_or_insert(OperationFee::ZERO);
        }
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
            None => price.bands.contains_key("standard"),
        };
        available.then_some(price)
    }
}
