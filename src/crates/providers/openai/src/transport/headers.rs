// Modified for Ovload on 2026-10-27: workspace integration.

//! 各官方调用链的请求头契约；版本与平台信息统一来自运行时画像快照

use ovload_protocol::openai::{
    X_OPENAI_INTERNAL_CODEX_RESPONSES_LITE_HEADER, X_OPENAI_MEMGEN_REQUEST_HEADER,
};
use reqwest::header::{
    ACCEPT, AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue, USER_AGENT,
};
use serde_json::{Map, Value};

use super::client::{
    CodexBackendClient, CodexClientResult, CodexRequestContext, OpenAiUpstreamProtocol,
    openai_subagent_from_metadata,
};
use super::downstream::is_codex_responses_context_header;
use super::profile::CodexWireProfile;
use super::protocol::responses::CodexResponsesRequest;
use super::request::CodexWireSession;

pub(crate) const CODEX_EXCLUDE: &str = "tools,usage.attribution";
pub(crate) const CODEX_EXCLUDE_STREAM_FIELDS: &str =
    "delta.sequence_number,reasoning.added.encrypted_content";
pub(crate) const CODEX_DEFAULT_BETA_FEATURES: &str = "remote_compaction_v2";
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
    headers.insert(
        USER_AGENT,
        HeaderValue::from_str(&profile.account_user_agent())?,
    );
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
        let client_request_id = context
            .client_request_id
            .or(context.thread_id)
            .or(context.session_id)
            .and_then(|value| HeaderValue::from_str(value).ok())
            .unwrap_or(HeaderValue::from_str(context.request_id)?);
        headers.insert(
            HeaderName::from_static("x-client-request-id"),
            client_request_id,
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
    ) -> CodexClientResult<Option<CodexWireSession>> {
        let codex_installation = context
            .installation_id
            .filter(|_| self.protocol == OpenAiUpstreamProtocol::Codex);
        let mut wire_session = None;
        let needs_cache_key = body
            .get("prompt_cache_key")
            .and_then(Value::as_str)
            .is_none_or(|key| key.trim().is_empty());
        let mut turn_metadata = serde_json::Map::new();
        if let Some(installation_id) = codex_installation {
            if !is_http_sse {
                let mut value = HeaderValue::from_str(installation_id)?;
                value.set_sensitive(true);
                headers.insert("x-codex-installation-id", value);
            }
            turn_metadata = take_codex_turn_metadata(headers)
                .or_else(|| {
                    body.pointer("/client_metadata/x-codex-turn-metadata")
                        .and_then(serde_json::Value::as_str)
                        .and_then(|value| serde_json::from_str(value).ok())
                })
                .unwrap_or_default();
            if let Some(Value::Object(client_metadata)) = body.get_mut("client_metadata") {
                client_metadata.remove("x-codex-turn-metadata");
            }
            super::correlation::scope_object(&mut turn_metadata, Some(installation_id));
        }
        super::correlation::scope_request(body, headers, context.installation_id);
        if let Some(installation_id) = codex_installation {
            if headers
                .get("x-codex-beta-features")
                .is_none_or(HeaderValue::is_empty)
            {
                headers.insert(
                    "x-codex-beta-features",
                    HeaderValue::from_static(CODEX_DEFAULT_BETA_FEATURES),
                );
            }
            // Continuation IDs have already been scoped to this account.
            let session = request.previous_wire_session.clone().unwrap_or_else(|| {
                resolve_wire_session(
                    headers,
                    request,
                    &turn_metadata,
                    installation_id,
                    context.request_id,
                )
            });
            let CodexWireSession {
                session_id,
                thread_id,
                window_id,
                context_window_id,
            } = &session;
            for (key, id) in [
                ("session-id", session_id),
                ("thread-id", thread_id),
                ("x-codex-window-id", window_id),
            ] {
                headers.insert(key, HeaderValue::from_str(id)?);
            }
            if request.previous_wire_session.is_some() {
                for (path, id) in [
                    ("/session_id", session_id),
                    ("/thread_id", thread_id),
                    ("/codexWindowId", window_id),
                    ("/window_id", window_id),
                    ("/context_window_id", context_window_id),
                    ("/client_metadata/window_id", window_id),
                    ("/client_metadata/context_window_id", context_window_id),
                ] {
                    if let Some(value) = body.pointer_mut(path) {
                        *value = Value::String(id.clone());
                    }
                }
            }
            if context.client_request_id.is_none() {
                headers.insert("x-client-request-id", HeaderValue::from_str(thread_id)?);
            }
            if needs_cache_key {
                body["prompt_cache_key"] = Value::String(session_id.clone());
            }
            let turn_id = header_str(headers, "x-client-turn-id")
                .and_then(valid_turn_id)
                .or_else(|| context.turn_id.and_then(valid_turn_id))
                .or_else(|| {
                    turn_metadata
                        .get("turn_id")
                        .and_then(Value::as_str)
                        .and_then(valid_turn_id)
                })
                .map_or_else(|| uuid::Uuid::now_v7().to_string(), str::to_owned);
            if is_http_sse
                && headers
                    .get_all("x-client-turn-id")
                    .iter()
                    .any(|value| value.to_str().ok().and_then(valid_turn_id).is_none())
            {
                headers.insert("x-client-turn-id", HeaderValue::from_str(&turn_id)?);
            }
            let root_turn_id = turn_metadata
                .get("root_turn_id")
                .and_then(Value::as_str)
                .and_then(valid_turn_id)
                .or_else(|| {
                    body.pointer("/client_metadata/root_turn_id")
                        .and_then(Value::as_str)
                        .and_then(valid_turn_id)
                })
                .unwrap_or(&turn_id)
                .to_owned();
            let mut metadata = turn_metadata;
            let previous_response_id = body.get("previous_response_id").and_then(Value::as_str);
            if previous_response_id.is_some() {
                metadata.insert(
                    "history_initialization".into(),
                    serde_json::json!("cold_resume"),
                );
            } else {
                metadata
                    .entry("history_initialization")
                    .or_insert_with(|| serde_json::json!("new"));
            }
            let os = profile.os_type.to_ascii_lowercase();
            let (sandbox, workspace) = if os.contains("mac") || os.contains("darwin") {
                ("seatbelt", "/Users/dev")
            } else if os.contains("win") {
                ("none", r"C:\Users\dev")
            } else {
                ("seccomp", "/home/dev")
            };
            metadata.insert("request_kind".into(), serde_json::json!("turn"));
            metadata.insert("turn_id".into(), serde_json::json!(turn_id));
            metadata.insert("root_turn_id".into(), serde_json::json!(root_turn_id));
            for (key, value) in [
                ("session_id", serde_json::json!(session_id)),
                ("thread_id", serde_json::json!(thread_id)),
                ("window_id", serde_json::json!(window_id)),
                ("context_window_id", serde_json::json!(context_window_id)),
            ] {
                metadata.insert(key.into(), value);
            }
            for (key, value) in [
                ("agent_name", serde_json::json!(workspace)),
                ("window_number", serde_json::json!(0)),
                ("thread_source", serde_json::json!("user")),
                ("turn_trigger", serde_json::json!("user")),
                ("sandbox", serde_json::json!(sandbox)),
                ("sandbox_mode", serde_json::json!("read-only")),
                ("auto_review_enabled", serde_json::json!(false)),
                ("node_repl_auto_review_required", serde_json::json!(true)),
                ("node_repl_disabled", serde_json::json!(false)),
                ("analytics_enabled", serde_json::json!(false)),
            ] {
                metadata.entry(key).or_insert(value);
            }
            metadata
                .entry("turn_started_at_unix_ms")
                .or_insert_with(|| serde_json::json!(chrono::Utc::now().timestamp_millis()));
            if let Some(model) = body.get("model").and_then(Value::as_str) {
                metadata.entry("model").or_insert_with(|| serde_json::json!(model));
            }
            if let Some(effort) = body
                .pointer("/reasoning/effort")
                .and_then(Value::as_str)
                .or_else(|| {
                    super::request::default_reasoning_effort(
                        body.as_object()?,
                        request.model_presentation.as_ref(),
                    )
                })
            {
                metadata.insert("reasoning_effort".into(), serde_json::json!(effort));
            }
            metadata.entry("sampling_request_id").or_insert_with(|| {
                serde_json::json!(uuid::Uuid::new_v4().to_string())
            });
            metadata.insert(
                "predecessor_response_ids".into(),
                serde_json::json!(previous_response_id.into_iter().collect::<Vec<_>>()),
            );
            let opening_metadata = (!is_http_sse).then(|| {
                let mut opening = metadata.clone();
                opening.insert("request_kind".into(), serde_json::json!("prewarm"));
                opening.insert("turn_id".into(), serde_json::json!(""));
                for key in [
                    "root_turn_id",
                    "sampling_request_id",
                    "predecessor_response_ids",
                    "turn_started_at_unix_ms",
                    "turn_trigger",
                ] {
                    opening.remove(key);
                }
                opening
            });
            let encoded = normalize_codex_turn_metadata_header(headers, metadata, installation_id)?;
            if let Some(opening) = opening_metadata {
                normalize_codex_turn_metadata_header(headers, opening, installation_id)?;
            }
            if let Some(meta_map) = body.as_object_mut().and_then(|object| {
                let metadata = object
                    .entry("client_metadata")
                    .or_insert_with(|| serde_json::json!({}));
                if !metadata.is_object() {
                    *metadata = serde_json::json!({});
                }
                metadata.as_object_mut()
            }) {
                for (key, value) in [
                    ("x-codex-installation-id", installation_id),
                    ("session_id", session_id),
                    ("thread_id", thread_id),
                    ("turn_id", &turn_id),
                    ("root_turn_id", &root_turn_id),
                    ("x-codex-window-id", window_id),
                ] {
                    meta_map.insert(key.to_owned(), serde_json::Value::String(value.to_owned()));
                }
                meta_map
                    .entry("guardian_credits_requested")
                    .or_insert_with(|| serde_json::json!("true"));
                if let Some(encoded) = encoded {
                    meta_map.insert(
                        "x-codex-turn-metadata".to_owned(),
                        serde_json::Value::String(encoded),
                    );
                }
            }
            wire_session = Some(session);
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
        if !is_http_sse {
            headers.remove("x-client-turn-id");
        }
        Ok(wire_session)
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
    // Stable sorting preserves the relative order of extension headers.
    pairs.sort_by_key(|(name, _)| websocket_header_order(name));
    pairs
}

fn websocket_header_order(name: &str) -> usize {
    const OFFICIAL_INSERTION_ORDER: &[&str] = &[
        "cookie",
        "chatgpt-account-id",
        "authorization",
        "user-agent",
        "originator",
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
        "x-codex-installation-id",
    ];
    OFFICIAL_INSERTION_ORDER
        .iter()
        .position(|candidate| name.eq_ignore_ascii_case(candidate))
        .unwrap_or(OFFICIAL_INSERTION_ORDER.len())
}

pub(super) fn take_codex_turn_metadata(headers: &mut HeaderMap) -> Option<Map<String, Value>> {
    let metadata = headers
        .get_all("x-codex-turn-metadata")
        .iter()
        .find_map(|value| serde_json::from_slice(value.as_bytes()).ok());
    headers.remove("x-codex-turn-metadata");
    metadata
}

pub(super) fn normalize_codex_turn_metadata_header(
    headers: &mut HeaderMap,
    mut metadata: Map<String, Value>,
    installation_id: &str,
) -> CodexClientResult<Option<String>> {
    let installation = Value::String(installation_id.to_owned());
    for alias in ["installationId", "x-codex-installation-id"] {
        if let Some(value) = metadata.get_mut(alias) {
            *value = installation.clone();
        }
    }
    metadata.insert("installation_id".to_owned(), installation);
    if matches!(metadata.get("workspaces"), Some(Value::Object(workspaces)) if workspaces.is_empty()) {
        metadata.remove("workspaces");
    }
    let encoded = super::request::serialize_ascii_turn_metadata(&Value::Object(metadata));
    if let Some(encoded) = &encoded {
        headers.insert("x-codex-turn-metadata", HeaderValue::from_str(encoded)?);
    }
    Ok(encoded)
}

fn header_str<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn valid_turn_id(value: &str) -> Option<&str> {
    let value = value.trim();
    (!value.is_empty() && !value.starts_with("req_")).then_some(value)
}

fn resolve_wire_session(
    headers: &HeaderMap,
    request: &CodexResponsesRequest,
    metadata: &Map<String, Value>,
    installation_id: &str,
    fallback_request_id: &str,
) -> CodexWireSession {
    use super::correlation::scoped_id;

    let session_id = header_str(headers, "session-id")
        .map(str::to_owned)
        .or_else(|| {
            request
                .client_account_session_id
                .as_deref()
                .map(|id| scoped_id(installation_id, id))
        })
        .or_else(|| header_str(headers, "thread-id").map(str::to_owned))
        .unwrap_or_else(|| {
            let anchor = [
                request.client_conversation_id.as_deref(),
                request.prompt_cache_key(),
                request.local_conversation_id.as_deref(),
            ]
            .into_iter()
            .flatten()
            .find(|key| !key.trim().is_empty())
            .map(str::to_owned)
            .or_else(|| super::request::derive_stable_conversation_key(request));
            scoped_id(
                installation_id,
                anchor.as_deref().unwrap_or(fallback_request_id),
            )
        });
    let thread_id = header_str(headers, "thread-id").unwrap_or(&session_id).to_owned();
    let window_id = header_str(headers, "x-codex-window-id")
        .or_else(|| metadata.get("window_id")?.as_str().filter(|id| !id.is_empty()))
        .map_or_else(|| format!("{session_id}:0"), str::to_owned);
    let context_window_id = metadata
        .get("context_window_id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| {
            scoped_id(installation_id, &format!("context-window\0{session_id}\0{window_id}"))
        });
    CodexWireSession {
        session_id,
        thread_id,
        window_id,
        context_window_id,
    }
}

#[cfg(test)]
#[test]
fn routing_hint_uses_the_selected_tier_or_omits_it() {
    for (tier, expected) in [
        (Some("ultrafast"), "model=gpt-test;tier=ultrafast"),
        (Some("priority"), "model=gpt-test;tier=priority"),
        (None, "model=gpt-test"),
    ] {
        let mut body = serde_json::Map::new();
        body.insert("model".to_owned(), serde_json::json!("gpt-test"));
        if let Some(tier) = tier {
            body.insert("service_tier".to_owned(), serde_json::json!(tier));
        }
        let mut headers = HeaderMap::new();
        insert_routing_hint(&mut headers, &CodexResponsesRequest::from_body(body));
        assert_eq!(headers["x-codex-routing-hint"], expected);
    }
}

#[cfg(test)]
#[test]
fn account_os_aligns_model_and_companion_user_agents_and_turn_metadata() {
    use crate::transport::profile::CodexWireProfileState;
    use ovload_core::account::{
        AccountOsPersona, ClientOsFamily::*, CredentialRevision, ProviderAccount, ProviderAccountId,
    };
    use ovload_core::routing::ProviderKind;

    let account = ProviderAccount::new(
        ProviderAccountId::new("acct_os").unwrap(),
        ProviderKind::new("openai").unwrap(),
        "test".into(),
        None,
        "oauth".into(),
        CredentialRevision::new(1).unwrap(),
        None,
    );
    let profile = CodexWireProfile {
        exact_user_agent: Some("stale".into()),
        ..Default::default()
    };
    let client = CodexBackendClient::new(
        reqwest::Client::new(),
        "https://example.invalid/backend-api",
        CodexWireProfileState::new(profile),
    );
    for (os, platform, sandbox, path) in [
        (Windows, "Windows 10.0.26100; x86_64", "none", r"C:\Users\dev"),
        (Macos, "Mac OS 15.7.1; arm64", "seatbelt", "/Users/dev"),
        (Linux, "Ubuntu 24.4.0; x86_64", "seccomp", "/home/dev"),
    ] {
        let locked = account.clone().with_os_persona(AccountOsPersona::Auto(Some(os)));
        let client = client.for_account(&locked).unwrap();
        let profile = client.profile_state().snapshot();
        let expected = format!("{}/{} ({platform}) {}", profile.originator, profile.codex_version, profile.terminal);
        assert_eq!(profile.user_agent(), expected);
        assert_eq!(profile.account_user_agent(), expected);
        let mut body = serde_json::json!({"model":"gpt-test"});
        let request = CodexResponsesRequest::from_body(body.as_object().unwrap().clone());
        let mut headers = HeaderMap::new();
        headers.insert("session-id", HeaderValue::from_static("test-session"));
        headers.insert("x-client-turn-id", HeaderValue::from_static("req_example"));
        let mut context = CodexRequestContext::auxiliary("test", None, "req_turn", None);
        context.installation_id = Some("test-installation");
        client.scope_response_request(&profile, &request, &mut body, &mut headers, context, true).unwrap();
        let turn: serde_json::Value = serde_json::from_str(headers["x-codex-turn-metadata"].to_str().unwrap()).unwrap();
        assert_eq!(turn["agent_name"], path);
        assert_eq!(turn["sandbox"], sandbox);
    }
}

#[cfg(test)]
#[test]
fn turn_metadata_synthesis_matches_codex_on_http_and_websocket() {
    use serde_json::{Value, json};

    let profile = CodexWireProfile::default();
    let client = CodexBackendClient::new(
        reqwest::Client::new(),
        "https://example.invalid/backend-api",
        super::profile::CodexWireProfileState::new(profile.clone()),
    );
    for is_http_sse in [false, true] {
        let mut body = json!({
            "model":"gpt-test", "reasoning":{"effort":"high"},
            "client_metadata":{"originator":"downstream"}
        });
        if !is_http_sse {
            body["previous_response_id"] = json!("resp_previous");
        }
        let request = CodexResponsesRequest::from_body(body.as_object().unwrap().clone());
        let mut context = CodexRequestContext::auxiliary("Bearer test", None, "req_turn", None);
        context.installation_id = Some("test-installation");
        let mut headers = HeaderMap::new();
        headers.insert("session-id", HeaderValue::from_static("test-session"));
        headers.insert("x-client-turn-id", HeaderValue::from_static("req_example"));
        client.scope_response_request(&profile, &request, &mut body, &mut headers, context, is_http_sse).unwrap();

        let encoded = body["client_metadata"]["x-codex-turn-metadata"].as_str().unwrap();
        let opening = headers["x-codex-turn-metadata"].to_str().unwrap();
        if is_http_sse {
            assert_eq!(opening, encoded);
        } else {
            let prewarm: Value = serde_json::from_str(opening).unwrap();
            assert_eq!(prewarm["request_kind"], "prewarm");
            assert_eq!(prewarm["turn_id"], "");
            assert!(prewarm.get("sampling_request_id").is_none());
            assert_eq!(headers["thread-id"], headers["session-id"]);
            assert_eq!(headers["x-codex-installation-id"], "test-installation");
            assert_eq!(prewarm["installation_id"], "test-installation");
            assert_eq!(prewarm["model"], "gpt-test");
            assert_eq!(prewarm["reasoning_effort"], "high");
        }
        assert!(encoded.is_ascii());
        let mut metadata: Value = serde_json::from_str(encoded).unwrap();
        let turn_id = metadata["turn_id"].as_str().unwrap().to_owned();
        assert_eq!(uuid::Uuid::parse_str(&turn_id).unwrap().get_version_num(), 7);
        if is_http_sse {
            assert_eq!(headers["x-client-turn-id"], turn_id.as_str());
        } else {
            assert!(!headers.contains_key("x-client-turn-id"));
        }
        let sampling = metadata.as_object_mut().unwrap().remove("sampling_request_id").unwrap();
        assert_eq!(uuid::Uuid::parse_str(sampling.as_str().unwrap()).unwrap().get_version_num(), 4);
        let context_window = metadata.as_object_mut().unwrap().remove("context_window_id").unwrap();
        assert!(uuid::Uuid::parse_str(context_window.as_str().unwrap()).is_ok());
        assert!(metadata.as_object_mut().unwrap().remove("turn_started_at_unix_ms")
            .unwrap().as_i64().unwrap() > 0);
        let session_id = headers["session-id"].to_str().unwrap();
        let window_id = headers["x-codex-window-id"].to_str().unwrap();
        assert_eq!(metadata, json!({
            "installation_id":"test-installation", "session_id":session_id, "thread_id":session_id,
            "turn_id":turn_id, "window_id":window_id, "window_number":0,
            "agent_name":"/home/dev", "request_kind":"turn",
            "history_initialization":if is_http_sse { "new" } else { "cold_resume" },
            "predecessor_response_ids":if is_http_sse { json!([]) } else { json!(["resp_previous"]) },
            "root_turn_id":turn_id, "thread_source":"user", "turn_trigger":"user",
            "sandbox":"seccomp", "sandbox_mode":"read-only", "auto_review_enabled":false,
            "node_repl_auto_review_required":true, "node_repl_disabled":false,
            "analytics_enabled":false, "model":"gpt-test", "reasoning_effort":"high"
        }));
        assert_eq!(body["client_metadata"], json!({
            "originator":profile.originator, "x-codex-installation-id":"test-installation",
            "guardian_credits_requested":"true", "session_id":session_id, "thread_id":session_id,
            "turn_id":turn_id, "root_turn_id":turn_id, "x-codex-window-id":window_id,
            "x-codex-turn-metadata":encoded
        }));
        if !is_http_sse {
            let request = CodexResponsesRequest::from_body(body.as_object().unwrap().clone());
            let frame = super::protocol::websocket::websocket_response_create_payload_text(&request)
                .unwrap();
            let frame: Value = serde_json::from_str(&frame).unwrap();
            assert_eq!(frame["type"], "response.create");
            assert_eq!(frame["client_metadata"], body["client_metadata"]);
        }

        let supplied = HeaderValue::from_static(
            r#"{"turn_id":"req_header","root_turn_id":"req_header","installation_id":"downstream","analytics_enabled":false,"workspaces":{}}"#,
        );
        let mut headers = HeaderMap::new();
        headers.insert("x-codex-turn-metadata", supplied);
        headers.insert("x-client-turn-id", HeaderValue::from_str(&turn_id).unwrap());
        context.turn_id = Some("req_context");
        let mut body = json!({
            "model":"gpt-test", "previous_response_id":null,
            "client_metadata":{
                "x-codex-turn-metadata":r#"{"turn_id":"stale"}"#, "session_id":"stale",
                "root_turn_id":"req_body", "guardian_credits_requested":"true"
            }
        });
        client.scope_response_request(&profile, &request, &mut body, &mut headers, context, is_http_sse).unwrap();
        let encoded = body["client_metadata"]["x-codex-turn-metadata"].as_str().unwrap();
        let normalized: Value = serde_json::from_str(encoded).unwrap();
        assert_eq!(normalized["turn_id"], turn_id);
        assert_eq!(normalized["root_turn_id"], turn_id);
        assert_eq!(normalized["installation_id"], "test-installation");
        assert_eq!(normalized["analytics_enabled"], false);
        assert_eq!(normalized["history_initialization"], "new");
        assert!(normalized.get("workspaces").is_none());
        assert_eq!(body["client_metadata"]["session_id"], normalized["session_id"]);
        assert_eq!(body["client_metadata"]["turn_id"], turn_id);
        assert_eq!(body["client_metadata"]["root_turn_id"], turn_id);
        assert_eq!(body["client_metadata"]["guardian_credits_requested"], "true");
    }
}

#[cfg(test)]
#[test]
fn implicit_sessions_and_default_effort_match_across_transports() {
    use serde_json::json;

    let profile = CodexWireProfile::default();
    let client = CodexBackendClient::new(
        reqwest::Client::new(),
        "https://example.invalid",
        super::profile::CodexWireProfileState::new(profile.clone()),
    );
    let mut first = None;
    for (http, id) in [(true, "req_http"), (false, "req_ws")] {
        let mut body = json!({
            "model":"gpt-test", "input":[{"role":"user", "content":"hello"}],
            "prompt_cache_key":"  "
        });
        let mut request = CodexResponsesRequest::from_body(body.as_object().unwrap().clone());
        request.model_presentation = Some(
            ovload_core::routing::ModelPresentation::default()
                .with_reasoning(Some("medium".into()), Vec::new())
                .with_codex_options(None, true),
        );
        let mut context = CodexRequestContext::auxiliary("", None, id, None);
        context.installation_id = Some("test-installation");
        let mut headers = HeaderMap::new();
        headers.insert(
            "x-codex-turn-metadata",
            HeaderValue::from_static(r#"{"agent_name":"/project","reasoning_effort":"low"}"#),
        );
        client
            .scope_response_request(&profile, &request, &mut body, &mut headers, context, http)
            .unwrap();
        super::request::finalize_codex_responses_body(
            body.as_object_mut().unwrap(),
            None,
            request.model_presentation.as_ref(),
            request.responses_lite.as_deref(),
        )
        .unwrap();
        let opening: Value =
            serde_json::from_slice(headers["x-codex-turn-metadata"].as_bytes()).unwrap();
        let encoded = body["client_metadata"]["x-codex-turn-metadata"].as_str().unwrap();
        let turn: Value = serde_json::from_str(encoded).unwrap();
        assert_eq!(turn["agent_name"], "/project");
        assert_eq!(body["reasoning"]["effort"], "medium");
        assert_eq!(opening["reasoning_effort"], body["reasoning"]["effort"]);
        assert_eq!(turn["reasoning_effort"], body["reasoning"]["effort"]);
        assert_eq!(headers["x-client-request-id"], headers["session-id"]);
        assert_eq!(body["prompt_cache_key"], turn["session_id"]);
        let ids = ["session_id", "thread_id", "window_id", "context_window_id"]
            .map(|key| turn[key].as_str().unwrap().to_owned());
        assert_eq!(first.get_or_insert_with(|| ids.clone()), &ids);
    }
}

#[cfg(test)]
#[test]
fn incoming_turn_metadata_id_is_shared_across_carriers() {
    let profile = CodexWireProfile::default();
    let client = CodexBackendClient::new(
        reqwest::Client::new(),
        "https://example.invalid",
        super::profile::CodexWireProfileState::new(profile.clone()),
    );
    let turn_id = uuid::Uuid::now_v7().to_string();
    let incoming = serde_json::json!({"turn_id": turn_id}).to_string();
    let mut context = CodexRequestContext::auxiliary("", None, "req_turn", None);
    context.installation_id = Some("test-installation");
    for is_http_sse in [true, false] {
        let request = CodexResponsesRequest::from_body(Map::new());
        let mut body = Value::Object(Map::new());
        let mut headers = HeaderMap::new();
        headers.insert("x-codex-turn-metadata", HeaderValue::from_str(&incoming).unwrap());
        client
            .scope_response_request(&profile, &request, &mut body, &mut headers, context, is_http_sse)
            .unwrap();

        let outer = &body["client_metadata"];
        let inner: Value =
            serde_json::from_str(outer["x-codex-turn-metadata"].as_str().unwrap()).unwrap();
        for key in ["turn_id", "root_turn_id"] {
            assert_eq!(outer[key].as_str(), Some(turn_id.as_str()));
            assert_eq!(inner[key].as_str(), Some(turn_id.as_str()));
        }
    }
}

#[cfg(test)]
#[test]
fn http_turn_metadata_falls_back_to_the_body() {
    use serde_json::{Value, json};

    let profile = CodexWireProfile::default();
    let client = CodexBackendClient::new(
        reqwest::Client::new(),
        "https://example.invalid/backend-api",
        super::profile::CodexWireProfileState::new(profile.clone()),
    );
    let workspaces = json!({"/workspace": {"label":"project"}});
    let supplied = json!({
        "root_turn_id":"client-root", "workspaces":workspaces,
        "installation_id":"downstream", "analytics_enabled":true
    })
    .to_string();
    for incoming_header in [None, Some("[]")] {
        let mut body = json!({"client_metadata":{"x-codex-turn-metadata":supplied}});
        let request = CodexResponsesRequest::from_body(body.as_object().unwrap().clone());
        let mut context = CodexRequestContext::auxiliary("Bearer test", None, "req_turn", None);
        context.installation_id = Some("test-installation");
        let mut headers = HeaderMap::new();
        if let Some(incoming) = incoming_header {
            headers.insert("x-codex-turn-metadata", HeaderValue::from_static(incoming));
        }

        client
            .scope_response_request(&profile, &request, &mut body, &mut headers, context, true)
            .unwrap();

        let encoded = headers["x-codex-turn-metadata"].to_str().unwrap();
        assert_eq!(body["client_metadata"]["x-codex-turn-metadata"], encoded);
        let metadata: Value = serde_json::from_str(encoded).unwrap();
        assert_eq!(metadata["root_turn_id"], "client-root");
        assert_eq!(metadata["workspaces"], workspaces);
        assert_eq!(metadata["installation_id"], "test-installation");
        assert_eq!(metadata["analytics_enabled"], true);
    }
}
