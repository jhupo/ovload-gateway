//! 验证 `/v1/messages` 与 `/v1/messages/count_tokens` 的路由、x-api-key 鉴权与请求校验

use axum::http::{Method, StatusCode};
use serde_json::json;
use tower::ServiceExt as _;

use crate::support::{RAW_KEY, json_request, response_json};

#[tokio::test]
async fn claude_messages_routes_accept_x_api_key_and_enforce_anthropic_validation() {
    let fixture = crate::admin::AdminTestFixture::new().await;
    let app = crate::openai::api_router_with_admin_and_client(
        fixture.services.clone(),
        RAW_KEY,
        "key_claude_test",
    );

    let unauth = app
        .clone()
        .oneshot(json_request(
            Method::POST,
            "/v1/messages",
            json!({
                "model": "claude-sonnet-4-5",
                "messages": [{ "role": "user", "content": "hi" }]
            }),
        ))
        .await
        .expect("unauth response");
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);
    let unauth_json = response_json(unauth).await;
    assert_eq!(unauth_json["type"], "error");
    assert_eq!(unauth_json["error"]["type"], "authentication_error");

    let mut bad_req = json_request(
        Method::POST,
        "/v1/messages",
        json!({
            "model": "   ",
            "messages": [{ "role": "user", "content": "hi" }]
        }),
    );
    bad_req
        .headers_mut()
        .insert("x-api-key", RAW_KEY.parse().expect("header"));
    let bad = app.clone().oneshot(bad_req).await.expect("bad response");
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
    let bad_json = response_json(bad).await;
    assert_eq!(bad_json["type"], "error");
    assert_eq!(bad_json["error"]["type"], "invalid_request_error");

    let mut bad_count = json_request(
        Method::POST,
        "/v1/messages/count_tokens",
        json!({
            "model": "",
            "messages": [{ "role": "user", "content": "count" }]
        }),
    );
    bad_count
        .headers_mut()
        .insert("x-api-key", RAW_KEY.parse().expect("header"));
    let count_resp = app
        .clone()
        .oneshot(bad_count)
        .await
        .expect("count_tokens response");
    assert_eq!(count_resp.status(), StatusCode::BAD_REQUEST);
    let count_json = response_json(count_resp).await;
    assert_eq!(count_json["error"]["type"], "invalid_request_error");
}

#[tokio::test]
async fn non_v1_claude_messages_routes_match_v1_auth_and_validation() {
    let fixture = crate::admin::AdminTestFixture::new().await;
    let app = crate::openai::api_router_with_admin_and_client(
        fixture.services.clone(),
        RAW_KEY,
        "key_claude_compat_test",
    );

    let unauth = app
        .clone()
        .oneshot(json_request(
            Method::POST,
            "/messages",
            json!({
                "model": "claude-sonnet-4-5",
                "messages": [{ "role": "user", "content": "hi" }]
            }),
        ))
        .await
        .expect("unauth /messages response");
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);
    let unauth_json = response_json(unauth).await;
    assert_eq!(unauth_json["type"], "error");
    assert_eq!(unauth_json["error"]["type"], "authentication_error");

    let mut bad_req = json_request(
        Method::POST,
        "/messages",
        json!({
            "model": "   ",
            "messages": [{ "role": "user", "content": "hi" }]
        }),
    );
    bad_req
        .headers_mut()
        .insert("x-api-key", RAW_KEY.parse().expect("header"));
    let bad = app.clone().oneshot(bad_req).await.expect("bad /messages response");
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
    let bad_json = response_json(bad).await;
    assert_eq!(bad_json["type"], "error");
    assert_eq!(bad_json["error"]["type"], "invalid_request_error");

    let mut bad_count = json_request(
        Method::POST,
        "/messages/count_tokens",
        json!({
            "model": "",
            "messages": [{ "role": "user", "content": "count" }]
        }),
    );
    bad_count
        .headers_mut()
        .insert("x-api-key", RAW_KEY.parse().expect("header"));
    let count_resp = app
        .oneshot(bad_count)
        .await
        .expect("/messages/count_tokens response");
    assert_eq!(count_resp.status(), StatusCode::BAD_REQUEST);
    let count_json = response_json(count_resp).await;
    assert_eq!(count_json["error"]["type"], "invalid_request_error");
}
