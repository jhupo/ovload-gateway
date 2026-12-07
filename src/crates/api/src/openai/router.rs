//! OpenAI 客户端协议路由

use axum::{
    Router,
    extract::DefaultBodyLimit,
    routing::{get, post},
};

use super::{
    compat::responses_json_endpoint,
    images::{image_edits, image_generations},
    live,
    models::{model_detail, models},
    responses::{responses, responses_websocket},
    search::standalone_search,
    usage,
};

use crate::ApiState;

// 公开协议路径由 API 层统一定义；Core 使用操作类型，不根据这些路径分派业务
pub(super) const RESPONSES_PATH: &str = "/v1/responses";
pub(super) const CHAT_COMPLETIONS_PATH: &str = "/v1/chat/completions";
pub(super) const IMAGE_GENERATIONS_PATH: &str = "/v1/images/generations";
pub(super) const IMAGE_EDITS_PATH: &str = "/v1/images/edits";
pub(super) const SEARCH_PATH: &str = "/v1/alpha/search";
pub(super) const MODELS_PATH: &str = "/v1/models";
pub(super) const MODEL_DETAIL_PATH: &str = "/v1/models/{model_id}";
pub(super) const USAGE_PATH: &str = "/v1/usage";

/// 构造 OpenAI 客户端协议路由
pub(crate) fn router() -> Router<ApiState> {
    Router::new()
        .route(IMAGE_GENERATIONS_PATH, post(image_generations))
        .route("/images/generations", post(image_generations))
        .route(IMAGE_EDITS_PATH, post(image_edits))
        .route("/images/edits", post(image_edits))
        .route("/v1/images/jobs/{id}", get(super::images::jobs::get))
        .route("/images/jobs/{id}", get(super::images::jobs::get))
        .route_layer(axum::middleware::from_fn(super::images::jobs::limit_body))
        .route(SEARCH_PATH, post(standalone_search))
        .route("/alpha/search", post(standalone_search))
        .route("/backend-api/codex/alpha/search", post(standalone_search))
        .route(RESPONSES_PATH, get(responses_websocket).post(responses))
        .route("/responses", get(responses_websocket).post(responses))
        .route(
            "/backend-api/codex/responses",
            get(responses_websocket).post(responses),
        )
        .route("/v1/responses/compact", post(responses_json_endpoint))
        .route("/responses/compact", post(responses_json_endpoint))
        .route(
            "/backend-api/codex/responses/compact",
            post(responses_json_endpoint),
        )
        .route("/v1/responses/input_tokens", post(responses_json_endpoint))
        .route("/responses/input_tokens", post(responses_json_endpoint))
        .route(
            "/backend-api/codex/responses/input_tokens",
            post(responses_json_endpoint),
        )
        .route("/v1/embeddings", post(responses_json_endpoint))
        .route("/embeddings", post(responses_json_endpoint))
        .route(
            CHAT_COMPLETIONS_PATH,
            post(super::responses::chat_completions),
        )
        .route(
            "/chat/completions",
            post(super::responses::chat_completions),
        )
        .route(MODELS_PATH, get(models))
        .route("/models", get(models))
        .route("/backend-api/codex/models", get(models))
        // 官方 OpenAI 模型详情合同使用 path ID；它不属于 Admin API 约束
        // Gemini model actions use the same single path segment as OpenAI model details.
        .route(
            MODEL_DETAIL_PATH,
            get(model_detail).post(crate::gemini::routes::handle_model_action),
        )
        .route("/models/{model_id}", get(model_detail))
        .route("/backend-api/codex/models/{model_id}", get(model_detail))
        // 注意：`/usage` 是前端 SPA 页面路由，不能在根路径添加别名，仅保留 `/v1/usage`
        .merge(usage::router())
        .merge(live::router())
        .merge(super::audio::router())
        // OpenAI 数据面正文属于客户端/上游协议；代理不能用私有大小上限提前拒绝
        // 上游本可接受的未来 payload
        .layer(DefaultBodyLimit::disable())
}
