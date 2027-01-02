// Modified for Ovload on 2026-10-27: workspace integration.

//! 验证设置服务调用、Provider 参数校验与价格管理行为

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex},
};

use async_trait::async_trait;

use ovload_admin::{
    model::{
        AdminErrorKind, MutationContext, Revision,
        pricing::{PricingChange, PricingSyncMode, PricingSyncPreview, StoredPricing, SyncPricing, UpdatePricing},
        settings::{
            AdminApiKey, AdminApiKeyMutation, ReplaceRuntimeSettings, RotationStrategy,
            RuntimeSettings,
        },
    },
    ports::store::{AdminStoreError, AdminStoreErrorKind, AdminStoreResult, SettingsStore},
};

struct UnusedSettingsStore;

#[derive(Default)]
struct PricingSettingsStore {
    updated: Mutex<Option<UpdatePricing>>,
    stored: StoredPricing,
    backfilled: Mutex<Vec<ovload_admin::model::pricing::PricingSyncChanges>>,
}

#[tokio::test]
async fn pricing_worker_fetches_only_missing_models_and_cools_down_catalog_misses() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use ovload_admin::{model::AdminError, ports::pricing::PricingSource};
    use ovload_core::{
        lifecycle::CancellationToken,
        metering::ModelPriceOverride,
        operation::OperationKind,
        routing::{ConfigRevision, ModelCapabilities, ProviderKind, ProviderModel, RuntimeSnapshot, UpstreamModelId},
        runtime::{RuntimeSnapshotHandle, SnapshotControl},
        settings::SettingsValues,
        task::{WorkerContribution, WorkerCycleContext, WorkerKind, WorkerRunnable},
    };

    struct Source {
        preview: PricingSyncPreview,
        calls: AtomicUsize,
        block_until_cancelled: Mutex<Option<(CancellationToken, Arc<tokio::sync::Notify>)>>,
    }
    #[async_trait]
    impl PricingSource for Source {
        async fn fetch(&self) -> Result<PricingSyncPreview, AdminError> {
            self.calls.fetch_add(1, Ordering::Relaxed);
            let blocked = self.block_until_cancelled.lock().unwrap().take();
            if let Some((cancellation, started)) = blocked {
                started.notify_one();
                cancellation.cancelled().await;
            }
            Ok(self.preview.clone())
        }
    }
    #[derive(Default)]
    struct Publication(Mutex<Vec<ConfigRevision>>);
    impl SnapshotControl for Publication {
        fn publish_committed(&self, revision: ConfigRevision) -> futures::future::BoxFuture<'_, ()> {
            Box::pin(async move { self.0.lock().unwrap().push(revision) })
        }
    }
    let price: ModelPriceOverride = serde_json::from_value(serde_json::json!({
        "multiplierBps": 10_000,
        "bands": {"standard": {"input":"1", "output":"2", "cacheRead":"1", "cacheWrite":"1"}}
    })).unwrap();
    let store = Arc::new(PricingSettingsStore {
        stored: StoredPricing {
            synced: BTreeMap::from([("xai".into(), BTreeMap::from([("synced".into(), price.clone())]))]),
            overrides: BTreeMap::from([("xai".into(), BTreeMap::from([
                ("manual".into(), price.clone()), ("deleted".into(), ModelPriceOverride::deleted()),
                ("new-model".into(), ModelPriceOverride {
                    multiplier_bps: 15_000,
                    bands: BTreeMap::new(),
                    ..price.clone()
                }),
            ]))]),
            ..Default::default()
        },
        ..Default::default()
    });
    let source = Arc::new(Source {
        preview: PricingSyncPreview {
            prices: BTreeMap::from([("xai".into(), ["new-model", "synced", "manual", "deleted", "undiscovered"]
                .into_iter().map(|model| (model.to_owned(), price.clone())).collect())]),
            skipped: Vec::new(),
        },
        calls: AtomicUsize::new(0),
        block_until_cancelled: Mutex::default(),
    });
    let provider = ProviderKind::new("xai").unwrap();
    let snapshot = |names: &[&str]| RuntimeSnapshot::new(
        ConfigRevision::new(1).unwrap(), SettingsValues::new(3, "smart", BTreeMap::new(), None, None),
        vec![provider.clone()], names.iter().map(|name| ProviderModel::new(
            provider.clone(), UpstreamModelId::new(*name).unwrap(),
            ModelCapabilities::new([OperationKind::Generate].into(), None),
        )).collect(), Vec::new(),
    ).unwrap();
    let published = RuntimeSnapshotHandle::new(snapshot(&[]));
    let publication = Arc::new(Publication::default());
    let mut bundle = super::AdminHarness::new().settings(store.clone())
        .snapshot(publication.clone()).pricing_backfill(published.clone(), source.clone())
        .build_bundle().await;
    let (id, task) = bundle.take_worker_contributions().into_iter().find_map(|contribution| {
        let WorkerContribution::Registration(worker) = contribution else { return None };
        if worker.id.kind() != WorkerKind::PricingBackfill { return None; }
        let WorkerRunnable::Scheduled { task, lease: Some(_), .. } = worker.runnable else { panic!("pricing worker requires a lease") };
        Some((worker.id, task))
    }).unwrap();
    let cycle = || WorkerCycleContext::new(id.clone(), None, CancellationToken::new());
    assert!(!task.needs_cycle());
    task.run_cycle(cycle()).await.unwrap();
    assert_eq!(source.calls.load(Ordering::Relaxed), 0);

    published.publish(snapshot(&["new-model", "no-price", "synced", "manual", "deleted"]));
    tokio::time::timeout(std::time::Duration::from_secs(1), task.wait_for_wake().unwrap())
        .await
        .expect("a catalog publication wakes the worker");
    assert!(task.needs_cycle());
    task.run_cycle(cycle()).await.unwrap();
    assert_eq!(source.calls.load(Ordering::Relaxed), 1);
    assert_eq!(*store.backfilled.lock().unwrap(), vec![BTreeMap::from([(
        "xai".into(), BTreeMap::from([("new-model".into(), Some(price))]),
    )])]);
    assert_eq!(*publication.0.lock().unwrap(), vec![ConfigRevision::new(2).unwrap()]);

    published.publish(snapshot(&["no-price"]));
    assert!(!task.needs_cycle());
    task.run_cycle(cycle()).await.unwrap();
    assert!(!task.needs_cycle());
    assert_eq!(source.calls.load(Ordering::Relaxed), 1);
    assert_eq!(store.backfilled.lock().unwrap().len(), 1);

    published.publish(snapshot(&["no-price", "undiscovered"]));
    assert!(task.needs_cycle());
    let cancellation = CancellationToken::new();
    let started = Arc::new(tokio::sync::Notify::new());
    *source.block_until_cancelled.lock().unwrap() = Some((cancellation.clone(), started.clone()));
    let context = WorkerCycleContext::new(id.clone(), None, cancellation.clone());
    let (result, ()) = tokio::join!(task.run_cycle(context), async {
        tokio::time::timeout(std::time::Duration::from_secs(1), started.notified())
            .await
            .expect("pricing source started");
        cancellation.cancel();
    });
    result.unwrap();
    assert_eq!(source.calls.load(Ordering::Relaxed), 2);
    assert_eq!(store.backfilled.lock().unwrap().len(), 1);
    assert_eq!(publication.0.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn explicit_service_calls_freeze_empty_plan_and_cancel_before_entering_terminal() {
    use ovload_admin::public_service::{Origin, Plan, scope};
    use std::sync::atomic::{AtomicUsize, Ordering};

    let resolutions = Arc::new(AtomicUsize::new(0));
    let source_calls = resolutions.clone();
    let store = Arc::new(PricingSettingsStore::default());
    let services = super::AdminHarness::new()
        .settings(store.clone())
        .service_middleware(Arc::new(move || {
            source_calls.fetch_add(1, Ordering::SeqCst);
            None
        }))
        .build()
        .await;
    let context = MutationContext {
        actor: ovload_admin::model::MutationActor::System,
        request_id: "empty-plan".into(),
    };
    let command = UpdatePricing {
        provider: "xai".into(),
        models: vec!["example-model".into()],
        change: PricingChange::Reset,
    };
    for expected in 1..=2 {
        services
            .public_services()
            .call(
                "settings.update_pricing",
                serde_json::to_value((&context, command.clone())).unwrap(),
            )
            .await
            .unwrap();
        // 内部 pricing 不再单独进入插件链；显式调用只解析一次发布集合
        assert_eq!(resolutions.load(Ordering::SeqCst), expected);
    }
    store.updated.lock().unwrap().take();
    let cancellation = ovload_core::lifecycle::CancellationToken::new();
    cancellation.cancel();
    let error = scope(
        Origin {
            request_id: "cancelled-native".into(),
            call_id: "entry".into(),
            cancellation,
            extensions: Default::default(),
            plan: Plan::Frozen(None),
        },
        services.public_services().call(
            "settings.update_pricing",
            serde_json::to_value((context, command)).unwrap(),
        ),
    )
    .await
    .unwrap_err();
    assert_eq!(error.kind, "unavailable");
    assert!(store.updated.lock().unwrap().is_none());
    assert_eq!(resolutions.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn client_profile_preview_rejects_unknown_provider_before_loading_settings() {
    let services = super::AdminHarness::new()
        .settings(Arc::new(UnusedSettingsStore))
        .build()
        .await;
    let error = services
        .settings()
        .preview_client_profile("unknown", None)
        .await
        .expect_err("unknown provider cannot use global settings");
    assert_eq!(error.kind(), AdminErrorKind::Invalid);
}

#[tokio::test]
async fn pricing_rejects_obsolete_bands_for_every_provider() {
    for provider in ["openai", "claude", "gemini", "xai"] {
        let store = Arc::new(PricingSettingsStore::default());
        let services = super::AdminHarness::new()
            .settings(store.clone())
            .provider(super::test_provider(provider))
            .build()
            .await;
        let context = MutationContext {
            actor: ovload_admin::model::MutationActor::System,
            request_id: "request-ultrafast-pricing".to_owned(),
        };
        for band in [
            "fast",
            "ultrafast",
            "flex",
            "long_standard",
            "long_ultrafast",
            "image",
        ] {
            let pricing = serde_json::from_value(serde_json::json!({
                "multiplierBps": 10000,
                "bands": {
                    "standard": {"input":"2", "output":"10", "cacheRead":"0.1", "cacheWrite":"2.5"},
                    (band): {"input":"12", "output":"60", "cacheRead":"0.6", "cacheWrite":"15"}
                }
            }))
            .expect("legacy price payload");
            let update = UpdatePricing {
                provider: provider.to_owned(),
                models: vec!["example-model".to_owned()],
                change: PricingChange::Replace(pricing),
            };
            let result = services.settings().update_pricing(&context, update).await;
            assert_eq!(
                result.expect_err("only standard rates are accepted").kind(),
                AdminErrorKind::Invalid
            );
            assert!(store.updated.lock().unwrap().is_none());
        }
    }
}

#[tokio::test]
async fn pricing_uses_canonical_providers_and_rejects_unknown_sync_provider() {
    let store = Arc::new(PricingSettingsStore::default());
    let services = super::AdminHarness::new()
        .settings(store.clone())
        .provider(super::test_provider("xai"))
        .provider(super::test_provider("xai_api"))
        .provider(super::test_provider("openai_api"))
        .provider(super::test_provider("claude"))
        .provider(super::test_provider("gemini"))
        .build()
        .await;
    let catalog = services.settings().pricing().await.unwrap();
    assert_eq!(
        catalog
            .defaults
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["claude", "gemini", "openai", "xai"]
    );
    let context = MutationContext {
        actor: ovload_admin::model::MutationActor::System,
        request_id: "request-native-pricing".to_owned(),
    };
    let pricing = serde_json::from_value(serde_json::json!({
        "multiplierBps": 10000,
        "bands": {"standard": {
            "input": "1", "output": "2", "cacheRead": "0", "cacheWrite": "0"
        }}
    }))
    .expect("native pricing");
    let update = UpdatePricing {
        provider: "xai".to_owned(),
        models: vec!["example-model".to_owned()],
        change: PricingChange::Replace(pricing),
    };

    services
        .settings()
        .update_pricing(
            &context,
            UpdatePricing {
                provider: "xai_api".to_owned(),
                ..update.clone()
            },
        )
        .await
        .expect("legacy provider resolves to the family price");
    assert_eq!(
        store.updated.lock().expect("updated pricing").as_ref(),
        Some(&update)
    );

    let error = services
        .settings()
        .sync_pricing(
            &context,
            SyncPricing {
                preview: PricingSyncPreview {
                    prices: BTreeMap::new(),
                    skipped: Vec::new(),
                },
                models: BTreeMap::from([(
                    "unregistered-provider".to_owned(),
                    BTreeSet::from(["example-model".to_owned()]),
                )]),
            },
        )
        .await
        .expect_err("unknown provider cannot enter pricing sync");
    assert_eq!(error.kind(), AdminErrorKind::Invalid);
}

#[async_trait]
impl SettingsStore for UnusedSettingsStore {
    async fn load_pricing(&self) -> AdminStoreResult<ovload_admin::model::pricing::StoredPricing> {
        Ok(Default::default())
    }
    async fn sync_pricing(
        &self,
        _: ovload_admin::model::pricing::PricingSyncChanges,
        _: PricingSyncMode,
        _: &MutationContext,
    ) -> AdminStoreResult<ovload_admin::model::Revision> {
        panic!("unexpected pricing sync")
    }
    async fn update_pricing(
        &self,
        _: ovload_admin::model::pricing::UpdatePricing,
        _: &MutationContext,
    ) -> AdminStoreResult<ovload_admin::model::Revision> {
        panic!("unexpected pricing update")
    }
    async fn load_runtime_settings(&self) -> AdminStoreResult<RuntimeSettings> {
        Err(unused())
    }

    async fn admin_api_key_exists(&self) -> AdminStoreResult<bool> {
        Err(unused())
    }

    async fn replace_runtime_settings(
        &self,
        _: ReplaceRuntimeSettings,
        _: &MutationContext,
    ) -> AdminStoreResult<RuntimeSettings> {
        Err(unused())
    }

    async fn replace_admin_api_key(
        &self,
        _: AdminApiKey,
        _: &MutationContext,
    ) -> AdminStoreResult<AdminApiKeyMutation> {
        Err(unused())
    }

    async fn delete_admin_api_key(
        &self,
        _: &MutationContext,
    ) -> AdminStoreResult<AdminApiKeyMutation> {
        Err(unused())
    }
}

#[async_trait]
impl SettingsStore for PricingSettingsStore {
    async fn load_pricing(&self) -> AdminStoreResult<StoredPricing> {
        Ok(self.stored.clone())
    }

    async fn sync_pricing(
        &self,
        changes: ovload_admin::model::pricing::PricingSyncChanges,
        mode: PricingSyncMode,
        context: &MutationContext,
    ) -> AdminStoreResult<Revision> {
        assert_eq!(context.actor, ovload_admin::model::MutationActor::System);
        assert_eq!(mode, PricingSyncMode::InsertMissing);
        self.backfilled.lock().unwrap().push(changes);
        Ok(Revision::new(2).unwrap())
    }

    async fn update_pricing(
        &self,
        command: UpdatePricing,
        _: &MutationContext,
    ) -> AdminStoreResult<Revision> {
        *self.updated.lock().expect("updated pricing") = Some(command);
        Ok(Revision::new(2).expect("revision"))
    }

    async fn load_runtime_settings(&self) -> AdminStoreResult<RuntimeSettings> {
        Err(unused())
    }

    async fn admin_api_key_exists(&self) -> AdminStoreResult<bool> {
        Err(unused())
    }

    async fn replace_runtime_settings(
        &self,
        _: ReplaceRuntimeSettings,
        _: &MutationContext,
    ) -> AdminStoreResult<RuntimeSettings> {
        Err(unused())
    }

    async fn replace_admin_api_key(
        &self,
        _: AdminApiKey,
        _: &MutationContext,
    ) -> AdminStoreResult<AdminApiKeyMutation> {
        Err(unused())
    }

    async fn delete_admin_api_key(
        &self,
        _: &MutationContext,
    ) -> AdminStoreResult<AdminApiKeyMutation> {
        Err(unused())
    }
}

#[tokio::test]
async fn settings_should_reject_zero_refresh_margin_before_store_call() {
    let services = super::AdminHarness::new()
        .settings(Arc::new(UnusedSettingsStore))
        .build()
        .await;
    let error = services
        .settings()
        .replace(
            &MutationContext {
                actor: ovload_admin::model::MutationActor::System,
                request_id: "request-settings".to_owned(),
            },
            ReplaceRuntimeSettings {
                expected_revision: ovload_admin::model::Revision::new(1).unwrap(),
                request_profile_updates: Default::default(),
                model_mappings: Default::default(),
                rotation_strategy: RotationStrategy::Smart,
                values: ovload_admin::model::settings::RuntimeSettingsValues {
                    codex_privacy_policy: Default::default(),
                    request_location_enabled: false,
                    request_location: Default::default(),
                    refresh_margin_seconds: 0,
                    refresh_concurrency: 1,
                    max_concurrent_per_account: 1,
                    max_waiting_per_key: 0,
                    max_waiting_per_account: 0,
                    concurrency_wait_timeout_seconds: 30,
                    openai_guardian_reserved_concurrency: 0,
                    openai_account_affinity: ovload_core::account::AccountAffinity::Relaxed,
                    openai_affinity_concurrency_wait_seconds: 3,
                    max_account_rotations: 3,
                    retryable_http_statuses: Vec::new(),
                    openai_session_affinity_ttl_hours: 24,
                    responses_max_decompressed_body_bytes: 64 * 1024 * 1024,
                    soft_max_tenants_per_account: 2,
                    quality_probe: Default::default(),
                    smart_scheduling: ovload_core::account::SmartSchedulingConfig::default(),
                    min_codex_desktop_version: None,
                    min_codex_cli_version: None,
                    usage_retention_days: 31,
                    ops_event_retention_days: 30,
                    audit_retention_days: 30,
                    account_auto_freeze_enabled: true,
                    account_auto_freeze_threshold: 12,
                    account_auto_freeze_window_seconds: 600,
                    account_auto_freeze_duration_seconds: 7_200,
                    account_auto_freeze_probe_enabled: true,
                    account_auto_freeze_probe_model: None,
                    account_auto_freeze_adaptive_concurrency: true,
                    account_warmup_enabled: false,
                    account_warmup_schedule_time: "08:00".to_owned(),
                    account_warmup_model: None,
                    reset_credit_lead_minutes: 10,
                    reset_credit_max_weekly_remaining_percent: None,
                },
            },
        )
        .await
        .expect_err("invalid settings");

    assert_eq!(error.kind(), AdminErrorKind::Invalid);
}

fn unused() -> AdminStoreError {
    AdminStoreError::new(
        AdminStoreErrorKind::Unavailable,
        "settings",
        "unused in this test",
    )
}
