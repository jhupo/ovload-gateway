use super::{PgApplicationSettings, alipay, wechat};
use crate::postgres::{
    engagement::commerce,
    identity::{access, db_error},
};
use ovload_admin::model::{
    application_settings::{PaymentSettings, minor, money},
    identity_access::{IdentityError, IdentityOwner, IdentityResult, IdentitySession},
};
use serde_json::{Value, json};
use sqlx::{Postgres, Row, Transaction};
use std::collections::BTreeMap;
use uuid::Uuid;

fn customer(s: &IdentitySession) -> IdentityResult<(Uuid, Uuid)> {
    match s.owner {
        IdentityOwner::Customer { tenant_id, user_id } => {
            Ok((tenant_id.as_uuid(), user_id.as_uuid()))
        }
        _ => Err(IdentityError::Forbidden),
    }
}
async fn order(tx: &mut Transaction<'_, Postgres>, user: Uuid, id: Uuid) -> IdentityResult<Value> {
    sqlx::query_scalar("select jsonb_build_object('id',id,'displayId',display_id,'number',order_number,'planName',plan_snapshot->>'name','method',coalesce(provider_config->>'method','alipay'),'amountCny',amount_cny::text,'feeCny',fee_cny::text,'totalCny',(amount_cny+fee_cny)::text,'creditUsd',credit_usd::text,'status',payment_order_effective_status(status,expires_at),'checkout',checkout,'createdAt',created_at,'expiresAt',expires_at,'paidAt',paid_at) from payment_orders where id=$1 and user_id=$2")
    .bind(id).bind(user).fetch_optional(&mut **tx).await.map_err(db_error)?.ok_or(IdentityError::NotFound)
}
pub(super) async fn command(
    store: &PgApplicationSettings,
    s: &IdentitySession,
    input: Value,
    origin: &str,
    payer_ip: Option<std::net::IpAddr>,
) -> IdentityResult<Value> {
    let (tenant, user) = customer(s)?;
    let action = input["action"].as_str().ok_or(IdentityError::Invalid)?;
    let mut tx = store.pool.begin().await.map_err(db_error)?;
    access::lock_session(&mut tx, s).await?;
    let doc = store.read(&mut tx, "payment", false).await?;
    let settings: PaymentSettings =
        serde_json::from_value(doc.values.clone()).map_err(|_| IdentityError::Unavailable)?;
    let method = match input.get("method") {
        None => "alipay",
        Some(v) => v
            .as_str()
            .filter(|v| matches!(*v, "alipay" | "wechat"))
            .ok_or(IdentityError::Invalid)?,
    };
    let methods = settings.methods();
    let is_plan = matches!(action, "quotePlan" | "createPlan");
    let enabled = if is_plan {
        settings.subscription_enabled
    } else {
        settings.balance_enabled
    };
    match action {
        "config" => {
            tx.commit().await.map_err(db_error)?;
            return Ok(
                json!({"methods":methods,"simulation":settings.simulation,"enabled":settings.balance_enabled && !methods.is_empty(),"subscriptionEnabled":settings.subscription_enabled && !methods.is_empty(),"minAmount":settings.min_amount,"maxAmount":settings.max_amount,"dailyLimit":settings.daily_limit,"rechargeMultiplier":settings.recharge_multiplier,"subscriptionRate":settings.subscription_rate,"feeRate":settings.fee_rate,"tiers":settings.tiers,"userOffers":settings.user_offers.iter().filter(|o|o.user_id==Some(user)).collect::<Vec<_>>() }),
            );
        }
        "orders" => {
            let rows:Value=sqlx::query_scalar("select coalesce(jsonb_agg(v order by created_at desc),'[]') from (select jsonb_build_object('id',id,'displayId',display_id,'number',order_number,'planName',plan_snapshot->>'name','method',coalesce(provider_config->>'method','alipay'),'amountCny',amount_cny::text,'feeCny',fee_cny::text,'totalCny',(amount_cny+fee_cny)::text,'creditUsd',credit_usd::text,'status',payment_order_effective_status(status,expires_at),'createdAt',created_at,'expiresAt',expires_at,'paidAt',paid_at) v,created_at from payment_orders where user_id=$1 order by created_at desc limit 200) s").bind(user).fetch_one(&mut *tx).await.map_err(db_error)?;
            tx.commit().await.map_err(db_error)?;
            return Ok(rows);
        }
        "get" => {
            let id = parse_id(&input, "id")?;
            let v = order(&mut tx, user, id).await?;
            tx.commit().await.map_err(db_error)?;
            return Ok(v);
        }
        "quote" | "quotePlan" => {
            if !enabled || !methods.contains(&method) {
                return Err(IdentityError::Unavailable);
            }
            let (mut quote, _) = quote_product(&mut tx, &settings, user, &input, is_plan).await?;
            quote["simulation"] = json!(settings.simulation);
            quote["mobileRedirect"] = json!(if method == "wechat" {
                settings.wechat_h5
            } else {
                !settings.force_qr
                    && (settings.mobile_deep_link || settings.alipay_mode == "redirect")
            });
            if is_plan {
                quote["settingsRevision"] = json!(doc.revision);
                quote["subscriptionRate"] = json!(settings.subscription_rate);
            }
            tx.commit().await.map_err(db_error)?;
            return Ok(quote);
        }
        "create" | "createPlan" if settings.simulation => return Err(IdentityError::Conflict),
        "create" | "createPlan" => {}
        "refresh" => {
            let id = parse_id(&input, "id")?;
            let row = sqlx::query("select payment_order_effective_status(status,expires_at) as status,provider_config,credentials,checkout,(extract(epoch from expires_at))::bigint as expiry,round((amount_cny+fee_cny)*100)::bigint as total from payment_orders where id=$1 and user_id=$2").bind(id).bind(user).fetch_optional(&mut *tx).await.map_err(db_error)?.ok_or(IdentityError::NotFound)?;
            let config: Value = row.get("provider_config");
            if config["method"] == "wechat" && row.get::<String, _>("status") == "pending" {
                let secrets = store.open("payment", Some(row.get("credentials")))?;
                tx.commit().await.map_err(db_error)?;
                let trade = wechat::query(&config, &secrets, id).await?;
                let previous: Option<Value> = row.get("checkout");
                let expired = previous
                    .as_ref()
                    .and_then(|c| c["validUntil"].as_i64())
                    .is_some_and(|end| end <= chrono::Utc::now().timestamp());
                let mut renewed = None;
                if trade["trade_status"] == "TRADE_SUCCESS" {
                    settle(store, id, &trade, true).await?;
                } else if trade["trade_status"] == "WAIT_BUYER_PAY"
                    && config["h5Checkout"] == true
                    && expired
                    && !settings.simulation
                    && settings.wechat_enabled
                    && settings.wechat_h5
                {
                    renewed = Some(
                        wechat::checkout(
                            &config,
                            &secrets,
                            id,
                            row.get("total"),
                            origin,
                            row.get("expiry"),
                            payer_ip,
                        )
                        .await?,
                    );
                }
                tx = store.pool.begin().await.map_err(db_error)?;
                access::lock_session(&mut tx, s).await?;
                if let Some(checkout) = renewed {
                    sqlx::query("update payment_orders set checkout=$1 where id=$2 and user_id=$3 and checkout=$4 and status='pending' and expires_at>clock_timestamp()")
                        .bind(checkout).bind(id).bind(user).bind(previous).execute(&mut *tx).await.map_err(db_error)?;
                }
            }
            let v = order(&mut tx, user, id).await?;
            tx.commit().await.map_err(db_error)?;
            return Ok(v);
        }
        "cancel" => {
            let id = parse_id(&input, "id")?;
            let row=sqlx::query("select status,provider_config,credentials,cancellation_requested_at>clock_timestamp()-interval '30 seconds' cancelling from payment_orders where id=$1 and user_id=$2 for update").bind(id).bind(user).fetch_optional(&mut *tx).await.map_err(db_error)?.ok_or(IdentityError::NotFound)?;
            if row.get::<String, _>("status") != "pending" {
                let v = order(&mut tx, user, id).await?;
                tx.commit().await.map_err(db_error)?;
                return Ok(v);
            }
            if settings.cancel_limit_enabled {
                let unit = match settings.cancel_unit.as_str() {
                    "minute" => 60,
                    "hour" => 3600,
                    _ => 86400,
                };
                let seconds = minor(&settings.cancel_window, 0)? * unit;
                let count:i64=sqlx::query_scalar("select count(*) from payment_orders where user_id=$1 and id<>$4 and ((status='cancelled' and cancelled_at >= case when $3 then to_timestamp(floor((extract(epoch from clock_timestamp())+28800)/$2)*$2-28800) else clock_timestamp()-make_interval(secs=>$2::double precision) end) or(status='pending' and cancellation_requested_at>clock_timestamp()-interval '30 seconds'))").bind(user).bind(seconds as f64).bind(settings.cancel_mode=="fixed").bind(id).fetch_one(&mut *tx).await.map_err(db_error)?;
                if count >= minor(&settings.cancel_max, 0)? {
                    return Err(IdentityError::RateLimited);
                }
            }
            let config: Value = row.get("provider_config");
            let secrets = store.open("payment", Some(row.get("credentials")))?;
            if row.get::<Option<bool>, _>("cancelling") == Some(true) {
                return Err(IdentityError::Conflict);
            }
            sqlx::query(
                "update payment_orders set cancellation_requested_at=clock_timestamp() where id=$1",
            )
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
            tx.commit().await.map_err(db_error)?;
            let wx = config["method"] == "wechat";
            let closed = if wx {
                wechat::close(&config, &secrets, id).await
            } else {
                alipay::close(&config, &secrets, id).await
            };
            if !matches!(closed, Ok(true)) {
                let trade = if wx {
                    wechat::query(&config, &secrets, id).await
                } else {
                    alipay::query(&config, &secrets, id).await
                };
                if let Ok(v) = trade {
                    if matches!(
                        v["trade_status"].as_str(),
                        Some("TRADE_SUCCESS" | "TRADE_FINISHED")
                    ) {
                        settle(store, id, &v, wx).await?;
                    } else if v["trade_status"] != "TRADE_CLOSED" {
                        clear_cancellation(store, id).await?;
                        return Err(IdentityError::Unavailable);
                    }
                } else {
                    clear_cancellation(store, id).await?;
                    return Err(IdentityError::Unavailable);
                }
            }
            let mut tx = store.pool.begin().await.map_err(db_error)?;
            access::lock_session(&mut tx, s).await?;
            sqlx::query("update payment_orders set status='cancelled',cancelled_at=clock_timestamp(),cancellation_requested_at=null where id=$1 and user_id=$2 and status='pending'").bind(id).bind(user).execute(&mut *tx).await.map_err(db_error)?;
            let v = order(&mut tx, user, id).await?;
            tx.commit().await.map_err(db_error)?;
            return Ok(v);
        }
        _ => return Err(IdentityError::Invalid),
    }
    let key = parse_id(&input, "idempotencyKey")?;
    let existing=sqlx::query("select id,amount_cny::text,plan_snapshot,settings_revision,checkout,provider_config,credentials,(extract(epoch from (expires_at-clock_timestamp()))/60)::bigint remaining,status from payment_orders where user_id=$1 and idempotency_key=$2 for update").bind(user).bind(key).fetch_optional(&mut *tx).await.map_err(db_error)?;
    let (id, config, secrets, total, timeout) = if let Some(row) = existing {
        let id: Uuid = row.get("id");
        let snapshot: Option<Value> = row.get("plan_snapshot");
        let same_product = match snapshot {
            Some(plan) => {
                is_plan
                    && plan["id"] == input["planId"]
                    && plan["revision"] == input["revision"]
                    && input["settingsRevision"].as_i64() == Some(row.get("settings_revision"))
            }
            None => {
                !is_plan
                    && minor(&row.get::<String, _>("amount_cny"), 2)? == recharge_amount(&input)?
            }
        };
        if !same_product
            || row.get::<Value, _>("provider_config")["method"]
                .as_str()
                .unwrap_or("alipay")
                != method
        {
            return Err(IdentityError::Conflict);
        }
        if row.get::<Option<Value>, _>("checkout").is_some()
            || row.get::<String, _>("status") != "pending"
            || row.get::<i64, _>("remaining") <= 0
        {
            let v = order(&mut tx, user, id).await?;
            tx.commit().await.map_err(db_error)?;
            return Ok(v);
        }
        let config: Value = row.get("provider_config");
        let secrets = store.open("payment", Some(row.get("credentials")))?;
        let total: i64 = sqlx::query_scalar(
            "select round((amount_cny+fee_cny)*100)::bigint from payment_orders where id=$1",
        )
        .bind(id)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_error)?;
        (
            id,
            config,
            secrets,
            total,
            row.get::<i64, _>("remaining").max(1),
        )
    } else {
        if is_plan && input["settingsRevision"].as_u64() != Some(doc.revision) {
            return Err(IdentityError::Conflict);
        }
        if !enabled || !methods.contains(&method) {
            return Err(IdentityError::Unavailable);
        }
        let (quote, snapshot) = quote_product(&mut tx, &settings, user, &input, is_plan).await?;
        let amount = minor(
            quote["amountCny"].as_str().ok_or(IdentityError::Invalid)?,
            2,
        )?;
        let count:i64=sqlx::query_scalar("select count(*) from payment_orders where user_id=$1 and status='pending' and expires_at>clock_timestamp()").bind(user).fetch_one(&mut *tx).await.map_err(db_error)?;
        if count >= minor(&settings.max_pending, 0)? {
            return Err(IdentityError::Conflict);
        }
        if !is_plan {
            let used:i64=sqlx::query_scalar("select coalesce(round(sum(amount_cny)*100),0)::bigint from payment_orders where user_id=$1 and plan_snapshot is null and created_at>=date_trunc('day',clock_timestamp() at time zone 'Asia/Shanghai') at time zone 'Asia/Shanghai' and (status='paid' or(status='pending' and expires_at>clock_timestamp()))").bind(user).fetch_one(&mut *tx).await.map_err(db_error)?;
            let daily = minor(&settings.daily_limit, 2)?;
            if daily > 0 && used.checked_add(amount).is_none_or(|n| n > daily) {
                return Err(IdentityError::RateLimited);
            }
        }
        let id = Uuid::now_v7();
        let timeout = minor(&settings.order_timeout, 0)?;
        let mut config = doc.values;
        config["method"] = json!(method);
        config["subscription"] = json!(is_plan);
        config["mobile"] = json!(input["mobile"] == true);
        if method == "wechat" && settings.wechat_h5 && input["mobile"] == true {
            payer_ip.ok_or(IdentityError::Unavailable)?;
            config["h5Checkout"] = json!(true);
        }
        let (app_id, merchant_id, names) = if method == "wechat" {
            (
                &settings.wechat_app_id,
                &settings.wechat_mch_id,
                wechat::SECRET_NAMES,
            )
        } else {
            (
                &settings.alipay_app_id,
                &settings.alipay_seller_id,
                &["privateKey", "publicKey"][..],
            )
        };
        let mut secrets = json!({});
        for name in names {
            secrets[*name] = doc.secrets[*name].clone();
        }
        sqlx::query("insert into payment_orders(id,tenant_id,user_id,idempotency_key,amount_cny,fee_cny,credit_usd,app_id,seller_id,settings_revision,provider_config,credentials,expires_at,plan_snapshot) values($1,$2,$3,$4,$5::text::numeric,$6::text::numeric,$7::text::numeric,$8,$9,$10,$11,$12,clock_timestamp()+make_interval(mins=>$13),$14)")
        .bind(id).bind(tenant).bind(user).bind(key).bind(money(amount)).bind(quote["feeCny"].as_str()).bind(if is_plan { "0" } else { quote["creditUsd"].as_str().ok_or(IdentityError::Invalid)? }).bind(app_id).bind(merchant_id).bind(doc.revision as i64).bind(&config).bind(store.seal("payment",&secrets)?).bind(timeout as i32).bind(snapshot).execute(&mut *tx).await.map_err(db_error)?;
        (
            id,
            config,
            secrets,
            minor(quote["totalCny"].as_str().ok_or(IdentityError::Invalid)?, 2)?,
            timeout,
        )
    };
    let expires: i64 = sqlx::query_scalar(
        "select extract(epoch from expires_at)::bigint from payment_orders where id=$1",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await
    .map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    let checkout = if method == "wechat" {
        wechat::checkout(&config, &secrets, id, total, origin, expires, payer_ip).await
    } else {
        alipay::checkout(
            &config,
            &secrets,
            id,
            total,
            origin,
            timeout,
            config["mobile"] == true,
        )
        .await
    }
    .map_err(|_| IdentityError::Unavailable)?;
    let mut tx = store.pool.begin().await.map_err(db_error)?;
    access::lock_session(&mut tx, s).await?;
    sqlx::query("update payment_orders set checkout=coalesce(checkout,$2) where id=$1 and user_id=$3 and status='pending' and expires_at>clock_timestamp()").bind(id).bind(checkout).bind(user).execute(&mut *tx).await.map_err(db_error)?;
    let v = order(&mut tx, user, id).await?;
    tx.commit().await.map_err(db_error)?;
    Ok(v)
}
fn recharge_amount(input: &Value) -> IdentityResult<i64> {
    minor(input["amount"].as_str().ok_or(IdentityError::Invalid)?, 2)
}

async fn quote_product(
    tx: &mut Transaction<'_, Postgres>,
    settings: &PaymentSettings,
    user: Uuid,
    input: &Value,
    is_plan: bool,
) -> IdentityResult<(Value, Option<Value>)> {
    if !is_plan {
        return Ok((settings.quote(recharge_amount(input)?, user)?, None));
    }
    let plan = commerce::plan(tx, parse_id(input, "planId")?).await?;
    if plan["revision"] != input["revision"] || !sale_open(&plan, chrono::Utc::now()) {
        return Err(IdentityError::Conflict);
    }
    let price = plan["priceCents"].as_i64().ok_or(IdentityError::Invalid)?;
    Ok((settings.subscription_quote(price)?, Some(plan)))
}

fn sale_open(plan: &Value, now: chrono::DateTime<chrono::Utc>) -> bool {
    match plan.get("saleEndsAt") {
        None | Some(Value::Null) => true,
        Some(value) => value
            .as_str()
            .and_then(|end| chrono::DateTime::parse_from_rfc3339(end).ok())
            .is_some_and(|end| end > now),
    }
}

fn parse_id(v: &Value, k: &str) -> IdentityResult<Uuid> {
    v[k].as_str()
        .ok_or(IdentityError::Invalid)?
        .parse()
        .map_err(|_| IdentityError::Invalid)
}
async fn clear_cancellation(store: &PgApplicationSettings, id: Uuid) -> IdentityResult<()> {
    sqlx::query(
        "update payment_orders set cancellation_requested_at=null where id=$1 and status='pending'",
    )
    .bind(id)
    .execute(&store.pool)
    .await
    .map_err(db_error)?;
    Ok(())
}
pub(super) async fn notify(
    store: &PgApplicationSettings,
    input: Vec<(String, String)>,
) -> IdentityResult<()> {
    let mut fields = BTreeMap::new();
    for (k, v) in input {
        if fields.insert(k, v).is_some() {
            return Err(IdentityError::Invalid);
        }
    }
    if fields.get("sign_type").map(String::as_str) != Some("RSA2") {
        return Err(IdentityError::Invalid);
    }
    let id = fields
        .get("out_trade_no")
        .ok_or(IdentityError::Invalid)?
        .parse::<Uuid>()
        .map_err(|_| IdentityError::Invalid)?;
    let secrets: Value = sqlx::query_scalar("select credentials from payment_orders where id=$1 and coalesce(provider_config->>'method','alipay')='alipay'")
        .bind(id)
        .fetch_optional(&store.pool)
        .await
        .map_err(db_error)?
        .ok_or(IdentityError::NotFound)?;
    let secrets = store.open("payment", Some(secrets))?;
    alipay::verify(
        secrets["publicKey"]
            .as_str()
            .ok_or(IdentityError::Unavailable)?,
        alipay::canonical(&fields, true).as_bytes(),
        fields.get("sign").ok_or(IdentityError::Invalid)?,
    )?;
    let value = serde_json::to_value(fields).map_err(|_| IdentityError::Invalid)?;
    settle(store, id, &value, true).await
}
pub(super) async fn wechat_notify(
    store: &PgApplicationSettings,
    id: Uuid,
    message: ovload_admin::model::application_settings::WechatMessage,
) -> IdentityResult<()> {
    let row=sqlx::query("select provider_config,credentials from payment_orders where id=$1 and provider_config->>'method'='wechat'").bind(id).fetch_optional(&store.pool).await.map_err(db_error)?.ok_or(IdentityError::NotFound)?;
    let config: Value = row.get("provider_config");
    let secrets = store.open("payment", Some(row.get("credentials")))?;
    let fields = wechat::notification(&config, &secrets, id, &message)?;
    settle(store, id, &fields, true).await
}
async fn settle(
    store: &PgApplicationSettings,
    id: Uuid,
    fields: &Value,
    notification: bool,
) -> IdentityResult<()> {
    let mut tx = store.pool.begin().await.map_err(db_error)?;
    let (tenant, recharge): (Uuid, bool) =
        sqlx::query_as("select tenant_id, plan_snapshot is null from payment_orders where id=$1")
            .bind(id)
            .fetch_one(&mut *tx)
            .await
            .map_err(db_error)?;
    sqlx::query("select id from identity_tenants where id=$1 for update")
        .bind(tenant)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    if recharge {
        sqlx::query("select tenant_id from identity_tenant_wallets where tenant_id=$1 for update")
            .bind(tenant)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
    }
    let row=sqlx::query("select user_id,plan_snapshot,app_id,seller_id,status,trade_no,round((amount_cny+fee_cny)*100)::bigint total from payment_orders where id=$1 for update").bind(id).fetch_one(&mut *tx).await.map_err(db_error)?;
    if notification
        && (fields["app_id"] != row.get::<String, _>("app_id")
            || fields["seller_id"] != row.get::<String, _>("seller_id"))
    {
        return Err(IdentityError::Forbidden);
    }
    if minor(
        fields["total_amount"]
            .as_str()
            .ok_or(IdentityError::Invalid)?,
        2,
    )? != row.get::<i64, _>("total")
    {
        return Err(IdentityError::Forbidden);
    }
    let status = fields["trade_status"]
        .as_str()
        .ok_or(IdentityError::Invalid)?;
    if !matches!(status, "TRADE_SUCCESS" | "TRADE_FINISHED") {
        tx.commit().await.map_err(db_error)?;
        return Ok(());
    }
    let trade = fields["trade_no"]
        .as_str()
        .filter(|v| !v.is_empty() && v.len() <= 128 && v.bytes().all(|c| c.is_ascii_alphanumeric()))
        .ok_or(IdentityError::Invalid)?;
    if row.get::<String, _>("status") == "paid" {
        if row.get::<Option<String>, _>("trade_no").as_deref() != Some(trade) {
            return Err(IdentityError::Conflict);
        }
        tx.commit().await.map_err(db_error)?;
        return Ok(());
    }
    let subscription = if let Some(plan) = row.get::<Option<Value>, _>("plan_snapshot") {
        let plan_id = parse_id(&plan, "id")?;
        Some(commerce::assign(&mut tx, tenant, row.get("user_id"), plan_id, plan, "").await?)
    } else {
        None
    };
    sqlx::query("update payment_orders set status='paid',trade_no=$2,subscription_id=$3,paid_at=clock_timestamp(),notified_at=clock_timestamp() where id=$1")
        .bind(id).bind(trade).bind(subscription).execute(&mut *tx).await.map_err(db_error)?;
    if subscription.is_some() {
        tx.commit().await.map_err(db_error)?;
        return Ok(());
    }
    sqlx::query("insert into wallet_ledger_entries(id,tenant_id,direction,entry_kind,amount_usd,source_id,idempotency_key) select $2,tenant_id,'credit','payment_credit',credit_usd,id,'payment:'||id::text from payment_orders where id=$1").bind(id).bind(Uuid::now_v7()).execute(&mut *tx).await.map_err(db_error)?;
    sqlx::query("insert into confirmed_recharges(id,tenant_id,amount_usd,paid_cny) select id,tenant_id,credit_usd,amount_cny from payment_orders where id=$1").bind(id).execute(&mut *tx).await.map_err(db_error)?;
    sqlx::query("insert into integration_mail_outbox(id,email,purpose,variables) select $1,u.email,'rechargeSuccess',jsonb_build_object('recharge_amount',o.amount_cny::text,'order_id',o.id::text,'current_balance',trim_scale(trunc(w.balance_usd-w.held_usd,2))::text,'recipient_name',u.display_name) from payment_orders o join identity_users u on u.id=o.user_id join identity_tenant_wallets w on w.tenant_id=o.tenant_id where o.id=$1 and u.email is not null on conflict(id) do nothing").bind(id).execute(&mut *tx).await.map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    Ok(())
}

#[cfg(test)]
mod plan_sale_tests {
    use super::*;

    #[test]
    fn sale_deadline_excludes_the_boundary_and_preserves_undated_plans() {
        let now = chrono::DateTime::parse_from_rfc3339("2026-12-01T00:00:00Z")
            .expect("valid fixture")
            .to_utc();
        assert!(sale_open(&json!({}), now));
        assert!(sale_open(
            &json!({"saleEndsAt":"2026-12-01T08:01:00+08:00"}),
            now
        ));
        assert!(!sale_open(
            &json!({"saleEndsAt":"2026-12-01T08:00:00+08:00"}),
            now
        ));
        assert!(!sale_open(
            &json!({"saleEndsAt":"2026-11-30T23:00:00Z"}),
            now
        ));
    }
}
