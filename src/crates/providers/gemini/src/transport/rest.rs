use std::time::Duration;

use ovload_core::{
    account::{AccountModelAccess, AccountModelAccessMode, OutboundProxy},
    error::{ProviderError, ProviderErrorKind},
    routing::UpstreamModelId,
    upstream::UpstreamSendState,
};
use serde::Deserialize;
use url::Url;

use crate::credential::{
    model::{DEFAULT_API_BASE_URL, GeminiCredentialEnvelope, parse_api_base_url},
    rpc::{RpcFailure, read_json},
};

use super::catalog::{GeminiCatalogModel, GeminiCatalogSnapshot};
use super::http2::GatewayHttp2Transport;
use super::proxy_connector::{ProxyConnectorError, resolve_public};

pub(crate) const API_KEY_HEADER: &str = "x-goog-api-key";
pub(crate) const REST_USER_AGENT: &str = "google-genai-sdk/1.0.0";

pub(crate) async fn account_client(
    transport: &GatewayHttp2Transport,
    credential: &GeminiCredentialEnvelope,
    proxy: Option<&OutboundProxy>,
) -> Result<reqwest::Client, ProviderError> {
    let error = |kind| ProviderError::new(kind, UpstreamSendState::NotSent);
    let url = models_url(credential).map_err(|_| error(ProviderErrorKind::InvalidRequest))?;
    let mut builder = transport
        .rest_client_builder(proxy)
        .map_err(|_| error(ProviderErrorKind::ProviderInfrastructureUnavailable))?;
    if proxy.is_none()
        && let Some(url::Host::Domain(host)) = url.host()
    {
        let port = url.port_or_known_default().unwrap_or(443);
        let addresses = tokio::time::timeout(Duration::from_secs(10), resolve_public(host, port))
            .await
            .map_err(|_| error(ProviderErrorKind::Timeout))?
            .map_err(|failure| match failure {
                ProxyConnectorError::PrivateIpBlocked => {
                    error(ProviderErrorKind::RequestPolicyDenied).with_retry_prohibited()
                }
                _ => error(ProviderErrorKind::Transport),
            })?;
        builder = builder.resolve_to_addrs(host, &addresses);
    }
    builder
        .build()
        .map_err(|_| error(ProviderErrorKind::ProviderInfrastructureUnavailable))
}

pub(crate) fn models_url(credential: &GeminiCredentialEnvelope) -> Result<Url, &'static str> {
    let mut url = parse_api_base_url(
        credential
            .base_url
            .as_deref()
            .unwrap_or(DEFAULT_API_BASE_URL),
    )?;
    url.path_segments_mut()
        .map_err(|_| "invalid Gemini base URL")?
        .push("models");
    Ok(url)
}

pub(crate) fn generation_url(
    credential: &GeminiCredentialEnvelope,
    model: &str,
    stream: bool,
) -> Result<Url, &'static str> {
    let method = if stream {
        "streamGenerateContent"
    } else {
        "generateContent"
    };
    let mut url = model_action_url(credential, model, method)?;
    if stream {
        url.query_pairs_mut().append_pair("alt", "sse");
    }
    Ok(url)
}

pub(crate) fn model_action_url(
    credential: &GeminiCredentialEnvelope,
    model: &str,
    action: &str,
) -> Result<Url, &'static str> {
    let mut url = models_url(credential)?;
    url.path_segments_mut()
        .map_err(|_| "invalid Gemini base URL")?
        .push(&format!("{model}:{action}"));
    Ok(url)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ModelsPage {
    #[serde(default)]
    models: Vec<RestModel>,
    next_page_token: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RestModel {
    name: String,
    display_name: Option<String>,
    #[serde(default)]
    supported_generation_methods: Vec<String>,
}

impl RestModel {
    fn into_catalog_model(self) -> Option<GeminiCatalogModel> {
        let id = self.name.strip_prefix("models/").unwrap_or(&self.name);
        if !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
            || UpstreamModelId::new(id).is_err()
            || (!self.supported_generation_methods.is_empty()
                && !self
                    .supported_generation_methods
                    .iter()
                    .any(|method| method == "generateContent"))
        {
            return None;
        }
        Some(GeminiCatalogModel {
            id: id.to_owned(),
            display_name: self
                .display_name
                .filter(|name| !name.trim().is_empty())
                .unwrap_or_else(|| id.to_owned()),
            family_display_name: None,
            pricing_parent: None,
            thinking_level: None,
            quota_group: None,
            text_generation: true,
            count_tokens: self.supported_generation_methods.is_empty()
                || self.supported_generation_methods.iter().any(|method| method == "countTokens"),
            image_generation: id.split('-').any(|part| part == "image"),
            model_enum: None,
            supports_thinking: false,
            max_output_tokens: None,
        })
    }
}

pub(crate) fn explicit_model(
    authentication_kind: &str,
    access: &AccountModelAccess,
    id: &str,
) -> Option<GeminiCatalogModel> {
    if authentication_kind != "api_key"
        || access.mode() != AccountModelAccessMode::Allowlist
        || !access.allows(id)
        || id.contains('/')
    {
        return None;
    }
    RestModel {
        name: id.to_owned(),
        display_name: None,
        supported_generation_methods: Vec::new(),
    }
    .into_catalog_model()
}

pub(crate) async fn fetch_catalog(
    client: &reqwest::Client,
    credential: &GeminiCredentialEnvelope,
) -> Result<GeminiCatalogSnapshot, RpcFailure> {
    const RPC: &str = "models.list";
    let url = models_url(credential).map_err(|_| RpcFailure::new(RPC, None, "invalid_base_url"))?;
    let key = credential
        .api_key_header()
        .map_err(|_| RpcFailure::new(RPC, None, "invalid_api_key"))?;
    let mut models = Vec::new();
    let mut token: Option<String> = None;
    for _ in 0..32 {
        let mut page_url = url.clone();
        if let Some(token) = &token {
            page_url.query_pairs_mut().append_pair("pageToken", token);
        }
        let (_, page): (_, ModelsPage) = match read_json(
            RPC,
            client
                .get(page_url)
                .header(http::header::USER_AGENT, REST_USER_AGENT)
                .header(API_KEY_HEADER, key.clone())
                .send()
                .await,
        )
        .await
        {
            Ok(page) => page,
            Err(failure) if token.is_none() && failure.decision_status() == Some(404) => {
                return Ok(GeminiCatalogSnapshot::default());
            }
            Err(failure) => return Err(failure),
        };
        models.extend(
            page.models
                .into_iter()
                .filter_map(RestModel::into_catalog_model),
        );
        token = page.next_page_token.filter(|token| !token.is_empty());
        if token.is_none() {
            return Ok(GeminiCatalogSnapshot::from_qualified_models(models));
        }
    }
    Err(RpcFailure::new(RPC, None, "catalog_page_limit"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn models_endpoint_preserves_normalized_rest_paths() {
        for (path, expected) in [
            ("", "/v1beta"),
            ("/", "/v1beta"),
            ("/v1", "/v1"),
            ("/v1beta/", "/v1beta"),
            ("/custom/proxy///", "/custom/proxy"),
            ("/models/", "/v1beta"),
            ("/v1/models/", "/v1"),
            ("/custom/proxy/models", "/custom/proxy"),
        ] {
            let credential = GeminiCredentialEnvelope::for_api_key(
                "test-key",
                &format!("https://relay.example{path}"),
            )
            .unwrap();
            assert_eq!(
                credential.base_url.as_deref().unwrap(),
                format!("https://relay.example{expected}"),
            );
            assert_eq!(
                models_url(&credential).unwrap().path(),
                format!("{expected}/models"),
            );
        }
    }

    #[test]
    fn relay_model_discovery_accepts_abbreviated_records() {
        for name in ["gemini-example", "models/gemini-example"] {
            let model: RestModel =
                serde_json::from_value(serde_json::json!({"name": name})).unwrap();
            assert_eq!(model.into_catalog_model().unwrap().id, "gemini-example");
        }
        let embedding: RestModel = serde_json::from_value(serde_json::json!({
            "name": "models/embedding", "supportedGenerationMethods": ["embedContent"]
        }))
        .unwrap();
        assert!(embedding.into_catalog_model().is_none());
        assert!(!REST_USER_AGENT.contains("ovload-gateway"));
    }

    #[test]
    fn discovery_only_admits_supported_token_counts() {
        use ovload_core::operation::OperationKind;

        for (methods, supports_count) in [
            (vec!["generateContent"], false),
            (vec!["generateContent", "countTokens"], true),
            (vec![], true),
        ] {
            let model = RestModel {
                name: "models/gemini-test".to_owned(),
                display_name: None,
                supported_generation_methods: methods.into_iter().map(str::to_owned).collect(),
            }.into_catalog_model().unwrap();
            let catalog = GeminiCatalogSnapshot::from_qualified_models(vec![model]);
            assert!(catalog.resolve_for_operation("gemini-test", None, OperationKind::Generate).is_some());
            assert_eq!(catalog.public_models()[0].operations.contains(&OperationKind::CountTokens), supports_count);
            assert_eq!(catalog.resolve_for_operation("gemini-test", None, OperationKind::CountTokens).is_some(), supports_count);
        }
    }

    #[test]
    fn rest_urls_preserve_base_path_and_keep_key_out_of_query() {
        let credential =
            GeminiCredentialEnvelope::for_api_key("test-key", "https://example.test/api/v1/")
                .unwrap();
        assert_eq!(
            models_url(&credential).unwrap().as_str(),
            "https://example.test/api/v1/models"
        );
        assert_eq!(
            generation_url(&credential, "gemini-2.5-pro", true)
                .unwrap()
                .as_str(),
            "https://example.test/api/v1/models/gemini-2.5-pro:streamGenerateContent?alt=sse"
        );
        assert_eq!(
            generation_url(&credential, "gemini-2.5-pro", false)
                .unwrap()
                .as_str(),
            "https://example.test/api/v1/models/gemini-2.5-pro:generateContent"
        );
        assert_eq!(
            model_action_url(&credential, "gemini-2.5-pro", "countTokens")
                .unwrap()
                .as_str(),
            "https://example.test/api/v1/models/gemini-2.5-pro:countTokens"
        );
        assert!(credential.api_key_header().unwrap().is_sensitive());
        assert!(parse_api_base_url("https://example.test/v1?key=test-key").is_err());
        for url in [
            "https://localhost./v1",
            "https://127.0.0.1/v1",
            "https://[::ffff:127.0.0.1]/v1",
        ] {
            assert!(parse_api_base_url(url).is_err());
        }
    }
}
