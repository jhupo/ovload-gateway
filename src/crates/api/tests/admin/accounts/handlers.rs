// Modified for Ovload on 2026-10-27: workspace integration.

//! 验证账号管理接口的身份要求、查询校验与服务调用边界

use crate::admin::TestBrowserRouter as _;

use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
};
use ovload_api::admin;
use tower::ServiceExt as _;

use super::super::{AdminTestFixture, AdminTestState};

#[tokio::test]
async fn quality_probe_accepts_optional_overrides_and_filters_the_saved_state() {
    use ovload_core::account::{AccountStatusFacts, CredentialState, QuotaState};
    let fixture = AdminTestFixture::new().await;
    fixture.insert_management_session();
    *fixture.account.lock().unwrap() = Some(account_page_item(AccountStatusFacts {
        enabled: true,
        credential_state: CredentialState::Ready,
        access_token_expires_at: None,
        quota: QuotaState::unknown(),
        cooldown: None,
        last_error_reason: None,
        last_error_message: None,
    }, chrono::Utc::now(), "oauth"));
    let router = admin::router::<AdminTestState>().with_state(fixture.state()).with_browser_policy();
    let path = "/api/admin/accounts/acct_cooldown/quality-probe";
    let request = || Request::builder()
        .header("x-request-id", "req_quality")
        .header(header::COOKIE, crate::admin::MANAGEMENT_COOKIE)
        .header("origin", crate::admin::MANAGEMENT_ORIGIN)
        .header("x-csrf-token", crate::admin::management_csrf());
    let missing_csrf = Request::post(path)
        .header("x-request-id", "req_quality_missing_csrf")
        .header("origin", crate::admin::MANAGEMENT_ORIGIN)
        .body(Body::empty())
        .unwrap();
    let response = router.clone().oneshot(missing_csrf).await.unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);

    let missing_session = Request::get("/api/admin/accounts?qualityStates=degraded")
        .header("x-request-id", "req_quality_unauthenticated")
        .body(Body::empty())
        .unwrap();
    let response = router.clone().oneshot(missing_session).await.unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let probe = |body: Option<&'static str>, content_type: Option<&'static str>| {
        let mut builder = request().method("POST").uri(path);
        if let Some(content_type) = content_type {
            builder = builder.header(header::CONTENT_TYPE, content_type);
        }
        builder.body(body.map_or_else(Body::empty, Body::from)).unwrap()
    };
    let json = Some("application/json");
    for (body, content_type, model) in [
        (None, json, "gpt-6"),
        (None, None, "gpt-6"),
        (Some(" \t\r\n"), json, "gpt-6"),
        (Some(r#"{"model":"basic","reasoningEffort":"high"}"#), json, "basic"),
    ] {
        let response = router.clone().oneshot(probe(body, content_type)).await.unwrap();
        assert_eq!(response.status(), StatusCode::ACCEPTED);
        let body = to_bytes(response.into_body(), 8192).await.unwrap();
        let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let started = &value["data"];
        assert_eq!(started["accountId"], "acct_cooldown");
        assert_eq!(started["model"], model);
        assert_eq!(started["probing"], true);
        let mut status = serde_json::Value::Null;
        for _ in 0..50 {
            let list = router
                .clone()
                .oneshot(request().uri("/api/admin/accounts").body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(list.status(), StatusCode::OK);
            let list_body = to_bytes(list.into_body(), 32768).await.unwrap();
            let list_json: serde_json::Value = serde_json::from_slice(&list_body).unwrap();
            let item = &list_json["data"]["items"][0];
            if item["qualityProbing"] == false && item["qualityStatus"]["model"] == model {
                status = item["qualityStatus"].clone();
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert_eq!(status["model"], model);
        assert_eq!(status["state"], "degraded");
        assert_eq!(status["total"], 2);
        assert_eq!(status["reasoningTokens"], 34);
    }
    for (body, content_type, expected) in [
        ("{", json, StatusCode::BAD_REQUEST),
        ("{}", None, StatusCode::UNSUPPORTED_MEDIA_TYPE),
        (r#"{"unexpected":1}"#, json, StatusCode::UNPROCESSABLE_ENTITY),
        (r#"{"model":"o3"}"#, json, StatusCode::BAD_REQUEST),
        (r#"{"reasoningEffort":"invalid"}"#, json, StatusCode::BAD_REQUEST),
    ] {
        let response = router.clone().oneshot(probe(Some(body), content_type)).await.unwrap();
        assert_eq!(response.status(), expected);
    }
    for (states, expected) in [("normal,degraded", Some(1)), ("unknown,suspected", Some(0)),
        ("normal,invalid", None), ("normal,", None)] {
        let response = router.clone().oneshot(request()
            .uri(format!("/api/admin/accounts?qualityStates={states}"))
            .body(Body::empty()).unwrap()).await.unwrap();
        if let Some(count) = expected {
            assert_eq!(response.status(), StatusCode::OK);
            let body = to_bytes(response.into_body(), 32768).await.unwrap();
            let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(value["data"]["items"].as_array().unwrap().len(), count);
        } else {
            assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        }
    }
}

#[tokio::test]
async fn account_proxy_binding_is_distinct_from_the_redacted_endpoint() {
    use chrono::Utc;
    use ovload_core::account::{AccountStatusFacts, CredentialState, OutboundProxy, QuotaState};

    let fixture = AdminTestFixture::new().await;
    fixture.insert_management_session();
    for (proxy_id, proxy_url, enabled) in [
        (
            Some("proxy-a"),
            Some("socks5h://alice:secret@127.0.0.1:50101"),
            true,
        ),
        (
            Some("proxy-b"),
            Some("socks5h://bob:secret@127.0.0.1:50101"),
            false,
        ),
        (None, Some("socks5h://alice:secret@127.0.0.1:50101"), true),
        (None, None, true),
    ] {
        let now = Utc::now();
        let facts = AccountStatusFacts {
            enabled: true,
            credential_state: CredentialState::Ready,
            access_token_expires_at: None,
            quota: QuotaState::unknown(),
            cooldown: None,
            last_error_reason: None,
            last_error_message: None,
        };
        let mut item = account_page_item(facts, now, "oauth");
        item.account.outbound_proxy_id = proxy_id.map(str::to_owned);
        item.account.outbound_proxy = proxy_url.map(|url| OutboundProxy::parse(url).unwrap());
        item.account.outbound_proxy_enabled = enabled;
        *fixture.account.lock().unwrap() = Some(item);
        let response = admin::accounts::router::<AdminTestState>()
            .with_state(fixture.state())
            .with_browser_policy()
            .oneshot(
                Request::builder()
                    .uri("/api/admin/accounts")
                    .header("x-request-id", "req_proxy_binding")
                    .header(header::COOKIE, crate::admin::MANAGEMENT_COOKIE)
                    .header("origin", crate::admin::MANAGEMENT_ORIGIN)
                    .header("x-csrf-token", crate::admin::management_csrf())
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), 32768).await.unwrap();
        let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let account = &value["data"]["items"][0];
        assert_eq!(account["outboundProxyId"], serde_json::json!(proxy_id));
        assert_eq!(
            account["outboundProxyEndpoint"],
            serde_json::json!(proxy_url.map(|_| "socks5h://127.0.0.1:50101"))
        );
        assert!(!String::from_utf8(body.to_vec()).unwrap().contains("secret"));
    }
}

#[tokio::test]
async fn account_cooldown_returns_an_instant_and_server_formatted_recovery() {
    use chrono::{DateTime, Duration, Utc};
    use ovload_core::account::{
        AccountCooldown, AccountCooldownKind, AccountStatusFacts, CredentialState, QuotaState,
    };

    for zone in ["Asia/Shanghai", "UTC", "Asia/Kathmandu", "America/New_York"] {
        let zone = zone
            .parse::<ovload_core::time::DeploymentTimeZone>()
            .unwrap();
        let fixture = AdminTestFixture::with_timezone(zone).await;
        fixture.insert_management_session();
        for (seconds, kind, expected) in [
            (
                Some(1200),
                AccountCooldownKind::RateLimit,
                Some("剩余 20 分钟"),
            ),
            (
                Some(7200),
                AccountCooldownKind::CapacityFreeze,
                Some("剩余 2 小时"),
            ),
            (
                Some(7500),
                AccountCooldownKind::CapacityFreezeProbe,
                Some("剩余 2 小时 5 分"),
            ),
            (
                Some(-60),
                AccountCooldownKind::CapacityFreezeProbe,
                Some("等待探测成功"),
            ),
            (Some(20), AccountCooldownKind::RateLimit, None),
            (None, AccountCooldownKind::RateLimit, None),
        ] {
            let now = Utc::now();
            let until = seconds.map(|seconds| now + Duration::seconds(seconds));
            let facts = AccountStatusFacts {
                enabled: true,
                credential_state: CredentialState::Ready,
                access_token_expires_at: None,
                quota: QuotaState::unknown(),
                cooldown: until.map(|until| AccountCooldown {
                    until: until.into(),
                    kind,
                }),
                last_error_reason: None,
                last_error_message: None,
            };
            *fixture.account.lock().unwrap() = Some(account_page_item(facts, now, "oauth"));
            let response = admin::accounts::router::<AdminTestState>()
                .with_state(fixture.state())
                .with_browser_policy()
                .oneshot(
                    Request::builder()
                        .uri("/api/admin/accounts")
                        .header("x-request-id", "req_cooldown_timezone")
                        .header(header::COOKIE, crate::admin::MANAGEMENT_COOKIE)
                        .header("origin", crate::admin::MANAGEMENT_ORIGIN)
                        .header("x-csrf-token", crate::admin::management_csrf())
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let body = to_bytes(response.into_body(), 32768).await.unwrap();
            let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
            let quota = &value["data"]["items"][0]["quota"];
            match until {
                Some(until) => {
                    assert_eq!(
                        DateTime::parse_from_rfc3339(quota["rateLimitedUntil"].as_str().unwrap())
                            .unwrap()
                            .to_utc(),
                        until
                    );
                    let expected = expected.map(str::to_owned).unwrap_or_else(|| {
                        zone.local(until).format("%Y-%m-%d %H:%M:%S").to_string()
                    });
                    assert_eq!(quota["rateLimitRecoveryDisplay"], expected);
                }
                None => {
                    assert!(quota["rateLimitedUntil"].is_null());
                    assert!(quota["rateLimitRecoveryDisplay"].is_null());
                }
            }
        }
    }
}

#[tokio::test]
async fn account_quota_refresh_time_uses_server_clock_and_deployment_timezone() {
    use chrono::{DateTime, Duration, Utc};
    use ovload_admin::model::provider_credentials::ProviderQuota;
    use ovload_core::account::{AccountStatusFacts, CredentialState, QuotaState};
    use serde_json::json;

    for zone in ["UTC", "Asia/Shanghai", "Asia/Kathmandu", "America/New_York"] {
        let zone = zone
            .parse::<ovload_core::time::DeploymentTimeZone>()
            .unwrap();
        let fixture = AdminTestFixture::with_timezone(zone).await;
        fixture.insert_management_session();
        let now = Utc::now();
        *fixture.account.lock().unwrap() = Some(account_page_item(
            AccountStatusFacts {
                enabled: true,
                credential_state: CredentialState::Ready,
                access_token_expires_at: None,
                quota: QuotaState::unknown(),
                cooldown: None,
                last_error_reason: None,
                last_error_message: None,
            },
            now,
            "oauth",
        ));
        let future = now + Duration::days(1);
        let future_display = zone.local(future).format("%Y-%m-%d %H:%M:%S").to_string();
        for (observed_at, expected) in [
            (None, json!(null)),
            (Some(now), json!({ "kind": "just_now" })),
            (
                Some(now - Duration::seconds(90)),
                json!({ "kind": "elapsed", "value": 1, "unit": "minute" }),
            ),
            (
                Some(now - Duration::hours(25)),
                json!({ "kind": "elapsed", "value": 1, "unit": "day" }),
            ),
            (
                Some(future),
                json!({ "kind": "absolute", "value": future_display }),
            ),
        ] {
            *fixture.provider_quota.lock().unwrap() = Some(ProviderQuota {
                plan_type: None,
                observed_at,
                refresh_token_expires_at: None,
                windows: Vec::new(),
                credits: None,
                limit_reached: false,
                provider_data: None,
            });
            let response = admin::accounts::router::<AdminTestState>()
                .with_state(fixture.state())
                .with_browser_policy()
                .oneshot(
                    Request::builder()
                        .uri("/api/admin/accounts")
                        .header("x-request-id", "req_quota_relative_time")
                        .header(header::COOKIE, crate::admin::MANAGEMENT_COOKIE)
                        .header("origin", crate::admin::MANAGEMENT_ORIGIN)
                        .header("x-csrf-token", crate::admin::management_csrf())
                        .header(header::ACCEPT_LANGUAGE, "en")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let body = to_bytes(response.into_body(), 32768).await.unwrap();
            let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
            let quota = &value["data"]["items"][0]["quota"];
            assert_eq!(quota["refreshedAtRelative"], expected);
            assert!(quota.get("refreshedAtDisplay").is_none());
            let refreshed_at = quota["refreshedAt"]
                .as_str()
                .map(|value| DateTime::parse_from_rfc3339(value).unwrap().to_utc());
            assert_eq!(refreshed_at, observed_at);
        }
    }
}

fn account_page_item(
    facts: ovload_core::account::AccountStatusFacts,
    now: chrono::DateTime<chrono::Utc>,
    authentication_kind: &str,
) -> ovload_admin::model::accounts::AccountPageItem {
    use ovload_admin::model::{
        Revision,
        accounts::{AccountCapacity, AccountPageItem, AccountRecord},
    };
    use ovload_core::account::resolve_account_status;

    AccountPageItem {
        config_revision: Revision::new(1).unwrap(),
        account: AccountRecord {
            os_persona: Default::default(),
            quality: None,
            outbound_proxy_id: None,
            outbound_proxy_enabled: true,
            id: "acct_cooldown".to_owned(),
            provider_kind: ovload_core::routing::ProviderKind::new("openai").unwrap(),
            groups: Vec::new(),
            name: "synthetic cooldown account".to_owned(),
            notes: None,
            email: None,
            upstream_user_id: None,
            upstream_account_id: None,
            plan_type: None,
            authentication_kind: authentication_kind.to_owned(),
            credential_revision: Revision::new(1).unwrap(),
            has_refresh_token: authentication_kind == "oauth",
            access_token_expires_at: None,
            next_refresh_at: None,
            enabled: true,
            concurrency_limit: None,
            weight: Default::default(),
            model_access: Default::default(),
            outbound_proxy: None,
            credential_state: facts.credential_state,
            credential_observed_at: now,
            quota: facts.quota,
            last_error_reason: None,
            last_error_message: None,
            created_at: now,
            updated_at: now,
        },
        capacity: AccountCapacity {
            used_slots: None,
            total_slots: None,
        },
        projection: resolve_account_status(&facts, now.into()),
    }
}

#[tokio::test]
async fn account_usage_preserves_cache_read_and_write_counts_and_missing_values() {
    use chrono::Utc;
    use ovload_admin::model::accounts::AccountUsage;
    use ovload_core::account::{AccountStatusFacts, CredentialState, QuotaState};

    let fixture = AdminTestFixture::new().await;
    fixture.insert_management_session();
    let now = Utc::now();
    let facts = AccountStatusFacts {
        enabled: true,
        credential_state: CredentialState::Ready,
        access_token_expires_at: None,
        quota: QuotaState::unknown(),
        cooldown: None,
        last_error_reason: None,
        last_error_message: None,
    };
    *fixture.account.lock().unwrap() = Some(account_page_item(facts, now, "api_key"));
    for (read, write) in [(Some(13), Some(7)), (None, None)] {
        *fixture.account_usage.lock().unwrap() = vec![AccountUsage {
            retail_charge_usd: "0.0000000123".to_owned(),
            account_id: "acct_cooldown".to_owned(),
            request_count: 1,
            success_count: 1,
            input_tokens: Some(100),
            output_tokens: Some(20),
            cached_input_tokens: read,
            cache_write_input_tokens: write,
            reasoning_output_tokens: Some(3),
            image_input_tokens: None,
            image_output_tokens: None,
            image_request_count: 0,
            image_request_failed_count: 0,
            total_tokens: Some(120),
            cost_coverage: Default::default(),
            costs: Vec::new(),
            last_used_at: Some(now),
            request_buckets: Vec::new(),
            models: Vec::new(),
        }];
        let response = admin::accounts::router::<AdminTestState>()
            .with_state(fixture.state())
            .with_browser_policy()
            .oneshot(
                Request::builder()
                    .uri("/api/admin/accounts")
                    .header("x-request-id", "req_account_usage_contract")
                    .header(header::COOKIE, crate::admin::MANAGEMENT_COOKIE)
                    .header("origin", crate::admin::MANAGEMENT_ORIGIN)
                    .header("x-csrf-token", crate::admin::management_csrf())
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let body = to_bytes(response.into_body(), 32768).await.unwrap();
        let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(status, StatusCode::OK, "{value}");
        let usage = &value["data"]["items"][0]["usage"];
        assert_eq!(usage["retailChargeUsd"], "0.0000000123");
        assert_eq!(usage["cachedInputTokens"], serde_json::json!(read));
        assert_eq!(usage["cacheWriteInputTokens"], serde_json::json!(write));
        assert_eq!(
            usage["cachedInputTokensDisplay"],
            if read.is_some() { "13" } else { "—" }
        );
        assert_eq!(
            usage["cacheWriteInputTokensDisplay"],
            if write.is_some() { "7" } else { "—" }
        );
    }
}

#[tokio::test]
async fn connection_update_requires_admin_and_validates_before_calling_the_service() {
    let fixture = AdminTestFixture::new().await;
    fixture.insert_management_session();
    let input = serde_json::json!({
        "configRevision": 1,
        "accountId":"acct_api",
        "enabled":true,
        "concurrencyLimit":null,
        "weight":1,
        "groupIds":[],
        "connection":{"baseUrl":"https://api.example.invalid/v1", "transport":"http"}
    });
    for (authenticated, transport, oauth, expected) in [
        // Mutations reject missing CSRF before session authentication.
        (false, "http", false, StatusCode::FORBIDDEN),
        (true, "invalid", false, StatusCode::BAD_REQUEST),
        // 夹具没有凭据 Store，合法输入必须进入服务，不能按普通设置静默保存
        (true, "http", false, StatusCode::SERVICE_UNAVAILABLE),
        (true, "http", true, StatusCode::SERVICE_UNAVAILABLE),
    ] {
        let mut input = input.clone();
        input["connection"]["transport"] = serde_json::json!(transport);
        if oauth {
            input["connection"]
                .as_object_mut()
                .unwrap()
                .remove("baseUrl");
        }
        let mut request = Request::builder()
            .method("POST")
            .uri("/api/admin/accounts/update")
            .header(header::CONTENT_TYPE, "application/json")
            .header("x-request-id", "req_connection_update")
            .header("origin", crate::admin::MANAGEMENT_ORIGIN);
        if authenticated {
            request = request
                .header(header::COOKIE, crate::admin::MANAGEMENT_COOKIE)
                .header("x-csrf-token", crate::admin::management_csrf());
        }
        let response = admin::router::<AdminTestState>()
            .with_state(fixture.state())
            .with_browser_policy()
            .oneshot(request.body(Body::from(input.to_string())).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), expected);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    }
}

#[tokio::test]
async fn personal_info_requires_admin_and_a_valid_account_query() {
    let fixture = AdminTestFixture::new().await;
    fixture.insert_management_session();
    for (query, authenticated, expected) in [
        ("?accountId=acct_test", false, StatusCode::UNAUTHORIZED),
        ("", true, StatusCode::BAD_REQUEST),
        ("?accountId=bad", true, StatusCode::BAD_REQUEST),
        (
            "?accountId=acct_test&refresh=true",
            true,
            StatusCode::BAD_REQUEST,
        ),
        // 此夹具未提供账号 Store，合法查询应透传服务不可用，而非绕过查询
        (
            "?accountId=acct_test",
            true,
            StatusCode::SERVICE_UNAVAILABLE,
        ),
    ] {
        let mut request = Request::builder()
            .uri(format!("/api/admin/accounts/personal-info{query}"))
            .header("x-request-id", "req_personal_info");
        if authenticated {
            request = request
                .header(header::COOKIE, crate::admin::MANAGEMENT_COOKIE)
                .header("origin", crate::admin::MANAGEMENT_ORIGIN)
                .header("x-csrf-token", crate::admin::management_csrf());
        }
        let response = admin::router::<AdminTestState>()
            .with_state(fixture.state())
            .with_browser_policy()
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), expected, "{query}");
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    }
}

#[tokio::test]
async fn concurrency_details_require_admin_validate_paging_and_report_lease_time() {
    let fixture = AdminTestFixture::new().await;
    fixture.insert_management_session();
    *fixture.account.lock().unwrap() = Some(account_page_item(
        ovload_core::account::AccountStatusFacts {
            enabled: true,
            credential_state: ovload_core::account::CredentialState::Ready,
            access_token_expires_at: None,
            quota: ovload_core::account::QuotaState::unknown(),
            cooldown: None,
            last_error_reason: None,
            last_error_message: None,
        },
        chrono::Utc::now(),
        "api_key",
    ));
    let router = admin::accounts::router::<AdminTestState>()
        .with_state(fixture.state())
        .with_browser_policy();
    for (authenticated, query, expected) in [
        (false, "accountId=acct_cooldown", StatusCode::UNAUTHORIZED),
        (
            true,
            "accountId=acct_cooldown&page=0",
            StatusCode::BAD_REQUEST,
        ),
        (
            true,
            "accountId=acct_cooldown&pageSize=101",
            StatusCode::BAD_REQUEST,
        ),
        (
            true,
            "accountId=acct_cooldown&page=4294967295&pageSize=100",
            StatusCode::BAD_REQUEST,
        ),
        (true, "accountId=acct_missing", StatusCode::NOT_FOUND),
        (
            true,
            "accountId=acct_cooldown&page=2&pageSize=20",
            StatusCode::OK,
        ),
    ] {
        let mut request = Request::builder()
            .uri(format!("/api/admin/accounts/concurrency?{query}"))
            .header("x-request-id", "req_concurrency");
        if authenticated {
            request = request
                .header(header::COOKIE, crate::admin::MANAGEMENT_COOKIE)
                .header("origin", crate::admin::MANAGEMENT_ORIGIN)
                .header("x-csrf-token", crate::admin::management_csrf());
        }
        let response = router
            .clone()
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), expected, "{query}");
        if expected == StatusCode::OK {
            assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
            let body = to_bytes(response.into_body(), 8192).await.unwrap();
            let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(value["data"]["total"], 21);
            assert_eq!(value["data"]["page"], 2);
            assert_eq!(value["data"]["entries"][0]["occupiedMs"], 5000);
            assert_eq!(value["data"]["entries"][0]["clientIp"], "2001:db8::376");
            assert_eq!(
                value["data"]["entries"][0]["startedAtDisplay"],
                "2026-10-17 07:59:45"
            );
        }
    }
}
