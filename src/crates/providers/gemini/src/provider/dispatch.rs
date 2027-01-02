//! Account-bound Gemini inference, failover and upstream response observations.

use std::collections::BTreeSet;
use std::io::{self, Write};
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use async_compression::tokio::bufread::GzipDecoder;
use bytes::Bytes;
use flate2::{Compression, write::GzEncoder};
use futures::{Stream, StreamExt, TryStreamExt};
use ovload_core::{
    account::{AccountErrorReason, AccountHistorySnapshot, AccountStateChange, CredentialState, ProviderAccount},
    engine::{
        AttemptContext,
        execution::ClientTransport,
        middleware::MiddlewareHeader,
        provider::{ProviderCallMetadata, ProviderStream},
    },
    error::{ProviderError, ProviderErrorKind},
    event::{
        ContentItem, ContentKind, FinishReason, GatewayEvent, ProtocolWireEvent, ProviderEvent,
        ProviderResponseObservation, ProviderResponseTimings, ReasoningDelta, ResponseMeta,
        TextDelta, ToolCallDelta, UpstreamHttpVersion,
    },
    operation::Operation,
    provider_ports::{GeminiAccountMetadataRecord, ProviderCooldown, ProviderScopedCooldown},
    routing::UpstreamModelId,
    upstream::{OpaqueUpstreamValue, UpstreamSendState, UpstreamTransport},
};
use ovload_protocol::gemini::{
    BoundedGenerateContentStreamDecoder, DecodedGeminiChunk, GeminiStreamPart,
    GenerateContentPayload, ProtocolGeminiError, StreamTerminalUsage, messages, responses,
};
use ovload_protocol::openai::sse::SseEventDecoder;
use serde_json::{Map, Value};
use tokio_util::io::{ReaderStream, StreamReader};

use crate::credential::onboarding::resolve_or_onboard_project;
use crate::credential::rpc::{RpcFailure, logical_source, response_failure};
use crate::credential::scheduler::SelectedGeminiAccount;
use crate::transport::billing::{billing_breakdown_with_override, usage_from_metadata};
use crate::transport::envelope::{
    apply_quota_project_header, build_transient_send_headers_with_ua, encode_content,
    rewrite_request,
};
use crate::transport::error_classification::{
    GeminiFailureDisposition, classify_rest_failure, classify_upstream_failure,
};
use crate::transport::http2::{EndpointOrigin, H2DispatchError, H2PoolKey};
use crate::transport::rest::{API_KEY_HEADER, REST_USER_AGENT, generation_url, model_action_url};
use crate::transport::signature::SignatureScope;
use secrecy::ExposeSecret;

use super::GeminiProvider;

struct UpstreamBodyStream(Pin<Box<dyn Stream<Item = io::Result<Bytes>> + Send>>);

impl UpstreamBodyStream {
    fn h2(mut recv: h2::RecvStream) -> Self {
        Self(Box::pin(async_stream::try_stream! {
            while let Some(chunk) = recv.data().await {
                let chunk = chunk.map_err(io::Error::other)?;
                let _ = recv.flow_control().release_capacity(chunk.len());
                yield chunk;
            }
        }))
    }

    fn reqwest(response: reqwest::Response) -> Self {
        Self(Box::pin(response.bytes_stream().map_err(io::Error::other)))
    }

    fn decode_gzip(self, gzip: bool) -> Self {
        if !gzip {
            return self;
        }
        let mut decoder = GzipDecoder::new(StreamReader::new(self.0));
        decoder.multiple_members(true);
        Self(Box::pin(ReaderStream::new(decoder)))
    }

    async fn next_chunk(&mut self) -> Option<Result<Bytes, ProviderError>> {
        self.0.next().await.map(|chunk| {
            chunk.map_err(|_| {
                ProviderError::new(ProviderErrorKind::Transport, UpstreamSendState::Sent)
            })
        })
    }

    async fn collect_error_bytes(&mut self, limit: usize) -> Result<Vec<u8>, Vec<u8>> {
        let mut buf = Vec::new();
        let read = async {
            while let Some(chunk) = self.next_chunk().await {
                let chunk = chunk.map_err(|_| ())?;
                if buf.len().saturating_add(chunk.len()) > limit {
                    return Err(());
                }
                buf.extend_from_slice(&chunk);
            }
            Ok(())
        };
        match tokio::time::timeout(Duration::from_secs(5), read).await {
            Ok(Ok(())) => Ok(buf),
            Ok(Err(())) | Err(_) => Err(buf),
        }
    }
}

fn gzip_body(body: &[u8]) -> io::Result<Bytes> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(body)?;
    encoder.finish().map(Bytes::from)
}

fn is_gzip(headers: &http::HeaderMap) -> bool {
    headers
        .get(http::header::CONTENT_ENCODING)
        .is_some_and(|encoding| encoding.as_bytes().eq_ignore_ascii_case(b"gzip"))
}

/// Build a lazy attempt stream without starting network or background work.
pub fn stream_attempt(
    provider: Arc<GeminiProvider>,
    selected: Arc<SelectedGeminiAccount>,
    candidate_model: Option<UpstreamModelId>,
    model: UpstreamModelId,
    context: AttemptContext,
    operation: Operation,
    middleware_headers: Vec<MiddlewareHeader>,
) -> Result<ProviderStream, ProviderError> {
    let transport = UpstreamTransport::new("http").map_err(|_| {
        ProviderError::new(ProviderErrorKind::Protocol, UpstreamSendState::NotSent)
    })?;
    let metadata = match candidate_model {
        Some(candidate_model) => ProviderCallMetadata::new(
            provider.kind().clone(),
            candidate_model,
            selected.account.id().clone(),
            transport,
        ),
        None => ProviderCallMetadata::for_provider_endpoint(
            provider.kind().clone(),
            selected.account.id().clone(),
            transport,
        ),
    }
    .with_account_snapshot(Some(AccountHistorySnapshot::from_account(&selected.account)));
    let lease = Arc::clone(&selected);
    let feedback = provider.ports().account_feedback();
    let events = async_stream::try_stream! {
        let started_at = Instant::now();
        let count_tokens = matches!(&operation, Operation::CountTokens(_));
        let rpc = if count_tokens { "countTokens" } else { "streamGenerateContent" };
        let (mut active_account, mut active_envelope) = provider
            .refresh_attempt_credential(
                selected.account.clone(), false, allows_state_mutation(&selected.account, &context),
            ).await?;
        let validate_account_scope = |account: &ovload_core::account::ProviderAccount, revision| {
            if account.revision() != revision
                || (!context.is_diagnostic_required_account() && (!account.enabled() || !account.model_access().allows(model.as_str())
                    || !matches!(account.credential_state(), ovload_core::account::CredentialState::Ready | ovload_core::account::CredentialState::Unknown)))
            {
                return Err(ProviderError::new(ProviderErrorKind::NoEligibleAccount, UpstreamSendState::NotSent));
            }
            Ok(())
        };
        validate_account_scope(&active_account, active_account.revision())?;

        let operation_kind = operation.kind();
        let image_request = matches!(&operation, Operation::GenerateImage(_));
        let requested_effort = extract_requested_effort(&operation)?;
        let resolve_model = |account: &ovload_core::account::ProviderAccount| {
            provider.catalog_cooldown_scope(account, &model, requested_effort.as_deref(), operation_kind)
                .filter(|scope| scope == &selected.cooldown_scope)
                .and_then(|_| provider.resolve_upstream_model(account, &model, requested_effort.as_deref(), operation_kind))
                .ok_or_else(|| ProviderError::new(ProviderErrorKind::NoEligibleAccount, UpstreamSendState::NotSent))
        };
        let resolved_model = resolve_model(&active_account)?;
        let validate_refresh_scope = |account: &ovload_core::account::ProviderAccount, revision| {
            validate_account_scope(account, revision)?;
            if resolve_model(account)? != resolved_model {
                return Err(ProviderError::new(ProviderErrorKind::NoEligibleAccount, UpstreamSendState::NotSent));
            }
            Ok(())
        };
        let rest = active_account.authentication_kind() == "api_key";
        let catalog = provider.account_catalogs.published(active_account.id(), active_account.revision());
        let catalog_model = catalog.as_ref().and_then(|entry| entry.catalog.model(&resolved_model));
        let native_rest = match &operation {
            Operation::Generate(request) if rest => request.protocol_payload().http_source("gemini"),
            _ => None,
        };
        let payload = if native_rest.is_some() || count_tokens {
            None
        } else {
            let mut payload = operation_to_generate_content(&operation, &resolved_model)?;
            if !image_request {
                let supports_thinking = if rest {
                    rest_supports_thinking_level(&resolved_model)
                } else {
                    catalog_model.is_some_and(|model| model.supports_thinking)
                };
                let want_thoughts = matches!(&operation, Operation::Generate(request)
                    if request.protocol_payload().protocol() == "openai"
                        && (!rest || wants_reasoning_summary(request.protocol_payload().body())));
                apply_native_thinking(&mut payload, requested_effort.as_deref(), supports_thinking, want_thoughts)?;
            }
            Some(payload)
        };
        let access_secret = active_envelope.access_secret();
        let proxy_url = active_account
            .outbound_proxy()
            .map(|p| p.expose_url().to_owned());
        let client = if rest {
            crate::transport::rest::account_client(
                provider.transport(), &active_envelope, active_account.outbound_proxy(),
            ).await?
        } else {
            provider.transport()
                .build_account_reqwest_client(active_account.outbound_proxy())
                .map_err(|_| ProviderError::new(ProviderErrorKind::Transport, UpstreamSendState::NotSent))?
        };
        let json_response = rest && !matches!(
            context.client_transport(), ClientTransport::HttpSse | ClientTransport::WebSocket
        );
        let user_agent = if rest {
            crate::profile::resolve_user_agent(context.request_profile())
        } else {
            let os = context.effective_oauth_os(active_account.os_persona().effective_os());
            match (os, context.request_profile()) {
                (None, Some(profile)) => crate::profile::resolve_user_agent(Some(profile)),
                _ => provider.active_user_agent(os).await,
            }
        };
        let project_id = if rest || count_tokens {
            None
        } else {
            let (project_id, _) = resolve_or_onboard_project(
                &client,
                provider.config(),
                &access_secret,
                active_envelope.cloudaicompanion_project.as_deref(),
                user_agent,
            )
            .await
            .map_err(|error| {
                RpcFailure::from(error).warn(Some(active_account.id().as_str()));
                ProviderError::new(
                    ProviderErrorKind::ProviderInfrastructureUnavailable,
                    UpstreamSendState::NotSent,
                )
            })?;
            Some(project_id)
        };

        if let (Some(project_id), Some(meta_port)) = (&project_id, provider.ports().gemini_metadata())
            && let Err(error) = meta_port
                .upsert_fenced(
                    GeminiAccountMetadataRecord {
                        account_id: active_account.id().clone(),
                        channel_kind: active_envelope.channel_kind.as_str().to_owned(),
                        cloudaicompanion_project: Some(project_id.clone()),
                        onboarding_state: "active".to_owned(),
                        google_one_ai_credits_available: active_envelope.google_one_ai_credits_available,
                        action_required_verify_url: None,
                    },
                    active_account.revision(),
                )
                .await
        {
            tracing::warn!(provider = "gemini", account_id = %active_account.id(),
                request_id = context.request_id().as_str(), operation = "write_inference_project_metadata",
                error_kind = ?error.kind(), "Gemini project metadata write failed");
        }

        let conversation = match &operation {
            Operation::Generate(request) => request.prompt_cache_key(),
            _ => None,
        };
        let signature_scope = payload.as_ref().map(|payload| SignatureScope::new(
            context.client_api_key_ref().as_str(), active_account.id().as_str(),
            &resolved_model, conversation, payload,
        )).transpose().map_err(|_| ProviderError::new(ProviderErrorKind::InvalidRequest, UpstreamSendState::NotSent))?;
        let enable_credits = provider.config().enable_google_one_ai_credits
            && active_envelope.google_one_ai_credits_available;
        let sig_port = provider.ports().thought_signatures();
        let invalid_request = |_| ProviderError::new(
            ProviderErrorKind::InvalidRequest, UpstreamSendState::NotSent,
        );
        let mut trajectory_id = None;
        let (mut final_body, injected_signature_keys, cloud_endpoint) = if let Operation::CountTokens(request) = &operation {
            let body = encode_count_tokens_body(request.payload().body(), &resolved_model, rest)?;
            (body, Vec::new(), (!rest).then_some("/v1internal:countTokens"))
        } else if let Some(original) = native_rest {
            (encode_native_rest_body(original, &resolved_model)?, Vec::new(), None)
        } else if let Some((payload, signature_scope)) = payload.zip(signature_scope.as_ref()) {
            if let Some(project_id) = &project_id {
                let native_fields = match &operation {
                    Operation::Generate(request) if request.protocol_payload().protocol() == "gemini" => {
                        Some(request.protocol_payload().body())
                    }
                    _ => None,
                };
                let wire = rewrite_request(
                    payload,
                    project_id,
                    context.client_api_key_ref().as_str(),
                    conversation,
                    catalog_model.and_then(|model| model.model_enum.as_deref()),
                    signature_scope,
                    enable_credits,
                    sig_port.as_deref(),
                    native_fields,
                ).await.map_err(invalid_request)?;
                trajectory_id = Some(wire.trajectory_id);
                (wire.body_bytes, wire.injected_signature_keys, Some(wire.endpoint_path))
            } else {
                let (body, keys) = encode_content(payload, signature_scope, sig_port.as_deref())
                    .await.map_err(invalid_request)?;
                (Bytes::from(serde_json::to_vec(&body).map_err(invalid_request)?), keys, None)
            }
        } else {
            Err(ProviderError::new(ProviderErrorKind::InvalidRequest, UpstreamSendState::NotSent))?
        };

        let mut headers = if rest {
            http::HeaderMap::from_iter([
                (http::header::CONTENT_TYPE, http::HeaderValue::from_static("application/json")),
                (http::header::USER_AGENT, http::HeaderValue::from_static(REST_USER_AGENT)),
            ])
        } else {
            build_transient_send_headers_with_ua(&access_secret, user_agent)
                .map_err(|_| ProviderError::new(ProviderErrorKind::Unauthorized, UpstreamSendState::NotSent))?
        };
        for extra in &middleware_headers {
            if let (Ok(name), Ok(val)) = (
                http::header::HeaderName::from_bytes(extra.name().as_bytes()),
                http::header::HeaderValue::from_bytes(extra.value()),
            ) && name != http::header::AUTHORIZATION
                && name != http::header::USER_AGENT
                && name != http::header::CONTENT_TYPE
                && name != API_KEY_HEADER
                && name.as_str() != crate::config::AICODE_ACCOUNT_TRACK_HEADER
            {
                headers.insert(name, val);
            }
        }
        if let Some(privacy) = context.privacy() {
            let denied = || ProviderError::new(ProviderErrorKind::RequestPolicyDenied, UpstreamSendState::NotSent);
            let mut body_json = serde_json::from_slice(&final_body).map_err(|_| denied())?;
            privacy
                .apply(&mut body_json, &mut headers, &mut None, &|| {
                    context.cancellation().is_cancelled() || context.deadline().is_elapsed()
                })
                .map_err(|_| denied())?;
            final_body = Bytes::from(serde_json::to_vec(&body_json).map_err(|_| denied())?);
        }

        let (status, http_version, upstream_request_id, retry_after, mut body_stream) = if let Some(endpoint) = cloud_endpoint {
            let gzip = http::HeaderValue::from_static("gzip");
            headers.remove(http::header::ACCEPT);
            headers.remove(http::header::CONTENT_LENGTH);
            headers.remove(http::header::CONTENT_ENCODING);
            let final_body = if count_tokens {
                final_body
            } else {
                headers.insert(http::header::CONTENT_ENCODING, gzip.clone());
                gzip_body(&final_body).map_err(|_| ProviderError::new(
                    ProviderErrorKind::Transport, UpstreamSendState::NotSent,
                ))?
            };
            headers.insert(http::header::ACCEPT_ENCODING, gzip);
            let mut attempt = 0u8;
            loop {
                context.revalidate_model_key().await?;
                validate_refresh_scope(&provider.repository().get_account(active_account.id()).await?, active_account.revision())?;
                if let Some(project_id) = &project_id {
                    apply_quota_project_header(&mut headers, project_id, active_envelope.quota_project_id.as_ref())
                        .map_err(|_| ProviderError::new(ProviderErrorKind::InvalidRequest, UpstreamSendState::NotSent))?;
                } else {
                    headers.remove("x-goog-user-project");
                }
                let (primary, secondary) = provider.config().inference_origins();
                if let Some(trajectory_id) = trajectory_id.take().filter(|_| active_account.enabled()) {
                    provider.companion.spawn_trajectory_acl(active_account.id(), &client, primary, trajectory_id, &access_secret, user_agent);
                }
                let (mut st, mut ver, mut req_id, mut stream) = dispatch_single_origin(
                    &provider,
                    &active_account,
                    active_envelope.channel_kind,
                    &client,
                    proxy_url.as_deref(),
                    EndpointOrigin::Primary,
                    primary,
                    rpc,
                    endpoint,
                    headers.clone(),
                    final_body.clone(),
                )
                .await.map_err(|error| {
                    if image_request {
                        ProviderError::new(error.kind(), UpstreamSendState::Ambiguous).with_retry_prohibited()
                    } else {
                        error
                    }
                })?;

                if !image_request && matches!(st, 502..=504) && let Some(secondary) = secondary {
                    context.revalidate_model_key().await?;
                    validate_refresh_scope(&provider.repository().get_account(active_account.id()).await?, active_account.revision())?;
                    (st, ver, req_id, stream) = dispatch_single_origin(
                        &provider,
                        &active_account,
                        active_envelope.channel_kind,
                        &client,
                        proxy_url.as_deref(),
                        EndpointOrigin::Failover,
                        secondary,
                        rpc,
                        endpoint,
                        headers.clone(),
                        final_body.clone(),
                    )
                    .await?;
                }

                if st == 401 && attempt == 0 && active_account.authentication_kind() == "oauth" {
                    let err_bytes = stream.collect_error_bytes(65_536).await.unwrap_or_else(|prefix| prefix);
                    let document = serde_json::from_slice(&err_bytes).ok();
                    response_failure(rpc, st, document.as_ref())
                        .warn(Some(active_account.id().as_str()));
                    let (refreshed_account, refreshed_env) = provider
                        .refresh_attempt_credential(
                            active_account.clone(), true, allows_state_mutation(&active_account, &context),
                        ).await?;
                    validate_refresh_scope(&refreshed_account, refreshed_account.revision())?;
                    active_account = refreshed_account;
                    active_envelope = refreshed_env;
                    let bearer = format!(
                        "Bearer {}",
                        active_envelope.access_secret().expose_secret()
                    );
                    let mut auth_val = http::header::HeaderValue::from_str(&bearer).map_err(|_| {
                        ProviderError::new(
                            ProviderErrorKind::Unauthorized,
                            UpstreamSendState::NotSent,
                        )
                    })?;
                    auth_val.set_sensitive(true);
                    headers.insert(http::header::AUTHORIZATION, auth_val);
                    attempt = 1;
                    continue;
                }

                break (st, ver, req_id, None, stream);
            }
        } else {
            let url = if count_tokens {
                model_action_url(&active_envelope, &resolved_model, rpc)
            } else {
                generation_url(&active_envelope, &resolved_model, !json_response)
            }
                .map_err(|_| ProviderError::new(ProviderErrorKind::InvalidRequest, UpstreamSendState::NotSent))?;
            headers.remove(http::header::AUTHORIZATION);
            headers.remove(http::header::COOKIE);
            headers.remove("x-goog-user-project");
            headers.insert(API_KEY_HEADER, active_envelope.api_key_header()
                .map_err(|_| ProviderError::new(ProviderErrorKind::Unauthorized, UpstreamSendState::NotSent))?);
            context.revalidate_model_key().await?;
            validate_refresh_scope(&provider.repository().get_account(active_account.id()).await?, active_account.revision())?;
            let response = client.post(url).headers(headers).body(final_body).send().await
                .map_err(|error| {
                    let state = if error.is_connect() { UpstreamSendState::NotSent } else { UpstreamSendState::Ambiguous };
                    let failure = ProviderError::new(ProviderErrorKind::Transport, state);
                    if image_request { failure.with_retry_prohibited() } else { failure }
                })?;
            (
                response.status().as_u16(),
                map_http_version(response.version()),
                extract_request_id(response.headers()),
                ovload_protocol::http::relay_retry_after(response.headers()),
                UpstreamBodyStream::reqwest(response),
            )
        };

        let headers_ms = elapsed_ms(context.timing_started_at());
        let transport = UpstreamTransport::new("http").map_err(|_| {
            ProviderError::new(ProviderErrorKind::Protocol, UpstreamSendState::Sent)
        })?;
        let mut observation = ProviderResponseObservation::new(transport)
            .with_status_code(status)
            .with_http_version(http_version)
            .with_timings(ProviderResponseTimings {
                headers_ms: Some(headers_ms),
                ..ProviderResponseTimings::default()
            });
        if let Some(request_id) = upstream_request_id {
            observation = observation.with_request_id(OpaqueUpstreamValue::new(request_id));
        }
        yield ProviderEvent::observation(observation.clone());

        if !(200..300).contains(&status) {
            let limit = if rest { ovload_protocol::http::MAX_RELAY_ERROR_BODY_BYTES } else { 65_536 };
            let collected = body_stream.collect_error_bytes(limit).await;
            let err_bytes = if rest { collected.unwrap_or_default() } else { collected.unwrap_or_else(|prefix| prefix) };
            let document = serde_json::from_slice(&err_bytes).ok();
            response_failure(rpc, status, document.as_ref())
                .warn(Some(active_account.id().as_str()));
            if rest {
                let http_status = http::StatusCode::from_u16(status)
                    .map_err(|_| ProviderError::new(ProviderErrorKind::Protocol, UpstreamSendState::Sent))?;
                let mut failure = classify_rest_failure(http_status, &err_bytes, retry_after);
                let invalid_key = status == 401 || invalid_api_key(document.as_ref());
                if invalid_key {
                    failure = ProviderError::new(
                        ProviderErrorKind::Unauthorized,
                        UpstreamSendState::Sent,
                    )
                    .with_status(status)
                    .with_replay_safe();
                }
                let key_permission_error = status == 403 && document.as_ref().is_some_and(|body| {
                    body.pointer("/error/status").and_then(Value::as_str) == Some("PERMISSION_DENIED")
                        || body.pointer("/error/details").and_then(Value::as_array).is_some_and(|details| {
                            details.iter().any(|detail| matches!(detail.get("reason").and_then(Value::as_str),
                                Some("PERMISSION_DENIED" | "CONSUMER_INVALID")))
                        })
                });
                let policy = active_account.effective_api_retry_policy();
                let failure = policy.apply_retry_intent(failure);
                match policy.classify_failure(
                    &failure,
                    invalid_key || key_permission_error,
                    failure.relay_cooldown(),
                ) {
                    ovload_core::account::ApiAccountFailureAction::Ignore => {}
                    ovload_core::account::ApiAccountFailureAction::MarkInvalid => {
                        write_credential_state(
                            &provider,
                            &active_account,
                            &context,
                            CredentialState::Invalid,
                            Some(AccountErrorReason::CredentialInvalid),
                        )
                        .await;
                    }
                    ovload_core::account::ApiAccountFailureAction::Cooldown(delay) => {
                        let result = provider.ports().cooldowns().put_if_later(ProviderCooldown::new(
                            active_account.id().clone(),
                            active_account.revision(),
                            SystemTime::now() + delay,
                        )).await;
                        if result.is_err() {
                            tracing::warn!(account_id = %active_account.id(), "Gemini cooldown write failed");
                        }
                    }
                }
                Err(failure)?;
                return;
            }
            if image_request && status >= 500 {
                Err(ProviderError::new(ProviderErrorKind::Unavailable, UpstreamSendState::Sent)
                    .with_status(status).with_retry_prohibited())?;
            }
            let disposition = classify_upstream_failure(status, &err_bytes);
            match disposition {
                GeminiFailureDisposition::ModelGroupRateLimited { cooldown, .. } => {
                    // Redis also fences concurrent writers by credential revision and deadline.
                    if provider.repository().get_account(active_account.id()).await
                        .is_ok_and(|current| current.revision() == active_account.revision()) {
                        let until = SystemTime::now() + cooldown;
                        let cooldowns = provider.ports().cooldowns();
                        let result = if explicitly_account_limited(&err_bytes) {
                            cooldowns.put_if_later(ProviderCooldown::new(
                                active_account.id().clone(), active_account.revision(), until,
                            )).await
                        } else {
                            cooldowns.put_scoped_if_later(ProviderScopedCooldown::new(
                                active_account.id().clone(), active_account.revision(), selected.cooldown_scope.clone(), until,
                            )).await
                        };
                        if result.is_err() {
                            tracing::warn!(account_id = %active_account.id(), "Gemini cooldown write failed");
                        }
                    }
                    Err(ProviderError::new(ProviderErrorKind::RateLimited, UpstreamSendState::NotSent))?;
                }
                GeminiFailureDisposition::ThoughtSignatureCorrupted => {
                    if let Some(port) = sig_port.as_deref()
                        && port.evict_corrupted_signatures(&injected_signature_keys).await.is_err()
                    {
                        tracing::warn!("Gemini thought signature eviction failed");
                    }
                    Err(ProviderError::new(ProviderErrorKind::InvalidRequest, UpstreamSendState::NotSent))?;
                }
                GeminiFailureDisposition::RefreshOAuthOnce => {
                    write_credential_state(&provider, &active_account, &context,
                        CredentialState::Expired, Some(AccountErrorReason::AccessTokenExpired)).await;
                    Err(ProviderError::new(ProviderErrorKind::Unauthorized, UpstreamSendState::Sent).with_status(401))?;
                }
                GeminiFailureDisposition::AccountActionRequired { verify_url } => {
                    write_credential_state(&provider, &active_account, &context,
                        CredentialState::Invalid, Some(AccountErrorReason::AccountUnverified)).await;
                    if allows_state_mutation(&active_account, &context)
                        && let Some(meta_port) = provider.ports().gemini_metadata()
                        && let Err(error) = meta_port
                            .record_action_required(
                                active_account.id(),
                                active_account.revision(),
                                verify_url.as_deref(),
                            )
                            .await
                    {
                        tracing::warn!(provider = "gemini", account_id = %active_account.id(),
                            request_id = context.request_id().as_str(), operation = "write_action_required",
                            error_kind = ?error.kind(), "Gemini action requirement write failed");
                    }
                    Err(ProviderError::new(ProviderErrorKind::PermissionDenied, UpstreamSendState::Sent).with_status(403))?;
                }
                GeminiFailureDisposition::AccountBanned | GeminiFailureDisposition::AccountPermissionDenied => {
                    let (state, reason) = if matches!(disposition, GeminiFailureDisposition::AccountBanned) {
                        (CredentialState::Banned, AccountErrorReason::AccountBanned)
                    } else {
                        (CredentialState::Invalid, AccountErrorReason::CredentialInvalid)
                    };
                    write_credential_state(&provider, &active_account, &context, state, Some(reason)).await;
                    Err(ProviderError::new(ProviderErrorKind::PermissionDenied, UpstreamSendState::Sent).with_status(403))?;
                }
                GeminiFailureDisposition::SameAccountProdFallback => {
                    Err(ProviderError::new(ProviderErrorKind::Unavailable, UpstreamSendState::NotSent))?;
                }
                GeminiFailureDisposition::TerminalUpstreamError => {
                    Err(ProviderError::new(ProviderErrorKind::Protocol, UpstreamSendState::NotSent))?;
                }
            }
        }

        if count_tokens {
            let protocol_error = || ProviderError::new(ProviderErrorKind::Protocol, UpstreamSendState::Sent);
            let mut bytes = Vec::new();
            while let Some(chunk) = body_stream.next_chunk().await.transpose()? {
                if bytes.len().saturating_add(chunk.len()) > 512 * 1024 {
                    Err(protocol_error())?;
                }
                bytes.extend_from_slice(&chunk);
            }
            let tokens = parse_total_tokens(&bytes).ok_or_else(protocol_error)?;
            record_credential_success(&provider, &active_account, &context).await;
            let wire = ProtocolWireEvent::raw_json("gemini", Bytes::from(bytes)).map_err(|_| protocol_error())?;
            let meta = ResponseMeta::new(context.request_id().as_str(), &resolved_model);
            let facts = vec![GatewayEvent::Started(meta.clone()), GatewayEvent::Usage(ovload_core::metering::Usage {
                input_tokens: Some(tokens),
                output_tokens: Some(0),
                total_tokens: Some(tokens),
                ..Default::default()
            }), GatewayEvent::Completed(meta.with_finish_reason(FinishReason::Stop))];
            yield ProviderEvent::canonical_with_wire(facts, wire);
            return;
        }

        let explicit_pricing = context
            .pricing()
            .get(provider.kind().as_str())
            .and_then(|models| {
                models
                    .get(model.as_str())
                    .or_else(|| models.get(resolved_model.as_str()))
            });
        let native_claude = resolved_model.starts_with("claude-")
            && matches!(&operation, Operation::Generate(req) if req.protocol_payload().protocol() == "gemini");
        let mut decoder = BoundedGenerateContentStreamDecoder::default().with_native_tool_call_ids(native_claude);
        let public_model = context.requested_model().map_or(model.as_str(), |id| id.as_str());
        let mut canonical_state = GeminiCanonicalState::new(public_model, &resolved_model);
        canonical_state.billing_policy = ovload_core::metering::BillingSurchargePolicy::for_attempt(&context);
        let mut image_output = image_request.then(super::images::ImageOutput::default);
        let mut image_stream_bytes: usize = 0;
        let invalid_stream = || {
            let error = super::openai::invalid_stream();
            if image_request { error.with_retry_prohibited() } else { error }
        };
        let mut openai_output = match &operation {
            Operation::Generate(req) if req.protocol_payload().protocol() == "openai" => {
                Some(super::openai::OpenAiOutput::new(wants_reasoning_summary(req.protocol_payload().body())))
            }
            _ => None,
        };
        let mut messages_output = match &operation {
            Operation::Generate(req) if req.protocol_payload().protocol() == "claude" => Some(
                super::messages::MessagesOutput::new(context.client_transport() == ovload_core::engine::execution::ClientTransport::HttpSse)
            ),
            _ => None,
        };

        let mut json_body = Vec::new();
        let mut native_sse = (native_rest.is_some() && !json_response).then(SseEventDecoder::default);
        let terminal_usage = loop {
            let mut native_error = false;
            let chunk = body_stream.next_chunk().await.transpose()
                .map_err(|error| if image_request { error.with_retry_prohibited() } else { error })?;
            let (decoded_frames, terminal) = if let Some(sse) = native_sse.as_mut() {
                let frames = match &chunk {
                    Some(chunk) => sse.push_frames(chunk),
                    None => sse.finish_frames(),
                };
                let mut decoded = Vec::new();
                for raw in frames {
                    let (raw, _) = raw.into_parts();
                    let frame = match decode_native_rest_frame(&mut decoder, &raw, chunk.is_none()) {
                        Err(ProtocolGeminiError::UpstreamError) => {
                            native_error = true;
                            DecodedGeminiChunk::default()
                        }
                        result => result.map_err(|_| invalid_stream())?,
                    };
                    let wire = ProtocolWireEvent::raw_sse("gemini", Bytes::from(raw)).map_err(|_| invalid_stream())?;
                    decoded.push((frame, Some(wire)));
                    if native_error { break; }
                }
                (decoded, chunk.is_none().then(|| decoder.terminal_usage().clone()))
            } else if let Some(chunk) = chunk {
                if image_request {
                    image_stream_bytes = image_stream_bytes.saturating_add(chunk.len());
                    if image_stream_bytes > 2 * ovload_protocol::gemini::MAX_SSE_EVENT_BYTES {
                        Err(invalid_stream())?;
                    }
                }
                if json_response {
                    if json_body.len().saturating_add(chunk.len()) > ovload_protocol::gemini::MAX_SSE_EVENT_BYTES {
                        Err(invalid_stream())?;
                    }
                    json_body.extend_from_slice(&chunk);
                    continue;
                }
                (decoder.push(&chunk).map_err(|_| invalid_stream())?.into_iter().map(|chunk| (chunk, None)).collect(), None)
            } else if json_response {
                let mut frame = decoder.decode_json_response(&json_body).map_err(|_| invalid_stream())?;
                let wire = if native_rest.is_some() {
                    finish_native_rest_response(&mut frame).map_err(|_| invalid_stream())?;
                    Some(ProtocolWireEvent::raw_json("gemini", Bytes::from(std::mem::take(&mut json_body)))
                        .map_err(|_| invalid_stream())?)
                } else {
                    None
                };
                (vec![(frame, wire)], Some(decoder.terminal_usage().clone()))
            } else {
                let (trailing, usage) = decoder.finish().map_err(|_| invalid_stream())?;
                (trailing.into_iter().map(|chunk| (chunk, None)).collect(), Some(usage))
            };
            for (frame, wire) in decoded_frames {
                if let Some(output) = image_output.as_mut() {
                    if let Some(payload) = frame.raw_payload.as_ref() {
                        output.observe(payload, frame.finish_reason.as_deref())?;
                    }
                    continue;
                }
                if let (Some(port), Some(signature_scope)) = (sig_port.as_deref(), &signature_scope) {
                    let ttl = Duration::from_secs(provider.config().thought_signature_ttl_seconds);
                    for sig in &frame.captured_signatures {
                        let lookup = signature_scope.lookup(sig.tool_call_id.as_deref(), sig.thought_text.as_deref());
                        if port
                            .store_signature(
                                lookup.tool_call_id.as_deref(),
                                lookup.session_text_digest.as_deref(),
                                &sig.signature,
                                ttl,
                            )
                            .await.is_err()
                        {
                            tracing::warn!("Gemini thought signature write failed");
                        }
                    }
                }
                let facts = canonical_state.project_frame(&frame);
                if observe_gemini_timings(&mut observation, &facts, context.timing_started_at()) {
                    yield ProviderEvent::observation(observation.clone());
                }
                if let Some(wire) = wire {
                    yield ProviderEvent::canonical_with_wire(facts, wire);
                } else if let Some(output) = openai_output.as_mut() {
                    output.observe_grounding(frame.raw_payload.as_ref());
                    for event in output.project(facts)? { yield event; }
                } else if let Some(output) = messages_output.as_mut() {
                    for event in output.project(Some(&frame), facts, &canonical_state.response_id, public_model)? { yield event; }
                } else if let Some(raw_payload) = frame.raw_payload
                    && let Ok(wire) = ProtocolWireEvent::json("gemini", None, raw_payload)
                {
                    if facts.is_empty() {
                        yield ProviderEvent::wire(wire);
                    } else {
                        yield ProviderEvent::canonical_with_wire(facts, wire);
                    }
                } else if let Some(event) = canonical_batch(facts) {
                    yield event;
                }
            }
            if native_error { Err(invalid_stream())?; }
            if let Some(usage) = terminal { break usage; }
        };

        let mut final_timings = observation.timings();
        final_timings.upstream_response_ms = Some(elapsed_ms(started_at));
        observation = observation.with_timings(final_timings);
        yield ProviderEvent::observation(observation);

        if canonical_state.finish_reason.is_some() && image_output.is_none() {
            record_credential_success(&provider, &active_account, &context).await;
        }
        if let Some(output) = image_output {
            let usage = match &terminal_usage {
                StreamTerminalUsage::Observed(metadata) => {
                    let mut usage = usage_from_metadata(metadata);
                    usage.image_output_tokens = output.image_output_tokens;
                    Some(usage)
                },
                StreamTerminalUsage::Unknown => None,
            };
            let wire = output.finish(usage.as_ref())?;
            canonical_state.finish_reason = Some(FinishReason::Stop);
            let terminal_facts = canonical_state.finish_with_usage(usage, explicit_pricing, Some("image"))?;
            record_credential_success(&provider, &active_account, &context).await;
            yield ProviderEvent::canonical_with_wire(terminal_facts, wire);
        } else if let Some(output) = openai_output.as_mut() {
            let terminal_facts = canonical_state.finish(&terminal_usage, explicit_pricing)?;
            for event in output.project(terminal_facts)? { yield event; }
        } else if let Some(output) = messages_output.as_mut() {
            let terminal_facts = canonical_state.finish(&terminal_usage, explicit_pricing)?;
            for event in output.project(None, terminal_facts, &canonical_state.response_id, public_model)? { yield event; }
        } else if let Some(event) = canonical_batch(canonical_state.finish(&terminal_usage, explicit_pricing)?) {
            yield event;
        }

    };

    Ok(ProviderStream::new(metadata, events, lease).with_account_feedback(feedback))
}

fn allows_state_mutation(account: &ProviderAccount, context: &AttemptContext) -> bool {
    !context.is_diagnostic_required_account() || account.enabled()
}

async fn write_credential_state(
    provider: &GeminiProvider,
    account: &ProviderAccount,
    context: &AttemptContext,
    state: CredentialState,
    reason: Option<AccountErrorReason>,
) {
    if !allows_state_mutation(account, context) {
        return;
    }
    let message = reason.map(|reason| match reason {
        AccountErrorReason::AccountUnverified => "Upstream requires account verification",
        AccountErrorReason::AccountBanned => "Upstream suspended the account",
        AccountErrorReason::AccessTokenExpired | AccountErrorReason::CredentialExpired => "Upstream rejected the access token",
        AccountErrorReason::CredentialInvalid => "Upstream account access was denied",
    }.to_owned());
    if let Err(error) = provider.ports().accounts().apply_state_change(AccountStateChange {
        account_id: account.id().clone(),
        expected_revision: account.revision(),
        expected_state: Some(account.credential_state()),
        credential_state: state,
        observed_at: SystemTime::now(),
        error_reason: reason,
        message,
    }).await {
        tracing::warn!(account_id = %account.id(), error_kind = ?error.kind(), "Gemini credential state update failed");
    }
}

async fn record_credential_success(provider: &GeminiProvider, account: &ProviderAccount, context: &AttemptContext) {
    if account.credential_state() != CredentialState::Ready || account.last_error_reason().is_some() {
        write_credential_state(provider, account, context, CredentialState::Ready, None).await;
    }
    if allows_state_mutation(account, context)
        && account.authentication_kind() == "oauth"
        && let Some(metadata) = provider.ports().gemini_metadata()
        && let Err(error) = metadata.clear_action_required(account.id(), account.revision()).await
    {
        tracing::warn!(account_id = %account.id(), error_kind = ?error.kind(), "Gemini action requirement clear failed");
    }
}

fn encode_native_rest_body(body: &Map<String, Value>, model: &str) -> Result<Bytes, ProviderError> {
    // Image generation uses a separate operation with its own permission and billing rules.
    if body
        .get("generationConfig")
        .and_then(|config| config.get("responseModalities"))
        .and_then(Value::as_array)
        .is_some_and(|modalities| {
            requests_image_modality(modalities.iter().filter_map(Value::as_str))
        })
    {
        return Err(ProviderError::new(
            ProviderErrorKind::InvalidRequest,
            UpstreamSendState::NotSent,
        ));
    }
    let mut body = body.clone();
    if let Some(model_field) = body.get_mut("model") {
        *model_field = Value::String(model.to_owned());
    }
    serde_json::to_vec(&body).map(Bytes::from).map_err(|_| {
        ProviderError::new(
            ProviderErrorKind::InvalidRequest,
            UpstreamSendState::NotSent,
        )
    })
}

fn decode_native_rest_frame(
    decoder: &mut BoundedGenerateContentStreamDecoder,
    raw: &[u8],
    eof: bool,
) -> Result<DecodedGeminiChunk, ProtocolGeminiError> {
    use ovload_protocol::gemini::MAX_SSE_EVENT_BYTES;

    // The raw SSE framer can return opaque fragments above its observation budget.
    if raw.len() > MAX_SSE_EVENT_BYTES {
        return Err(ProtocolGeminiError::FrameTooLarge {
            max_bytes: MAX_SSE_EVENT_BYTES,
        });
    }
    let frame = decoder.push(raw)?.pop();
    if eof {
        let (trailing, _) = decoder.finish()?;
        return Ok(trailing.or(frame).unwrap_or_default());
    }
    Ok(frame.unwrap_or_default())
}

fn finish_native_rest_response(frame: &mut DecodedGeminiChunk) -> Result<(), ProtocolGeminiError> {
    let response = frame
        .raw_payload
        .as_ref()
        .ok_or(ProtocolGeminiError::MalformedStreamEvent)?;
    if !response.get("candidates").is_some_and(Value::is_array)
        && !response.get("promptFeedback").is_some_and(Value::is_object)
        && !response.get("usageMetadata").is_some_and(Value::is_object)
    {
        return Err(ProtocolGeminiError::MalformedStreamEvent);
    }
    // A complete JSON response does not require an SSE finish marker.
    frame
        .finish_reason
        .get_or_insert_with(|| "OTHER".to_owned());
    Ok(())
}

fn invalid_api_key(document: Option<&serde_json::Value>) -> bool {
    document
        .and_then(|doc| doc.pointer("/error/details"))
        .and_then(serde_json::Value::as_array)
        .is_some_and(|details| {
            details.iter().any(|detail| {
                detail.get("@type").and_then(serde_json::Value::as_str)
                    == Some("type.googleapis.com/google.rpc.ErrorInfo")
                    && detail.get("reason").and_then(serde_json::Value::as_str)
                        == Some("API_KEY_INVALID")
            })
        })
}

fn explicitly_account_limited(body: &[u8]) -> bool {
    serde_json::from_slice::<serde_json::Value>(body)
        .ok()
        .and_then(|json| {
            json.pointer("/error/details")?.as_array().map(|details| {
                details.iter().any(|detail| {
                    detail.get("@type").and_then(serde_json::Value::as_str)
                        == Some("type.googleapis.com/google.rpc.ErrorInfo")
                        && detail
                            .pointer("/metadata/quotaScope")
                            .and_then(serde_json::Value::as_str)
                            .is_some_and(|scope| scope.eq_ignore_ascii_case("account"))
                })
            })
        })
        .unwrap_or(false)
}

#[expect(clippy::too_many_arguments)]
async fn dispatch_single_origin(
    provider: &GeminiProvider,
    account: &ovload_core::account::ProviderAccount,
    channel_kind: crate::credential::model::GeminiChannelKind,
    reqwest_client: &reqwest::Client,
    proxy_url: Option<&str>,
    origin_kind: EndpointOrigin,
    origin_url: &str,
    rpc: &'static str,
    path_and_query: &str,
    headers: http::HeaderMap,
    body: Bytes,
) -> Result<(u16, UpstreamHttpVersion, Option<String>, UpstreamBodyStream), ProviderError> {
    if proxy_url.is_none() {
        let pool_key = H2PoolKey::new(account.id().clone(), None, channel_kind, origin_kind);
        let resp = provider
            .transport()
            .send_direct_h2_post(pool_key, origin_url, path_and_query, headers, body)
            .await
            .map_err(|error| {
                tracing::warn!(provider = "gemini", account_id = %account.id(),
                    rpc, source = logical_source(origin_url),
                    error_kind = "h2_transport", "Gemini inference transport failed");
                ProviderError::new(ProviderErrorKind::Transport, if matches!(error, H2DispatchError::H2Request) {
                    UpstreamSendState::Ambiguous
                } else {
                    UpstreamSendState::NotSent
                })
            })?;
        let status = resp.status().as_u16();
        let request_id = extract_request_id(resp.headers());
        let gzip = is_gzip(resp.headers());
        return Ok((
            status,
            UpstreamHttpVersion::Http2,
            request_id,
            UpstreamBodyStream::h2(resp.into_body()).decode_gzip(gzip),
        ));
    }

    let full_url = format!("{origin_url}{path_and_query}");
    let resp = reqwest_client
        .post(&full_url)
        .headers(headers)
        .body(body)
        .send()
        .await
        .map_err(|error| {
            RpcFailure::transport(rpc, error)
                .at_origin(origin_url)
                .warn(Some(account.id().as_str()));
            ProviderError::new(ProviderErrorKind::Transport, UpstreamSendState::NotSent)
        })?;
    let status = resp.status().as_u16();
    let http_version = map_http_version(resp.version());
    let request_id = extract_request_id(resp.headers());
    let gzip = is_gzip(resp.headers());
    Ok((
        status,
        http_version,
        request_id,
        UpstreamBodyStream::reqwest(resp).decode_gzip(gzip),
    ))
}

struct GeminiCanonicalState {
    billing_policy: ovload_core::metering::BillingSurchargePolicy,
    model: String,
    resolved_model: String,
    response_id: String,
    started: bool,
    added_contents: BTreeSet<u32>,
    finish_reason: Option<FinishReason>,
    next_tool_index: u32,
}

impl GeminiCanonicalState {
    fn new(model: &str, resolved_model: &str) -> Self {
        Self {
            billing_policy: Default::default(),
            model: model.to_owned(),
            resolved_model: resolved_model.to_owned(),
            response_id: format!("gem_{}", uuid::Uuid::now_v7().simple()),
            started: false,
            added_contents: BTreeSet::new(),
            finish_reason: None,
            next_tool_index: 2,
        }
    }

    fn ensure_started(&mut self, facts: &mut Vec<GatewayEvent>) {
        if !self.started {
            self.started = true;
            facts.push(GatewayEvent::Started(ResponseMeta::new(
                &self.response_id,
                &self.model,
            )));
        }
    }

    fn ensure_content(&mut self, index: u32, kind: ContentKind, facts: &mut Vec<GatewayEvent>) {
        if self.added_contents.insert(index) {
            facts.push(GatewayEvent::ContentAdded(ContentItem::new(index, kind)));
        }
    }

    fn project_frame(&mut self, frame: &DecodedGeminiChunk) -> Vec<GatewayEvent> {
        let mut facts = Vec::new();
        if !self.started
            && let Some(id) = frame
                .raw_payload
                .as_ref()
                .and_then(|v| v.get("responseId"))
                .and_then(serde_json::Value::as_str)
                .filter(|s| !s.is_empty())
        {
            self.response_id = id.to_owned();
        }
        if let Some(reason) = frame.finish_reason.as_deref() {
            self.finish_reason = Some(match reason {
                "MAX_TOKENS" => FinishReason::Length,
                "SAFETY" | "RECITATION" | "BLOCKLIST" | "PROHIBITED_CONTENT" | "SPII" => {
                    FinishReason::ContentFilter
                }
                "STOP" => FinishReason::Stop,
                _ => FinishReason::Other,
            });
        }
        for part in &frame.parts {
            match part {
                GeminiStreamPart::Reasoning(text) if !text.is_empty() => {
                    self.ensure_started(&mut facts);
                    self.ensure_content(0, ContentKind::Reasoning, &mut facts);
                    facts.push(GatewayEvent::ReasoningDelta(ReasoningDelta {
                        content_index: 0,
                        text: text.clone(),
                    }));
                }
                GeminiStreamPart::Text(text) if !text.is_empty() => {
                    self.ensure_started(&mut facts);
                    self.ensure_content(1, ContentKind::Text, &mut facts);
                    facts.push(GatewayEvent::TextDelta(TextDelta {
                        content_index: 1,
                        text: text.clone(),
                    }));
                }
                GeminiStreamPart::FunctionCall(call) => {
                    self.ensure_started(&mut facts);
                    let index = self.next_tool_index;
                    self.next_tool_index = index.saturating_add(1);
                    self.ensure_content(index, ContentKind::ToolCall, &mut facts);
                    let call_id = call
                        .id
                        .clone()
                        .unwrap_or_else(|| format!("call_{}", uuid::Uuid::now_v7().simple()));
                    facts.push(GatewayEvent::ToolCallDelta(ToolCallDelta {
                        content_index: index,
                        call_id,
                        name: Some(call.name.clone()),
                        arguments_delta: call.args.to_string(),
                    }));
                }
                _ => {}
            }
        }
        facts
    }

    fn finish(
        &mut self,
        terminal_usage: &StreamTerminalUsage,
        explicit_pricing: Option<&ovload_core::metering::ModelPriceOverride>,
    ) -> Result<Vec<GatewayEvent>, ProviderError> {
        let usage = match terminal_usage {
            StreamTerminalUsage::Observed(metadata) => Some(usage_from_metadata(metadata)),
            StreamTerminalUsage::Unknown => None,
        };
        self.finish_with_usage(usage, explicit_pricing, None)
    }

    fn finish_with_usage(
        &mut self,
        usage: Option<ovload_core::metering::Usage>,
        explicit_pricing: Option<&ovload_core::metering::ModelPriceOverride>,
        service_tier: Option<&str>,
    ) -> Result<Vec<GatewayEvent>, ProviderError> {
        // Only an upstream finish signal authorizes a successful terminal event.
        // Tool calls can precede that signal in a separate SSE frame.
        let reason = match self.finish_reason {
            Some(FinishReason::Stop) if self.next_tool_index > 2 => FinishReason::ToolCall,
            Some(reason) => reason,
            None => return Err(super::openai::invalid_stream()),
        };
        let mut facts = Vec::new();
        self.ensure_started(&mut facts);
        if let Some(usage) = usage {
            if let Some(cost) =
                billing_breakdown_with_override(&self.model, &usage, service_tier, explicit_pricing, self.billing_policy)
                    .or_else(|| {
                        billing_breakdown_with_override(
                            &self.resolved_model,
                            &usage,
                            service_tier,
                            explicit_pricing,
                            self.billing_policy,
                        )
                    })
            {
                facts.push(GatewayEvent::CalculatedCost(cost.calculated_cost()));
            }
            facts.push(GatewayEvent::Usage(usage));
        }
        facts.push(GatewayEvent::Completed(
            ResponseMeta::new(&self.response_id, &self.model).with_finish_reason(reason),
        ));
        Ok(facts)
    }
}

pub(super) fn canonical_batch(facts: Vec<GatewayEvent>) -> Option<ProviderEvent> {
    let mut iter = facts.into_iter();
    let first = iter.next()?;
    Some(iter.fold(ProviderEvent::canonical(first), ProviderEvent::with_fact))
}

fn elapsed_ms(started_at: Instant) -> u64 {
    u64::try_from(started_at.elapsed().as_millis()).unwrap_or(u64::MAX)
}

fn observe_gemini_timings(
    observation: &mut ProviderResponseObservation,
    facts: &[GatewayEvent],
    started_at: Instant,
) -> bool {
    if facts.is_empty() {
        return false;
    }
    let previous = observation.timings();
    let mut timings = previous;
    let ms = elapsed_ms(started_at);
    timings.first_event_ms.get_or_insert(ms);
    for fact in facts {
        match fact {
            GatewayEvent::ReasoningDelta(delta) if !delta.text.is_empty() => {
                timings.first_reasoning_ms.get_or_insert(ms);
                timings.first_token_ms.get_or_insert(ms);
            }
            GatewayEvent::TextDelta(delta) if !delta.text.is_empty() => {
                timings.first_text_ms.get_or_insert(ms);
                timings.first_token_ms.get_or_insert(ms);
            }
            GatewayEvent::ToolCallDelta(delta) if !delta.arguments_delta.is_empty() => {
                timings.first_token_ms.get_or_insert(ms);
            }
            _ => {}
        }
    }
    if timings == previous {
        return false;
    }
    *observation = observation.clone().with_timings(timings);
    true
}

fn extract_request_id(headers: &http::HeaderMap) -> Option<String> {
    ["x-request-id", "x-guploader-uploadid", "x-goog-request-id"]
        .into_iter()
        .find_map(|name| {
            headers
                .get(name)
                .and_then(|v| v.to_str().ok())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        })
}

fn map_http_version(version: http::Version) -> UpstreamHttpVersion {
    match version {
        http::Version::HTTP_09 => UpstreamHttpVersion::Http09,
        http::Version::HTTP_10 => UpstreamHttpVersion::Http10,
        http::Version::HTTP_11 => UpstreamHttpVersion::Http11,
        http::Version::HTTP_2 => UpstreamHttpVersion::Http2,
        http::Version::HTTP_3 => UpstreamHttpVersion::Http3,
        _ => UpstreamHttpVersion::Unknown,
    }
}

pub(crate) fn extract_requested_effort(
    operation: &Operation,
) -> Result<Option<String>, ProviderError> {
    let Operation::Generate(req) = operation else {
        return Ok(None);
    };
    let protocol = req.protocol_payload();
    let body = protocol.body();
    let claude_effort = (protocol.protocol() == "claude")
        .then(|| body.get("output_config").and_then(|v| v.get("effort")))
        .flatten();
    let mut effort = None;
    for value in [
        body.get("reasoning").and_then(|v| v.get("effort")),
        body.get("reasoning_effort"),
        claude_effort,
        body.get("generationConfig")
            .and_then(|v| v.get("thinkingConfig"))
            .and_then(|v| v.get("thinkingLevel")),
    ]
    .into_iter()
    .flatten()
    .filter(|v| !v.is_null())
    {
        let invalid = || {
            ProviderError::new(
                ProviderErrorKind::InvalidRequest,
                UpstreamSendState::NotSent,
            )
        };
        let level = value
            .as_str()
            .ok_or_else(invalid)?
            .trim()
            .to_ascii_lowercase();
        let normalized = if level == "extra_high" {
            "xhigh".to_owned()
        } else {
            level
        };
        if normalized.is_empty() || effort.as_ref().is_some_and(|old| old != &normalized) {
            return Err(invalid());
        }
        effort = Some(normalized);
    }
    Ok(effort)
}

fn rest_supports_thinking_level(model: &str) -> bool {
    ["gemini-3", "gemini-4", "gemini-helium", "gemini-pro-orchestrator"]
        .iter().any(|prefix| model.starts_with(prefix))
        || matches!(model, "helium" | "pro-orchestrator")
}

fn apply_native_thinking(
    payload: &mut GenerateContentPayload,
    effort: Option<&str>,
    supports_thinking: bool,
    want_thoughts: bool,
) -> Result<(), ProviderError> {
    let gemini = !payload.model.starts_with("claude-") && !payload.model.starts_with("gpt-");
    if !supports_thinking || !gemini {
        if let Some(config) = payload.generation_config.as_mut()
            && let Some(thinking) = config.thinking_config.as_mut()
        {
            thinking.thinking_level = None;
            thinking.include_thoughts = None;
            if thinking.thinking_budget.is_none() {
                config.thinking_config = None;
            }
        }
        return Ok(());
    }
    let invalid = || {
        ProviderError::new(
            ProviderErrorKind::InvalidRequest,
            UpstreamSendState::NotSent,
        )
    };
    if payload
        .generation_config
        .as_ref()
        .and_then(|config| config.thinking_config.as_ref())
        .is_some_and(|thinking| {
            thinking.thinking_budget.is_some() && thinking.thinking_level.is_some()
        })
    {
        return Err(invalid());
    }
    if let Some(effort) = effort
        && !payload.model.starts_with("gemini-2.5-")
    {
        let thinking = payload
            .generation_config
            .get_or_insert_with(Default::default)
            .thinking_config
            .get_or_insert_with(Default::default);
        if thinking.thinking_budget.is_some() {
            return Err(invalid());
        }
        let level = crate::transport::catalog::native_thinking_level(effort).ok_or_else(invalid)?;
        thinking.thinking_level = Some(level.to_owned());
    }
    if want_thoughts {
        let thinking = payload.generation_config.get_or_insert_with(Default::default)
            .thinking_config.get_or_insert_with(Default::default);
        if thinking.thinking_budget != Some(0) {
            thinking.include_thoughts.get_or_insert(true);
        }
    }
    Ok(())
}

fn parse_total_tokens(bytes: &[u8]) -> Option<u64> {
    let json: Value = serde_json::from_slice(bytes).ok()?;
    if json.get("error").is_some() {
        return None;
    }
    json.get("totalTokens")?.as_u64()
}

fn encode_count_tokens_body(raw: &[u8], model: &str, rest: bool) -> Result<Bytes, ProviderError> {
    let invalid = || ProviderError::new(ProviderErrorKind::InvalidRequest, UpstreamSendState::NotSent);
    let mut document: Value = serde_json::from_slice(raw).map_err(|_| invalid())?;
    ovload_protocol::gemini::codec::decode_count_tokens_request(model, &document)
        .map_err(|_| invalid())?;
    let resource = format!("models/{model}");
    let body = if rest {
        let object = document.as_object_mut().ok_or_else(invalid)?;
        object.remove("model");
        if let Some(request) = object.get_mut("generateContentRequest") {
            request.as_object_mut().ok_or_else(invalid)?.insert("model".to_owned(), Value::String(resource));
        }
        document
    } else {
        let nested = document.as_object_mut().ok_or_else(invalid)?.remove("generateContentRequest");
        let mut inner = nested.unwrap_or(document);
        let object = inner.as_object_mut().ok_or_else(invalid)?;
        object.insert("model".to_owned(), Value::String(resource));
        if let Some(tools) = object.get_mut("tools").and_then(Value::as_array_mut) {
            crate::transport::schema::sanitize_function_schemas(tools);
        }
        serde_json::json!({"request": inner})
    };
    serde_json::to_vec(&body).map(Bytes::from).map_err(|_| invalid())
}

fn wants_reasoning_summary(body: &serde_json::Map<String, serde_json::Value>) -> bool {
    matches!(
        body.get("reasoning")
            .and_then(|v| v.get("summary"))
            .and_then(serde_json::Value::as_str),
        Some("auto" | "concise" | "detailed")
    )
}

fn operation_to_generate_content(
    operation: &Operation,
    model: &str,
) -> Result<GenerateContentPayload, ProviderError> {
    if let Operation::GenerateImage(request) = operation {
        return super::images::request_payload(request, model);
    }
    let Operation::Generate(req) = operation else {
        return Err(ProviderError::new(
            ProviderErrorKind::InvalidRequest,
            UpstreamSendState::NotSent,
        ));
    };
    let protocol = req.protocol_payload();
    let raw_value = serde_json::Value::Object(protocol.body().clone());
    let invalid = || {
        ProviderError::new(
            ProviderErrorKind::InvalidRequest,
            UpstreamSendState::NotSent,
        )
    };
    let mut payload = match protocol.protocol() {
        "gemini" => serde_json::from_value(raw_value).map_err(|_| invalid())?,
        // Both public OpenAI routes enter execution in Responses format.
        "openai" => responses::request_to_generate_content(&raw_value).map_err(|_| invalid())?,
        "claude" => messages::request_to_generate_content(&raw_value).map_err(|_| invalid())?,
        _ => return Err(invalid()),
    };
    if payload.generation_config.as_ref().is_some_and(|config| {
        requests_image_modality(config.response_modalities.iter().map(String::as_str))
    }) {
        return Err(invalid());
    }
    payload.model = model.to_owned();
    crate::transport::conversation::normalize(payload).map_err(|_| invalid())
}

fn requests_image_modality<'a>(mut modalities: impl Iterator<Item = &'a str>) -> bool {
    modalities.any(|modality| modality.eq_ignore_ascii_case("image"))
}

#[cfg(test)]
mod stream_completion_tests {
    use super::*;

    mod unpolled_ports {
        use std::{sync::Arc, time::Duration};

        use futures::future::BoxFuture;
        use ovload_core::{
            account::{
                AccountStateChange, CredentialCasOutcome, CredentialCasUpdate, CredentialRevision,
                LoadedCredential, NewProviderAccount, OpaqueProviderData, ProviderAccount,
                ProviderAccountId, ProviderAccountStore, ProviderAccountUpdate, ProviderRefreshQuery,
                QuotaAccessChange, QuotaObservation, QuotaObservationTouch, QuotaWriteOutcome,
            },
            diagnostics::{OperationalDiagnostics, OperationalFailure},
            error::StoreError,
            policy::ClientApiKeyId,
            provider_ports::{
                NewOAuthPendingFlow, OAuthPendingBinding, OAuthPendingClaimOutcome,
                OAuthPendingConsumeOutcome, OAuthPendingFlowPort, OAuthPendingPutOutcome,
                OAuthPendingReleaseOutcome, ProviderArtifactProfile, ProviderArtifactProfileCachePort,
                ProviderCatalogCacheKey, ProviderCatalogCachePort, ProviderConcurrencyPool,
                ProviderCooldown, ProviderCooldownPort, ProviderCooldownScope, ProviderCredentialState,
                ProviderCredentialStatePort, ProviderLeaseAcquisition, ProviderLeasePort,
                ProviderLeaseRequest, ProviderRefreshPolicy, ProviderRuntimePolicyPort,
                ProviderSchedulingState, ProviderScopedCooldown, ProviderSessionAffinityKey,
                ProviderSessionAffinityPort, ProviderSessionAlias, ProviderSessionBinding,
                ProviderSessionExclusionPort, ProviderSessionExclusions, ProviderStoreError,
                ProviderStorePorts,
            },
            routing::ProviderKind,
        };

        type PortFuture<'a, T> = BoxFuture<'a, Result<T, ProviderStoreError>>;

        struct UnpolledPorts(Option<ProviderAccount>);

        // Building stream metadata must not call any backing store.
        macro_rules! reject_port_calls {
            (async $port:ident { $($implemented:item)* } rejecting { $(fn $method:ident($($args:tt)*) -> $result:ty;)* }) => {
                #[async_trait::async_trait]
                impl $port for UnpolledPorts {
                    $($implemented)*
                    $(async fn $method($($args)*) -> $result {
                        panic!(concat!("unexpected store call: ", stringify!($method)))
                    })*
                }
            };
            (async $port:ident { $(fn $method:ident($($args:tt)*) -> $result:ty;)* }) => {
                #[async_trait::async_trait]
                impl $port for UnpolledPorts {
                    $(async fn $method($($args)*) -> $result {
                        panic!(concat!("unexpected store call: ", stringify!($method)))
                    })*
                }
            };
            ($port:ident { $(fn $method:ident $(<$lifetime:lifetime>)? ($($args:tt)*) -> $result:ty;)* }) => {
                impl $port for UnpolledPorts {
                    $(fn $method $(<$lifetime>)? ($($args)*) -> $result {
                        panic!(concat!("unexpected store call: ", stringify!($method)))
                    })*
                }
            };
        }

        reject_port_calls!(async ProviderAccountStore {
            async fn get_account(
                &self,
                id: &ProviderAccountId,
            ) -> Result<Option<ProviderAccount>, StoreError> {
                let account = self.0.as_ref().expect("unexpected account lookup");
                assert_eq!(account.id(), id);
                Ok(Some(account.clone()))
            }
            async fn load_credential(
                &self,
                id: &ProviderAccountId,
                revision: CredentialRevision,
            ) -> Result<LoadedCredential, StoreError> {
                let account = self.get_account(id).await?.unwrap();
                assert_eq!(account.revision(), revision);
                let fields = serde_json::json!({"access_token":"fixture", "refresh_token":"fixture"});
                Ok(LoadedCredential {
                    account,
                    credential: ovload_core::account::PlaintextCredential::new(fields.as_object().unwrap().clone()),
                })
            }
        } rejecting {
            fn try_lock_auto_os_persona(&self, _: &ProviderAccountId, _: ovload_core::account::ClientOsFamily) -> Result<bool, StoreError>;
            fn create_account(&self, _: NewProviderAccount) -> Result<(), StoreError>;
            fn list_accounts(&self) -> Result<Vec<ProviderAccount>, StoreError>;
            fn list_for_provider(
                &self,
                _: &ProviderKind,
                _: Option<&[ProviderAccountId]>,
            ) -> Result<Vec<ProviderAccount>, StoreError>;
            fn list_refresh_candidates(
                &self,
                _: ProviderRefreshQuery,
            ) -> Result<Vec<LoadedCredential>, StoreError>;
            fn load_current_credential(
                &self,
                _: &ProviderAccountId,
            ) -> Result<LoadedCredential, StoreError>;
            fn compare_and_swap_credential(
                &self,
                _: CredentialCasUpdate,
            ) -> Result<CredentialCasOutcome, StoreError>;
            fn get_quotas(
                &self,
                _: &[ProviderAccountId],
            ) -> Result<Vec<QuotaObservation>, StoreError>;
            fn compare_and_swap_quota(
                &self,
                _: QuotaObservation,
            ) -> Result<QuotaWriteOutcome, StoreError>;
            fn touch_quota_observation(
                &self,
                _: QuotaObservationTouch,
            ) -> Result<QuotaWriteOutcome, StoreError>;
            fn apply_quota_access(
                &self,
                _: QuotaAccessChange,
            ) -> Result<QuotaWriteOutcome, StoreError>;
            fn apply_state_change(&self, _: AccountStateChange) -> Result<(), StoreError>;
            fn update_account(&self, _: ProviderAccountUpdate) -> Result<(), StoreError>;
            fn set_enabled(&self, _: &ProviderAccountId, _: bool) -> Result<(), StoreError>;
            fn delete_account(&self, _: &ProviderAccountId) -> Result<(), StoreError>;
        });

        reject_port_calls!(async OperationalDiagnostics {
            fn record_failure(&self, _: OperationalFailure) -> Result<(), StoreError>;
        });

        reject_port_calls!(ProviderSessionAffinityPort {
            fn load<'a>(
                &'a self,
                _: &'a ProviderKind,
                _: &'a ProviderSessionAffinityKey,
            ) -> PortFuture<'a, Option<ProviderSessionBinding>>;
            fn compare_and_bind<'a>(
                &'a self,
                _: &'a ProviderKind,
                _: &'a ProviderSessionAffinityKey,
                _: Option<&'a ProviderSessionBinding>,
                _: &'a ProviderAccountId,
                _: Duration,
            ) -> PortFuture<'a, Option<ProviderSessionBinding>>;
            fn load_alias<'a>(
                &'a self,
                _: &'a ProviderKind,
                _: &'a ProviderSessionAffinityKey,
            ) -> PortFuture<'a, Option<ProviderSessionAlias>>;
            fn bind_alias<'a>(
                &'a self,
                _: &'a ProviderKind,
                _: &'a ProviderSessionAffinityKey,
                _: &'a ProviderSessionAlias,
                _: Duration,
            ) -> PortFuture<'a, bool>;
        });

        reject_port_calls!(ProviderSessionExclusionPort {
            fn load<'a>(
                &'a self,
                _: &'a ProviderKind,
                _: &'a ProviderSessionAffinityKey,
            ) -> PortFuture<'a, Option<ProviderSessionExclusions>>;
            fn record_failure<'a>(
                &'a self,
                _: &'a ProviderKind,
                _: &'a ProviderSessionAffinityKey,
                _: &'a ProviderAccountId,
                _: Duration,
            ) -> PortFuture<'a, ProviderSessionExclusions>;
            fn clear<'a>(
                &'a self,
                _: &'a ProviderKind,
                _: &'a ProviderSessionAffinityKey,
                _: &'a str,
            ) -> PortFuture<'a, bool>;
        });

        reject_port_calls!(ProviderCatalogCachePort {
            fn replace<'a>(
                &'a self,
                _: &'a ProviderCatalogCacheKey,
                _: &'a OpaqueProviderData,
                _: Duration,
            ) -> PortFuture<'a, ()>;
            fn read<'a>(
                &'a self,
                _: &'a ProviderCatalogCacheKey,
            ) -> PortFuture<'a, Option<OpaqueProviderData>>;
        });

        reject_port_calls!(ProviderArtifactProfileCachePort {
            fn replace_if_newer(
                &self,
                _: ProviderArtifactProfile,
                _: Duration,
            ) -> PortFuture<'_, bool>;
            fn read<'a>(
                &'a self,
                _: &'a ProviderKind,
                _: &'a str,
            ) -> PortFuture<'a, Option<ProviderArtifactProfile>>;
        });

        reject_port_calls!(ProviderCooldownPort {
            fn put_if_later(&self, _: ProviderCooldown) -> PortFuture<'_, bool>;
            fn read<'a>(
                &'a self,
                _: &'a ProviderAccountId,
            ) -> PortFuture<'a, Option<ProviderCooldown>>;
            fn clear<'a>(
                &'a self,
                _: &'a ProviderAccountId,
                _: CredentialRevision,
            ) -> PortFuture<'a, bool>;
            fn put_scoped_if_later(&self, _: ProviderScopedCooldown) -> PortFuture<'_, bool>;
            fn read_scoped<'a>(
                &'a self,
                _: &'a ProviderAccountId,
                _: &'a ProviderCooldownScope,
            ) -> PortFuture<'a, Option<ProviderScopedCooldown>>;
            fn clear_scoped<'a>(
                &'a self,
                _: &'a ProviderAccountId,
                _: &'a ProviderCooldownScope,
                _: CredentialRevision,
            ) -> PortFuture<'a, bool>;
            fn clear_all<'a>(&'a self, _: &'a ProviderAccountId) -> PortFuture<'a, bool>;
            fn record_capacity_failure<'a>(
                &'a self,
                _: &'a ProviderAccountId,
                _: Duration,
                _: u32,
            ) -> PortFuture<'a, u32>;
            fn clear_after_success<'a>(
                &'a self,
                _: &'a ProviderAccountId,
                _: CredentialRevision,
            ) -> PortFuture<'a, ()>;
            fn capacity_peak_in_flight<'a>(
                &'a self,
                _: &'a ProviderAccountId,
            ) -> PortFuture<'a, Option<u32>>;
        });

        reject_port_calls!(ProviderCredentialStatePort {
            fn replace(&self, _: ProviderCredentialState) -> PortFuture<'_, ()>;
            fn read<'a>(
                &'a self,
                _: &'a ProviderAccountId,
            ) -> PortFuture<'a, Option<ProviderCredentialState>>;
            fn clear<'a>(&'a self, _: &'a ProviderAccountId) -> PortFuture<'a, bool>;
            fn record_refresh_backoff<'a>(
                &'a self,
                _: &'a ProviderAccountId,
                _: Duration,
            ) -> PortFuture<'a, u32>;
            fn clear_refresh_backoff<'a>(&'a self, _: &'a ProviderAccountId) -> PortFuture<'a, ()>;
        });

        reject_port_calls!(ProviderLeasePort {
            fn load_state<'a>(
                &'a self,
                _: &'a ClientApiKeyId,
                _: &'a ProviderKind,
                _: &'a [ProviderAccountId],
                _: ProviderConcurrencyPool,
            ) -> PortFuture<'a, ProviderSchedulingState>;
            fn try_acquire(
                &self,
                _: ProviderLeaseRequest,
            ) -> PortFuture<'_, ProviderLeaseAcquisition>;
        });

        reject_port_calls!(OAuthPendingFlowPort {
            fn put_if_absent(&self, _: NewOAuthPendingFlow) -> PortFuture<'_, OAuthPendingPutOutcome>;
            fn claim_if_owner<'a>(
                &'a self,
                _: &'a ProviderKind,
                _: &'a OAuthPendingBinding,
                _: &'a OAuthPendingBinding,
                _: &'a OAuthPendingBinding,
                _: Duration,
            ) -> PortFuture<'a, OAuthPendingClaimOutcome>;
            fn release_claim<'a>(
                &'a self,
                _: &'a ProviderKind,
                _: &'a OAuthPendingBinding,
                _: &'a OAuthPendingBinding,
                _: &'a OAuthPendingBinding,
            ) -> PortFuture<'a, OAuthPendingReleaseOutcome>;
            fn consume_claim<'a>(
                &'a self,
                _: &'a ProviderKind,
                _: &'a OAuthPendingBinding,
                _: &'a OAuthPendingBinding,
                _: &'a OAuthPendingBinding,
            ) -> PortFuture<'a, OAuthPendingConsumeOutcome>;
        });

        impl ProviderRuntimePolicyPort for UnpolledPorts {
            fn load_refresh_policy(&self) -> PortFuture<'_, ProviderRefreshPolicy> {
                assert!(self.0.is_some(), "unexpected refresh policy lookup");
                Box::pin(async { ProviderRefreshPolicy::try_new(Duration::from_secs(300), std::num::NonZeroU32::MIN) })
            }
        }

        pub(super) fn new() -> ProviderStorePorts {
            with_account(None)
        }

        pub(super) fn with_account(account: Option<ProviderAccount>) -> ProviderStorePorts {
            let ports = Arc::new(UnpolledPorts(account));
            ProviderStorePorts::new(
                ports.clone(),
                ports.clone(),
                ports.clone(),
                ports.clone(),
                ports.clone(),
                ports.clone(),
                ports.clone(),
                ports.clone(),
                ports.clone(),
                ports.clone(),
                ports,
            )
        }
    }

    #[tokio::test]
    async fn disabled_diagnostic_catalog_does_not_expire_rejected_oauth_grant() {
        use ovload_admin::ports::provider::ProviderAdminErrorKind;
        use ovload_core::{account::{CredentialRevision, ProviderAccountId, QuotaState}, routing::ProviderKind};

        let kind = ProviderKind::new("gemini").unwrap();
        let account = ProviderAccount::new(
            ProviderAccountId::new("acct_disabled_diagnostic").unwrap(),
            kind.clone(),
            "Disabled diagnostic fixture".to_owned(),
            None,
            "oauth".to_owned(),
            CredentialRevision::new(1).unwrap(),
            Some(SystemTime::UNIX_EPOCH),
        ).with_account_facts(false, CredentialState::Ready, QuotaState::unknown(), None, None);
        let provider = GeminiProvider::new(
            kind,
            crate::GeminiConfig::default(),
            unpolled_ports::with_account(Some(account.clone())),
            Arc::new(crate::transport::http2::GatewayHttp2Transport::new(1).unwrap()),
        );
        let body = serde_json::json!({"error":"invalid_grant"});
        let failure = response_failure("oauth_automatic_refresh", 400, Some(&body));
        let result = crate::provider::TEST_REFRESH_FAILURE.scope(
            failure,
            provider.account_catalog_with_state_mutation(account.id(), false, account.enabled()),
        ).await;
        assert!(matches!(result, Err(error) if error.kind() == ProviderAdminErrorKind::CredentialRefreshRequired));
        let persisted = provider.repository().get_account(account.id()).await.unwrap();
        assert_eq!(persisted.credential_state(), CredentialState::Ready);
        assert!(persisted.last_error_reason().is_none());
    }

    #[test]
    fn stream_attempt_confirms_model_bound_and_model_less_candidates() {
        use ovload_core::{
            account::{CredentialRevision, ProviderAccount, ProviderAccountId},
            engine::{AccountAttemptContext, ModelRequestId, RequestAttemptContext},
            lifecycle::Deadline,
            operation::{
                GenerateRequest, ImageRequest, ImageRequestKind, OperationKind, ProtocolPayload,
                RawJsonPayload,
            },
            policy::ClientApiKeyId,
            provider_ports::ProviderCooldownScope,
            routing::{
                ConfigRevision, ModelCapabilities, ProviderKind, ProviderModel, PublicModelId,
                RuntimeAccount, RuntimeAccountDirectory, RuntimeSnapshot,
            },
            settings::SettingsValues,
        };

        let kind = ProviderKind::new("gemini").unwrap();
        let provider = Arc::new(GeminiProvider::new(
            kind.clone(),
            crate::GeminiConfig::default(),
            unpolled_ports::new(),
            Arc::new(crate::transport::http2::GatewayHttp2Transport::new(1).unwrap()),
        ));
        let model = UpstreamModelId::new("gemini-4-neon").unwrap();
        let account_id = ProviderAccountId::new("acct_gemini").unwrap();
        let account = ProviderAccount::new(
            account_id.clone(),
            kind.clone(),
            "Antigravity".to_owned(),
            None,
            "oauth".to_owned(),
            CredentialRevision::new(1).unwrap(),
            None,
        );
        let body = serde_json::json!({"input": "hello", "reasoning_effort": "medium"});
        let operation = Operation::Generate(GenerateRequest::from_protocol_payload(
            ProtocolPayload::json_object("openai", body.as_object().unwrap().clone()).unwrap(),
        ));
        let catalog = crate::transport::catalog::GeminiCatalogSnapshot::from_catalog_entries([(
            "gemini-4-neon-medium".to_owned(),
            None,
            Some(model.as_str().to_owned()),
        )]);
        let revision = account.revision();
        let write = provider.account_catalogs.begin(&account_id, revision);
        provider.account_catalogs.commit(&write, revision, catalog).unwrap();
        let effort = extract_requested_effort(&operation).unwrap();
        assert_eq!(
            provider
                .resolve_upstream_model(&account, &model, effort.as_deref(), operation.kind())
                .as_deref(),
            Some("gemini-4-neon-medium")
        );

        let snapshot = RuntimeSnapshot::new(
            ConfigRevision::new(1).unwrap(),
            SettingsValues::new(3, Default::default(), None, None),
            vec![kind.clone()],
            vec![ProviderModel::new(
                kind.clone(),
                model.clone(),
                ModelCapabilities::new(BTreeSet::from([OperationKind::Generate]), None),
            )],
            Vec::new(),
        )
        .unwrap()
        .with_account_directory(Arc::new(RuntimeAccountDirectory::new(
            [(account_id.clone(), RuntimeAccount::new(kind.clone(), BTreeSet::new()))].into(),
        )));
        let plan = snapshot
            .plan(
                &PublicModelId::new(model.as_str()).unwrap(),
                &operation,
                snapshot.all_account_scope(),
                &Default::default(),
            )
            .unwrap();
        let candidate = &plan.candidates()[0];
        let lease = |model| {
            Arc::new(SelectedGeminiAccount {
                account: account.clone(),
                cooldown_scope: ProviderCooldownScope::upstream_model(model),
                _guard: Box::new(()),
            })
        };
        let context = |model: &UpstreamModelId, account_context| {
            AttemptContext::new(
                RequestAttemptContext::new(
                    ModelRequestId::new("req_gemini_metadata").unwrap(),
                    ClientApiKeyId::new("key_gemini").unwrap(),
                )
                .with_requested_model(Some(PublicModelId::new(model.as_str()).unwrap())),
                std::num::NonZeroU32::MIN,
                Deadline::default(),
                plan.account_selection_policy(),
                account_context,
                None,
                Default::default(),
            )
        };
        let stream = stream_attempt(
            Arc::clone(&provider),
            lease(model.clone()),
            candidate.upstream_model().cloned(),
            model.clone(),
            context(&model, AccountAttemptContext::default()),
            operation,
            Vec::new(),
        )
        .unwrap();
        assert!(stream.metadata().confirms(candidate));
        assert_eq!(stream.metadata().upstream_model(), Some(&model));

        let image_model = UpstreamModelId::new("gemini-image").unwrap();
        let image = Operation::GenerateImage(ImageRequest::from_raw_json(
            ImageRequestKind::Generation,
            RawJsonPayload::new("openai", Bytes::from_static(br#"{"prompt":"hello"}"#)).unwrap(),
        ));
        let diagnostic_plan = snapshot
            .plan_provider_endpoint(
                &kind,
                None,
                &image,
                snapshot.all_account_scope(),
                &Default::default(),
            )
            .unwrap();
        let diagnostic_candidate = &diagnostic_plan.candidates()[0];
        assert_eq!(diagnostic_candidate.upstream_model(), None);
        let stream = stream_attempt(
            provider,
            lease(image_model.clone()),
            None,
            image_model.clone(),
            context(
                &image_model,
                AccountAttemptContext::diagnostic(BTreeSet::new(), account_id, None),
            ),
            image,
            Vec::new(),
        )
        .unwrap();
        assert!(stream.metadata().confirms(diagnostic_candidate));
        assert_eq!(stream.metadata().upstream_model(), None);
    }

    #[test]
    fn native_rest_sse_rejects_truncated_usage_after_finish_reason() {
        let mut decoder = BoundedGenerateContentStreamDecoder::default();
        let first = decode_native_rest_frame(
            &mut decoder,
            b"data: {\"candidates\":[{\"finishReason\":\"STOP\"}],\"future\":true}\n\n",
            false,
        )
        .unwrap();
        assert_eq!(first.finish_reason.as_deref(), Some("STOP"));
        for eof in [false, true] {
            let raw: &[u8] = if eof {
                b"data: {\"usageMetadata\":"
            } else {
                b"data: {\"usageMetadata\":\n\n"
            };
            assert!(matches!(
                decode_native_rest_frame(&mut decoder, raw, eof),
                Err(ProtocolGeminiError::MalformedStreamEvent)
            ));
        }
        let mut decoder = BoundedGenerateContentStreamDecoder::new(32);
        assert!(matches!(
            decode_native_rest_frame(
                &mut decoder,
                b"data: {\"extension\":\"too large for this frame limit\"}\n\n",
                false
            ),
            Err(ProtocolGeminiError::FrameTooLarge { .. })
        ));
    }

    #[test]
    fn native_rest_json_keeps_extensions_and_finishes_with_billable_usage() {
        let model = "gemini-2.5-pro";
        let credential = crate::credential::model::GeminiCredentialEnvelope::for_api_key(
            "test-key",
            "https://relay.example",
        )
        .unwrap();
        let endpoint = generation_url(&credential, model, false).unwrap();
        assert_eq!(
            endpoint.path(),
            "/v1beta/models/gemini-2.5-pro:generateContent"
        );
        assert!(endpoint.query().is_none());

        let body = serde_json::json!({
            "contents":[{"parts":[{"text":"Hello","future_part_option":true}]}],
            "generationConfig":{"futureOption":42}, "futureField":{"enabled":true},
        });
        let outbound = encode_native_rest_body(body.as_object().unwrap(), model).unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&outbound).unwrap(), body);
        let mut image_body = body.as_object().unwrap().clone();
        image_body.get_mut("generationConfig").unwrap()["responseModalities"] =
            serde_json::json!(["TEXT", "IMAGE"]);
        let error = encode_native_rest_body(&image_body, model).unwrap_err();
        assert_eq!(error.kind(), ProviderErrorKind::InvalidRequest);
        assert_eq!(error.send_state(), UpstreamSendState::NotSent);

        let raw = Bytes::from_static(br#"{
          "responseId":"gem_test", "candidates":[{"content":{"parts":[{"text":"Hi"}]},"future":true}],
          "usageMetadata":{"promptTokenCount":100,"candidatesTokenCount":10,"totalTokenCount":110,"cachedContentTokenCount":20},
          "relayExtension":{}
        }"#);
        let mut decoder = BoundedGenerateContentStreamDecoder::default();
        let mut frame = decoder.decode_json_response(&raw).unwrap();
        finish_native_rest_response(&mut frame).unwrap();
        let mut canonical = GeminiCanonicalState::new(model, model);
        let mut facts = canonical.project_frame(&frame);
        facts.extend(canonical.finish(decoder.terminal_usage(), None).unwrap());
        let wire = ProtocolWireEvent::raw_json("gemini", raw.clone()).unwrap();
        let event = ProviderEvent::canonical_with_wire(facts, wire);
        assert_eq!(event.wire_event().unwrap().raw_json_body(), Some(&raw));
        let facts = event.canonical_facts();
        assert!(
            facts
                .iter()
                .any(|fact| matches!(fact, GatewayEvent::Usage(usage)
            if usage.input_tokens == Some(100) && usage.output_tokens == Some(10)
                && usage.cached_input_tokens == Some(20) && usage.total_tokens == Some(110)))
        );
        assert!(
            facts
                .iter()
                .any(|fact| matches!(fact, GatewayEvent::CalculatedCost(_)))
        );
        assert!(
            facts
                .iter()
                .any(|fact| matches!(fact, GatewayEvent::TextDelta(delta) if delta.text == "Hi"))
        );
        assert!(matches!(facts.last(), Some(GatewayEvent::Completed(_))));
    }

    #[test]
    fn count_tokens_uses_distinct_rest_and_cloud_code_envelopes() {
        let raw = br#"{"generateContentRequest":{"model":"models/old","contents":[{"parts":[{"fileData":{"fileUri":"gs://fixture/file","mimeType":"text/plain"}}]}],"cachedContent":"cachedContents/fixture","systemInstruction":{"parts":[{"text":"Count this"}]},"tools":[{"functionDeclarations":[{"name":"example","parameters":{"type":"object","additionalProperties":false}}]}]}}"#;
        let decode = |rest| -> Value {
            serde_json::from_slice(&encode_count_tokens_body(raw, "gemini-test", rest).unwrap()).unwrap()
        };
        let rest = decode(true);
        assert_eq!(rest["generateContentRequest"]["model"], "models/gemini-test");
        let cloud = decode(false);
        assert_eq!(cloud["request"]["model"], "models/gemini-test");
        assert_eq!(cloud["request"]["contents"], rest["generateContentRequest"]["contents"]);
        assert_eq!(cloud["request"]["systemInstruction"], rest["generateContentRequest"]["systemInstruction"]);
        assert_eq!(cloud.as_object().unwrap().len(), 1);
        for inner in [&rest["generateContentRequest"], &cloud["request"]] {
            assert_eq!(inner["cachedContent"], "cachedContents/fixture");
            assert_eq!(inner["contents"][0]["parts"][0]["fileData"]["fileUri"], "gs://fixture/file");
        }
        let parameters = "/tools/0/functionDeclarations/0/parameters";
        assert_eq!(cloud["request"].pointer(parameters).unwrap(), &serde_json::json!({"type":"object"}));
        assert_eq!(rest["generateContentRequest"].pointer(parameters).unwrap()["additionalProperties"], false);
        assert_eq!(parse_total_tokens(br#"{"totalTokens":17}"#), Some(17));
        assert_eq!(parse_total_tokens(br#"{"totalTokens":17,"error":{}}"#), None);
    }

    #[test]
    fn unsupported_models_strip_prepopulated_native_thinking_fields() {
        for (model, supports_thinking) in [("gemini-test", false), ("claude-test", true)] {
            for budget in [None, Some(1024)] {
                let mut payload = serde_json::from_value(serde_json::json!({
                    "model": model,
                    "generationConfig": {"thinkingConfig": {
                        "includeThoughts": true, "thinkingLevel": "HIGH", "thinkingBudget": budget,
                    }},
                })).unwrap();
                apply_native_thinking(&mut payload, None, supports_thinking, true).unwrap();
                let thinking = payload.generation_config.unwrap().thinking_config;
                if let Some(budget) = budget {
                    let thinking = thinking.unwrap();
                    assert_eq!(thinking.thinking_budget, Some(budget));
                    assert_eq!(thinking.thinking_level, None);
                    assert_eq!(thinking.include_thoughts, None);
                } else {
                    assert!(thinking.is_none());
                }
            }
        }
    }

    #[test]
    fn reasoning_summary_does_not_enable_thoughts_on_unsupported_models() {
        use ovload_core::operation::{GenerateRequest, ProtocolPayload};
        let body = serde_json::json!({"input":"Hello", "reasoning":{"summary":"auto"}});
        let body = body.as_object().unwrap();
        let operation = Operation::Generate(GenerateRequest::from_protocol_payload(
            ProtocolPayload::json_object("openai", body.clone()).unwrap(),
        ));
        let mut payload = operation_to_generate_content(&operation, "gemini-test").unwrap();
        assert!(wants_reasoning_summary(body));
        apply_native_thinking(&mut payload, None, false, true).unwrap();
        let document = serde_json::to_value(payload).unwrap();
        assert!(document.pointer("/generationConfig/thinkingConfig/includeThoughts").is_none());
    }

    #[tokio::test]
    async fn gzip_body_decodes_across_response_chunks() {
        let payload = b"data: {\"candidates\":[]}\n\n";
        let compressed = gzip_body(payload).unwrap();
        assert!(compressed.starts_with(&[0x1f, 0x8b]));
        let chunks = [Ok(compressed.slice(..3)), Ok(compressed.slice(3..))];
        let mut stream =
            UpstreamBodyStream(Box::pin(futures::stream::iter(chunks))).decode_gzip(true);
        let mut decoded = Vec::new();
        while let Some(chunk) = stream.next_chunk().await {
            decoded.extend_from_slice(&chunk.unwrap());
        }
        assert_eq!(decoded.as_slice(), payload);
    }

    #[test]
    fn converter_follows_protocol_before_inspecting_request_fields() {
        use ovload_core::operation::{GenerateRequest, ProtocolPayload};
        let operation = |protocol, body: serde_json::Value| {
            Operation::Generate(GenerateRequest::from_protocol_payload(
                ProtocolPayload::json_object(protocol, body.as_object().unwrap().clone()).unwrap(),
            ))
        };
        let ambiguous = serde_json::json!({"messages":[{"role":"user","content":"ignored"}],"input":"wrong protocol"});
        assert!(
            operation_to_generate_content(&operation("claude", ambiguous.clone()), "m").is_err()
        );
        assert!(operation_to_generate_content(&operation("unknown", ambiguous), "m").is_err());
        let messages = operation(
            "claude",
            serde_json::json!({
                "max_tokens":4, "messages":[{"role":"user","content":"actual"}], "stream":true
            }),
        );
        let converted = operation_to_generate_content(&messages, "m").unwrap();
        assert_eq!(
            converted.contents[0].parts[0].text.as_deref(),
            Some("actual")
        );
    }

    #[test]
    fn only_structured_account_scope_can_freeze_all_models() {
        assert!(!explicitly_account_limited(
            br#"{"error":{"message":"account quota exhausted"}}"#
        ));
        assert!(!explicitly_account_limited(
            br#"{"error":{"details":[{"metadata":{"quotaScope":"account"}}]}}"#
        ));
        assert!(explicitly_account_limited(br#"{"error":{"details":[{"@type":"type.googleapis.com/google.rpc.ErrorInfo","metadata":{"quotaScope":"ACCOUNT"}}]}}"#));
    }

    #[test]
    fn empty_or_partial_stream_requires_upstream_finish() {
        let mut state = GeminiCanonicalState::new("gemini", "gemini");
        assert!(state.finish(&StreamTerminalUsage::Unknown, None).is_err());
        let _ = state.project_frame(&DecodedGeminiChunk {
            parts: vec![GeminiStreamPart::Text("partial".into())],
            ..Default::default()
        });
        assert!(state.finish(&StreamTerminalUsage::Unknown, None).is_err());
    }

    #[test]
    fn separate_tool_and_finish_frames_preserve_terminal_reason() {
        for (upstream, expected) in [
            ("STOP", FinishReason::ToolCall),
            ("MAX_TOKENS", FinishReason::Length),
            ("SAFETY", FinishReason::ContentFilter),
        ] {
            let mut state = GeminiCanonicalState::new("gemini", "gemini");
            let _ = state.project_frame(&DecodedGeminiChunk {
                parts: vec![GeminiStreamPart::FunctionCall(
                    ovload_protocol::gemini::GeminiFunctionCall {
                        id: Some("tool".into()),
                        name: "weather".into(),
                        args: serde_json::json!({}),
                    },
                )],
                ..Default::default()
            });
            let _ = state.project_frame(&DecodedGeminiChunk {
                finish_reason: Some(upstream.into()),
                ..Default::default()
            });
            let facts = state.finish(&StreamTerminalUsage::Unknown, None).unwrap();
            assert!(
                matches!(facts.last(), Some(GatewayEvent::Completed(meta)) if meta.finish_reason() == Some(expected))
            );
        }
    }
    #[test]
    fn projects_parts_in_upstream_order() {
        let mut decoder = BoundedGenerateContentStreamDecoder::default();
        let frames = decoder.push(br#"data: {"candidates":[{"content":{"parts":[{"text":"answer"},{"text":"late","thought":true},{"functionCall":{"name":"lookup"}},{"text":"next"}]}}]}

"#).unwrap();
        let mut state = GeminiCanonicalState::new("gemini", "gemini");
        let facts = state.project_frame(&frames[0]);
        let order: Vec<_> = facts
            .iter()
            .filter_map(|fact| match fact {
                GatewayEvent::TextDelta(text) => Some(text.text.as_str()),
                GatewayEvent::ReasoningDelta(thought) => Some(thought.text.as_str()),
                GatewayEvent::ToolCallDelta(tool) => tool.name.as_deref(),
                _ => None,
            })
            .collect();
        assert_eq!(order, ["answer", "late", "lookup", "next"]);
    }
    #[test]
    fn cross_protocol_effort_uses_the_native_gemini_4_level() {
        let mut payload = GenerateContentPayload {
            model: "gemini-4-hydrogen-high".into(),
            ..Default::default()
        };
        apply_native_thinking(&mut payload, Some("xhigh"), true, true).unwrap();
        let thinking = payload
            .generation_config
            .as_mut()
            .unwrap()
            .thinking_config
            .as_mut()
            .unwrap();
        assert_eq!(thinking.thinking_level.as_deref(), Some("EXTRA_HIGH"));
        assert_eq!(thinking.include_thoughts, Some(true));
        thinking.thinking_budget = Some(128);
        assert!(apply_native_thinking(&mut payload, Some("xhigh"), true, true).is_err());

        let mut claude = GenerateContentPayload {
            model: "claude-sonnet-high".into(),
            ..Default::default()
        };
        apply_native_thinking(&mut claude, Some("high"), true, true).unwrap();
        assert!(claude.generation_config.is_none());
    }
}
