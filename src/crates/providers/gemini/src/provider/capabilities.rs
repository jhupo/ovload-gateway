//! `ovload_core::engine::provider::Provider` 能力声明实现

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use async_trait::async_trait;
use ovload_core::{
    account::{AccountModelAccess, CredentialState, ProviderAccountId},
    engine::provider::{AccountScheduler, Provider},
    error::ProviderError,
    operation::OperationKind,
    routing::{
        ModelCapabilities, ModelPresentation, ProviderCatalogGeneration, ProviderModelCapabilities,
        UpstreamModelId,
    },
};

use crate::credential::scheduler::GeminiAccountScheduler;
use crate::transport::catalog::GeminiCatalogSnapshot;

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
        true
    }

    async fn query_model_capabilities(
        &self,
    ) -> Result<Vec<ProviderModelCapabilities>, ProviderError> {
        let accounts = self.repository().list_accounts().await?;
        let catalogs = accounts
            .into_iter()
            .filter_map(|account| {
                if !account.enabled()
                    || !matches!(
                        account.credential_state(),
                        CredentialState::Unknown | CredentialState::Ready
                    )
                {
                    return None;
                }
                let snapshot = self
                    .account_catalogs
                    .published(account.id(), account.revision())?;
                Some((
                    account.id().clone(),
                    account.model_access().clone(),
                    snapshot.catalog,
                ))
            })
            .collect();
        Ok(scoped_capabilities(catalogs))
    }

    fn account_scheduler(self: Arc<Self>) -> Arc<dyn AccountScheduler> {
        Arc::new(GeminiAccountScheduler::new(self))
    }
}

fn scoped_capabilities(
    catalogs: Vec<(ProviderAccountId, AccountModelAccess, GeminiCatalogSnapshot)>,
) -> Vec<ProviderModelCapabilities> {
    #[derive(Default)]
    struct Sources {
        owners: BTreeSet<ProviderAccountId>,
        labels: BTreeSet<String>,
        parents: BTreeSet<Option<String>>,
    }
    let mut entries = BTreeMap::<UpstreamModelId, Sources>::new();
    for (account, access, catalog) in catalogs {
        for model in catalog
            .models()
            .iter()
            .filter(|model| access.allows(&model.id))
        {
            if let Ok(id) = UpstreamModelId::new(model.id.clone()) {
                let sources = entries.entry(id).or_default();
                sources.owners.insert(account.clone());
                sources.labels.insert(model.display_name.clone());
                sources.parents.insert(model.pricing_parent.clone());
            }
        }
    }
    entries
        .into_iter()
        .map(|(id, mut sources)| {
            let capabilities = ModelCapabilities::new([OperationKind::Generate].into(), None)
                .with_upstream_feature_validation();
            // The capability is provider-wide. Only publish a label shared by every owner.
            let label = if sources.labels.len() == 1 {
                sources.labels.pop_first()
            } else {
                None
            };
            let model = ProviderModelCapabilities::new(id, capabilities)
                .with_catalog_accounts(sources.owners)
                .with_presentation(ModelPresentation::new(label, None));
            if sources.parents.len() == 1
                && let Some(Some(parent)) = sources.parents.pop_first()
                && let Ok(parent) = UpstreamModelId::new(parent)
            {
                model.with_pricing_parent(parent)
            } else {
                model
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn policy_denied_accounts_cannot_supply_prices_labels_or_membership() {
        use ovload_core::account::AccountModelAccessMode;
        let owner = ProviderAccountId::new("acct_allowed").unwrap();
        let denied =
            AccountModelAccess::new(AccountModelAccessMode::Denylist, vec!["alpha-high".into()])
                .unwrap();
        let snapshot = |parent: &str| {
            GeminiCatalogSnapshot::from_catalog_entries([(
                "alpha-high".into(),
                Some(parent.into()),
                Some(parent.into()),
            )])
        };
        let caps = scoped_capabilities(vec![
            (owner.clone(), AccountModelAccess::all(), snapshot("alpha")),
            (
                ProviderAccountId::new("acct_denied").unwrap(),
                denied,
                snapshot("other"),
            ),
        ]);
        assert_eq!(
            caps[0].catalog_accounts().unwrap(),
            &BTreeSet::from([owner])
        );
        assert_eq!(caps[0].pricing_parent().unwrap().as_str(), "alpha");
        assert_eq!(
            caps[0].presentation().unwrap().display_name(),
            Some("alpha")
        );
    }

    #[test]
    fn publishes_only_unambiguous_catalog_display_names() {
        let account = |id, private_label: &str| {
            (
                ProviderAccountId::new(id).unwrap(),
                AccountModelAccess::all(),
                GeminiCatalogSnapshot::from_selectable_models(vec![
                    ("alpha".into(), Some("Alpha Model".into())),
                    ("shared".into(), Some(private_label.to_owned())),
                ]),
            )
        };
        let caps = scoped_capabilities(vec![
            account("acct_a", "A name"),
            account("acct_b", "B name"),
        ]);
        assert_eq!(
            caps[0].presentation().unwrap().display_name(),
            Some("Alpha Model")
        );
        assert_eq!(caps[1].presentation().unwrap().display_name(), None);
    }

    #[test]
    fn pricing_parent_requires_explicit_unanimous_account_evidence() {
        let owner = |id, parent: Option<&str>| {
            (
                ProviderAccountId::new(id).unwrap(),
                AccountModelAccess::all(),
                GeminiCatalogSnapshot::from_catalog_entries([(
                    "alpha-high".into(),
                    None,
                    parent.map(str::to_owned),
                )]),
            )
        };
        for (parent, expected) in [
            (Some("alpha"), Some("alpha")),
            (None, None),
            (Some("other"), None),
        ] {
            let caps = scoped_capabilities(vec![
                owner("acct_a", Some("alpha")),
                owner("acct_b", parent),
            ]);
            assert_eq!(
                caps[0].pricing_parent().map(UpstreamModelId::as_str),
                expected
            );
        }
    }

    #[test]
    fn models_keep_exact_account_membership_without_global_defaults() {
        let a = ProviderAccountId::new("acct_a").unwrap();
        let b = ProviderAccountId::new("acct_b").unwrap();
        let catalog = |ids: &[&str]| {
            GeminiCatalogSnapshot::from_selectable_models(
                ids.iter()
                    .map(|id| ((*id).to_owned(), None))
                    .collect::<Vec<_>>(),
            )
        };
        let caps = scoped_capabilities(vec![
            (
                a.clone(),
                AccountModelAccess::all(),
                catalog(&["alpha", "shared"]),
            ),
            (
                b.clone(),
                AccountModelAccess::all(),
                catalog(&["beta", "shared"]),
            ),
        ]);
        let memberships: BTreeMap<_, _> = caps
            .iter()
            .map(|m| {
                (
                    m.upstream_model().as_str(),
                    m.catalog_accounts().unwrap().clone(),
                )
            })
            .collect();
        assert_eq!(
            memberships,
            BTreeMap::from([
                ("alpha", BTreeSet::from([a.clone()])),
                ("beta", BTreeSet::from([b.clone()])),
                ("shared", BTreeSet::from([a, b]))
            ])
        );
        assert!(scoped_capabilities(vec![]).is_empty());
    }
}
