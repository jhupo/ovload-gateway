// Modified for Ovload on 2026-10-27: workspace integration.

//! API 层测试入口，以及静态页面资源解析与服务测试

#[path = "../../../../tests/support/execution_prices.rs"]
mod execution_prices;

mod admin;
mod architecture;
mod auth;
mod claude;
mod health;
#[path = "../../../../tests/support/identity_stores.rs"]
mod identity_stores;
mod middleware;
#[path = "../../../../tests/support/model_key_store.rs"]
mod model_key_store;
#[path = "../../../../tests/support/model_keys.rs"]
mod model_keys;
mod openai;
mod provider;
mod support;

#[tokio::test]
async fn api_should_serve_resolved_assets_with_relative_environment_override() {
    use axum::{body::Body, http::Request};
    use std::{fs, process::Command};
    use tower::ServiceExt as _;

    const CHILD_ENV: &str = "CPR_TEST_ASSET_DIRECTORY";
    let Ok(directory) = std::env::var(CHILD_ENV) else {
        let directory = std::env::temp_dir().join(format!("cpr-assets-{}", uuid::Uuid::now_v7()));
        fs::create_dir_all(directory.join("deploy")).expect("config directory");
        fs::create_dir_all(directory.join("web/dist")).expect("asset directory");
        fs::write(directory.join("web/dist/index.html"), "resolved-web-assets").expect("index");
        fs::write(directory.join("web/dist/favicon.svg"), "<svg/>").expect("favicon");
        let output = Command::new(std::env::current_exe().expect("test executable"))
            .args([
                "--exact",
                "api_should_serve_resolved_assets_with_relative_environment_override",
            ])
            .current_dir(&directory)
            .env(CHILD_ENV, &directory)
            .env("CPR_WEB_DIST_DIR", "../web/dist")
            .output()
            .expect("isolated asset directory test");
        fs::remove_dir_all(directory).expect("remove fixture");
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    };
    let mut config = ovload_api::ApiConfig {
        identity_public_origin: "https://gateway.example.test".to_owned(),
        asset_directory: "unused".into(),
        cors_allowed_origins: Vec::new(),
        request_timeout_seconds: None,
        request_id_header: "x-request-id".to_owned(),
    };
    config
        .resolve_and_validate(&std::path::Path::new(&directory).join("deploy"))
        .expect("resolved API config");
    let asset_dir = std::path::Path::new(&directory).join("web/dist/assets");
    std::fs::create_dir_all(&asset_dir).expect("create assets dir");
    std::fs::write(asset_dir.join("app-abc123.js"), "console.log(1)").expect("write asset");
    let admin = admin::AdminTestFixture::new().await;
    let router = openai::api_router_with_config(admin.services, config);
    let response = router
        .clone()
        .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
        .await
        .expect("static response");
    assert_eq!(response.status(), axum::http::StatusCode::OK);
    assert_eq!(
        response.headers()["cache-control"],
        "no-cache, no-store, must-revalidate"
    );
    assert_eq!(response.headers()["cdn-cache-control"], "no-store");
    assert_eq!(
        response.headers()["cloudflare-cdn-cache-control"],
        "no-store"
    );
    let body = axum::body::to_bytes(response.into_body(), 1024)
        .await
        .unwrap();
    assert_eq!(body.as_ref(), b"resolved-web-assets");
    for (uri, expected_body) in [
        ("/favicon.svg", "<svg/>"),
        ("/plugins/one/main", "resolved-web-assets"),
    ] {
        let response = router
            .clone()
            .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), axum::http::StatusCode::OK, "{uri}");
        assert_eq!(
            response.headers()["cache-control"],
            "no-cache, no-store, must-revalidate",
            "{uri}"
        );
        assert_eq!(response.headers()["cdn-cache-control"], "no-store", "{uri}");
        let body = axum::body::to_bytes(response.into_body(), 1024)
            .await
            .unwrap();
        assert_eq!(body.as_ref(), expected_body.as_bytes(), "{uri}");
    }
    let asset = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/assets/app-abc123.js")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(asset.status(), axum::http::StatusCode::OK);
    assert_eq!(
        asset.headers()["cache-control"],
        "public, max-age=31536000, immutable"
    );
    let missing = router
        .oneshot(
            Request::builder()
                .uri("/assets/missing.js")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(missing.status(), axum::http::StatusCode::NOT_FOUND);
    assert_eq!(missing.headers()["cache-control"], "no-store");
}
