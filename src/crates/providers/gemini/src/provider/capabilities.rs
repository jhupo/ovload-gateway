//! Gemini capabilities and request observations.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use async_trait::async_trait;
use ovload_core::{
    account::{AccountModelAccess, CredentialState, OpaqueProviderData, ProviderAccountId},
    engine::provider::{AccountScheduler, Provider, ProviderRequestObservation},
    error::ProviderError,
    operation::{Operation, OperationKind},
    policy::ClientApiKeyId,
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
    fn resolve_request_profile(
        &self,
        configuration: &OpaqueProviderData,
    ) -> Result<OpaqueProviderData, ProviderError> {
        resolve_profile(configuration)
    }

    fn default_request_profile(&self) -> Result<Option<OpaqueProviderData>, ProviderError> {
        Ok(Some(crate::profile::defaults()))
    }

    fn request_observation(
        &self,
        operation: &Operation,
        _client_api_key_id: &ClientApiKeyId,
    ) -> ProviderRequestObservation {
        observe_operation(operation)
    }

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
                let catalog = self
                    .account_catalogs
                    .published(account.id(), account.revision())
                    .map(|snapshot| snapshot.catalog);
                let catalog = catalog_with_explicit_models(
                    account.authentication_kind(),
                    account.model_access(),
                    catalog,
                )?;
                Some((
                    account.id().clone(),
                    account.model_access().clone(),
                    catalog,
                ))
            })
            .collect();
        Ok(scoped_capabilities(catalogs))
    }

    fn account_scheduler(self: Arc<Self>) -> Arc<dyn AccountScheduler> {
        Arc::new(GeminiAccountScheduler::new(self))
    }
}

fn resolve_profile(
    configuration: &OpaqueProviderData,
) -> Result<OpaqueProviderData, ProviderError> {
    crate::profile::parse(configuration).map_err(|_| {
        ProviderError::new(
            ovload_core::error::ProviderErrorKind::InvalidRequest,
            ovload_core::upstream::UpstreamSendState::NotSent,
        )
    })?;
    Ok(configuration.clone())
}

fn observe_operation(operation: &Operation) -> ProviderRequestObservation {
    let request_kind = match operation {
        Operation::Generate(_) => Some("turn".to_owned()),
        Operation::GenerateImage(_) => Some("image_generation".to_owned()),
        Operation::CountTokens(request) if request.payload().protocol() == "gemini" => {
            Some("count_tokens".to_owned())
        }
        _ => return ProviderRequestObservation::default(),
    };
    let mut observation = ProviderRequestObservation {
        reasoning_effort: super::dispatch::extract_requested_effort(operation)
            .ok()
            .flatten(),
        request_kind,
        ..Default::default()
    };
    if let Operation::Generate(request) = operation {
        let payload = request.protocol_payload();
        if payload.protocol() == "openai" {
            let semantics = ovload_protocol::openai::codex_responses_request_semantics(
                payload.body(),
                payload.context(),
            );
            observation.reasoning_effort =
                semantics.reasoning_effort.or(observation.reasoning_effort);
            observation.request_kind = semantics.request_kind;
            observation.subagent_kind = semantics.subagent_kind;
            observation.compact = semantics.compact;
        }
    }
    observation
}

fn catalog_with_explicit_models(
    authentication_kind: &str,
    access: &AccountModelAccess,
    catalog: Option<GeminiCatalogSnapshot>,
) -> Option<GeminiCatalogSnapshot> {
    if authentication_kind != "api_key"
        || access.mode() != ovload_core::account::AccountModelAccessMode::Allowlist
    {
        return catalog;
    }
    let mut models = catalog.unwrap_or_default().models().to_vec();
    for id in access.models() {
        if !models.iter().any(|entry| entry.id == *id)
            && let Some(model) =
                crate::transport::rest::explicit_model(authentication_kind, access, id)
        {
            models.push(model);
        }
    }
    Some(GeminiCatalogSnapshot::from_qualified_models(models))
}

fn scoped_capabilities(
    catalogs: Vec<(ProviderAccountId, AccountModelAccess, GeminiCatalogSnapshot)>,
) -> Vec<ProviderModelCapabilities> {
    #[derive(Default)]
    struct Sources {
        owners: BTreeSet<ProviderAccountId>,
        labels: BTreeSet<String>,
        operation_accounts: BTreeMap<OperationKind, BTreeSet<ProviderAccountId>>,
        output_limits: BTreeSet<Option<u32>>,
    }
    let mut entries = BTreeMap::<UpstreamModelId, Sources>::new();
    for (account, access, catalog) in catalogs {
        for model in catalog
            .public_models()
            .into_iter()
            .filter(|model| access.allows(&model.id))
        {
            if let Ok(id) = UpstreamModelId::new(model.id.clone()) {
                let sources = entries.entry(id).or_default();
                sources.owners.insert(account.clone());
                sources.labels.insert(model.display_name);
                for operation in model.operations {
                    sources
                        .operation_accounts
                        .entry(operation)
                        .or_default()
                        .insert(account.clone());
                }
                sources.output_limits.insert(model.max_output_tokens);
            }
        }
    }
    entries
        .into_iter()
        .map(|(id, mut sources)| {
            let max_output_tokens = if sources.output_limits.contains(&None) {
                None
            } else {
                sources.output_limits.first().copied().flatten().map(u64::from)
            };
            let capabilities = ModelCapabilities::new(
                sources.operation_accounts.keys().copied().collect(),
                max_output_tokens,
            )
            .with_upstream_feature_validation();
            // The capability is provider-wide. Only publish a label shared by every owner.
            let label = if sources.labels.len() == 1 {
                sources.labels.pop_first()
            } else {
                None
            };
            ProviderModelCapabilities::new(id, capabilities)
                .with_catalog_accounts(sources.owners)
                .with_operation_accounts(sources.operation_accounts)
                .with_presentation(ModelPresentation::new(label, None))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ovload_core::operation::{
        GenerateRequest, ImageRequest, ImageRequestKind, ProtocolPayload, RawJsonPayload,
    };
    use serde_json::json;

    #[test]
    fn api_key_allowlist_supplies_models_without_discovery() {
        let access = AccountModelAccess::new(
            ovload_core::account::AccountModelAccessMode::Allowlist,
            vec!["relay-gemini".into()],
        )
        .unwrap();
        for discovered in [None, Some(GeminiCatalogSnapshot::default())] {
            let catalog = catalog_with_explicit_models("api_key", &access, discovered).unwrap();
            assert_eq!(
                catalog.resolve_upstream_model("relay-gemini", None),
                Some("relay-gemini")
            );
            assert!(catalog.resolve_upstream_model("unlisted", None).is_none());
        }
        assert!(catalog_with_explicit_models("oauth", &access, None).is_none());
        assert!(
            catalog_with_explicit_models("api_key", &AccountModelAccess::all(), None).is_none()
        );
    }

    #[test]
    fn observes_openai_compaction_and_subagent() {
        let payload = ProtocolPayload::json_object(
            "openai",
            json!({"turn_metadata": "{\"request_kind\":\"compaction\",\"subagent_kind\":\"worker\"}"})
                .as_object()
                .unwrap()
                .clone(),
        ).unwrap();
        let observation = observe_operation(&Operation::Generate(
            GenerateRequest::from_protocol_payload(payload),
        ));
        assert_eq!(observation.request_kind.as_deref(), Some("compaction"));
        assert_eq!(observation.subagent_kind.as_deref(), Some("worker"));
        assert!(observation.compact);
    }

    #[test]
    fn resolves_the_selected_profile_instead_of_the_default() {
        let configuration =
            OpaqueProviderData::new(json!({"preset":"macos-arm64"}).as_object().unwrap().clone());
        let resolved = resolve_profile(&configuration).unwrap();
        assert_eq!(
            resolved.expose_to_provider(),
            configuration.expose_to_provider()
        );
        assert_eq!(
            crate::profile::resolve_user_agent(Some(&resolved)),
            crate::profile::UA_MACOS_ARM64
        );
    }

    #[test]
    fn observes_reasoning_effort_across_supported_protocols() {
        for (protocol, body, effort, request_kind) in [
            (
                "gemini",
                json!({"generationConfig":{"thinkingConfig":{"thinkingLevel":"EXTRA_HIGH"}}}),
                "xhigh",
                Some("turn"),
            ),
            (
                "openai",
                json!({"reasoning_effort":"medium"}),
                "medium",
                None,
            ),
            (
                "claude",
                json!({"output_config":{"effort":"high"}}),
                "high",
                Some("turn"),
            ),
        ] {
            let payload =
                ProtocolPayload::json_object(protocol, body.as_object().unwrap().clone()).unwrap();
            let operation = Operation::Generate(GenerateRequest::from_protocol_payload(payload));
            let observation = observe_operation(&operation);
            assert_eq!(observation.reasoning_effort.as_deref(), Some(effort));
            assert_eq!(observation.request_kind.as_deref(), request_kind);
        }
    }

    #[test]
    fn observes_image_generation_separately_from_text_turns() {
        let payload = RawJsonPayload::new("gemini", bytes::Bytes::from_static(b"{}")).unwrap();
        let operation = Operation::GenerateImage(ImageRequest::from_raw_json(
            ImageRequestKind::Generation,
            payload,
        ));
        let observation = observe_operation(&operation);
        assert_eq!(observation.reasoning_effort, None);
        assert_eq!(
            observation.request_kind.as_deref(),
            Some("image_generation")
        );
    }

    #[test]
    fn policy_denied_accounts_cannot_supply_prices_labels_or_membership() {
        use ovload_core::account::AccountModelAccessMode;
        let owner = ProviderAccountId::new("acct_allowed").unwrap();
        let denied =
            AccountModelAccess::new(AccountModelAccessMode::Denylist, vec!["alpha".into()])
                .unwrap();
        let snapshot = |label: &str| {
            GeminiCatalogSnapshot::from_qualified_models(vec![
                crate::transport::catalog::GeminiCatalogModel {
                    id: "alpha-high".into(),
                    display_name: format!("{label} High"),
                    family_display_name: Some(label.into()),
                    pricing_parent: Some("alpha".into()),
                    thinking_level: Some("high".into()),
                    quota_group: None,
                    text_generation: true,
                    count_tokens: true,
                    image_generation: false,
                    model_enum: None,
                    supports_thinking: true,
                    max_output_tokens: None,
                },
            ])
        };
        let caps = scoped_capabilities(vec![
            (owner.clone(), AccountModelAccess::all(), snapshot("Alpha")),
            (
                ProviderAccountId::new("acct_denied").unwrap(),
                denied,
                snapshot("Other"),
            ),
        ]);
        assert_eq!(caps[0].upstream_model().as_str(), "alpha");
        assert_eq!(
            caps[0].catalog_accounts().unwrap(),
            &BTreeSet::from([owner])
        );
        assert_eq!(
            caps[0].presentation().unwrap().display_name(),
            Some("Alpha")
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
    fn thinking_variants_collapse_into_unified_base_model() {
        let owner = ProviderAccountId::new("acct_a").unwrap();
        let snapshot = GeminiCatalogSnapshot::from_catalog_entries([
            ("alpha-low".into(), None, Some("alpha".into())),
            ("alpha-high".into(), None, Some("alpha".into())),
        ]);
        let caps = scoped_capabilities(vec![(owner, AccountModelAccess::all(), snapshot)]);
        assert_eq!(caps.len(), 1);
        assert_eq!(caps[0].upstream_model().as_str(), "alpha");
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
