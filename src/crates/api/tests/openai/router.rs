//! 验证 OpenAI 路由暴露范围、请求体限制与跨域行为

use axum::{
    body::Body,
    http::{Method, Request, StatusCode},
};
use tower::ServiceExt;

use super::api_router_with_origins;
use super::models::ModelsExecution;

const LARGE_BODY_BYTES: usize = 17 * 1024 * 1024;

#[tokio::test]
async fn browser_identity_requires_configured_origin_and_always_uses_secure_host_cookies() {
    use axum::body::to_bytes;
    use serde_json::{Value, json};
    let app = api_router_with_origins(ModelsExecution::new(), Vec::new())
        .await
        .layer(axum::Extension(axum::extract::ConnectInfo(
            std::net::SocketAddr::from(([127, 0, 0, 1], 41000)),
        )));
    for origins in [
        vec!["https://gateway.example.test"],
        vec!["http://admin.example.test"],
        vec!["http://192.0.2.1:8080"],
        vec!["http://[::1]:8080"],
        vec!["https://admin.example.test"],
        vec![],
        vec!["null"],
        vec!["invalid-origin"],
        vec!["http://admin.example.test/path"],
        vec!["http://admin.example.test?https"],
        vec!["http://user@admin.example.test"],
        vec!["http://admin.example.test", "https://admin.example.test"],
    ] {
        let request = |path: &str| {
            let mut builder = Request::post(path)
                .header("content-type", "application/json")
                .header("x-forwarded-proto", "http")
                .header("forwarded", "proto=http");
            for origin in &origins {
                builder = builder.header("origin", *origin);
            }
            builder
        };
        let response = app
            .clone()
            .oneshot(
                request("/api/admin/v1/auth/sessions")
                    .body(Body::from(
                        json!({"username": "admin_1", "password": "strong-admin-password"})
                            .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        let expected = if origins.len() > 1 {
            StatusCode::BAD_REQUEST
        } else if origins == ["https://gateway.example.test"] {
            StatusCode::OK
        } else {
            StatusCode::FORBIDDEN
        };
        assert_eq!(response.status(), expected);
        if expected != StatusCode::OK {
            assert!(!response.headers().contains_key("set-cookie"));
            continue;
        }
        let cookie = response.headers()["set-cookie"].to_str().unwrap();
        let session = cookie.split(';').next().unwrap().to_owned();
        let attrs: Vec<_> = cookie.split(';').map(str::trim).collect();
        assert!(cookie.starts_with("__Host-ovload_management="));
        for attribute in ["Path=/", "Secure", "HttpOnly", "SameSite=Strict"] {
            assert!(attrs.contains(&attribute));
        }

        let response = app
            .clone()
            .oneshot(
                Request::get("/api/admin/v1/session")
                    .header("cookie", &session)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(body["audience"], "management");
        let csrf = body["csrf_token"].as_str().unwrap();

        let response = app
            .clone()
            .oneshot(
                Request::delete("/api/admin/v1/auth/session")
                    .header("origin", "https://gateway.example.test")
                    .header("x-csrf-token", csrf)
                    .header("cookie", &session)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        let cookies = response.headers().get_all("set-cookie");
        for name in ["__Host-ovload_management=;", "__Host-ovload_customer=;"] {
            let cookie = cookies
                .iter()
                .map(|header| header.to_str().unwrap())
                .find(|cookie| cookie.starts_with(name))
                .expect("logout clears both sessions");
            let attrs: Vec<_> = cookie.split(';').map(str::trim).collect();
            for attribute in [
                "Path=/",
                "Secure",
                "HttpOnly",
                "SameSite=Strict",
                "Max-Age=0",
            ] {
                assert!(attrs.contains(&attribute));
            }
        }

        let response = app
            .clone()
            .oneshot(
                Request::get("/api/admin/v1/session")
                    .header("cookie", &session)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(body["error"]["code"], "identity.unauthorized");
    }
}

#[tokio::test]
async fn large_responses_bodies_should_reach_authentication() {
    let router = api_router_with_origins(ModelsExecution::new(), Vec::new()).await;
    let response = router
        .oneshot(
            Request::post("/v1/responses")
                .body(Body::from(vec![b'a'; LARGE_BODY_BYTES]))
                .expect("build large request"),
        )
        .await
        .expect("route large request");

    // 请求进入处理器后应因缺少凭据而被拒绝
    // 若提前施加正文大小限制，则会在认证前返回 413
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn openai_text_routes_authenticate_before_polling_body() {
    let router = api_router_with_origins(ModelsExecution::new(), Vec::new()).await;
    for path in [
        "/v1/responses",
        "/chat/completions",
        "/backend-api/codex/responses",
    ] {
        let body = Body::from_stream(futures::stream::poll_fn(
            |_| -> std::task::Poll<Option<Result<bytes::Bytes, std::io::Error>>> {
                panic!("unauthenticated request body was polled")
            },
        ));
        let response = router
            .clone()
            .oneshot(Request::post(path).body(body).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{path}");
    }
}

#[tokio::test]
async fn authenticated_openai_text_body_over_limit_returns_json_413() {
    use axum::body::to_bytes;
    use serde_json::Value;

    let router = api_router_with_origins(ModelsExecution::new(), Vec::new()).await;
    let chunk = bytes::Bytes::from(vec![b' '; 1024 * 1024]);
    let body = Body::from_stream(futures::stream::iter(
        (0..65).map(move |_| Ok::<_, std::io::Error>(chunk.clone())),
    ));
    let response = router
        .oneshot(
            Request::post("/v1/responses")
                .header("authorization", "Bearer sk_models_test")
                .body(body)
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
    assert_eq!(body["error"]["type"], "invalid_request_error");
}

#[tokio::test]
async fn configured_cors_origin_assembles_router_and_answers_preflight() {
    let router = api_router_with_origins(
        ModelsExecution::new(),
        vec!["https://app.example.com".into()],
    )
    .await;

    let response = router
        .oneshot(
            Request::builder()
                .method(Method::OPTIONS)
                .uri("/v1/models")
                .header("origin", "https://app.example.com")
                .header("access-control-request-method", "GET")
                .header("access-control-request-headers", "authorization")
                .body(Body::empty())
                .expect("build preflight request"),
        )
        .await
        .expect("route preflight request");

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response
            .headers()
            .get("access-control-allow-origin")
            .and_then(|value| value.to_str().ok()),
        Some("https://app.example.com")
    );
    assert_eq!(
        response
            .headers()
            .get("access-control-allow-credentials")
            .and_then(|value| value.to_str().ok()),
        Some("true")
    );
    let allow_headers = response
        .headers()
        .get("access-control-allow-headers")
        .and_then(|value| value.to_str().ok())
        .expect("allow-headers present");
    assert!(allow_headers.contains("authorization"));
    assert!(allow_headers.contains("x-api-key"));
    assert!(
        allow_headers
            .split(',')
            .any(|name| name.trim() == "x-goog-api-key")
    );
    assert!(
        response.headers()["access-control-allow-methods"]
            .to_str()
            .unwrap()
            .split(',')
            .any(|method| method.trim() == "PUT")
    );
    assert!(allow_headers.contains("x-request-id"));
}

#[tokio::test]
async fn non_v1_and_codex_direct_openai_routes_reach_handlers_without_shadowing_spa_usage() {
    let router = api_router_with_origins(ModelsExecution::new(), Vec::new()).await;

    for (method, path) in [
        (Method::POST, "/responses"),
        (Method::POST, "/backend-api/codex/responses"),
        (Method::POST, "/chat/completions"),
        (Method::POST, "/v1/responses/compact"),
        (Method::POST, "/responses/compact"),
        (Method::POST, "/backend-api/codex/responses/compact"),
        (Method::POST, "/v1/responses/input_tokens"),
        (Method::POST, "/responses/input_tokens"),
        (Method::POST, "/backend-api/codex/responses/input_tokens"),
        (Method::POST, "/v1/embeddings"),
        (Method::POST, "/embeddings"),
        (Method::GET, "/models"),
        (Method::GET, "/models/gpt-5.4"),
        (Method::GET, "/backend-api/codex/models"),
        (Method::GET, "/backend-api/codex/models/gpt-5.4"),
        (Method::POST, "/alpha/search"),
        (Method::POST, "/backend-api/codex/alpha/search"),
        (Method::POST, "/images/generations"),
        (Method::POST, "/images/edits"),
        (Method::GET, "/images/jobs/job_test"),
        (Method::POST, "/live"),
        (Method::POST, "/realtime"),
        (Method::POST, "/realtime/calls"),
        (Method::POST, "/backend-api/codex/realtime/calls"),
        (Method::GET, "/v1/usage"),
    ] {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(method.clone())
                    .uri(path)
                    .body(Body::empty())
                    .expect("build compat request"),
            )
            .await
            .expect("route compat request");
        assert_eq!(
            response.status(),
            StatusCode::UNAUTHORIZED,
            "{method} {path} should reach OpenAI handler auth instead of SPA fallback"
        );
    }

    // Large payload on non-/v1 /responses must also bypass Axum's default 2 MiB body limit.
    let large_response = router
        .clone()
        .oneshot(
            Request::post("/responses")
                .body(Body::from(vec![b'a'; LARGE_BODY_BYTES]))
                .expect("build large /responses request"),
        )
        .await
        .expect("route large /responses request");
    assert_eq!(large_response.status(), StatusCode::UNAUTHORIZED);

    // WebSocket GET aliases on /responses and /backend-api/codex/responses must match /v1/responses exactly.
    let v1_ws_status = router
        .clone()
        .oneshot(
            Request::get("/v1/responses")
                .body(Body::empty())
                .expect("build /v1/responses ws request"),
        )
        .await
        .expect("route /v1/responses ws request")
        .status();
    assert_eq!(v1_ws_status, StatusCode::BAD_REQUEST);
    for ws_path in ["/responses", "/backend-api/codex/responses"] {
        let ws_response = router
            .clone()
            .oneshot(
                Request::get(ws_path)
                    .body(Body::empty())
                    .expect("build ws alias request"),
            )
            .await
            .expect("route ws alias request");
        assert_eq!(
            ws_response.status(),
            v1_ws_status,
            "GET {ws_path} should match GET /v1/responses"
        );
    }

    // Root /usage belongs to the frontend SPA and must NOT be shadowed by OpenAI /v1/usage.
    let spa_usage = router
        .oneshot(
            Request::get("/usage")
                .body(Body::empty())
                .expect("build /usage request"),
        )
        .await
        .expect("route /usage request");
    assert_ne!(
        spa_usage.status(),
        StatusCode::UNAUTHORIZED,
        "GET /usage must fall through to SPA rather than OpenAI auth"
    );
}
