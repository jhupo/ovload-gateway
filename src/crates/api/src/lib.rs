// Modified for Ovload on 2026-10-27: workspace integration.

//! 客户端与管理端 HTTP 协议 adapter
//!
//! 本 crate 只负责请求解码、Core/Admin 调用和 HTTP/WS/SSE delivery

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::str::FromStr as _;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::http::{HeaderName, HeaderValue, Method, Request};
use axum::routing::get;
use ovload_admin::AdminServices;
use ovload_core::engine::execution::ExecutionService;
use ovload_core::health::{HealthProbe, WorkerHealthSource};
use ovload_core::lifecycle::ConnectionLifecycle;
use serde::Deserialize;
use tower_http::cors::CorsLayer;
use tower_http::request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer};
use tower_http::services::{ServeDir, ServeFile};
use tower_http::trace::TraceLayer;
use url::Url;

const WEB_DIST_ENV: &str = "CPR_WEB_DIST_DIR";

use crate::health::HealthStatus;
use crate::openai::service::OpenAiService;

pub mod admin;
pub mod auth;
pub mod claude;
pub mod gemini;
mod health;
mod identity;
mod middleware;
pub mod openai;
mod provider;
mod request_context;
mod time;

pub use time::{RequestBucketView, TimePresenter};

/// API-owned HTTP 与静态资源配置
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct ApiConfig {
    pub asset_directory: PathBuf,
    pub cors_allowed_origins: Vec<String>,
    pub identity_public_origin: String,
    pub request_timeout_seconds: Option<u64>,
    pub request_id_header: String,
}

impl ApiConfig {
    /// 解析静态资源相对路径并校验全部 HTTP 配置
    ///
    /// # Errors
    ///
    /// 路径为空、origin/header 非法或 timeout 为零时返回脱敏错误
    pub fn resolve_and_validate(&mut self, source_dir: &Path) -> Result<(), ApiConfigError> {
        match std::env::var(WEB_DIST_ENV) {
            Ok(value) if value.trim().is_empty() => {
                return Err(ApiConfigError::InvalidAssetDirectory);
            }
            Ok(value) => self.asset_directory = PathBuf::from(value),
            Err(std::env::VarError::NotPresent) => {}
            Err(std::env::VarError::NotUnicode(_)) => {
                return Err(ApiConfigError::InvalidAssetDirectory);
            }
        }
        self.validate()?;
        if self.asset_directory.is_relative() {
            self.asset_directory = source_dir.join(&self.asset_directory);
        }
        Ok(())
    }

    fn validate(&mut self) -> Result<(), ApiConfigError> {
        if self.asset_directory.as_os_str().is_empty() {
            return Err(ApiConfigError::InvalidAssetDirectory);
        }
        if self.request_timeout_seconds == Some(0) {
            return Err(ApiConfigError::InvalidRequestTimeout);
        }
        let header = HeaderName::from_str(&self.request_id_header)
            .map_err(|_| ApiConfigError::InvalidRequestIdHeader)?;
        self.request_id_header = header.as_str().to_owned();
        let identity_origin = validate_origin(&self.identity_public_origin)
            .map_err(|_| ApiConfigError::InvalidIdentityOrigin)?;
        if !identity_origin.starts_with("https://") {
            return Err(ApiConfigError::InvalidIdentityOrigin);
        }
        self.identity_public_origin = identity_origin;

        let mut origins = Vec::with_capacity(self.cors_allowed_origins.len());
        let mut unique = BTreeSet::new();
        for origin in &self.cors_allowed_origins {
            let origin = validate_origin(origin)?;
            if !unique.insert(origin.clone()) {
                return Err(ApiConfigError::DuplicateCorsOrigin);
            }
            origins.push(origin);
        }
        self.cors_allowed_origins = origins;
        Ok(())
    }
}

/// API 配置非法的稳定分类
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ApiConfigError {
    #[error("API asset directory is invalid")]
    InvalidAssetDirectory,
    #[error("API CORS origin is invalid")]
    InvalidCorsOrigin,
    #[error("API CORS origin is duplicated")]
    DuplicateCorsOrigin,
    #[error("identity public origin must be an explicit HTTPS origin")]
    InvalidIdentityOrigin,
    #[error("API request timeout is invalid")]
    InvalidRequestTimeout,
    #[error("API request ID header is invalid")]
    InvalidRequestIdHeader,
}

/// 完成组装的唯一 API router
pub struct ApiBundle {
    router: Router,
    settings: middleware::SettingsSource,
    middleware: Option<middleware::PlanSource>,
    timeout: Option<Duration>,
    request_id_header: HeaderName,
}

impl ApiBundle {
    /// 组合根从请求已冻结的快照解析计划；响应流持有同一代次
    #[must_use]
    pub fn with_middleware(
        mut self,
        source: impl Fn(
            Option<&ovload_core::routing::RuntimeSnapshot>,
        ) -> Option<ovload_core::engine::middleware::FrozenMiddlewarePlan>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        self.middleware = Some(Arc::new(source));
        self
    }

    /// 内部调用使用同一总路由；组合根持有强引用，Runtime 只保存 Weak
    pub fn dispatcher(&self) -> Arc<dyn ovload_core::engine::middleware::http::Dispatcher> {
        Arc::new(middleware::RouterDispatcher {
            router: middleware::wrap(
                self.router.clone(),
                self.middleware.clone(),
                self.timeout,
                self.request_id_header.clone(),
                self.settings.clone(),
            ),
            settings: self.settings.clone(),
        })
    }

    pub fn router(self) -> Router {
        middleware::wrap(
            self.router,
            self.middleware,
            self.timeout,
            self.request_id_header,
            self.settings,
        )
    }
}

/// 组装客户端、管理端、健康检查和静态资源路由
pub fn initialize(
    mut config: ApiConfig,
    execution: Arc<dyn ExecutionService>,
    admin: AdminServices,
    probes: Vec<Arc<dyn HealthProbe>>,
    worker_health: Arc<dyn WorkerHealthSource>,
    lifecycle: Arc<dyn ConnectionLifecycle>,
    diagnostics: Arc<dyn ovload_core::diagnostics::OperationalDiagnostics>,
) -> Result<ApiBundle, ApiError> {
    // 配置加载已解析环境变量与相对路径，初始化只校验，避免覆盖最终目录
    config.validate().map_err(ApiError::Config)?;
    let request_id_header = HeaderName::from_str(&config.request_id_header)
        .map_err(|_| ApiError::Config(ApiConfigError::InvalidRequestIdHeader))?;
    let settings: middleware::SettingsSource = {
        let execution = execution.clone();
        let timeout_ms = config
            .request_timeout_seconds
            .map(|seconds| seconds.saturating_mul(1000));
        Arc::new(move || {
            execution
                .request_settings()
                .map(|settings| settings.with_http_timeout(timeout_ms))
        })
    };
    let state = ApiState {
        admin,
        openai: OpenAiService::new(execution, lifecycle),
        health: HealthStatus::new(probes, worker_health, diagnostics.clone()),
    };
    let index = config.asset_directory.join("index.html");
    let hashed_assets = config.asset_directory.join("assets");
    let mut router = Router::new()
        .route("/healthz", get(health::healthz))
        .merge(openai::router::router())
        .merge(claude::routes::router())
        .merge(gemini::routes::router())
        .merge(provider::router())
        .merge(admin::browser_router(
            admin::router::<ApiState>(),
            config.identity_public_origin.clone(),
        ))
        .merge(identity::router::<ApiState>(config.identity_public_origin))
        .nest_service(
            "/assets",
            Router::new()
                .fallback_service(ServeDir::new(hashed_assets))
                .layer(axum::middleware::map_response(asset_cache_control)),
        )
        .fallback_service(
            Router::new()
                .fallback_service(
                    ServeDir::new(config.asset_directory).fallback(ServeFile::new(index)),
                )
                .layer(axum::middleware::map_response(static_cache_control)),
        );
    if !config.cors_allowed_origins.is_empty() {
        let origins = config
            .cors_allowed_origins
            .iter()
            .map(|origin| {
                HeaderValue::from_str(origin)
                    .map_err(|_| ApiError::Config(ApiConfigError::InvalidCorsOrigin))
            })
            .collect::<Result<Vec<_>, _>>()?;
        // credentials 模式禁止通配 allow_headers；显式列出鉴权与内容协商头
        router = router.layer(
            CorsLayer::new()
                .allow_origin(origins)
                .allow_methods([
                    Method::GET,
                    Method::POST,
                    Method::PUT,
                    Method::DELETE,
                    Method::PATCH,
                ])
                .allow_headers([
                    axum::http::header::AUTHORIZATION,
                    axum::http::header::CONTENT_TYPE,
                    HeaderName::from_static("x-api-key"),
                    HeaderName::from_static("x-goog-api-key"),
                    HeaderName::from_static("anthropic-version"),
                    HeaderName::from_static("anthropic-beta"),
                    HeaderName::from_static("x-csrf-token"),
                    HeaderName::from_static("idempotency-key"),
                    axum::http::header::IF_MATCH,
                    request_id_header.clone(),
                ])
                .allow_credentials(true),
        );
    }
    // Trace 必须在 SetRequestId 内侧，span 才能捕获本服务生成的 request_id；
    // 默认 DEBUG span 会被 info 日志过滤器丢弃，这里显式用 info_span
    let trace_layer = TraceLayer::new_for_http().make_span_with({
        let request_id_header = request_id_header.clone();
        move |request: &Request<_>| {
            let path = request.uri().path();
            if matches!(path, "/healthz" | "/readyz") {
                return tracing::Span::none();
            }
            let request_id = request
                .headers()
                .get(&request_id_header)
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default();
            tracing::info_span!(
                "request",
                request_id = %request_id,
                method = %request.method().as_str(),
                uri = %path,
            )
        }
    })
    .on_request(|_request: &Request<_>, span: &tracing::Span| {
        if span.is_none() {
            return;
        }
        tracing::info!(target: "request_trace", stage = "http.received", "HTTP request received");
    })
    .on_response(|response: &axum::http::Response<_>, latency: Duration, span: &tracing::Span| {
        if span.is_none() {
            return;
        }
        tracing::info!(target: "request_trace", stage = "http.response", status = response.status().as_u16(),
            headers_ms = latency.as_millis(), "HTTP response headers ready");
    });
    let router = router
        .layer(axum::middleware::from_fn_with_state(
            diagnostics,
            admin::diagnostics::record_failure,
        ))
        .layer(PropagateRequestIdLayer::new(request_id_header.clone()))
        .layer(trace_layer)
        .layer(SetRequestIdLayer::new(
            request_id_header.clone(),
            MakeRequestUuid,
        ))
        .with_state(state);
    Ok(ApiBundle {
        settings,
        router,
        middleware: None,
        timeout: config.request_timeout_seconds.map(Duration::from_secs),
        request_id_header,
    })
}

async fn asset_cache_control(mut response: axum::response::Response) -> axum::response::Response {
    let value = if response.status().is_success() {
        HeaderValue::from_static("public, max-age=31536000, immutable")
    } else {
        HeaderValue::from_static("no-store")
    };
    response
        .headers_mut()
        .insert(axum::http::header::CACHE_CONTROL, value);
    response
}

async fn static_cache_control(mut response: axum::response::Response) -> axum::response::Response {
    let headers = response.headers_mut();
    headers.insert(
        axum::http::header::CACHE_CONTROL,
        HeaderValue::from_static("no-cache, no-store, must-revalidate"),
    );
    headers.insert(
        axum::http::header::PRAGMA,
        HeaderValue::from_static("no-cache"),
    );
    headers.insert(
        HeaderName::from_static("cdn-cache-control"),
        HeaderValue::from_static("no-store"),
    );
    headers.insert(
        HeaderName::from_static("cloudflare-cdn-cache-control"),
        HeaderValue::from_static("no-store"),
    );
    response
}

/// API 初始化失败的脱敏分类
#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    #[error(transparent)]
    Config(ApiConfigError),
}

#[derive(Clone)]
pub(crate) struct ApiState {
    admin: AdminServices,
    openai: OpenAiService,
    health: HealthStatus,
}

impl ApiState {
    #[must_use]
    pub(crate) const fn openai(&self) -> &OpenAiService {
        &self.openai
    }

    #[must_use]
    pub(crate) const fn health(&self) -> &HealthStatus {
        &self.health
    }
}

impl auth::SessionState for ApiState {
    fn group_catalog_diagnostics(
        &self,
        group: &ovload_core::routing::AccountGroupId,
        account: &ovload_core::account::ProviderAccountId,
    ) -> Result<
        Option<ovload_core::routing::snapshot::GroupCatalogDiagnostics>,
        ovload_core::routing::ProviderCatalogUnavailable,
    > {
        self.openai()
            .execution()
            .group_catalog_diagnostics(group, account)
    }

    fn customer_catalog(
        &self,
        group: &ovload_core::routing::AccountGroupId,
    ) -> Option<Vec<ovload_core::routing::PublicModelId>> {
        self.openai()
            .execution()
            .request_settings()?
            .snapshot()
            .public_models_for_group(group)
    }
    fn admin_services(&self) -> &AdminServices {
        &self.admin
    }
}

fn validate_origin(raw: &str) -> Result<String, ApiConfigError> {
    let url = Url::parse(raw).map_err(|_| ApiConfigError::InvalidCorsOrigin)?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(ApiConfigError::InvalidCorsOrigin);
    }
    let origin = url.origin().ascii_serialization();
    HeaderValue::from_str(&origin).map_err(|_| ApiConfigError::InvalidCorsOrigin)?;
    Ok(origin)
}
