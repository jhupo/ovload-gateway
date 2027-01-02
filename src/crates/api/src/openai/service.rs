// Modified for Ovload on 2026-10-27: workspace integration.

//! OpenAI wire adapter 到 Core 执行用例的唯一映射

use std::net::IpAddr;
use std::sync::Arc;

use ovload_core::engine::authentication::ClientAuthenticationRequest;
use ovload_core::engine::continuation::PreviousResponseId;
use ovload_core::engine::execution::{
    AuthenticatedClient, ClientAuthenticationError, ClientTransport, ExecutionRequestMetadata,
    ExecutionService, PreparedExecutionRequest, PreparedRootExecution, StartProviderExecution,
    StartedExecution,
};
use ovload_core::error::{GatewayError, GatewayErrorKind};
use ovload_core::lifecycle::{ConnectionDraining, ConnectionGuard, ConnectionLifecycle};
use ovload_core::operation::{ImageRequestKind, Operation};
use ovload_core::routing::{
    ProviderCatalogUnavailable, ProviderKind, PublicModelDescriptor, PublicModelId, UpstreamModelId,
};
use uuid::Uuid;

use super::auth::ClientApiKeyAuthError;
use super::responses::{ContinuationIntent, DecodedResponsesRequest};

/// OpenAI HTTP/WS adapter 共享的 Core 与连接生命周期能力
#[derive(Clone)]
pub(crate) struct OpenAiService {
    execution: Arc<dyn ExecutionService>,
    lifecycle: Arc<dyn ConnectionLifecycle>,
}

impl OpenAiService {
    pub(crate) fn execution(&self) -> Arc<dyn ExecutionService> {
        Arc::clone(&self.execution)
    }

    #[must_use]
    pub(crate) const fn new(
        execution: Arc<dyn ExecutionService>,
        lifecycle: Arc<dyn ConnectionLifecycle>,
    ) -> Self {
        Self {
            execution,
            lifecycle,
        }
    }

    pub(crate) async fn authenticate(
        &self,
        request: ClientAuthenticationRequest,
    ) -> Result<AuthenticatedClient, ClientApiKeyAuthError> {
        self.execution
            .authenticate_request(request)
            .await
            .map_err(map_authentication_error)
    }

    pub(crate) async fn verify(
        &self,
        request: ClientAuthenticationRequest,
    ) -> Result<AuthenticatedClient, ClientApiKeyAuthError> {
        self.execution
            .verify_request(request)
            .await
            .map_err(map_authentication_error)
    }

    pub(crate) fn public_models(
        &self,
        client: &AuthenticatedClient,
        protocol: ovload_core::routing::PublicModelProtocol,
    ) -> Vec<String> {
        self.execution
            .public_models(client, protocol)
            .into_iter()
            .map(|model| model.as_str().to_owned())
            .collect()
    }

    pub(crate) async fn client_model_catalog(
        &self,
        client: &AuthenticatedClient,
        client_version: &str,
    ) -> Result<Vec<PublicModelDescriptor>, ProviderCatalogUnavailable> {
        self.execution
            .client_model_catalog(client, "codex", client_version)
            .await
    }

    pub(crate) fn contains_public_model(
        &self,
        client: &AuthenticatedClient,
        model: &PublicModelId,
    ) -> bool {
        self.execution.contains_public_model(client, model)
    }

    pub(crate) async fn start_prepared_response(
        &self,
        prepared: PreparedRootExecution,
        request: DecodedResponsesRequest,
        transport: ClientTransport,
        endpoint: &'static str,
    ) -> Result<StartedExecution, GatewayError> {
        self.start_prepared_protocol_response(prepared, request, transport, endpoint, "openai")
            .await
    }

    pub(crate) async fn start_prepared_protocol_response(
        &self,
        prepared: PreparedRootExecution,
        request: DecodedResponsesRequest,
        transport: ClientTransport,
        endpoint: &'static str,
        protocol: &'static str,
    ) -> Result<StartedExecution, GatewayError> {
        let (operation, metadata) = request.into_parts();
        let client_os = metadata.client_os.or_else(|| {
            prepared.extension_scope().request().and_then(|request| request.client_os)
        });
        let public_model = PublicModelId::from_client_wire(metadata.requested_model().to_owned())
            .map_err(|_| {
            GatewayError::new(
                GatewayErrorKind::ModelNotFound,
                "requested model was not found",
            )
        })?;
        let previous_response_id = match metadata.continuation() {
            ContinuationIntent::None => None,
            ContinuationIntent::PreviousResponseId(value) => {
                Some(PreviousResponseId::new(value.clone()))
            }
        };
        self.execution
            .start_prepared(
                prepared,
                PreparedExecutionRequest {
                    public_model,
                    operation,
                    metadata: ExecutionRequestMetadata {
                        client_os,
                        protocol: protocol.to_owned(),
                        endpoint: endpoint.to_owned(),
                        transport,
                        stream: metadata.stream(),
                        client_ip: metadata.client_ip(),
                        user_agent: metadata.user_agent().map(str::to_owned),
                        request_host: metadata.request_host().map(str::to_owned),
                        previous_response_id,
                    },
                },
            )
            .await
    }

    pub(crate) async fn start_prepared_provider_endpoint(
        &self,
        prepared: PreparedRootExecution,
        operation: Operation,
        upstream_model: Option<UpstreamModelId>,
        client_ip: Option<IpAddr>,
        user_agent: Option<String>,
        request_host: Option<String>,
        endpoint: String,
    ) -> Result<StartedExecution, GatewayError> {
        let metadata = ExecutionRequestMetadata {
            client_os: prepared.extension_scope().request().and_then(|request| request.client_os),
            protocol: "openai".to_owned(),
            endpoint,
            transport: ClientTransport::HttpJson,
            stream: false,
            client_ip,
            user_agent,
            request_host,
            previous_response_id: None,
        };
        if let Operation::GenerateImage(image) = &operation
            && image.kind() == ImageRequestKind::Generation
        {
            #[derive(serde::Deserialize)]
            struct ImageTarget {
                model: Option<String>,
            }
            let target: ImageTarget =
                serde_json::from_slice(image.payload().body()).map_err(|_| {
                    GatewayError::new(
                        GatewayErrorKind::InvalidRequest,
                        "invalid image generation request",
                    )
                })?;
            if let Some(model) = target.model {
                let public_model = PublicModelId::from_client_wire(model).map_err(|_| {
                    GatewayError::new(GatewayErrorKind::InvalidRequest, "invalid image model")
                })?;
                let client = prepared.client();
                let legacy = public_model.as_str().starts_with("gpt-image-")
                    || public_model.as_str().starts_with("dall-e-");
                if !legacy
                    || client
                        .snapshot()
                        .routes_image_model(&public_model, client.policy().account_scope())
                {
                    return self
                        .execution
                        .start_prepared(
                            prepared,
                            PreparedExecutionRequest {
                                public_model,
                                operation,
                                metadata,
                            },
                        )
                        .await;
                }
            }
        }
        let provider = ProviderKind::new("openai").map_err(|_| {
            GatewayError::new(
                GatewayErrorKind::Internal,
                "OpenAI provider identifier is invalid",
            )
        })?;
        self.execution
            .start_prepared_provider_endpoint(
                prepared,
                provider,
                upstream_model,
                operation,
                metadata,
            )
            .await
    }

    pub(crate) async fn start_bound_provider_endpoint(
        &self,
        request: StartProviderExecution,
    ) -> Result<StartedExecution, GatewayError> {
        self.execution.start_provider_endpoint(request).await
    }

    /// Live 语音 sideband 能力；组合未提供时协议层回退到稳定 501。
    #[must_use]
    pub(crate) fn live_gateway(&self) -> Option<Arc<dyn ovload_core::live::LiveGateway>> {
        self.execution.live_gateway()
    }

    pub(crate) fn try_register_connection(
        &self,
    ) -> Result<Box<dyn ConnectionGuard>, ConnectionDraining> {
        self.lifecycle.try_register()
    }

    #[must_use]
    pub(crate) fn lifecycle(&self) -> Arc<dyn ConnectionLifecycle> {
        Arc::clone(&self.lifecycle)
    }

    #[must_use]
    pub(crate) fn next_request_id(&self) -> String {
        format!("req_{}", Uuid::now_v7().simple())
    }
}

const fn map_authentication_error(error: ClientAuthenticationError) -> ClientApiKeyAuthError {
    match error {
        ClientAuthenticationError::InvalidKey => ClientApiKeyAuthError::InvalidKey,
        ClientAuthenticationError::SnapshotUnavailable => ClientApiKeyAuthError::RuntimeUnavailable,
        ClientAuthenticationError::ProviderUnavailable => ClientApiKeyAuthError::RuntimeUnavailable,
        ClientAuthenticationError::AuthorityUnavailable => {
            ClientApiKeyAuthError::RuntimeUnavailable
        }
    }
}
