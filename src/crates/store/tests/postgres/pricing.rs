// Modified for Ovload on 2026-10-27: workspace integration.

//! 验证并发价格变更与同步保留其他模型、人工覆盖和冻结快照

use ovload_admin::model::{
    MutationActor, MutationContext,
    pricing::{PricingChange, PricingSyncMode, UpdatePricing},
};
use ovload_core::metering::ModelPriceOverride;
use ovload_store::postgres::{PgRuntimeSnapshotRepository, RuntimeSnapshotRepository};
use serde_json::json;

use super::TestDatabase;

async fn pricing_store(name: &str) -> Option<(TestDatabase, ovload_store::StoreBundle)> {
    let redis_url = crate::support::test_env("CPR_TEST_REDIS_URL")?;
    let database = TestDatabase::create(name).await?;
    let mut database_url = url::Url::parse(
        &crate::support::test_env("CPR_TEST_DATABASE_URL").expect("test database URL"),
    )
    .unwrap();
    database_url
        .query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={}", database.schema));
    let mut config: ovload_store::StoreConfig = serde_json::from_value(json!({
        "provider_credential_key_file":"synthetic-provider-key.bin",
        "database":crate::support::config_connection(database_url),
        "redis":crate::support::config_connection(url::Url::parse(&redis_url).unwrap()),
    }))
    .unwrap();
    let runtime = tempfile::tempdir().unwrap();
    crate::support::write_provider_key(runtime.path());
    config.resolve_credential_key_path(runtime.path());
    config.resolve_and_validate(runtime.path()).unwrap();
    let bundle = ovload_store::initialize(config).await.unwrap();
    Some((database, bundle))
}

#[tokio::test]
async fn concurrent_price_edits_preserve_other_models_and_sync_preserves_manual_prices() {
    let Some((database, bundle)) = pricing_store("pricing").await else {
        return;
    };
    let settings = bundle.admin_ports().settings();
    let context = MutationContext {
        actor: MutationActor::System,
        request_id: "pricing-test".to_owned(),
    };
    let pricing: ModelPriceOverride = serde_json::from_value(json!({
        "multiplierBps":12500, "searchCallUsd":"0.0123456789", "realtimeSessionUsd":"0",
        "bands":{"standard":{"input":"2","output":"10","cacheRead":"0","cacheWrite":"1"}}
    }))
    .unwrap();
    let update = |model: &str, change| UpdatePricing {
        provider: "openai".to_owned(),
        models: vec![model.to_owned()],
        change,
    };
    let (first, second) = tokio::join!(
        settings.update_pricing(
            update("model-a", PricingChange::Replace(pricing.clone())),
            &context
        ),
        settings.update_pricing(
            update("model-b", PricingChange::Replace(pricing.clone())),
            &context
        ),
    );
    assert_ne!(first.unwrap(), second.unwrap());
    let stored = settings.load_pricing().await.unwrap();
    assert_eq!(stored.overrides["openai"].len(), 2);

    let mut source = stored.overrides.clone();
    source
        .get_mut("openai")
        .unwrap()
        .get_mut("model-a")
        .unwrap()
        .bands
        .get_mut("standard")
        .unwrap()
        .input = "9".to_owned().try_into().unwrap();
    settings
        .sync_pricing(
            source
                .iter()
                .map(|(provider, models)| {
                    (
                        provider.clone(),
                        models
                            .iter()
                            .map(|(model, price)| (model.clone(), Some(price.clone())))
                            .collect(),
                    )
                })
                .collect(),
            PricingSyncMode::SelectedPatch,
            &context,
        )
        .await
        .unwrap();
    let stored = settings.load_pricing().await.unwrap();
    assert_eq!(stored.overrides["openai"]["model-a"], pricing);
    assert!(stored.synced_at.is_some());
    for _ in 0..2 {
        settings
            .update_pricing(
                update("model-a", PricingChange::Multiplier(20000)),
                &context,
            )
            .await
            .unwrap();
    }
    let snapshot = PgRuntimeSnapshotRepository::new(database.pool.clone());
    let frozen = snapshot.load_runtime_snapshot().await.unwrap();
    let frozen_pricing: ovload_core::metering::PricingOverrides =
        serde_json::from_value(serde_json::to_value(&frozen.settings).unwrap()["pricing"].clone())
            .unwrap();
    assert_eq!(frozen_pricing["openai"]["model-a"].multiplier_bps, 20000);
    let frozen_model = &frozen_pricing["openai"]["model-a"];
    assert_eq!(
        frozen_model
            .operation_cost("search")
            .unwrap()
            .total()
            .amount()
            .canonical(),
        "0.0246913578"
    );
    assert_eq!(
        frozen_model
            .operation_cost("realtime")
            .unwrap()
            .total()
            .amount()
            .canonical(),
        "0"
    );
    assert_eq!(frozen_pricing["openai"]["model-a"].bands, pricing.bands);

    settings
        .update_pricing(update("model-a", PricingChange::Reset), &context)
        .await
        .unwrap();
    let restored = snapshot.load_runtime_snapshot().await.unwrap();
    let restored_pricing: ovload_core::metering::PricingOverrides = serde_json::from_value(
        serde_json::to_value(&restored.settings).unwrap()["pricing"].clone(),
    )
    .unwrap();
    assert_eq!(
        restored_pricing["openai"]["model-a"],
        source["openai"]["model-a"]
    );
    assert_eq!(restored_pricing["openai"]["model-b"], pricing);
    assert_eq!(frozen_pricing["openai"]["model-a"].multiplier_bps, 20000);
    let frozen_model = &frozen_pricing["openai"]["model-a"];
    assert_eq!(
        frozen_model
            .operation_cost("search")
            .unwrap()
            .total()
            .amount()
            .canonical(),
        "0.0246913578"
    );
    assert_eq!(
        frozen_model
            .operation_cost("realtime")
            .unwrap()
            .total()
            .amount()
            .canonical(),
        "0"
    );
    let audits: i64 = sqlx::query_scalar("select count(*) from admin_audit_events where action in ('pricing.update', 'pricing.sync')")
        .fetch_one(&database.pool).await.unwrap();
    assert_eq!(audits, 6);
    drop(settings);
    drop(bundle);
    database.close().await;
}

#[tokio::test]
async fn deleting_pricing_removes_both_layers_and_preserves_other_models_and_frozen_snapshots() {
    let Some((database, bundle)) = pricing_store("pricing_delete").await else {
        return;
    };
    let settings = bundle.admin_ports().settings();
    let context = MutationContext {
        actor: MutationActor::System,
        request_id: "pricing-delete-test".to_owned(),
    };
    let value = json!({
        "multiplierBps":10000,
        "bands":{"standard":{"input":"2","output":"10","cacheRead":"0","cacheWrite":"1"}}
    });
    settings
        .sync_pricing(
            serde_json::from_value(json!({
                "openai":{"shared":value,"synced-only":value,"untouched":value},
                "xai":{"shared":value}
            }))
            .unwrap(),
            PricingSyncMode::SelectedPatch,
            &context,
        )
        .await
        .unwrap();
    settings
        .update_pricing(
            UpdatePricing {
                provider: "openai".to_owned(),
                models: vec![
                    "shared".to_owned(),
                    "custom-only".to_owned(),
                    "untouched".to_owned(),
                ],
                change: PricingChange::Replace(serde_json::from_value(value.clone()).unwrap()),
            },
            &context,
        )
        .await
        .unwrap();
    let repository = PgRuntimeSnapshotRepository::new(database.pool.clone());
    let frozen = repository.load_runtime_snapshot().await.unwrap();
    let frozen_pricing: ovload_core::metering::PricingOverrides =
        serde_json::from_value(serde_json::to_value(&frozen.settings).unwrap()["pricing"].clone())
            .unwrap();
    let synced_at = settings.load_pricing().await.unwrap().synced_at;
    settings
        .update_pricing(
            UpdatePricing {
                provider: "openai".to_owned(),
                models: vec![
                    "shared".to_owned(),
                    "synced-only".to_owned(),
                    "custom-only".to_owned(),
                ],
                change: PricingChange::Delete,
            },
            &context,
        )
        .await
        .unwrap();
    let stored = settings.load_pricing().await.unwrap();
    assert_eq!(
        serde_json::to_value(&stored.overrides).unwrap(),
        json!({"openai":{"untouched":value,"shared":{"deleted":true,"multiplierBps":10000,"bands":{}},"synced-only":{"deleted":true,"multiplierBps":10000,"bands":{}},"custom-only":{"deleted":true,"multiplierBps":10000,"bands":{}}}})
    );
    assert_eq!(
        serde_json::to_value(&stored.synced).unwrap(),
        json!({"openai":{"untouched":value},"xai":{"shared":value}})
    );
    assert_eq!(stored.synced_at, synced_at);
    let current = repository.load_runtime_snapshot().await.unwrap();
    let current_pricing: ovload_core::metering::PricingOverrides =
        serde_json::from_value(serde_json::to_value(&current.settings).unwrap()["pricing"].clone())
            .unwrap();
    assert_eq!(current_pricing["openai"].len(), 4);
    assert!(current_pricing["openai"]["shared"].deleted);
    assert!(current_pricing["xai"].contains_key("shared"));
    assert_eq!(frozen_pricing["openai"].len(), 4);
    let audits: i64 = sqlx::query_scalar(
        "select count(*) from admin_audit_events where action = 'pricing.update'",
    )
    .fetch_one(&database.pool)
    .await
    .unwrap();
    assert_eq!(audits, 2);
    settings
        .update_pricing(
            UpdatePricing {
                provider: "openai".into(),
                models: vec!["new-model".into()],
                change: PricingChange::Multiplier(15_000),
            },
            &context,
        )
        .await
        .unwrap();
    let before_backfill = settings.load_pricing().await.unwrap();
    assert!(!before_backfill.overrides["openai"]["new-model"].has_base_price());
    assert!(!before_backfill.synced["openai"].contains_key("new-model"));
    settings
        .sync_pricing(
            serde_json::from_value(json!({
                "openai": {"shared": value, "untouched": null, "new-model": value},
                "xai": {"shared": null},
            })).unwrap(),
            PricingSyncMode::InsertMissing,
            &context,
        )
        .await
        .unwrap();
    let backfilled = settings.load_pricing().await.unwrap();
    assert_eq!(backfilled.overrides, before_backfill.overrides);
    assert_eq!(backfilled.synced["xai"], stored.synced["xai"]);
    assert_eq!(backfilled.synced["openai"]["untouched"], stored.synced["openai"]["untouched"]);
    assert!(!backfilled.synced["openai"].contains_key("shared"));
    assert_eq!(serde_json::to_value(&backfilled.synced["openai"]["new-model"]).unwrap(), value);
    let effective = repository.load_runtime_snapshot().await.unwrap();
    let effective_pricing: ovload_core::metering::PricingOverrides = serde_json::from_value(
        serde_json::to_value(&effective.settings).unwrap()["pricing"].clone(),
    ).unwrap();
    let effective = &effective_pricing["openai"]["new-model"];
    assert!(effective.has_base_price());
    assert_eq!(effective.multiplier_bps, 15_000);
    settings
        .sync_pricing(
            serde_json::from_value(json!({"openai":{"shared":value}})).unwrap(),
            PricingSyncMode::SelectedPatch,
            &context,
        )
        .await
        .unwrap();
    let restored = settings.load_pricing().await.unwrap();
    assert!(!restored.overrides["openai"].contains_key("shared"));
    assert!(restored.synced["openai"].contains_key("shared"));
    assert!(restored.overrides["openai"]["custom-only"].deleted);

    drop(settings);
    drop(bundle);
    database.close().await;
}

#[tokio::test]
async fn legacy_price_keys_read_as_one_family_and_are_rewritten_on_mutation() {
    let Some((database, bundle)) = pricing_store("pricing_provider_families").await else {
        return;
    };
    let settings = bundle.admin_ports().settings();
    let context = MutationContext {
        actor: MutationActor::System,
        request_id: "pricing-provider-families".to_owned(),
    };
    let price = |input: &str| {
        json!({
            "multiplierBps": 10000,
            "bands": {"standard": {"input": input, "output": "2", "cacheRead": "0", "cacheWrite": "0"}}
        })
    };
    let mut legacy = price("2");
    legacy["bands"]["fast"] = price("8")["bands"]["standard"].clone();
    legacy["bands"]["image"] = price("9")["bands"]["standard"].clone();
    let synced = json!({
        "openai": {"shared": price("1"), "masked": price("1")},
        "openai_api": {"shared": price("9"), "legacy-only": legacy},
        "xai_api": {"grok": price("3")}
    });
    let overrides = json!({
        "openai": {"masked": ModelPriceOverride::deleted()},
        "openai_api": {
            "masked": price("9"),
            "shared": {"multiplierBps": 12000, "bands": {}}
        }
    });
    sqlx::query("update runtime_settings set pricing_synced_json = $1, pricing_overrides_json = $2 where id = 1")
        .bind(sqlx::types::Json(synced))
        .bind(sqlx::types::Json(overrides))
        .execute(&database.pool)
        .await
        .unwrap();

    let stored = settings.load_pricing().await.unwrap();
    assert_eq!(
        serde_json::to_value(&stored.synced).unwrap(),
        json!({
            "openai": {"shared": price("1"), "masked": price("1"), "legacy-only": price("2")},
            "xai": {"grok": price("3")}
        })
    );
    assert!(stored.overrides["openai"]["masked"].deleted);
    let snapshot = PgRuntimeSnapshotRepository::new(database.pool.clone())
        .load_runtime_snapshot()
        .await
        .unwrap();
    let pricing = serde_json::to_value(&snapshot.settings).unwrap()["pricing"].clone();
    assert_eq!(pricing["openai"]["shared"]["multiplierBps"], 12000);
    assert_eq!(
        pricing["openai"]["shared"]["bands"]["standard"]["input"],
        "1"
    );
    assert_eq!(pricing["openai"]["masked"]["deleted"], true);

    settings
        .update_pricing(
            UpdatePricing {
                provider: "openai_api".to_owned(),
                models: vec!["shared".to_owned()],
                change: PricingChange::Reset,
            },
            &context,
        )
        .await
        .unwrap();
    let (sqlx::types::Json(synced), sqlx::types::Json(overrides)) = sqlx::query_as::<
        _,
        (
            sqlx::types::Json<serde_json::Value>,
            sqlx::types::Json<serde_json::Value>,
        ),
    >(
        "select pricing_synced_json, pricing_overrides_json from runtime_settings where id = 1",
    )
    .fetch_one(&database.pool)
    .await
    .unwrap();
    assert_eq!(synced, serde_json::to_value(&stored.synced).unwrap());
    assert_eq!(
        overrides,
        json!({"openai": {"masked": ModelPriceOverride::deleted()}})
    );
    drop(settings);
    drop(bundle);
    database.close().await;
}

#[tokio::test]
async fn concurrent_pricing_syncs_merge_selected_changes_and_remove_only_selected_models() {
    let Some((database, bundle)) = pricing_store("pricing_selection").await else {
        return;
    };
    let settings = bundle.admin_ports().settings();
    let context = MutationContext {
        actor: MutationActor::System,
        request_id: "pricing-selection-test".to_owned(),
    };
    let price = json!({
        "multiplierBps":10000,
        "bands":{"standard":{"input":"2","output":"10","cacheRead":"0","cacheWrite":"1"}}
    });
    let patch = |value| {
        serde_json::from_value::<ovload_admin::model::pricing::PricingSyncChanges>(value).unwrap()
    };
    let (first, second) = tokio::join!(
        settings.sync_pricing(patch(json!({"openai": {"model-a": price}})), PricingSyncMode::SelectedPatch, &context),
        settings.sync_pricing(
            patch(json!({
                "openai_api": {"model-b": price},
                "xai_api": {"model-a": price},
            })),
            PricingSyncMode::SelectedPatch,
            &context
        ),
    );
    assert_ne!(first.unwrap(), second.unwrap());
    let stored = settings.load_pricing().await.unwrap();
    assert_eq!(
        serde_json::to_value(&stored.synced).unwrap(),
        json!({
            "openai": {"model-a": price, "model-b": price},
            "xai": {"model-a": price}
        })
    );
    let snapshot = PgRuntimeSnapshotRepository::new(database.pool.clone())
        .load_runtime_snapshot()
        .await
        .unwrap();
    let snapshot_pricing: ovload_core::metering::PricingOverrides = serde_json::from_value(
        serde_json::to_value(&snapshot.settings).unwrap()["pricing"].clone(),
    )
    .unwrap();
    assert!(snapshot_pricing["xai"].contains_key("model-a"));
    settings
        .sync_pricing(patch(json!({"openai": {"model-a": null}})), PricingSyncMode::SelectedPatch, &context)
        .await
        .unwrap();
    let stored = settings.load_pricing().await.unwrap();
    assert_eq!(
        serde_json::to_value(&stored.synced).unwrap(),
        json!({
            "openai": {"model-b": price},
            "xai": {"model-a": price}
        })
    );
    let before = stored;
    assert!(
        settings
            .sync_pricing(
                patch(json!({
                    "openai": {"model-b": null}, "__invalid": {"model-c": price}
                })),
                PricingSyncMode::SelectedPatch,
                &context
            )
            .await
            .is_err()
    );
    assert_eq!(settings.load_pricing().await.unwrap(), before);
    let audits: i64 =
        sqlx::query_scalar("select count(*) from admin_audit_events where action = 'pricing.sync'")
            .fetch_one(&database.pool)
            .await
            .unwrap();
    assert_eq!(audits, 3);
    drop(settings);
    drop(bundle);
    database.close().await;
}
