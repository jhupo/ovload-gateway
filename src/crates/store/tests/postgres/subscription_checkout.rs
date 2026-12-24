use super::{
    TestDatabase, credential_cipher,
    customer_directory::{commerce_session, customer, operator},
    encrypted_credentials,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use ovload_admin::{
    model::application_settings::defaults,
    ports::{
        application_settings::ApplicationSettingsStore as _,
        commerce::{CommercePageQuery, CommerceQuery, CommerceStore as _},
        site_settings::SiteSettingsStore as _,
    },
};
use ovload_store::postgres::{
    PgCommerceStore, PgIdentityStore, PgSiteSettingsStore,
    application_settings::PgApplicationSettings,
};
use ring::signature::{self, KeyPair as _};
use serde_json::json;
use uuid::Uuid;

#[tokio::test]
async fn direct_checkout_fulfills_a_signed_provider_order_once_without_wallet_entries() {
    let Some(db) = TestDatabase::create("plan_checkout").await else {
        return;
    };
    let identity = PgIdentityStore::new(db.pool.clone());
    let admin = operator(&db.pool, None, vec!["identity.users.manage"]).await;
    let owner = customer(&identity, admin, "PlanCheckout").await;
    let session = commerce_session(&identity, &owner).await;
    let store = PgApplicationSettings::new(db.pool.clone(), credential_cipher());
    let commerce = PgCommerceStore::new(db.pool.clone());
    let plan = Uuid::now_v7();
    sqlx::query("insert into commerce_plans(id, document) values($1,$2)")
        .bind(plan)
        .bind(json!({"name":"Pro", "priceCents":2900, "days":30, "published":true}))
        .execute(&db.pool)
        .await
        .unwrap();
    // Use a disposable RSA2 merchant in redirect mode. No payment network is contacted.
    let key = std::process::Command::new("openssl")
        .args(["genrsa", "-traditional", "2048"])
        .output()
        .unwrap();
    assert!(key.status.success());
    let pem = String::from_utf8(key.stdout).unwrap();
    let der = STANDARD
        .decode(
            pem.lines()
                .filter(|l| !l.starts_with('-'))
                .collect::<String>(),
        )
        .unwrap();
    let rsa = signature::RsaKeyPair::from_der(&der).unwrap();
    let credentials = encrypted_credentials(
        "application:payment",
        json!({
            "privateKey":pem, "publicKey":STANDARD.encode(rsa.public_key().as_ref())
        }),
    );
    let mut settings = defaults("payment").unwrap();
    settings["enabled"] = true.into();
    settings["alipayMode"] = "redirect".into();
    settings["alipayAppId"] = "12345".into();
    settings["alipaySellerId"] = "67890".into();
    settings["balanceEnabled"] = false.into();
    settings["subscriptionEnabled"] = true.into();
    settings["subscriptionRate"] = "7".into();
    settings["feeRate"] = "1".into();
    sqlx::query("insert into application_settings(kind,values,credentials) values('payment',$1,$2) on conflict(kind) do update set values=excluded.values,credentials=excluded.credentials")
        .bind(settings).bind(credentials).execute(&db.pool).await.unwrap();
    let pay = |body| store.payment_command(&session, body, "https://example.invalid", None);
    assert!(
        pay(json!({"action":"quote", "method":"alipay", "amount":"100"}))
            .await
            .is_err()
    );
    let mut input = json!({"action":"quotePlan", "planId":plan, "revision":1,"method":"alipay"});
    let quote = pay(input.clone()).await.unwrap();
    assert_eq!(quote["totalCny"], "205.03");
    input["action"] = "createPlan".into();
    input["idempotencyKey"] = json!(Uuid::now_v7());
    input["settingsRevision"] = json!(0);
    assert!(pay(input.clone()).await.is_err());
    input["settingsRevision"] = quote["settingsRevision"].clone();
    let order = pay(input.clone()).await.unwrap();
    assert_eq!(order["status"], "pending");
    assert_eq!(order["planName"], "Pro");
    assert_eq!(order["checkout"]["mode"], "redirect");
    assert_eq!(pay(input.clone()).await.unwrap()["id"], order["id"]);
    input["revision"] = json!(2);
    assert!(pay(input).await.is_err());
    sqlx::query("update commerce_plans set deleted=true, revision=2 where id=$1")
        .bind(plan)
        .execute(&db.pool)
        .await
        .unwrap();
    let notify = |amount: &str| {
        let message = format!(
            "app_id=12345&out_trade_no={}&seller_id=67890&total_amount={amount}&trade_no=20261213001&trade_status=TRADE_SUCCESS",
            order["id"].as_str().unwrap()
        );
        let mut bytes = vec![0; rsa.public().modulus_len()];
        rsa.sign(
            &signature::RSA_PKCS1_SHA256,
            &ring::rand::SystemRandom::new(),
            message.as_bytes(),
            &mut bytes,
        )
        .unwrap();
        let mut fields: Vec<_> = url::form_urlencoded::parse(message.as_bytes())
            .into_owned()
            .collect();
        fields.push(("sign_type".into(), "RSA2".into()));
        fields.push(("sign".into(), STANDARD.encode(bytes)));
        store.payment_notification(fields)
    };
    assert!(notify("1.00").await.is_err());
    let (first, second) = tokio::join!(notify("205.03"), notify("205.03"));
    first.unwrap();
    second.unwrap();
    let rows = commerce
        .query(
            &session,
            CommerceQuery::Page(CommercePageQuery {
                scope: "orders".into(),
                params: [("type".into(), "plan".into())].into(),
            }),
        )
        .await
        .unwrap();
    assert_eq!(rows["total"], 1);
    let paid = &rows["orders"][0];
    assert_eq!(paid["plan"], "Pro");
    assert_eq!(paid["method"], "alipay");
    assert_eq!(paid["paid"], 20503);
    assert_eq!(paid["status"], "paid");
    assert!(paid["subscriptionId"].is_string());
    assert!(
        paid["subscriptionDisplayId"]
            .as_i64()
            .is_some_and(|id| id > 0)
    );
    let counts:(i64,i64,i64,i64)=sqlx::query_as("select (select count(*) from commerce_subscriptions), (select count(*) from wallet_ledger_entries), (select count(*) from confirmed_recharges), (select count(*) from commerce_purchases)").fetch_one(&db.pool).await.unwrap();
    assert_eq!(counts, (1, 0, 0, 0));
    sqlx::query("update application_settings set values='{}' where kind='payment'")
        .execute(&db.pool)
        .await
        .unwrap();
    let site = PgSiteSettingsStore::new(db.pool.clone());
    let other = customer(&identity, admin, "NoPurchases").await;
    let other_session = commerce_session(&identity, &other).await;
    let owner_flags = site.workspace_visibility(Some(&session)).await.unwrap();
    let other_flags = site
        .workspace_visibility(Some(&other_session))
        .await
        .unwrap();
    assert!(owner_flags.recharge);
    assert!(!other_flags.recharge);
    db.close().await;
}

#[tokio::test]
async fn simulated_payments_quote_both_channels_without_creating_orders() {
    let Some(db) = TestDatabase::create("payment_preview").await else {
        return;
    };
    let identity = PgIdentityStore::new(db.pool.clone());
    let admin = operator(&db.pool, None, vec!["identity.users.manage"]).await;
    let owner = customer(&identity, admin, "PaymentPreview").await;
    let session = commerce_session(&identity, &owner).await;
    let store = PgApplicationSettings::new(db.pool.clone(), credential_cipher());
    let mut settings = defaults("payment").unwrap();
    settings["simulation"] = true.into();
    settings["enabled"] = true.into();
    settings["wechatEnabled"] = true.into();
    settings["wechatH5"] = true.into();
    settings["mobileDeepLink"] = true.into();
    settings["subscriptionEnabled"] = true.into();
    settings["subscriptionRate"] = "7".into();
    ovload_admin::model::application_settings::validate("payment", &settings).unwrap();
    let plan = Uuid::now_v7();
    sqlx::query("insert into commerce_plans(id,document) values($1,$2)")
        .bind(plan)
        .bind(json!({"name":"Pro","priceCents":1100,"days":30,"published":true}))
        .execute(&db.pool)
        .await
        .unwrap();
    sqlx::query("insert into application_settings(kind,values) values('payment',$1) on conflict(kind) do update set values=excluded.values")
        .bind(&settings).execute(&db.pool).await.unwrap();
    let pay = |body| store.payment_command(&session, body, "https://example.invalid", None);
    let config = pay(json!({"action":"config"})).await.unwrap();
    assert_eq!(config["simulation"], true);
    assert_eq!(config["methods"], json!(["alipay", "wechat"]));
    for method in ["alipay", "wechat"] {
        for (action, create) in [("quote", "create"), ("quotePlan", "createPlan")] {
            let mut input =
                json!({"action":action,"method":method,"amount":"100","planId":plan,"revision":1});
            let quote = pay(input.clone()).await.unwrap();
            assert_eq!(quote["simulation"], true);
            assert_eq!(quote["mobileRedirect"], true);
            input["action"] = create.into();
            input["idempotencyKey"] = json!(Uuid::now_v7());
            input["settingsRevision"] = quote["settingsRevision"].clone();
            assert!(matches!(
                pay(input).await,
                Err(ovload_admin::model::identity_access::IdentityError::Conflict)
            ));
        }
    }
    let count: i64 = sqlx::query_scalar("select count(*) from payment_orders")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    assert_eq!(count, 0);
    settings["simulation"] = false.into();
    assert!(ovload_admin::model::application_settings::validate("payment", &settings).is_err());
    db.close().await;
}
