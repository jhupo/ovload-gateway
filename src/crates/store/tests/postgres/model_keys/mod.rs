//! Credential authority, isolation, idempotency and retained-history contracts.

pub(crate) mod fixture;

use super::{TestDatabase, credential_cipher};
use fixture::KeyFixture;
use ovload_admin::{
    model::{
        identity_access::IdentityError,
        model_keys::{
            ModelKeyBilling, ModelKeyListQuery, ModelKeySort, NewModelKey, RevokeModelKey,
            RotateModelKey, UpdateModelKey,
        },
    },
    ports::model_keys::ModelKeyStore as _,
};
use ovload_core::{
    engine::ExecutionStore as _,
    engine::authentication::{ModelKeyAuthority as _, ModelKeyAuthorityError, model_key_digest},
    policy::{ClientApiKeyId, RateLimits},
    time::DeploymentTimeZone,
};
use ovload_store::postgres::{PgExecutionStore, PgModelKeyStore};
use secrecy::{ExposeSecret as _, SecretString};

async fn weekly_subscription(database: &TestDatabase, fixture: &KeyFixture) -> uuid::Uuid {
    let plan = uuid::Uuid::new_v4();
    sqlx::query("insert into commerce_plans(id, document) values ($1, '{}')")
        .bind(plan)
        .execute(&database.pool)
        .await
        .unwrap();
    sqlx::query_scalar(
        "insert into commerce_subscriptions(id, tenant_id, user_id, plan_id, plan, ends_at)
         values (gen_random_uuid(), $1, $2, $3, $4, now() + interval '1 day') returning id",
    )
    .bind(fixture.owner.tenant_id.as_uuid())
    .bind(fixture.owner.user_id.as_uuid())
    .bind(plan)
    .bind(serde_json::json!({
        "name": "Fixture plan", "timezone": "UTC", "resetTime": "00:00",
        "weeklyCents": 1,
        "unlimited": {"daily": true, "weekly": false, "monthly": true}
    }))
    .fetch_one(&database.pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn subscription_holds_follow_quota_resets_and_request_leases() {
    let Some(database) = TestDatabase::create("subscription_holds").await else {
        return;
    };
    let pool = &database.pool;
    let fixture = KeyFixture::new(pool).await;
    fixture
        .insert_key(pool, "key_zero_attempt", "fixture", true)
        .await;
    let subscription = weekly_subscription(&database, &fixture).await;
    sqlx::query(
        "update client_api_keys set billing_mode='subscription', subscription_id=$1
         where id='key_zero_attempt'",
    )
    .bind(subscription)
    .execute(pool)
    .await
    .unwrap();
    let admit = |id: &str| {
        sqlx::query_scalar::<_, bool>("select commerce_execution_admit('key_zero_attempt', $1)")
            .bind(id.to_owned())
            .fetch_one(pool)
    };
    // A late charge from the previous week must not set the new week's estimate.
    sqlx::query(
        "insert into commerce_execution_charges (request_id, key_id, tenant_id, user_id, amount_usd,
             completed_at, state, subscription_id, subscription_generation, subscription_periods)
         select 'previous', 'key_zero_attempt', tenant_id, user_id, 0.01, now(), 'subscription',
             id, quota_generation, commerce_periods(s, now() - interval '7 days')
         from commerce_subscriptions s where id=$1",
    )
    .bind(subscription)
    .execute(pool)
    .await
    .unwrap();
    assert!(admit("missing").await.unwrap());
    let store = PgExecutionStore::new(pool.clone());
    let now = std::time::SystemTime::now();
    let ttl = ovload_core::lifecycle::REQUEST_LEASE_TTL;
    store.recover_expired(now).await.unwrap();
    assert!(!admit("blocked").await.unwrap());
    store.recover_expired(now + ttl * 2).await.unwrap();
    assert!(!admit("missing").await.unwrap());
    let request = super::execution::accepted_request("req_active");
    assert!(admit(request.id.as_str()).await.unwrap());
    sqlx::query("update commerce_admission_bindings set admitted_at=now()-interval '1 hour'")
        .execute(pool)
        .await
        .unwrap();
    let renewal = store.maintain_request(&request.id, request.deadline_at);
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while !sqlx::query_scalar::<_, bool>(
            "select hold_renewed_at is not null from commerce_admission_bindings where request_id='req_active'",
        )
        .fetch_one(pool)
        .await
        .unwrap()
        {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    drop(renewal);
    store.recover_expired(now).await.unwrap();
    assert!(!admit("blocked").await.unwrap());
    store.create_model_request(request).await.unwrap();
    sqlx::query(
        "update commerce_admission_bindings set hold_renewed_at=null where request_id='req_active'",
    )
    .execute(pool)
    .await
    .unwrap();
    store.recover_expired(now).await.unwrap();
    assert!(!admit("blocked").await.unwrap());
    assert_eq!(store.recover_expired(now + ttl).await.unwrap().requests, 1);
    assert!(admit("after_crash").await.unwrap());
    sqlx::query(
        "insert into client_api_key_charge_events values ('after_crash','key_zero_attempt',now(),0.01)",
    )
    .execute(pool)
    .await
    .unwrap();
    assert!(!admit("full").await.unwrap());
    sqlx::query(
        "update commerce_subscriptions set quota_generation=quota_generation+1 where id=$1",
    )
    .bind(subscription)
    .execute(pool)
    .await
    .unwrap();
    assert!(admit("reset").await.unwrap());
    sqlx::query("update client_api_keys set billing_mode='wallet', subscription_id=null")
        .execute(pool)
        .await
        .unwrap();
    let late: bool = sqlx::query_scalar(
        "insert into client_api_key_charge_events values ('req_active','key_zero_attempt',now(),0.01)
         returning amount_usd = 0",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    assert!(
        late,
        "late charges must respect the exhausted original quota"
    );
    database.close().await;
}

#[tokio::test]
async fn numbered_key_pages_are_filtered_sorted_and_scoped_to_the_owner() {
    let Some(database) = TestDatabase::create("model_key_pages").await else {
        return;
    };
    let fixture = KeyFixture::new(&database.pool).await;
    let other = KeyFixture::new(&database.pool).await;
    sqlx::query("update account_groups set platform = 'gemini' where id = $1")
        .bind(fixture.group.as_str())
        .execute(&database.pool)
        .await
        .unwrap();
    for (id, enabled) in [
        ("key_alpha", true),
        ("key_beta", false),
        ("key_gamma", true),
    ] {
        fixture.insert_key(&database.pool, id, id, enabled).await;
    }
    other
        .insert_key(&database.pool, "key_other", "other", true)
        .await;
    for (id, days, charge, state) in [
        ("req_key_today", 0, 2, "wallet"),
        ("req_key_previous", 2, 3, "wallet"),
        ("req_key_pending", 0, 8, "pending"),
    ] {
        sqlx::query(
            "insert into model_requests (
                id, client_api_key_ref, operation, client_transport, started_at, outcome,
                completed_at, tenant_id, user_id, key_generation, user_generation,
                tenant_generation, request_observation_json
            ) values (
                $1, 'key_alpha', 'responses', 'http_sse', now() - make_interval(days => $2),
                'failed', now(), $3, $4, 1, 1, 1,
                '{\"request\":{\"configRevision\":1,\"protocol\":\"openai\",\"endpoint\":\"/v1/responses\",\"compact\":false},
                  \"routing\":{\"scope\":\"all\",\"groupRefs\":[],\"groupNamesSnapshot\":[]}}'::jsonb
            )",
        )
        .bind(id)
        .bind(days)
        .bind(fixture.owner.tenant_id.as_uuid())
        .bind(fixture.owner.user_id.as_uuid())
        .execute(&database.pool)
        .await
        .unwrap();
        sqlx::query(
            "insert into commerce_execution_charges
                (request_id, key_id, tenant_id, user_id, amount_usd, completed_at, state)
             values ($1, 'key_alpha', $2, $3, $4::integer, now(), $5)",
        )
        .bind(id)
        .bind(fixture.owner.tenant_id.as_uuid())
        .bind(fixture.owner.user_id.as_uuid())
        .bind(charge)
        .bind(state)
        .execute(&database.pool)
        .await
        .unwrap();
    }

    let store = PgModelKeyStore::new(database.pool.clone(), credential_cipher());
    let query = |page| ModelKeyListQuery {
        owner: fixture.owner,
        page,
        size: 1,
        search: "SK_FIX".to_owned(),
        statuses: vec!["active".to_owned()],
        groups: vec![fixture.group.clone()],
        billing: Some(ModelKeyBilling::Wallet),
        sort: ModelKeySort::Name,
        descending: true,
        timezone: DeploymentTimeZone::default(),
    };
    let first = store.list(&fixture.session, query(1)).await.unwrap();
    assert_eq!((first.page, first.total), (1, 2));
    assert_eq!(first.items[0].record.name, "key_gamma");
    assert!(first.items[0].record.secret.is_none());
    let legacy = store
        .get(&fixture.session, fixture.owner, &first.items[0].record.id)
        .await
        .unwrap();
    assert!(legacy.secret.is_none());
    assert_eq!(first.items[0].lifetime_usd, "0");

    let last = store.list(&fixture.session, query(99)).await.unwrap();
    assert_eq!((last.page, last.total), (2, 2));
    let key = &last.items[0];
    assert_eq!(key.record.name, "key_alpha");
    assert_eq!(key.group_name.as_deref(), Some(fixture.group.as_str()));
    assert_eq!(key.group_platform.as_deref(), Some("gemini"));
    assert_eq!(key.retail_multiplier_bps, Some(10_000));
    assert_eq!(key.record.billing_source, "wallet");
    assert_eq!(key.record.subscription_id, None);
    assert_eq!(key.today_usd, "2.0000000000");
    assert_eq!(key.lifetime_usd, "5.0000000000");

    let empty = store
        .list(
            &fixture.session,
            ModelKeyListQuery {
                groups: vec![other.group.clone()],
                ..query(2)
            },
        )
        .await
        .unwrap();
    assert_eq!((empty.page, empty.total), (1, 0));
    assert!(empty.items.is_empty());
    let subscription_query = || ModelKeyListQuery {
        billing: Some(ModelKeyBilling::Subscription),
        ..query(1)
    };
    let no_subscription = store
        .list(&fixture.session, subscription_query())
        .await
        .unwrap();
    assert_eq!(no_subscription.total, 0);

    let subscription_id = weekly_subscription(&database, &fixture).await;
    let update = |id: &str, expected_revision, source: Option<&str>| UpdateModelKey {
        id: ClientApiKeyId::new(id).unwrap(),
        expected_revision,
        billing_source: source.map(str::to_owned),
        subscription_id: source.map(|_| subscription_id),
        name: id.into(),
        enabled: true,
        limits: key.record.limits,
        expires_at: None,
        reason: "fixture billing change".into(),
    };
    assert!(matches!(
        store.update(&other.session, other.owner, update("key_other", 1, Some("subscription"))).await,
        Err(IdentityError::Invalid)
    ));
    let bound = store
        .update(&fixture.session, fixture.owner, update("key_alpha", key.record.revision, Some("subscription")))
        .await
        .unwrap();
    let retained = store
        .update(&fixture.session, fixture.owner, update("key_alpha", bound.revision, None))
        .await
        .unwrap();
    assert_eq!(retained.subscription_id, Some(subscription_id));
    let subscription = store
        .list(&fixture.session, subscription_query())
        .await
        .unwrap();
    assert_eq!(subscription.total, 1);
    let listed = &subscription.items[0].record;
    assert_eq!(listed.name, "key_alpha");
    assert_eq!(listed.billing_source, "subscription");
    assert_eq!(listed.subscription_id, Some(subscription_id));
    assert_eq!(listed.subscription_name.as_deref(), Some("Fixture plan"));
    let wallet = store.list(&fixture.session, query(1)).await.unwrap();
    assert_eq!(wallet.total, 1);
    assert_eq!(wallet.items[0].record.name, "key_gamma");

    let admit = |id: &str| {
        sqlx::query_scalar::<_, bool>("select commerce_execution_admit('key_alpha', $1)")
            .bind(id.to_owned())
            .fetch_one(&database.pool)
    };
    let (a, b) = tokio::join!(admit("race_a"), admit("race_b"));
    let won = a.unwrap();
    assert_ne!(won, b.unwrap());
    let winner = if won { "race_a" } else { "race_b" };
    assert!(admit(winner).await.unwrap());
    sqlx::query("insert into client_api_key_charge_events values ($1, 'key_alpha', now(), 0)")
        .bind(winner)
        .execute(&database.pool)
        .await
        .unwrap();
    assert!(!admit(winner).await.unwrap());
    let limit = |cents: i32| {
        sqlx::query("update commerce_subscriptions set plan=plan || jsonb_build_object('weeklyCents',$2::int) where id=$1")
            .bind(subscription_id)
            .bind(cents)
            .execute(&database.pool)
    };
    limit(3).await.unwrap();
    assert!(admit("cap_a").await.unwrap());
    assert!(admit("cap_b").await.unwrap());
    sqlx::query("insert into client_api_key_charge_events values ('cap_a','key_alpha',now(),1), ('cap_b','key_alpha',now(),1)")
        .execute(&database.pool)
        .await
        .unwrap();
    let capped: bool = sqlx::query_scalar(
        "select sum(amount_usd) = 0.03 and min(amount_usd) = 0.01 from commerce_execution_charges where subscription_id=$1",
    )
    .bind(subscription_id)
    .fetch_one(&database.pool)
    .await
    .unwrap();
    assert!(capped);
    assert!(!admit("over_limit").await.unwrap());
    limit(200).await.unwrap();
    let admissions: (bool, bool) = sqlx::query_as(
        "select commerce_execution_admit('key_alpha', 'req_selected_plan'), commerce_execution_admit('key_gamma', 'req_wallet_denied')",
    )
    .fetch_one(&database.pool)
    .await
    .unwrap();
    assert_eq!(admissions, (true, false));
    // Switching key_alpha to wallet while req_selected_plan is in flight must not redirect its charge.
    sqlx::query("update client_api_keys set billing_mode='wallet', subscription_id=null where id='key_alpha'")
        .execute(&database.pool)
        .await
        .unwrap();
    sqlx::query("insert into client_api_key_charge_events values ('req_selected_plan', 'key_alpha', now(), 1)")
        .execute(&database.pool)
        .await
        .unwrap();
    let charge: (String, uuid::Uuid) = sqlx::query_as(
        "select state, subscription_id from commerce_execution_charges where request_id='req_selected_plan'",
    )
    .fetch_one(&database.pool)
    .await
    .unwrap();
    assert_eq!(charge, ("subscription".into(), subscription_id));
    let remaining_bindings: i64 = sqlx::query_scalar(
        "select count(*) from commerce_admission_bindings where request_id='req_selected_plan'",
    )
    .fetch_one(&database.pool)
    .await
    .unwrap();
    assert_eq!(remaining_bindings, 0);
    sqlx::query("update client_api_keys set enabled=false, billing_mode='unconfirmed' where id='key_alpha'")
        .execute(&database.pool)
        .await
        .unwrap();
    assert!(!admit("unconfirmed").await.unwrap());
    assert!(matches!(
        store.update(&fixture.session, fixture.owner, update("key_alpha", retained.revision, None)).await,
        Err(IdentityError::Invalid)
    ));
    database.close().await;
}

fn create(fixture: &KeyFixture, id: &str, secret: &str) -> NewModelKey {
    NewModelKey {
        billing_source: "wallet".into(),
        subscription_id: None,
        secret: SecretString::from(secret.to_owned()),
        id: ClientApiKeyId::new(id).unwrap(),
        group_id: fixture.group.clone(),
        name: "Customer key".into(),
        limits: RateLimits {
            max_concurrency: 4,
            requests_per_minute: 60,
        },
        expires_at: None,
        digest: model_key_digest(secret),
        prefix: "sk_fixture".into(),
        idempotency_key: "create-fixture".into(),
        fingerprint: [1; 32],
        reason: "fixture creation".into(),
    }
}

#[tokio::test]
async fn issuance_replay_is_owner_scoped_and_stores_recoverable_ciphertext() {
    let Some(database) = TestDatabase::create("model_key_issue").await else {
        return;
    };
    let fixture = KeyFixture::new(&database.pool).await;
    let other = KeyFixture::new(&database.pool).await;
    let store = PgModelKeyStore::new(database.pool.clone(), credential_cipher());
    let first = store
        .create(
            &fixture.session,
            fixture.owner,
            create(&fixture, "key_issue", "fixture secret"),
        )
        .await
        .unwrap();
    assert!(!first.replayed);
    let replay = store
        .create(
            &fixture.session,
            fixture.owner,
            create(&fixture, "key_ignored", "different random secret"),
        )
        .await
        .unwrap();
    assert!(replay.replayed);
    assert_eq!(first.record.id, replay.record.id);
    assert!(replay.record.secret.is_none());
    let mut changed = create(&fixture, "key_changed", "secret");
    changed.fingerprint = [2; 32];
    assert!(matches!(
        store.create(&fixture.session, fixture.owner, changed).await,
        Err(IdentityError::Conflict)
    ));
    assert!(matches!(
        store
            .get(&other.session, fixture.owner, &first.record.id)
            .await,
        Err(IdentityError::NotFound)
    ));
    let identity = store
        .authenticate(model_key_digest("fixture secret"))
        .await
        .unwrap();
    assert_eq!(identity.tenant_id, fixture.owner.tenant_id);
    assert_eq!(identity.user_id, fixture.owner.user_id);
    let fetched = store
        .get(&fixture.session, fixture.owner, &first.record.id)
        .await
        .unwrap();
    assert!(
        fetched
            .secret
            .is_some_and(|secret| secret.expose_secret() == "fixture secret")
    );
    let listed = store
        .list(
            &fixture.session,
            ModelKeyListQuery {
                owner: fixture.owner,
                page: 1,
                size: 10,
                search: String::new(),
                statuses: vec![],
                groups: vec![],
                billing: None,
                sort: ModelKeySort::CreatedAt,
                descending: true,
                timezone: DeploymentTimeZone::default(),
            },
        )
        .await
        .unwrap();
    assert!(
        listed.items[0]
            .record
            .secret
            .as_ref()
            .is_some_and(|secret| secret.expose_secret() == "fixture secret")
    );
    let ciphertext: serde_json::Value =
        sqlx::query_scalar("select encrypted_secret from client_api_keys where id=$1")
            .bind(first.record.id.as_str())
            .fetch_one(&database.pool)
            .await
            .unwrap();
    assert!(ciphertext.is_object());
    assert!(!ciphertext.to_string().contains("fixture secret"));
    let plaintext_columns:i64=sqlx::query_scalar("select count(*) from information_schema.columns where table_schema=current_schema() and table_name='client_api_keys' and column_name='key'")
        .fetch_one(&database.pool).await.unwrap();
    assert_eq!(plaintext_columns, 0);
    let count: i64 = sqlx::query_scalar("select count(*) from client_api_keys")
        .fetch_one(&database.pool)
        .await
        .unwrap();
    assert_eq!(count, 1);
    database.close().await;
}

#[tokio::test]
async fn concurrent_rotation_has_one_replacement_and_revocation_keeps_old_row() {
    let Some(database) = TestDatabase::create("model_key_rotate").await else {
        return;
    };
    let fixture = KeyFixture::new(&database.pool).await;
    let store = PgModelKeyStore::new(database.pool.clone(), credential_cipher());
    let first = store
        .create(
            &fixture.session,
            fixture.owner,
            create(&fixture, "key_old", "old secret"),
        )
        .await
        .unwrap();
    let old_identity = store
        .authenticate(model_key_digest("old secret"))
        .await
        .unwrap();
    let command = |replacement: &str| RotateModelKey {
        secret: SecretString::from(replacement.to_owned()),
        id: first.record.id.clone(),
        expected_revision: 1,
        replacement_id: ClientApiKeyId::new(replacement).unwrap(),
        digest: model_key_digest(replacement),
        prefix: "sk_fixture".into(),
        idempotency_key: "rotate-fixture".into(),
        fingerprint: [3; 32],
        reason: "fixture rotation".into(),
    };
    let (left, right) = tokio::join!(
        store.rotate(&fixture.session, fixture.owner, command("key_left")),
        store.rotate(&fixture.session, fixture.owner, command("key_right"))
    );
    let left = left.unwrap();
    let right = right.unwrap();
    assert_ne!(left.replayed, right.replayed);
    assert_eq!(left.record.id, right.record.id);
    let replacement = store
        .get(&fixture.session, fixture.owner, &left.record.id)
        .await
        .unwrap();
    assert!(
        replacement
            .secret
            .is_some_and(|secret| secret.expose_secret() == left.record.id.as_str())
    );
    assert!(matches!(
        store.revalidate(&old_identity).await,
        Err(ModelKeyAuthorityError::InvalidKey)
    ));
    let revoked = store
        .revoke(
            &fixture.session,
            fixture.owner,
            RevokeModelKey {
                id: left.record.id.clone(),
                expected_revision: left.record.revision,
                reason: "fixture revocation".into(),
            },
        )
        .await
        .unwrap();
    assert!(revoked.revoked_at.is_some());
    assert!(matches!(
        store.resolve(&revoked.id).await,
        Err(ModelKeyAuthorityError::InvalidKey)
    ));
    let rows: i64 = sqlx::query_scalar("select count(*) from client_api_keys")
        .fetch_one(&database.pool)
        .await
        .unwrap();
    assert_eq!(rows, 2);
    let retained_secrets: i64 = sqlx::query_scalar(
        "select count(*) from client_api_keys where encrypted_secret is not null",
    )
    .fetch_one(&database.pool)
    .await
    .unwrap();
    assert_eq!(retained_secrets, 0);
    assert!(
        sqlx::query("delete from client_api_keys where id=$1")
            .bind(first.record.id.as_str())
            .execute(&database.pool)
            .await
            .is_err()
    );
    database.close().await;
}

#[tokio::test]
async fn pinned_identity_cannot_outlive_user_suspension_or_generation_change() {
    let Some(database) = TestDatabase::create("model_key_generation").await else {
        return;
    };
    let fixture = KeyFixture::new(&database.pool).await;
    fixture
        .insert_key(&database.pool, "key_generation", "generation secret", true)
        .await;
    let store = PgModelKeyStore::new(database.pool.clone(), credential_cipher());
    let identity = store
        .authenticate(model_key_digest("generation secret"))
        .await
        .unwrap();
    sqlx::query("update identity_users set status='suspended',revision=revision+1,authority_generation=authority_generation+1 where id=$1")
        .bind(fixture.owner.user_id.as_uuid())
        .execute(&database.pool)
        .await
        .unwrap();
    assert!(matches!(
        store.revalidate(&identity).await,
        Err(ModelKeyAuthorityError::InvalidKey)
    ));
    sqlx::query("update identity_users set status='active',revision=revision+1,authority_generation=authority_generation+1 where id=$1")
        .bind(fixture.owner.user_id.as_uuid())
        .execute(&database.pool)
        .await
        .unwrap();
    assert!(matches!(
        store.revalidate(&identity).await,
        Err(ModelKeyAuthorityError::InvalidKey)
    ));
    let current = store
        .authenticate(model_key_digest("generation secret"))
        .await
        .unwrap();
    assert_ne!(identity.user_generation, current.user_generation);
    database.close().await;
}
