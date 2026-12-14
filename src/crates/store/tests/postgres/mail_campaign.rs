use super::{
    TestDatabase, credential_cipher,
    customer_directory::{commerce_session, customer, operator},
};
use chrono::{Duration, Utc};
use ovload_admin::{
    model::{
        engagement::EngagementCommand,
        identity_access::{IdentityOwner, IdentitySession},
    },
    ports::{
        application_settings::ApplicationSettingsStore as _, site_settings::SiteSettingsStore as _,
    },
};
use ovload_store::postgres::{
    PgIdentityStore, PgSiteSettingsStore, application_settings::PgApplicationSettings,
};
use serde_json::{Value, json};
use uuid::Uuid;

fn mail(command: Value) -> EngagementCommand {
    serde_json::from_value(json!({"op":"mail","command":command})).unwrap()
}

#[tokio::test]
async fn mail_campaign_snapshots_and_retries_only_failed_recipients() {
    let Some(db) = TestDatabase::create("mail_campaign").await else {
        return;
    };
    let identity = PgIdentityStore::new(db.pool.clone());
    let site = PgSiteSettingsStore::new(db.pool.clone());
    let outbox = PgApplicationSettings::new(db.pool.clone(), credential_cipher());
    let actor = operator(
        &db.pool,
        None,
        vec![
            "identity.users.manage",
            "identity.users.read",
            "security.settings.manage",
        ],
    )
    .await;
    let session = IdentitySession {
        id: actor.session_id,
        owner: IdentityOwner::Management(actor.principal_id),
        authority_generation: 1,
        expires_at: Utc::now() + Duration::hours(1),
    };
    let alice = customer(&identity, actor, "Alice").await;
    let bob = customer(&identity, actor, "Bob").await;
    let user = commerce_session(&identity, &bob).await;
    let audience =
        json!({"kind":"users","ids":[alice.id.as_uuid(),alice.id.as_uuid(),bob.id.as_uuid()]});
    let count = || mail(json!({"action":"count","audience":audience}));
    assert!(site.engagement_command(&user, count()).await.is_err());
    assert_eq!(
        site.engagement_command(&session, count()).await.unwrap()["total"],
        2
    );
    let group = "grp_00000000000000000000000000000001";
    sqlx::query("insert into account_groups(id,name,color,visibility,created_at,updated_at) values($1,'Mail users','#2563EBFF','public',now(),now())")
        .bind(group).execute(&db.pool).await.unwrap();
    sqlx::query("insert into model_key_group_grants(tenant_id,user_id,account_group_id,granted) values($1,$2,$3,false)")
        .bind(bob.tenant_id.as_uuid()).bind(bob.id.as_uuid()).bind(group).execute(&db.pool).await.unwrap();
    let groups = mail(json!({"action":"count","audience":{"kind":"groups","ids":[group,group]}}));
    assert_eq!(
        site.engagement_command(&session, groups).await.unwrap()["total"],
        1
    );
    let search = mail(json!({"action":"search","query":alice.id.as_uuid()}));
    assert_eq!(
        site.engagement_command(&session, search).await.unwrap()[0]["name"],
        "Alice"
    );
    let id = Uuid::now_v7();
    let create = || {
        mail(
            json!({"action":"create","id":id,"audience":audience,"content":{"subject":"Hello","body":"Welcome {{recipient_name}}"},"expected":2}),
        )
    };
    for _ in 0..2 {
        site.engagement_command(&session, create()).await.unwrap();
    }
    let list =
        || mail(json!({"action":"list","search":"hello","statuses":[],"limit":10,"offset":0}));
    let records = site.engagement_command(&session, list()).await.unwrap();
    assert_eq!(records["total"], 1);
    assert_eq!(records["items"][0]["total"], 2);
    sqlx::query("insert into integration_mail_outbox(id,email,purpose,variables) values(gen_random_uuid(),'system@example.invalid','rechargeSuccess','{}')").execute(&db.pool).await.unwrap();
    let system = outbox.claim_mail().await.unwrap().unwrap();
    assert_eq!(system.3, "rechargeSuccess");
    outbox.finish_mail(system.0, system.1, None).await.unwrap();
    let (a, b) = tokio::join!(outbox.claim_mail(), outbox.claim_mail());
    let a = a.unwrap().unwrap();
    let b = b.unwrap().unwrap();
    assert_ne!(a.0, b.0);
    assert_eq!(a.4["subject"], "Hello");
    outbox.finish_mail(a.0, a.1, None).await.unwrap();
    outbox
        .finish_mail(b.0, b.1, Some("transport"))
        .await
        .unwrap();
    assert!(outbox.claim_mail().await.unwrap().is_none());
    sqlx::query("update integration_mail_outbox set attempts=12 where id=$1")
        .bind(b.0)
        .execute(&db.pool)
        .await
        .unwrap();
    let detail = site
        .engagement_command(
            &session,
            mail(json!({"action":"detail","id":id,"offset":0,"limit":10,"failed_only":true})),
        )
        .await
        .unwrap();
    assert_eq!(detail["total"], 1);
    assert_eq!(detail["items"][0]["failure"], "transport");
    site.engagement_command(&session, mail(json!({"action":"retry","id":id})))
        .await
        .unwrap();
    let retry = outbox.claim_mail().await.unwrap().unwrap();
    assert_eq!(retry.0, b.0);
    outbox
        .finish_mail(b.0, b.1, Some("transport"))
        .await
        .unwrap();
    outbox.finish_mail(retry.0, retry.1, None).await.unwrap();
    assert_eq!(
        site.engagement_command(&session, list()).await.unwrap()["items"][0]["sent"],
        2
    );
    let notice = Uuid::now_v7();
    let publish = |rev: Option<i64>| EngagementCommand::SaveAnnouncement {
        id: rev.map(|_| notice),
        revision: rev,
        document: json!({"title":"Notice","content":"News","delivery":"silent","groupIds":[],"status":"published","syncMail":true,"requestId":notice,"mailCount":2}),
    };
    site.engagement_command(&session, publish(None))
        .await
        .unwrap();
    site.engagement_command(&user, EngagementCommand::MailPreference { enabled: false })
        .await
        .unwrap();
    assert_eq!(
        site.engagement_command(&session, count()).await.unwrap()["total"],
        1
    );
    for _ in 0..2 {
        if let Some(row) = outbox.claim_mail().await.unwrap() {
            assert_eq!(row.2, "alice@fixture.example");
            outbox.finish_mail(row.0, row.1, None).await.unwrap();
        }
    }
    site.engagement_command(&session, publish(Some(1)))
        .await
        .unwrap();
    assert!(outbox.claim_mail().await.unwrap().is_none());
    let pending = Uuid::now_v7();
    site.engagement_command(&session,mail(json!({"action":"create","id":pending,"audience":{"kind":"all"},"content":{"subject":"Later","body":"Scheduled"},"scheduled":Utc::now()+Duration::hours(1),"expected":1}))).await.unwrap();
    assert!(outbox.claim_mail().await.unwrap().is_none());
    site.engagement_command(&session, mail(json!({"action":"cancel","id":pending})))
        .await
        .unwrap();
    db.close().await;
}
