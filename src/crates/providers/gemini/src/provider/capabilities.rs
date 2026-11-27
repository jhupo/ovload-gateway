//! `ovload_core::engine::provider::Provider` 能力声明实现

use std::collections::BTreeSet;
use std::sync::Arc;

use async_trait::async_trait;
use ovload_core::{
    engine::provider::{AccountScheduler, Provider},
    error::ProviderError,
    operation::OperationKind,
    routing::{
        ModelCapabilities, ProviderCatalogGeneration, ProviderModelCapabilities, UpstreamModelId,
    },
};

use crate::credential::scheduler::GeminiAccountScheduler;
use crate::transport::catalog::default_catalog_models;

use super::GeminiProvider;

#[async_trait]
impl Provider for GeminiProvider {
    fn name(&self) -> &str {
        self.kind().as_str()
    }

    fn catalog_generation(&self) -> ProviderCatalogGeneration {
        ProviderCatalogGeneration::new(self.current_catalog_generation())
    }

    fn model_catalog_is_exhaustive(&self) -> bool {
        false
    }

    async fn query_model_capabilities(
        &self,
    ) -> Result<Vec<ProviderModelCapabilities>, ProviderError> {
        let mut seen = BTreeSet::new();
        let mut caps = Vec::new();
        for model in self.shared_catalog_models() {
            if seen.insert(model.id.clone())
                && let Ok(model_id) = UpstreamModelId::new(model.id)
            {
                let capabilities = ModelCapabilities::new([OperationKind::Generate].into(), None)
                    .with_upstream_feature_validation();
                caps.push(ProviderModelCapabilities::new(model_id, capabilities));
            }
        }
        for raw_model in default_catalog_models() {
            if seen.insert((*raw_model).to_owned())
                && let Ok(model_id) = UpstreamModelId::new((*raw_model).to_owned())
            {
                let capabilities = ModelCapabilities::new([OperationKind::Generate].into(), None)
                    .with_upstream_feature_validation();
                caps.push(ProviderModelCapabilities::new(model_id, capabilities));
            }
        }
        Ok(caps)
    }

    fn account_scheduler(self: Arc<Self>) -> Arc<dyn AccountScheduler> {
        Arc::new(GeminiAccountScheduler::new(self))
    }
}
