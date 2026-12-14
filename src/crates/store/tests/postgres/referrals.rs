use chrono::{Duration, Utc};
use ovload_admin::{
    model::{
        engagement::{
            EngagementCommand, ReferralHistoryItems, ReferralHistoryKind, ReferralHistoryQuery,
        },
        identity::CustomerUserRecord,
        identity_access::{IdentityError, IdentityOwner, IdentitySession, NewIdentitySession},
        workspace_settings::WorkspaceSettingsKind,
    },
    ports::{identity::IdentityStore as _, site_settings::SiteSettingsStore as _},
};
use ovload_core::engine::authentication::model_key_digest;
use ovload_store::postgres::{PgIdentityStore, PgSiteSettingsStore};
use std::collections::HashSet;
use uuid::Uuid;

use super::{
    TestDatabase,
    customer_directory::{customer, operator},
};

async fn customer_session(
    identity: &PgIdentityStore,
    owner: &CustomerUserRecord,
) -> IdentitySession {
    let session = IdentitySession {
        id: Uuid::now_v7().into(),
        owner: IdentityOwner::Customer {
            tenant_id: owner.tenant_id,
            user_id: owner.id,
        },
        authority_generation: 1,
        expires_at: Utc::now() + Duration::hours(1),
    };
    identity
        .create_session(NewIdentitySession {
            session: session.clone(),
            access_digest: model_key_digest(&format!("fixture-referral-access-{}", session.id)),
            csrf_digest: model_key_digest(&format!("fixture-referral-csrf-{}", session.id)),
            previous_session: None,
            consent: None,
        })
        .await
        .unwrap();
    session
}

#[tokio::test]
async fn pausing_referrals_stops_new_rewards_and_preserves_earned_funds() {
    let Some(db) = TestDatabase::create("referral_toggle").await else {
        return;
    };
    let identity = PgIdentityStore::new(db.pool.clone());
    let store = PgSiteSettingsStore::new(db.pool.clone());
    let actor = operator(
        &db.pool,
        None,
        vec!["identity.users.manage", "security.settings.manage"],
    )
    .await;
    let inviter = customer(&identity, actor, "Inviter").await;
    let invitee = customer(&identity, actor, "Invitee").await;
    let session = customer_session(&identity, &inviter).await;
    let other = customer_session(&identity, &invitee).await;
    let kind = WorkspaceSettingsKind::Features;
    let mut settings = store.workspace_get(actor, kind).await.unwrap();
    settings.values["referral"]["rate"] = "10".into();
    sqlx::query("insert into referral_invitations(inviter_id, invitee_id, code) select user_id, $2, code from referral_accounts where user_id = $1")
        .bind(inviter.id.as_uuid())
        .bind(invitee.id.as_uuid())
        .execute(&db.pool).await.unwrap();
    // Three identical purchases: released, frozen, then after pausing the program.
    for (enabled, hours) in [(true, "0"), (true, "24"), (false, "24")] {
        settings.values["referral"]["enabled"] = enabled.into();
        settings.values["referral"]["freezeHours"] = hours.into();
        settings = store
            .workspace_update(actor, kind, settings.revision, settings.values)
            .await
            .unwrap();
        let flags = store.workspace_visibility(Some(&other)).await.unwrap();
        assert_eq!(flags.referral, enabled);
        assert_eq!(
            store.workspace_visibility(None).await.unwrap().referral,
            enabled
        );
        let order = Uuid::now_v7();
        sqlx::query(
            "insert into payment_orders(id,tenant_id,user_id,idempotency_key,amount_cny,
             fee_cny,credit_usd,status,app_id,seller_id,settings_revision,provider_config,credentials,expires_at)
             values($1,$2,$3,$1,70,0,10,'paid','fixture','fixture',1,'{}','{}',now())",
        )
        .bind(order).bind(invitee.tenant_id.as_uuid()).bind(invitee.id.as_uuid())
        .execute(&db.pool).await.unwrap();
        sqlx::query(
            "insert into confirmed_recharges(id,tenant_id,amount_usd,paid_cny) values($1,$2,10,70)",
        )
        .bind(order)
        .bind(invitee.tenant_id.as_uuid())
        .execute(&db.pool)
        .await
        .unwrap();
    }
    let flags = store.workspace_visibility(Some(&session)).await.unwrap();
    assert!(flags.referral);
    let summary = store.referral_summary(&session).await.unwrap();
    assert!(!summary.enabled);
    assert_eq!(summary.total, "2.0000000000");
    assert_eq!(summary.frozen, "1.0000000000");
    assert_eq!(summary.available, "1.0000000000");
    let transfer = || EngagementCommand::TransferReferral {
        key: "transfer-once".into(),
    };
    let receipt = store
        .engagement_command(&session, transfer())
        .await
        .unwrap();
    assert_eq!(receipt["amountUsd"], "1.0000000000");
    assert_eq!(
        store
            .engagement_command(&session, transfer())
            .await
            .unwrap(),
        receipt
    );
    let summary = store.referral_summary(&session).await.unwrap();
    assert_eq!(summary.available, "0.0000000000");
    assert_eq!(summary.frozen, "1.0000000000");
    db.close().await;
}

#[tokio::test]
async fn customer_referrals_page_past_500_without_leaking_other_owners() {
    let Some(db) = TestDatabase::create("referral_history").await else {
        return;
    };
    let identity = PgIdentityStore::new(db.pool.clone());
    let store = PgSiteSettingsStore::new(db.pool.clone());
    let actor = operator(&db.pool, None, vec!["identity.users.manage"]).await;
    let owner = customer(&identity, actor, "ReferralOwner").await;
    let other = customer(&identity, actor, "ReferralOther").await;
    let session = customer_session(&identity, &owner).await;

    sqlx::query(
        "with seeded as (
             insert into identity_users(tenant_id, email, password_hash, display_name)
             select $1, 'referrals-' || i || '@fixture.example', 'synthetic-password',
                    case when i = 503 then 'Other owner record' else 'Invited customer' end
             from generate_series(1, 503) i
             returning id, display_name
         )
         insert into referral_invitations(invitee_id, inviter_id, code, created_at)
         select id, case when display_name = 'Other owner record' then $3 else $2 end,
                'TEST', '2026-12-01 00:00:00+00'::timestamptz
         from seeded",
    )
    .bind(owner.tenant_id.as_uuid())
    .bind(owner.id.as_uuid())
    .bind(other.id.as_uuid())
    .execute(&db.pool)
    .await
    .unwrap();

    let summary = store.referral_summary(&session).await.unwrap();
    assert_eq!(summary.invited, 502);
    let flags = store.workspace_visibility(Some(&session)).await.unwrap();
    assert!(flags.referral);
    assert!(matches!(
        store.engagement_view(&session, "referrals").await,
        Err(IdentityError::Forbidden)
    ));
    let private = store
        .referral_history(
            &session,
            ReferralHistoryQuery {
                kind: ReferralHistoryKind::Invitations,
                before: None,
                limit: 1,
                search: "Other owner record".into(),
                status: None,
            },
        )
        .await
        .unwrap();
    assert!(
        matches!(private.records, ReferralHistoryItems::Invitations(items) if items.is_empty())
    );

    let first = store
        .referral_history(
            &session,
            ReferralHistoryQuery {
                kind: ReferralHistoryKind::Invitations,
                before: None,
                limit: 1,
                search: "invited CUSTOMER".into(),
                status: None,
            },
        )
        .await
        .unwrap();
    let response = serde_json::to_value(first).unwrap();
    assert_eq!(response["kind"], "invitations");
    assert_eq!(response["items"][0]["invitee"], "Invited customer");
    assert_eq!(response["items"][0].as_object().unwrap().len(), 3);
    assert_eq!(response["nextCursor"]["id"], response["items"][0]["id"]);

    let mut seen = HashSet::new();
    let mut last = None;
    let mut before = None;
    loop {
        let page = store
            .referral_history(
                &session,
                ReferralHistoryQuery {
                    kind: ReferralHistoryKind::Invitations,
                    before,
                    limit: 50,
                    search: String::new(),
                    status: None,
                },
            )
            .await
            .unwrap();
        let ReferralHistoryItems::Invitations(items) = page.records else {
            panic!("invitation page must return invitation records")
        };
        for item in items {
            assert_eq!(item.invitee, "Invited customer");
            assert!(seen.insert(item.id));
            assert!(last.is_none_or(|previous| previous > item.id));
            last = Some(item.id);
        }
        before = page.next_cursor;
        if before.is_none() {
            break;
        }
    }
    assert_eq!(seen.len(), 502);
    db.close().await;
}
