//! Shared application-service access for browser HTTP adapters.

use ovload_admin::AdminServices;

pub trait SessionState {
    fn group_catalog_diagnostics(
        &self,
        _group: &ovload_core::routing::AccountGroupId,
        _account: &ovload_core::account::ProviderAccountId,
    ) -> Result<
        Option<ovload_core::routing::snapshot::GroupCatalogDiagnostics>,
        ovload_core::routing::ProviderCatalogUnavailable,
    > {
        Err(ovload_core::routing::ProviderCatalogUnavailable)
    }

    fn customer_catalog(
        &self,
        _group: &ovload_core::routing::AccountGroupId,
    ) -> Option<Vec<ovload_core::routing::PublicModelId>> {
        None
    }
    fn admin_services(&self) -> &AdminServices;
}
