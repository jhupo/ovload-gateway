//! WeChat Pay API v3, direct merchant Native and H5 checkout with WeChat Pay public-key verification.
use super::alipay;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use chrono::{DateTime, Utc};
use ovload_admin::model::{
    application_settings::{WechatMessage, money},
    identity_access::{IdentityError, IdentityResult},
};
use reqwest::{Method, StatusCode};
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use serde_json::{Value, json};
use uuid::Uuid;

pub(super) const SECRET_NAMES: &[&str] = &["wechatPrivateKey", "wechatPublicKey", "wechatApiV3Key"];

fn field<'a>(obj: &'a Value, key: &str) -> IdentityResult<&'a str> {
    obj[key].as_str().ok_or(IdentityError::Invalid)
}

fn verify(config: &Value, secrets: &Value, message: &WechatMessage) -> IdentityResult<()> {
    let timestamp = message
        .timestamp
        .parse::<i64>()
        .map_err(|_| IdentityError::Forbidden)?;
    if Utc::now().timestamp().abs_diff(timestamp) > 300
        || message.serial != field(config, "wechatPublicKeyId")?
        || message.nonce.is_empty()
    {
        return Err(IdentityError::Forbidden);
    }
    let mut signed = format!("{}\n{}\n", message.timestamp, message.nonce).into_bytes();
    signed.extend_from_slice(&message.body);
    signed.push(b'\n');
    alipay::verify(
        field(secrets, "wechatPublicKey")?,
        &signed,
        &message.signature,
    )
}

async fn request(
    config: &Value,
    secrets: &Value,
    method: Method,
    path: &str,
    payload: Option<Value>,
    expected: StatusCode,
) -> IdentityResult<Vec<u8>> {
    let timestamp = Utc::now().timestamp();
    let nonce = Uuid::new_v4().simple();
    let body = payload.map(|v| v.to_string()).unwrap_or_default();
    let signature = alipay::sign(
        field(secrets, "wechatPrivateKey")?,
        format!("{method}\n{path}\n{timestamp}\n{nonce}\n{body}\n").as_bytes(),
    )?;
    let merchant = field(config, "wechatMchId")?;
    let serial = field(config, "wechatMerchantSerial")?;
    let authorization = format!(
        r#"WECHATPAY2-SHA256-RSA2048 mchid="{merchant}",nonce_str="{nonce}",timestamp="{timestamp}",serial_no="{serial}",signature="{signature}""#
    );
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(8))
        .build()
        .map_err(|_| IdentityError::Unavailable)?;
    let mut req = client
        .request(method, format!("https://api.mch.weixin.qq.com{path}"))
        .header("Authorization", authorization)
        .header("Wechatpay-Serial", field(config, "wechatPublicKeyId")?)
        .header("Accept", "application/json")
        .header("User-Agent", "Ovload-Gateway/1");
    if !body.is_empty() {
        req = req.header("Content-Type", "application/json").body(body);
    }
    let mut res = req.send().await.map_err(|_| IdentityError::Unavailable)?;
    if res.status() != expected {
        return Err(IdentityError::Unavailable);
    }
    let header = |name: &str| {
        res.headers()
            .get(name)
            .and_then(|h| h.to_str().ok())
            .map(str::to_owned)
            .ok_or(IdentityError::Unavailable)
    };
    let mut message = WechatMessage {
        serial: header("wechatpay-serial")?,
        timestamp: header("wechatpay-timestamp")?,
        nonce: header("wechatpay-nonce")?,
        signature: header("wechatpay-signature")?,
        body: Vec::new(),
    };
    while let Some(chunk) = res.chunk().await.map_err(|_| IdentityError::Unavailable)? {
        if message.body.len() + chunk.len() > 65536 {
            return Err(IdentityError::Unavailable);
        }
        message.body.extend_from_slice(&chunk);
    }
    verify(config, secrets, &message).map_err(|_| IdentityError::Unavailable)?;
    Ok(message.body)
}

pub(super) async fn checkout(
    config: &Value,
    secrets: &Value,
    id: Uuid,
    total: i64,
    origin: &str,
    expiry: i64,
    payer_ip: Option<std::net::IpAddr>,
) -> IdentityResult<Value> {
    let expire = DateTime::from_timestamp(expiry, 0).ok_or(IdentityError::Invalid)?;
    let description = if config["subscription"] == true {
        "Ovload Gateway subscription"
    } else {
        "Ovload Gateway balance recharge"
    };
    let mut payload = json!({"appid":config["wechatAppId"],"mchid":config["wechatMchId"],"description":description,"out_trade_no": id.simple().to_string(),"time_expire":expire.to_rfc3339(),"notify_url":format!("{}/api/payments/wechat/notify/{id}",origin.trim_end_matches('/')),"amount":{"total":total,"currency":"CNY"}});
    let path = if config["h5Checkout"] == true {
        let ip = payer_ip.ok_or(IdentityError::Unavailable)?;
        payload["scene_info"] = json!({"payer_client_ip":ip, "h5_info":{"type":"Wap"}});
        "/v3/pay/transactions/h5"
    } else {
        "/v3/pay/transactions/native"
    };
    let body = request(
        config,
        secrets,
        Method::POST,
        path,
        Some(payload),
        StatusCode::OK,
    )
    .await?;
    let value: Value = serde_json::from_slice(&body).map_err(|_| IdentityError::Unavailable)?;
    if config["h5Checkout"] == true {
        return h5_checkout(field(&value, "h5_url")?, origin);
    }
    let url = field(&value, "code_url")?;
    if !url.starts_with("weixin://wxpay/bizpayurl") || url.len() > 4096 {
        return Err(IdentityError::Unavailable);
    }
    Ok(json!({"mode":"qrcode","url":url}))
}

fn h5_checkout(raw: &str, origin: &str) -> IdentityResult<Value> {
    let url = url::Url::parse(raw).map_err(|_| IdentityError::Unavailable)?;
    if url.origin().ascii_serialization() != "https://wx.tenpay.com"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || url.query().is_none()
        || url.query_pairs().any(|(k, _)| k == "redirect_url")
    {
        return Err(IdentityError::Unavailable);
    }
    // Preserve the provider's signed query exactly as received.
    let callback = url::form_urlencoded::Serializer::new(String::new())
        .append_pair(
            "redirect_url",
            &format!("{}/user/recharge", origin.trim_end_matches('/')),
        )
        .finish();
    Ok(
        json!({"mode":"redirect","url":format!("{raw}&{callback}"),"validUntil":Utc::now().timestamp()+285}),
    )
}

fn trade_path(id: Uuid) -> String {
    format!("/v3/pay/transactions/out-trade-no/{}", id.simple())
}
pub(super) async fn close(config: &Value, secrets: &Value, id: Uuid) -> IdentityResult<bool> {
    request(
        config,
        secrets,
        Method::POST,
        &format!("{}/close", trade_path(id)),
        Some(json!({"mchid":config["wechatMchId"]})),
        StatusCode::NO_CONTENT,
    )
    .await?;
    Ok(true)
}
pub(super) async fn query(config: &Value, secrets: &Value, id: Uuid) -> IdentityResult<Value> {
    let path = format!("{}?mchid={}", trade_path(id), field(config, "wechatMchId")?);
    let body = request(config, secrets, Method::GET, &path, None, StatusCode::OK).await?;
    let value = serde_json::from_slice(&body).map_err(|_| IdentityError::Unavailable)?;
    transaction(config, id, &value)
}
fn transaction(config: &Value, id: Uuid, value: &Value) -> IdentityResult<Value> {
    if value["out_trade_no"] != id.simple().to_string()
        || value["mchid"] != config["wechatMchId"]
        || value["appid"] != config["wechatAppId"]
    {
        return Err(IdentityError::Forbidden);
    }
    match field(value, "trade_state")? {
        "SUCCESS" => {
            let fen = value["amount"]["total"]
                .as_i64()
                .filter(|n| *n > 0)
                .ok_or(IdentityError::Invalid)?;
            if value["amount"]["currency"] != "CNY" {
                return Err(IdentityError::Invalid);
            }
            Ok(
                json!({"trade_status":"TRADE_SUCCESS","trade_no":field(value,"transaction_id")?,"seller_id":value["mchid"],"app_id":value["appid"],"total_amount":money(fen)}),
            )
        }
        "CLOSED" => Ok(json!({"trade_status":"TRADE_CLOSED"})),
        _ => Ok(json!({"trade_status":"WAIT_BUYER_PAY"})),
    }
}
pub(super) fn notification(
    config: &Value,
    secrets: &Value,
    id: Uuid,
    message: &WechatMessage,
) -> IdentityResult<Value> {
    verify(config, secrets, message)?;
    let envelope: Value =
        serde_json::from_slice(&message.body).map_err(|_| IdentityError::Invalid)?;
    let resource = &envelope["resource"];
    if envelope["event_type"] != "TRANSACTION.SUCCESS"
        || resource["algorithm"] != "AEAD_AES_256_GCM"
        || resource["original_type"] != "transaction"
    {
        return Err(IdentityError::Invalid);
    }
    let key = UnboundKey::new(&AES_256_GCM, field(secrets, "wechatApiV3Key")?.as_bytes())
        .map_err(|_| IdentityError::Invalid)?;
    let nonce = Nonce::try_assume_unique_for_key(field(resource, "nonce")?.as_bytes())
        .map_err(|_| IdentityError::Invalid)?;
    let mut encrypted = STANDARD
        .decode(field(resource, "ciphertext")?)
        .map_err(|_| IdentityError::Invalid)?;
    let aad = resource["associated_data"].as_str().unwrap_or("");
    let bytes = LessSafeKey::new(key)
        .open_in_place(nonce, Aad::from(aad.as_bytes()), &mut encrypted)
        .map_err(|_| IdentityError::Forbidden)?;
    let data: Value = serde_json::from_slice(bytes).map_err(|_| IdentityError::Invalid)?;
    if data["trade_state"] != "SUCCESS" {
        return Err(IdentityError::Invalid);
    }
    transaction(config, id, &data)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn h5_keeps_signed_query_and_returns_to_the_merchant() {
        let raw = "https://wx.tenpay.com/cgi-bin/mmpayweb-bin/checkmweb?sign=a%2Fb%20x&ct=123";
        let origin = "https://example.invalid";
        let value = h5_checkout(raw, origin).unwrap();
        assert_eq!(value["mode"], "redirect");
        assert_eq!(
            value["url"],
            format!("{raw}&redirect_url=https%3A%2F%2Fexample.invalid%2Fuser%2Frecharge")
        );
        assert!(h5_checkout("https://wx.tenpay.com.example.invalid/?x=1", origin).is_err());
        assert!(h5_checkout(&format!("{raw}&redirect_url=x"), origin).is_err());
    }

    #[test]
    fn transaction_binds_order_merchant_currency_and_integer_fen() {
        let id = Uuid::new_v4();
        let config = json!({"wechatMchId":"1234567890","wechatAppId":"wx0123456789abcdef"});
        let trade = json!({"appid":config["wechatAppId"],"mchid":config["wechatMchId"],"out_trade_no":id.simple().to_string(),"trade_state":"SUCCESS","transaction_id":"4200123456","amount":{"currency":"CNY","total":101}});
        assert_eq!(
            transaction(&config, id, &trade).unwrap()["total_amount"],
            "1.01"
        );
        for (key, value) in [
            ("out_trade_no", json!("another")),
            ("mchid", json!("another")),
            ("appid", json!("another")),
            ("amount", json!({"currency":"USD","total":101})),
            ("amount", json!({"currency":"CNY","total":1.01})),
        ] {
            let mut invalid = trade.clone();
            invalid[key] = value;
            assert!(transaction(&config, id, &invalid).is_err());
        }
    }
}
