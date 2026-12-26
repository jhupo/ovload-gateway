// Modified for Ovload on 2026-10-27: workspace integration.

//! 模型列表、详情与客户端原生目录接口的投影及访问校验测试

use std::sync::{Arc, Mutex};

use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode, header::AUTHORIZATION},
};
use bytes::Bytes;
use futures::future::BoxFuture;
use ovload_core::account::FastMode;
use ovload_core::engine::execution::{
    AuthenticatedClient, ClientAuthenticationError, ExecutionService, StartExecution,
    StartProviderExecution, StartedExecution,
};
use ovload_core::error::{GatewayError, GatewayErrorKind};
use ovload_core::routing::{
    ModelPresentation, ModelServiceTier, ProviderCatalogUnavailable, PublicModelDescriptor,
    PublicModelId, PublicModelProfile,
};
use tower::ServiceExt;

use super::{api_router, authenticated_client, authenticated_client_with_min_versions};

pub(super) struct ModelsExecution {
    client: AuthenticatedClient,
    presentation: Option<ModelPresentation>,
    native: Option<Result<Vec<PublicModelDescriptor>, ProviderCatalogUnavailable>>,
    requested_versions: Mutex<Vec<String>>,
    middleware: Option<Arc<crate::openai::middleware::RequestMiddleware>>,
}

impl ModelsExecution {
    pub(super) fn new() -> Arc<Self> {
        Arc::new(Self {
            client: authenticated_client("sk_models_test"),
            presentation: None,
            native: None,
            requested_versions: Mutex::default(),
            middleware: None,
        })
    }

    fn with_profiles() -> Arc<Self> {
        Self::with_presentation(
            ModelPresentation::new(
                Some("Grok 4.5".to_owned()),
                Some("xAI Grok 4.5 frontier model.".to_owned()),
            )
            .with_reasoning(
                Some("medium".to_owned()),
                ["low", "medium", "high", "xhigh", "ultra", "persistent"]
                    .map(str::to_owned)
                    .to_vec(),
            )
            .with_context_window_tokens(Some(500_000))
            .with_max_context_window_tokens(Some(900_000))
            .with_image_input(true)
            .with_agent_tools(true, true)
            .with_codex_options(Some("Catalog instructions"), true)
            .with_service_tiers(vec![
                ModelServiceTier::new(
                    "priority",
                    "Fast",
                    "Route the request through Codex fast mode.",
                )
                .with_speed_tier("fast"),
            ]),
        )
    }

    fn with_presentation(presentation: ModelPresentation) -> Arc<Self> {
        Arc::new(Self {
            client: authenticated_client("sk_models_test"),
            presentation: Some(presentation),
            native: None,
            requested_versions: Mutex::default(),
            middleware: None,
        })
    }

    fn with_cli_min() -> Arc<Self> {
        Arc::new(Self {
            client: authenticated_client_with_min_versions("sk_models_test", None, Some("0.40.0")),
            presentation: None,
            native: None,
            requested_versions: Mutex::default(),
            middleware: None,
        })
    }

    fn with_desktop_min() -> Arc<Self> {
        Arc::new(Self {
            client: authenticated_client_with_min_versions(
                "sk_models_test",
                Some("26.825.51511"),
                None,
            ),
            presentation: None,
            native: None,
            requested_versions: Mutex::default(),
            middleware: None,
        })
    }

    fn profiles(&self) -> Vec<PublicModelProfile> {
        self.presentation
            .as_ref()
            .map(|presentation| {
                PublicModelProfile::new(
                    PublicModelId::new("grok-4.5").expect("model"),
                    presentation.clone(),
                )
            })
            .into_iter()
            .collect()
    }
}

impl ExecutionService for ModelsExecution {
    fn middleware_plan(
        &self,
        _: &ovload_core::engine::execution::PreparedRootExecution,
    ) -> Option<ovload_core::engine::middleware::FrozenMiddlewarePlan> {
        self.middleware
            .as_ref()
            .map(|middleware| middleware.frozen())
    }

    fn client_model_catalog<'a>(
        &'a self,
        _client: &'a AuthenticatedClient,
        protocol: &'a str,
        version: &'a str,
    ) -> BoxFuture<'a, Result<Vec<PublicModelDescriptor>, ProviderCatalogUnavailable>> {
        Box::pin(async move {
            assert_eq!(protocol, "codex");
            self.requested_versions
                .lock()
                .expect("versions")
                .push(version.to_owned());
            self.native.clone().unwrap_or_else(|| {
                Ok(self
                    .profiles()
                    .into_iter()
                    .map(PublicModelDescriptor::Adapted)
                    .collect())
            })
        })
    }

    fn authenticate_request(
        &self,
        request: ovload_core::engine::authentication::ClientAuthenticationRequest,
    ) -> BoxFuture<'_, Result<AuthenticatedClient, ClientAuthenticationError>> {
        Box::pin(async move {
            let plaintext = request
                .authorization()
                .strip_prefix("Bearer ")
                .ok_or(ClientAuthenticationError::InvalidKey)?;

            if plaintext == "sk_models_test" {
                Ok(self.client.clone())
            } else {
                Err(ClientAuthenticationError::InvalidKey)
            }
        })
    }

    fn public_models(
        &self,
        client: &AuthenticatedClient,
        protocol: ovload_core::routing::PublicModelProtocol,
    ) -> Vec<PublicModelId> {
        let ids: &[&str] = match protocol {
            ovload_core::routing::PublicModelProtocol::OpenAi
            | ovload_core::routing::PublicModelProtocol::Claude => &["model-a", "model-b"],
            ovload_core::routing::PublicModelProtocol::Gemini => &["model-a"],
        };
        ids.iter()
            .map(|model| PublicModelId::new(client.snapshot().mapped_model(model)).expect("model"))
            .collect()
    }

    fn contains_public_model(&self, _: &AuthenticatedClient, model: &PublicModelId) -> bool {
        matches!(model.as_str(), "model-a" | "model-b")
    }

    fn start(&self, request: StartExecution) -> BoxFuture<'_, Result<StartedExecution, GatewayError>> {
        Box::pin(async move {
            if let ovload_core::operation::Operation::CountTokens(count) = request.operation {
                assert_eq!(count.payload().protocol(), "gemini");
                assert_eq!(request.public_model.as_str(), "gemini-2.5-pro");
                assert_eq!(count.payload().body().as_ref(), GEMINI_COUNT_REQUEST.as_bytes());
                assert_eq!(request.metadata.transport, ovload_core::engine::execution::ClientTransport::HttpJson);
                assert!(matches!(request.metadata.endpoint.as_str(),
                    "/v1/models/{model}:countTokens" | "/v1beta/models/{model}:countTokens"));
                let session = super::endpoint::BufferedJsonSession::success(
                    Bytes::from_static(GEMINI_COUNT_RESPONSE.as_bytes()),
                    200,
                    Vec::new(),
                    Arc::default(),
                ).with_protocol("gemini");
                return Ok(StartedExecution {
                    request_id: ovload_core::engine::ModelRequestId::new("req_count_gemini").unwrap(),
                    created_at: std::time::SystemTime::now(),
                    stream: false,
                    session: Box::new(session),
                });
            }
            Err(GatewayError::new(
                GatewayErrorKind::Internal,
                "models test must not start a response",
            ))
        })
    }

    fn start_provider_endpoint(
        &self,
        _: StartProviderExecution,
    ) -> BoxFuture<'_, Result<StartedExecution, GatewayError>> {
        Box::pin(async {
            Err(GatewayError::new(
                GatewayErrorKind::Internal,
                "models test must not start a provider endpoint",
            ))
        })
    }
}

fn authorized_request(path: &str) -> Request<Body> {
    Request::get(path)
        .header(AUTHORIZATION, "Bearer sk_models_test")
        .body(Body::empty())
        .expect("build models request")
}

#[tokio::test]
async fn codex_format_with_api_key_header_uses_catalog_and_honors_explicit_version() {
    let execution = ModelsExecution::with_profiles();
    let app = api_router(execution.clone()).await;
    for (path, expected) in [
        ("/models?format=codex", ""),
        ("/v1/models?format=codex&client_version=0.174.1", "0.174.1"),
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::get(path)
                    .header("x-api-key", "sk_models_test")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), 65536)
            .await
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["models"][0]["slug"], "grok-4.5");
        assert_eq!(
            execution.requested_versions.lock().unwrap().last().unwrap(),
            expected
        );
    }
    let response = app
        .oneshot(
            Request::get("/v1/models")
                .header("authorization", "Bearer incorrect")
                .header("x-api-key", "sk_models_test")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn request_settings_reach_query_terminal_without_mutating_authenticated_baseline() {
    let mut execution = ModelsExecution::new();
    Arc::get_mut(&mut execution).unwrap().middleware =
        Some(Arc::new(crate::openai::middleware::RequestMiddleware {
            settings: Some(|settings| {
                let mut runtime = serde_json::to_value(&settings.runtime).unwrap();
                runtime["model_mappings"] = serde_json::json!({"model-a":"plugin-model"});
                runtime["concurrency_wait_timeout_seconds"] = serde_json::json!(30);
                settings.runtime = serde_json::from_value(runtime).unwrap();
                settings.fast_mode = FastMode::Disabled;
            }),
            ..Default::default()
        }));
    let app = api_router(execution.clone()).await;
    for _ in 0..2 {
        let response = app
            .clone()
            .oneshot(authorized_request("/v1/models"))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["data"][0]["id"], "plugin-model");
        assert_eq!(body["data"][1]["id"], "model-b");
        assert_eq!(
            execution.client.snapshot().mapped_model("model-a"),
            "model-a"
        );
        assert_ne!(
            execution.client.policy().account_scope().fast_mode(),
            FastMode::Disabled
        );
    }
}

#[tokio::test]
async fn model_queries_enter_the_same_chain_after_auth_and_hold_generation_until_body_end() {
    use std::sync::atomic::Ordering;

    let middleware = Arc::new(crate::openai::middleware::RequestMiddleware::default());
    let mut execution = ModelsExecution::new();
    Arc::get_mut(&mut execution).unwrap().middleware = Some(middleware.clone());
    let app = api_router(execution).await;
    let unauthenticated = Request::get("/v1/models").body(Body::empty()).unwrap();
    assert_eq!(
        app.clone().oneshot(unauthenticated).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    assert!(middleware.endpoints.lock().unwrap().is_empty());

    for (path, status) in [
        ("/v1/models", StatusCode::OK),
        ("/v1/models/model-a", StatusCode::OK),
        ("/v1/models/hidden-model", StatusCode::NOT_FOUND),
    ] {
        let response = app.clone().oneshot(authorized_request(path)).await.unwrap();
        assert_eq!(response.status(), status);
        assert_eq!(response.headers()["x-request-middleware"], "applied");
        assert_eq!(middleware.live_leases.load(Ordering::SeqCst), 1);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        assert!(!body.is_empty());
        assert_eq!(middleware.live_leases.load(Ordering::SeqCst), 0);
    }
    assert_eq!(
        *middleware.endpoints.lock().unwrap(),
        [
            "/v1/models",
            "/v1/models/model-a",
            "/v1/models/hidden-model"
        ]
    );
}

#[tokio::test]
async fn model_query_middleware_short_circuit_sets_json_content_type_without_calling_terminal() {
    let middleware = Arc::new(
        crate::openai::middleware::RequestMiddleware::default().with_json_short_circuit(
            Bytes::from_static(br#"{"object":"list","data":[],"source":"middleware"}"#),
        ),
    );
    let mut execution = ModelsExecution::new();
    Arc::get_mut(&mut execution).unwrap().middleware = Some(middleware);

    let response = api_router(execution.clone())
        .await
        .oneshot(authorized_request(
            "/v1/models?client_version=0.154.0-alpha.3",
        ))
        .await
        .expect("short-circuit response");

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["content-type"], "application/json");
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("short-circuit body");
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&body).expect("short-circuit JSON"),
        serde_json::json!({"object":"list","data":[],"source":"middleware"})
    );
    assert!(
        execution
            .requested_versions
            .lock()
            .expect("versions")
            .is_empty(),
        "terminal catalog lookup must not run after middleware short circuit"
    );
}

#[tokio::test]
async fn native_catalog_preserves_complete_objects_and_only_rewrites_alias_slug() {
    let original = serde_json::json!({
        "slug": "gpt-native", "display_name": "Official name", "priority": 47,
        "base_instructions": "Official instructions\nDo not replace.",
        "model_messages": {"token_budget": "upstream template", "future_section": [null, {"a": true}]},
        "service_tiers": [{"id": "priority", "name": "Fast", "description": "Official speed tier"}],
        "tool_mode": "code_mode_only", "use_responses_lite": true,
        "future_field": {"nested": [1, null, "value"]}, "explicit_null": null
    });
    let entry = |model: &str| PublicModelDescriptor::Native {
        model: PublicModelId::new(model).expect("model"),
        payload: ovload_core::operation::RawJsonPayload::new(
            "codex",
            serde_json::to_vec(&original).expect("JSON").into(),
        )
        .expect("payload"),
    };
    let execution = Arc::new(ModelsExecution {
        client: authenticated_client("sk_models_test"),
        presentation: None,
        native: Some(Ok(vec![entry("gpt-native"), entry("my-alias")])),
        requested_versions: Mutex::default(),
        middleware: None,
    });
    let response = api_router(execution.clone())
        .await
        .oneshot(authorized_request(
            "/v1/models?client_version=0.154.0-alpha.3",
        ))
        .await
        .expect("response");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["cache-control"], "private, no-store");
    assert!(response.headers().get("etag").is_none());
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body");
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["models"][0], original);
    let mut alias = original;
    alias["slug"] = serde_json::json!("my-alias");
    assert_eq!(value["models"][1], alias);
    assert_eq!(
        *execution.requested_versions.lock().expect("versions"),
        ["0.154.0-alpha.3"]
    );
}

#[tokio::test]
async fn native_catalog_failure_does_not_publish_a_synthetic_or_empty_success() {
    let execution = Arc::new(ModelsExecution {
        client: authenticated_client("sk_models_test"),
        presentation: None,
        native: Some(Err(ProviderCatalogUnavailable)),
        requested_versions: Mutex::default(),
        middleware: None,
    });
    let response = api_router(execution)
        .await
        .oneshot(authorized_request("/v1/models?client_version=0.154.0"))
        .await
        .expect("response");
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body");
    let value: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(value["error"]["code"], "model_catalog_unavailable");
    assert!(value.get("models").is_none());
}

#[tokio::test]
async fn catalog_rejects_unbounded_or_control_character_versions_before_fetching() {
    for version in [
        "x".repeat(65),
        "0.154.0%0A".to_owned(),
        "0.154.0%20".to_owned(),
    ] {
        let execution = ModelsExecution::new();
        let response = api_router(execution.clone())
            .await
            .oneshot(authorized_request(&format!(
                "/v1/models?client_version={version}"
            )))
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert!(
            execution
                .requested_versions
                .lock()
                .expect("versions")
                .is_empty()
        );
    }
}

#[tokio::test]
async fn models_should_encode_the_service_visible_catalog() {
    let response = api_router(ModelsExecution::new())
        .await
        .oneshot(authorized_request("/v1/models"))
        .await
        .expect("list models response");
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("read models body");
    let value: serde_json::Value = serde_json::from_slice(&body).expect("models JSON");

    assert_eq!(
        value,
        serde_json::json!({
            "object": "list",
            "data": [
                {"id":"model-a","object":"model","created":1700000000_i64,"owned_by":"gateway"},
                {"id":"model-b","object":"model","created":1700000000_i64,"owned_by":"gateway"}
            ]
        })
    );
}

#[tokio::test]
async fn models_should_accept_cli_below_the_old_configured_min() {
    let request = Request::get("/v1/models")
        .header(AUTHORIZATION, "Bearer sk_models_test")
        .header("user-agent", "codex_cli_rs/0.39.0 (Linux; x86_64)")
        .body(Body::empty())
        .expect("build models request");
    let response = api_router(ModelsExecution::with_cli_min())
        .await
        .oneshot(request)
        .await
        .expect("list models response");

    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn models_should_accept_cli_with_an_unrecognized_version() {
    let request = Request::get("/v1/models")
        .header(AUTHORIZATION, "Bearer sk_models_test")
        .header("user-agent", "codex-cli/not-a-version")
        .body(Body::empty())
        .expect("build models request");
    let response = api_router(ModelsExecution::with_cli_min())
        .await
        .oneshot(request)
        .await
        .expect("list models response");

    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn models_should_accept_desktop_below_the_old_configured_min() {
    let request = Request::get("/v1/models")
        .header(AUTHORIZATION, "Bearer sk_models_test")
        .header("originator", "Codex Desktop")
        .header("version", "26.825.50000")
        .header("user-agent", "codex_cli_rs/99.0.0 (Codex Desktop)")
        .body(Body::empty())
        .expect("build models request");
    let response = api_router(ModelsExecution::with_desktop_min())
        .await
        .oneshot(request)
        .await
        .expect("list models response");

    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn models_should_allow_cli_at_its_configured_min() {
    let request = Request::get("/v1/models")
        .header(AUTHORIZATION, "Bearer sk_models_test")
        .header("user-agent", "codex_cli_rs/0.40.0 (Linux; x86_64)")
        .body(Body::empty())
        .expect("build models request");
    let response = api_router(ModelsExecution::with_cli_min())
        .await
        .oneshot(request)
        .await
        .expect("list models response");

    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn models_should_leave_unknown_clients_unrestricted() {
    let request = Request::get("/v1/models")
        .header(AUTHORIZATION, "Bearer sk_models_test")
        .header("user-agent", "curl/8.14.1")
        .body(Body::empty())
        .expect("build models request");
    let response = api_router(ModelsExecution::with_cli_min())
        .await
        .oneshot(request)
        .await
        .expect("list models response");

    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn models_should_encode_provider_profiles_for_current_codex_clients() {
    let response = api_router(ModelsExecution::with_profiles())
        .await
        .oneshot(authorized_request("/v1/models?client_version=0.145.0"))
        .await
        .expect("list Codex models response");
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("read Codex models body");
    let value: serde_json::Value = serde_json::from_slice(&body).expect("models JSON");
    let model = &value["models"][0];

    assert_eq!(
        value
            .as_object()
            .map(|catalog| catalog.keys().map(String::as_str).collect::<Vec<_>>()),
        Some(vec!["models"])
    );
    assert_eq!(model["slug"], "grok-4.5");
    assert_eq!(model["default_reasoning_level"], "medium");
    assert_eq!(model["base_instructions"], "Catalog instructions");
    assert_eq!(model["use_responses_lite"], true);
    assert_eq!(model["context_window"], 500_000);
    assert_eq!(model["max_context_window"], 900_000);
    assert_eq!(model["apply_patch_tool_type"], "freeform");
    assert_eq!(model["additional_speed_tiers"], serde_json::json!(["fast"]));
    assert_eq!(
        model["service_tiers"],
        serde_json::json!([{
            "id": "priority",
            "name": "Fast",
            "description": "Route the request through Codex fast mode."
        }])
    );
    assert_eq!(
        model["supported_reasoning_levels"],
        serde_json::json!([
            {
                "effort": "low",
                "description": "Fast responses with lighter reasoning"
            },
            {
                "effort": "medium",
                "description": "Balances speed and reasoning depth for everyday tasks"
            },
            {
                "effort": "high",
                "description": "Greater reasoning depth for complex problems"
            },
            {
                "effort": "xhigh",
                "description": "Extra high reasoning depth for complex problems"
            },
            {
                "effort": "ultra",
                "description": "Maximum reasoning with automatic task delegation"
            },
            {
                "effort": "persistent",
                "description": "Keep working on long-running tasks"
            }
        ])
    );
}

#[tokio::test]
async fn models_should_preserve_unknown_context_windows() {
    for (context_window, max_context_window) in
        [(None, None), (Some(272_000), None), (None, Some(872_000))]
    {
        let presentation = ModelPresentation::default()
            .with_context_window_tokens(context_window)
            .with_max_context_window_tokens(max_context_window);
        let response = api_router(ModelsExecution::with_presentation(presentation))
            .await
            .oneshot(authorized_request("/v1/models?client_version=0.145.0"))
            .await
            .expect("list Codex models response");
        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("read Codex models body");
        let value: serde_json::Value = serde_json::from_slice(&body).expect("models JSON");
        let model = &value["models"][0];

        assert_eq!(model["base_instructions"], "");
        assert_eq!(model["context_window"], serde_json::json!(context_window));
        assert_eq!(
            model["max_context_window"],
            serde_json::json!(max_context_window)
        );
    }
}

#[tokio::test]
async fn models_should_keep_the_codex_contract_when_profiles_are_empty() {
    let response = api_router(ModelsExecution::new())
        .await
        .oneshot(authorized_request("/v1/models?client_version=0.145.0"))
        .await
        .expect("list empty Codex models response");
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("read empty Codex models body");
    let value: serde_json::Value = serde_json::from_slice(&body).expect("Codex models JSON");

    assert_eq!(value, serde_json::json!({ "models": [] }));
}

#[tokio::test]
async fn models_with_provider_profiles_should_keep_the_openai_list_contract() {
    let response = api_router(ModelsExecution::with_profiles())
        .await
        .oneshot(authorized_request("/v1/models"))
        .await
        .expect("list compatible models response");
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("read compatible models body");
    let value: serde_json::Value = serde_json::from_slice(&body).expect("models JSON");

    assert_eq!(
        value,
        serde_json::json!({
            "object": "list",
            "data": [
                {"id":"model-a","object":"model","created":1700000000_i64,"owned_by":"gateway"},
                {"id":"model-b","object":"model","created":1700000000_i64,"owned_by":"gateway"}
            ]
        })
    );
}

#[tokio::test]
async fn model_detail_should_keep_the_official_path_id_contract() {
    let response = api_router(ModelsExecution::new())
        .await
        .oneshot(authorized_request("/v1/models/model-a"))
        .await
        .expect("model detail response");

    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn model_detail_should_hide_unknown_models() {
    let response = api_router(ModelsExecution::new())
        .await
        .oneshot(authorized_request("/v1/models/model-private"))
        .await
        .expect("unknown model response");

    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn models_should_authenticate_old_cli_requests() {
    let response = api_router(ModelsExecution::with_cli_min())
        .await
        .oneshot(
            Request::get("/v1/models")
                .header("user-agent", "codex_cli_rs/0.1.0 (Linux; x86_64)")
                .body(Body::empty())
                .expect("build unauthenticated request"),
        )
        .await
        .expect("unauthenticated models response");

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn gemini_model_lists_accept_query_keys_on_both_versions() {
    let mut execution = ModelsExecution::new();
    Arc::get_mut(&mut execution).unwrap().client =
        super::authenticated_client_for_provider("sk_models_test", "gemini");
    let router = api_router(execution).await;
    for (uri, expected) in [
        (
            "/v1beta/models?key=sk%5Fmodels_test&pageSize=1000",
            StatusCode::OK,
        ),
        ("/v1beta/models?key=wrong", StatusCode::UNAUTHORIZED),
        ("/v1beta/models?key=a&key=b", StatusCode::BAD_REQUEST),
        ("/v1/models?key=sk_models_test", StatusCode::OK),
        ("/v1/models?key=wrong", StatusCode::UNAUTHORIZED),
        ("/v1/models?key=a&key=b", StatusCode::BAD_REQUEST),
        ("/models?key=sk_models_test", StatusCode::UNAUTHORIZED),
    ] {
        let response = router
            .clone()
            .oneshot(Request::get(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), expected);
        if expected == StatusCode::OK {
            assert_eq!(response.headers()["cache-control"], "private, no-store");
            let body = to_bytes(response.into_body(), 4096).await.unwrap();
            let doc: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(doc["models"].as_array().unwrap().len(), 1);
            assert_eq!(doc["models"][0]["name"], "models/model-a");
            assert_eq!(
                doc["models"][0]["supportedGenerationMethods"],
                serde_json::json!(["generateContent", "streamGenerateContent", "countTokens"])
            );
        }
    }
}

#[tokio::test]
async fn shared_v1_model_list_selects_the_credential_protocol() {
    let router = api_router(ModelsExecution::new()).await;
    for (header, token, field) in [
        ("x-goog-api-key", "sk_models_test", "models"),
        ("authorization", "Bearer sk_models_test", "data"),
        ("x-api-key", "sk_models_test", "data"),
    ] {
        let response = router
            .clone()
            .oneshot(
                Request::get("/v1/models")
                    .header(header, token)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), 4096).await.unwrap();
        let doc: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(doc[field].is_array());
    }
}

const GEMINI_COUNT_REQUEST: &str = r#"{"contents":[{"parts":[{"text":"Count this"}]}]}"#;
const GEMINI_COUNT_RESPONSE: &str = r#"{ "totalTokens": 2 }"#;

#[tokio::test]
async fn gemini_count_tokens_returns_upstream_json_on_both_versions() {
    let router = api_router(ModelsExecution::new()).await;
    for version in ["v1", "v1beta"] {
        let response = router.clone().oneshot(
            Request::post(format!("/{version}/models/gemini-2.5-pro:countTokens?key=sk_models_test"))
                .body(Body::from(GEMINI_COUNT_REQUEST))
                .unwrap(),
        ).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()["content-type"], "application/json");
        let body = to_bytes(response.into_body(), 4096).await.unwrap();
        assert_eq!(body.as_ref(), GEMINI_COUNT_RESPONSE.as_bytes());
    }
}

#[tokio::test]
async fn v1_gemini_post_actions_authenticate_and_validate_the_generate_content_body() {
    let router = api_router(ModelsExecution::new()).await;
    for action in ["generateContent", "streamGenerateContent", "countTokens"] {
        let response = router
            .clone()
            .oneshot(
                Request::post(format!(
                    "/v1/models/gemini-2.5-pro:{action}?alt=sse&key=sk_models_test"
                ))
                .body(Body::from("{}"))
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let body = to_bytes(response.into_body(), 4096).await.unwrap();
        let doc: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(doc["error"]["status"], "INVALID_ARGUMENT");
        assert_eq!(
            doc["error"]["message"],
            if action == "countTokens" {
                "invalid countTokens JSON request body"
            } else {
                "invalid GenerateContent JSON request body"
            }
        );
    }
}
