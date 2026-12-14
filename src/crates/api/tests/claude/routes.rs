//! 验证 `/v1/messages` 与 `/v1/messages/count_tokens` 的路由、x-api-key 鉴权与请求校验

use std::sync::{Arc, Mutex};

use axum::http::{Method, StatusCode};
use futures::future::BoxFuture;
use ovload_core::{
    engine::{
        authentication::ClientAuthenticationRequest,
        execution::{
            AuthenticatedClient, ClientAuthenticationError, ExecutionService, StartExecution,
            StartProviderExecution, StartedExecution,
        },
    },
    error::{GatewayError, GatewayErrorKind},
    operation::Operation,
    routing::{PublicModelId, PublicModelProtocol},
};
use serde_json::json;
use tower::ServiceExt as _;

use crate::support::{RAW_KEY, json_request, response_json};

#[derive(Default)]
struct BetaCapture(Mutex<Vec<String>>);

impl ExecutionService for BetaCapture {
    fn authenticate_request(
        &self,
        request: ClientAuthenticationRequest,
    ) -> BoxFuture<'_, Result<AuthenticatedClient, ClientAuthenticationError>> {
        Box::pin(async move {
            if request.authorization() == format!("Bearer {RAW_KEY}") {
                Ok(crate::openai::authenticated_client_for_provider(
                    RAW_KEY, "claude",
                ))
            } else {
                Err(ClientAuthenticationError::InvalidKey)
            }
        })
    }

    fn public_models(&self, _: &AuthenticatedClient, _: PublicModelProtocol) -> Vec<PublicModelId> {
        Vec::new()
    }

    fn contains_public_model(&self, _: &AuthenticatedClient, _: &PublicModelId) -> bool {
        true
    }

    fn start(
        &self,
        request: StartExecution,
    ) -> BoxFuture<'_, Result<StartedExecution, GatewayError>> {
        let context = match &request.operation {
            Operation::Generate(generate) => generate.protocol_payload().context(),
            Operation::CountTokens(count) => count.payload().context(),
            operation => panic!("unexpected operation {:?}", operation.kind()),
        };
        self.0.lock().unwrap().push(
            context
                .get("anthropic-beta")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_owned(),
        );
        Box::pin(async {
            Err(GatewayError::new(
                GatewayErrorKind::Internal,
                "beta captured",
            ))
        })
    }

    fn start_provider_endpoint(
        &self,
        _: StartProviderExecution,
    ) -> BoxFuture<'_, Result<StartedExecution, GatewayError>> {
        panic!("Claude routes should retain their normal execution path")
    }
}

#[tokio::test]
async fn claude_messages_and_count_tokens_keep_multiple_beta_headers() {
    let capture = Arc::new(BetaCapture::default());
    let app = crate::openai::api_router(capture.clone()).await;
    for path in ["/v1/messages", "/messages/count_tokens"] {
        let mut body = json!({"model":"test-claude","messages":[{"role":"user","content":"hi"}]});
        if path == "/v1/messages" {
            body["max_tokens"] = json!(16);
        }
        let mut request = json_request(Method::POST, path, body);
        request
            .headers_mut()
            .insert("x-api-key", RAW_KEY.parse().unwrap());
        request
            .headers_mut()
            .append("anthropic-beta", "first, second".parse().unwrap());
        request
            .headers_mut()
            .append("anthropic-beta", "third".parse().unwrap());
        let response = app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    }
    assert_eq!(
        capture.0.lock().unwrap().as_slice(),
        ["first, second,third", "first, second,third"]
    );
}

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
    let bad = app
        .clone()
        .oneshot(bad_req)
        .await
        .expect("bad /messages response");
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
