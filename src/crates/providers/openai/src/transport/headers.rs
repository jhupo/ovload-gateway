// Modified for Ovload on 2026-10-27: workspace integration.

//! 各官方调用链的请求头契约；版本与平台信息统一来自运行时画像快照

use ovload_protocol::openai::{
    X_OPENAI_INTERNAL_CODEX_RESPONSES_LITE_HEADER, X_OPENAI_MEMGEN_REQUEST_HEADER,
};
use reqwest::header::{
    ACCEPT, AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue, USER_AGENT,
};

use super::client::{
    CodexBackendClient, CodexClientResult, CodexRequestContext, OpenAiUpstreamProtocol,
    openai_subagent_from_metadata,
};
use super::downstream::is_codex_responses_context_header;
use super::profile::CodexWireProfile;
use super::protocol::responses::CodexResponsesRequest;

pub(crate) const CODEX_EXCLUDE: &str = "tools,usage.attribution";
pub(crate) const CODEX_EXCLUDE_STREAM_FIELDS: &str =
    "delta.sequence_number,reasoning.added.encrypted_content";
pub(crate) const CODEX_WEBSOCKET_BETA: &str = "responses_websockets=2026-02-06";
pub(crate) const CODEX_HTTP_CONTENT_ENCODING: &str = "zstd";

/// 不透传下游携带的认证、账号及相关身份字段，避免影响网关选定的上游身份
/// 上游需要的官方身份头由网关构造；这里也包含通用认证和 Cookie 字段
pub(super) fn is_managed_identity_header(name: &str) -> bool {
    ovload_protocol::openai::is_client_credential_header(name)
        || matches!(
            name,
            "x-openai-actor-authorization"
            | "chatgpt-account-id"
            | "chatgpt-project-id"
            | "openai-organization"
            | "openai-project"
            // 工作区路由和合规属性属于认证账号，不能继承下游账号的值
            | "x-openai-account-routing-override"
            | "x-openai-fedramp"
            // 安装身份由当前账号提供
            | "x-codex-installation-id"
            // 画像和设备证明须属于选定账号，不能由下游覆盖
            | "originator"
            | "user-agent"
            | "version"
            | "x-openai-internal-codex-residency"
            | "x-oai-attestation"
            | "x-oai-is"
            | "x-oai-is-update"
        )
}

/// 构造 Codex Core 为模型请求设置的稳定身份请求头
pub fn build_codex_model_headers(
    profile: &CodexWireProfile,
    authorization: &str,
    account_id: Option<&str>,
) -> CodexClientResult<HeaderMap> {
    let mut headers = build_codex_profile_headers(profile)?;
    headers.insert(
        HeaderName::from_static("version"),
        HeaderValue::from_str(&profile.codex_version)?,
    );
    headers.insert(AUTHORIZATION, HeaderValue::from_str(authorization)?);
    insert_optional_header(&mut headers, "chatgpt-account-id", account_id)?;
    Ok(headers)
}

/// Core 默认客户端身份，用于模型接口及 OAuth refresh；raw token exchange 不使用
pub fn build_codex_profile_headers(profile: &CodexWireProfile) -> CodexClientResult<HeaderMap> {
    let mut headers = HeaderMap::new();
    headers.insert(
        HeaderName::from_static("originator"),
        HeaderValue::from_str(&profile.originator)?,
    );
    headers.insert(USER_AGENT, HeaderValue::from_str(&profile.user_agent())?);
    insert_optional_header(
        &mut headers,
        "x-openai-internal-codex-residency",
        profile.residency.as_deref(),
    )?;
    insert_optional_header(
        &mut headers,
        "x-openai-account-routing-override",
        profile.account_routing_override.as_deref(),
    )?;
    Ok(headers)
}

/// Core backend-client 的账号请求：不携带模型版本或 originator
pub fn build_codex_account_headers(
    profile: &CodexWireProfile,
    authorization: &str,
    account_id: Option<&str>,
) -> CodexClientResult<HeaderMap> {
    let mut headers = HeaderMap::new();
    headers.insert(USER_AGENT, HeaderValue::from_str(&profile.user_agent())?);
    headers.insert(AUTHORIZATION, HeaderValue::from_str(authorization)?);
    insert_optional_header(&mut headers, "chatgpt-account-id", account_id)?;
    Ok(headers)
}

/// 桌面下载的账号身份；完整性凭据须由认证主体持有，不能借用下游客户端的值
pub fn build_codex_download_headers(
    profile: &CodexWireProfile,
    authorization: &str,
    account_id: Option<&str>,
) -> CodexClientResult<HeaderMap> {
    let mut headers = HeaderMap::new();
    headers.insert(
        USER_AGENT,
        HeaderValue::from_str(&profile.desktop_user_agent())?,
    );
    headers.insert(AUTHORIZATION, HeaderValue::from_str(authorization)?);
    insert_optional_header(&mut headers, "chatgpt-account-id", account_id)?;
    headers.insert(
        HeaderName::from_static("originator"),
        HeaderValue::from_str(&profile.originator)?,
    );
    Ok(headers)
}

impl CodexBackendClient {
    pub(super) fn model_request_headers(
        &self,
        profile: &CodexWireProfile,
        context: CodexRequestContext<'_>,
    ) -> CodexClientResult<HeaderMap> {
        // 客户端画像与认证方式无关；API Key 不携带 OAuth 账号身份和 Cookie
        let (account_id, cookie_header) = match self.protocol {
            OpenAiUpstreamProtocol::Codex => (context.account_id, context.cookie_header),
            OpenAiUpstreamProtocol::ResponsesApi => (None, None),
        };
        let mut headers = build_codex_model_headers(profile, context.authorization, account_id)?;
        insert_optional_header(&mut headers, "cookie", cookie_header)?;
        Ok(headers)
    }

    pub(super) fn account_request_headers(
        &self,
        context: CodexRequestContext<'_>,
    ) -> CodexClientResult<HeaderMap> {
        let mut headers = build_codex_account_headers(
            &self.profile.snapshot(),
            context.authorization,
            context.account_id,
        )?;
        insert_optional_header(&mut headers, "cookie", context.cookie_header)?;
        Ok(headers)
    }

    pub(super) fn request_headers_for_http_response(
        &self,
        profile: &CodexWireProfile,
        request: &CodexResponsesRequest,
        context: CodexRequestContext<'_>,
    ) -> CodexClientResult<HeaderMap> {
        let mut headers = self.response_headers(profile, request, context)?;
        headers.remove("x-codex-routing-hint");
        if self.protocol == OpenAiUpstreamProtocol::Codex {
            insert_routing_hint(&mut headers, request);
        }
        headers.remove("x-codex-installation-id");
        headers.insert(ACCEPT, HeaderValue::from_static("text/event-stream"));
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        if self.protocol == OpenAiUpstreamProtocol::Codex
            && self.base_url.trim_end_matches('/') == self.official_base_url
            && let Some(installation_id) = context.installation_id
        {
            let mut value = HeaderValue::from_str(installation_id)?;
            value.set_sensitive(true);
            headers.insert("x-codex-installation-id", value);
        }
        insert_optional_protocol_header(
            &mut headers,
            X_OPENAI_INTERNAL_CODEX_RESPONSES_LITE_HEADER,
            request.responses_lite.as_deref(),
        );
        Ok(headers)
    }

    pub(super) fn request_headers_for_websocket_response(
        &self,
        profile: &CodexWireProfile,
        request: &CodexResponsesRequest,
        context: CodexRequestContext<'_>,
    ) -> CodexClientResult<HeaderMap> {
        let mut headers = self.response_headers(profile, request, context)?;
        insert_routing_hint(&mut headers, request);
        headers.insert(
            HeaderName::from_static("openai-beta"),
            HeaderValue::from_static(CODEX_WEBSOCKET_BETA),
        );
        Ok(headers)
    }

    /// HTTP 和 WS 共用的 Core 会话字段；传输专属字段由各自入口生成
    fn response_headers(
        &self,
        profile: &CodexWireProfile,
        request: &CodexResponsesRequest,
        context: CodexRequestContext<'_>,
    ) -> CodexClientResult<HeaderMap> {
        let mut headers = self.model_request_headers(profile, context)?;
        headers.insert(
            HeaderName::from_static("x-client-request-id"),
            HeaderValue::from_str(context.request_id)?,
        );
        insert_optional_protocol_header(
            &mut headers,
            "x-client-request-id",
            context
                .client_request_id
                .or(context.thread_id)
                .or(context.session_id),
        );
        for (name, value) in [
            ("session-id", context.session_id),
            ("thread-id", context.thread_id),
            ("x-codex-window-id", context.codex_window_id),
            ("x-codex-turn-state", context.turn_state),
            ("x-codex-turn-metadata", context.turn_metadata),
            ("x-codex-beta-features", context.beta_features),
            (
                "x-responsesapi-include-timing-metrics",
                context.include_timing_metrics,
            ),
            ("x-codex-parent-thread-id", context.parent_thread_id),
            (
                X_OPENAI_MEMGEN_REQUEST_HEADER,
                request.memgen_request.as_deref(),
            ),
        ] {
            insert_optional_protocol_header(&mut headers, name, value);
        }
        if let Some(subagent) = openai_subagent_from_metadata(request.client_metadata()) {
            insert_optional_protocol_header(&mut headers, "x-openai-subagent", Some(&subagent));
        }
        let codex_responses_only = self.protocol == OpenAiUpstreamProtocol::Codex;
        if codex_responses_only {
            headers.insert("x-codex-exclude", HeaderValue::from_static(CODEX_EXCLUDE));
            headers.insert(
                "x-codex-exclude-stream-fields",
                HeaderValue::from_static(CODEX_EXCLUDE_STREAM_FIELDS),
            );
        }
        append_passthrough_headers(
            &mut headers,
            &request.passthrough_headers,
            codex_responses_only,
        );
        self.append_middleware_headers(&mut headers)?;
        Ok(headers)
    }

    pub(super) fn scope_response_request(
        &self,
        profile: &CodexWireProfile,
        request: &CodexResponsesRequest,
        body: &mut serde_json::Value,
        headers: &mut HeaderMap,
        context: CodexRequestContext<'_>,
        is_http_sse: bool,
    ) -> CodexClientResult<()> {
        let default_http_session = self.protocol == OpenAiUpstreamProtocol::Codex
            && context.installation_id.is_some()
            && request.downstream_websocket_connection_id.is_none();
        if default_http_session {
            let derived_conversation = is_http_sse
                .then(|| super::request::derive_stable_conversation_key(request))
                .flatten();
            let header_anchor = resolve_http_session_anchor(
                headers,
                body,
                derived_conversation.as_deref(),
                context.request_id,
            );
            if header_str(headers, "session-id").is_none() {
                headers.insert("session-id", HeaderValue::from_str(&header_anchor)?);
            }
            if is_http_sse && header_str(headers, "thread-id").is_none() {
                headers.insert("thread-id", HeaderValue::from_str(&header_anchor)?);
            }
            if is_http_sse && header_str(headers, "x-codex-beta-features").is_none() {
                headers.insert(
                    "x-codex-beta-features",
                    HeaderValue::from_static("remote_compaction_v2"),
                );
            }
            if is_http_sse
                && context.client_request_id.is_none()
                && context.thread_id.is_none()
                && context.session_id.is_none()
            {
                headers.insert(
                    "x-client-request-id",
                    HeaderValue::from_str(&header_anchor)?,
                );
            }
            if is_http_sse
                && let Some(cache_anchor) = derived_conversation
                && let Some(object) = body.as_object_mut()
                && object
                    .get("prompt_cache_key")
                    .and_then(serde_json::Value::as_str)
                    .is_none_or(|value| value.trim().is_empty())
            {
                object.insert(
                    "prompt_cache_key".to_owned(),
                    serde_json::Value::String(cache_anchor),
                );
            }
        }
        super::correlation::scope_request(body, headers, context.installation_id);
        if default_http_session
            && headers
                .get("x-codex-window-id")
                .is_none_or(HeaderValue::is_empty)
            && let Some(session) = headers
                .get("session-id")
                .and_then(|value| value.to_str().ok())
        {
            let window_id = HeaderValue::from_str(&format!("{session}:0"))?;
            headers.insert("x-codex-window-id", window_id);
        }
        if default_http_session
            && is_http_sse
            && !context.account_selection.account_switch()
            && let Some(installation_id) = context.installation_id
            && let Some(session_id) = header_str(headers, "session-id").map(str::to_owned)
        {
            let thread_id =
                header_str(headers, "thread-id").map_or_else(|| session_id.clone(), str::to_owned);
            let window_id = header_str(headers, "x-codex-window-id")
                .map_or_else(|| format!("{session_id}:0"), str::to_owned);
            let turn_id = context.turn_id.unwrap_or(context.request_id).to_owned();
            let mut turn_meta_obj = serde_json::Map::new();
            turn_meta_obj.insert(
                "installation_id".to_owned(),
                serde_json::Value::String(installation_id.to_owned()),
            );
            turn_meta_obj.insert(
                "session_id".to_owned(),
                serde_json::Value::String(session_id.clone()),
            );
            turn_meta_obj.insert(
                "thread_id".to_owned(),
                serde_json::Value::String(thread_id.clone()),
            );
            turn_meta_obj.insert(
                "turn_id".to_owned(),
                serde_json::Value::String(turn_id.clone()),
            );
            turn_meta_obj.insert(
                "window_id".to_owned(),
                serde_json::Value::String(window_id.clone()),
            );
            turn_meta_obj.insert("window_number".to_owned(), serde_json::json!(0));
            turn_meta_obj.insert(
                "request_kind".to_owned(),
                serde_json::Value::String("turn".to_owned()),
            );
            turn_meta_obj.insert(
                "history_initialization".to_owned(),
                serde_json::Value::String("new".to_owned()),
            );
            turn_meta_obj.insert(
                "root_turn_id".to_owned(),
                serde_json::Value::String(turn_id.clone()),
            );
            turn_meta_obj.insert(
                "thread_source".to_owned(),
                serde_json::Value::String("user".to_owned()),
            );
            if let Some(model) = body.get("model").and_then(serde_json::Value::as_str) {
                turn_meta_obj.insert(
                    "model".to_owned(),
                    serde_json::Value::String(model.to_owned()),
                );
            }
            if let Some(effort) = body
                .pointer("/reasoning/effort")
                .and_then(serde_json::Value::as_str)
            {
                turn_meta_obj.insert(
                    "reasoning_effort".to_owned(),
                    serde_json::Value::String(effort.to_owned()),
                );
            }
            let turn_meta_value = serde_json::Value::Object(turn_meta_obj);
            let encoded_turn_meta = super::request::serialize_ascii_turn_metadata(&turn_meta_value);
            if header_str(headers, "x-codex-turn-metadata").is_none()
                && let Some(encoded) = encoded_turn_meta.as_deref()
                && let Ok(header_val) = HeaderValue::from_str(encoded)
            {
                headers.insert("x-codex-turn-metadata", header_val);
            }
            if let Some(body_obj) = body.as_object_mut() {
                let metadata = body_obj
                    .entry("client_metadata".to_owned())
                    .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()));
                if let Some(meta_map) = metadata.as_object_mut() {
                    meta_map
                        .entry("session_id".to_owned())
                        .or_insert_with(|| serde_json::Value::String(session_id));
                    meta_map
                        .entry("thread_id".to_owned())
                        .or_insert_with(|| serde_json::Value::String(thread_id));
                    meta_map
                        .entry("turn_id".to_owned())
                        .or_insert_with(|| serde_json::Value::String(turn_id.clone()));
                    meta_map
                        .entry("root_turn_id".to_owned())
                        .or_insert_with(|| serde_json::Value::String(turn_id));
                    meta_map
                        .entry("x-codex-window-id".to_owned())
                        .or_insert_with(|| serde_json::Value::String(window_id));
                    if let Some(encoded) = encoded_turn_meta {
                        meta_map
                            .entry("x-codex-turn-metadata".to_owned())
                            .or_insert(serde_json::Value::String(encoded));
                    }
                }
            }
        }
        if self.protocol == OpenAiUpstreamProtocol::Codex
            && let Some(metadata) = body
                .get_mut("client_metadata")
                .and_then(serde_json::Value::as_object_mut)
        {
            metadata.insert(
                "originator".to_owned(),
                serde_json::Value::String(profile.originator.clone()),
            );
        }
        Ok(())
    }

    pub(super) fn append_middleware_headers(
        &self,
        headers: &mut HeaderMap,
    ) -> CodexClientResult<()> {
        let mut replaced = std::collections::HashSet::new();
        for header in &self.middleware_headers {
            let name = HeaderName::from_bytes(header.name().as_bytes())?;
            // 宿主画像和账号鉴权先形成基线；插件首次写入同名头时替换，随后保留多值
            if replaced.insert(name.clone()) {
                headers.remove(&name);
            }
            headers.append(name, HeaderValue::from_bytes(header.value())?);
        }
        Ok(())
    }
}

pub(super) fn append_passthrough_headers(
    headers: &mut HeaderMap,
    passthrough: &HeaderMap,
    codex_responses_only: bool,
) {
    for name in passthrough.keys() {
        // 身份与传输字段只由画像/正文生成；其余协议头保留原始多值字节
        if (codex_responses_only
            && (!is_codex_responses_context_header(name.as_str()) || headers.contains_key(name)))
            || is_managed_identity_header(name.as_str())
            || matches!(
                name.as_str(),
                "openai-beta"
                    | "accept"
                    | "content-type"
                    | "content-encoding"
                    | "x-codex-routing-hint"
                    | "x-codex-turn-id"
                    | X_OPENAI_INTERNAL_CODEX_RESPONSES_LITE_HEADER
            )
        {
            continue;
        }
        headers.remove(name);
        for value in passthrough.get_all(name) {
            headers.append(name.clone(), value.clone());
        }
    }
}

pub(super) fn insert_optional_header(
    headers: &mut HeaderMap,
    name: &'static str,
    value: Option<&str>,
) -> CodexClientResult<()> {
    let Some(value) = value else {
        return Ok(());
    };
    headers.insert(HeaderName::from_static(name), HeaderValue::from_str(value)?);
    Ok(())
}

/// 尽力投影客户端协议值；无法表示为 HTTP header 时保留正文并跳过投影
pub(super) fn insert_optional_protocol_header(
    headers: &mut HeaderMap,
    name: &'static str,
    value: Option<&str>,
) {
    let Some(value) = value.and_then(|value| HeaderValue::from_str(value).ok()) else {
        return;
    };
    headers.insert(HeaderName::from_static(name), value);
}

fn insert_routing_hint(headers: &mut HeaderMap, request: &CodexResponsesRequest) {
    if !headers.contains_key("x-codex-routing-hint") {
        let hint = match request.service_tier() {
            Some(tier) => format!("model={};tier={tier}", request.model()),
            None => format!("model={}", request.model()),
        };
        insert_optional_protocol_header(headers, "x-codex-routing-hint", Some(&hint));
    }
}

fn header_pairs(headers: &HeaderMap) -> Vec<(String, String)> {
    headers
        .iter()
        // tungstenite 的 opening serializer 只接受可 `to_str()` 的值；逐条跳过
        // 无法构造的头，不能让一个扩展头中断业务 payload
        .filter_map(|(name, value)| {
            value
                .to_str()
                .ok()
                .map(|value| (name.as_str().to_owned(), value.to_owned()))
        })
        .collect()
}

pub(crate) fn websocket_header_pairs(headers: &HeaderMap) -> Vec<(String, String)> {
    let mut pairs = header_pairs(headers);
    // WebSocket opening 的 HeaderMap 先由业务头构造，再被 tungstenite 插入协议头；
    // 这里复现官方 HeaderMap 交给 tungstenite 时的迭代顺序，最终序列化后的
    // 线级顺序由 fingerprint 测试锁定
    // 未知扩展头仍保持相对顺序
    pairs.sort_by_key(|(name, _)| websocket_header_order(name));
    pairs
}

fn websocket_header_order(name: &str) -> usize {
    const OFFICIAL_INSERTION_ORDER: &[&str] = &[
        "version",
        "x-codex-exclude-stream-fields",
        "x-codex-exclude",
        "x-codex-beta-features",
        "x-client-request-id",
        "session-id",
        "thread-id",
        "x-codex-window-id",
        "x-codex-turn-metadata",
        "x-codex-routing-hint",
        "openai-beta",
        "x-responsesapi-include-timing-metrics",
        "originator",
        "user-agent",
        "authorization",
        "chatgpt-account-id",
        "cookie",
    ];
    OFFICIAL_INSERTION_ORDER
        .iter()
        .position(|candidate| name.eq_ignore_ascii_case(candidate))
        .unwrap_or(OFFICIAL_INSERTION_ORDER.len())
}

fn header_str<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn resolve_http_session_anchor(
    headers: &HeaderMap,
    body: &serde_json::Value,
    derived_conversation: Option<&str>,
    fallback_request_id: &str,
) -> String {
    if let Some(existing) = header_str(headers, "session-id")
        .or_else(|| header_str(headers, "thread-id"))
        .or_else(|| {
            body.get("prompt_cache_key")
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty() && HeaderValue::from_str(value).is_ok())
        })
    {
        return existing.to_owned();
    }

    derived_conversation
        .unwrap_or(fallback_request_id)
        .to_owned()
}
