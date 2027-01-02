//! HTTP audio adapters for the OpenAI and xAI data planes.

use std::net::SocketAddr;

use axum::{
    Json, Router,
    body::{Body, Bytes, to_bytes},
    extract::{ConnectInfo, DefaultBodyLimit, Extension, FromRequest, Multipart, Request, State},
    http::{HeaderValue, Method, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use ovload_core::{
    engine::execution::{
        AuthenticatedClient, ClientTransport, ExecutionRequestMetadata, PreparedExecutionRequest,
        StartProviderExecution, StartedExecution,
    },
    event::GatewayEvent,
    operation::{
        GenerateRequest, Operation, ProtocolPayload, ProviderHttpHeader, ProviderHttpMethod,
        ProviderHttpRequest, RawHttpPayload,
    },
    routing::{ProviderKind, PublicModelId, UpstreamModelId},
};
use serde_json::{Map, Value, json};

use crate::{ApiState, request_context::request_client_context};

use super::{
    auth::{authenticate_client, client_access_error_response},
    error::{engine_error_response, gateway_error_response, openai_error_response},
    middleware::PendingExecution,
    service::OpenAiService,
    with_model_request_id,
};

const MAX_BYTES: usize = 32 * 1024 * 1024;

pub(super) fn router() -> Router<ApiState> {
    let mut router = Router::new();
    for prefix in ["", "/v1"] {
        for path in [
            "/audio/transcriptions",
            "/audio/translations",
            "/audio/speech",
            "/tts",
            "/stt",
        ] {
            router = router.route(&format!("{prefix}{path}"), post(audio));
        }
        router = router
            .route(&format!("{prefix}/custom-voices"), get(audio).post(audio))
            .route(
                &format!("{prefix}/custom-voices/{{voice_id}}"),
                get(audio).patch(audio).delete(audio),
            )
            .route(
                &format!("{prefix}/custom-voices/{{voice_id}}/audio"),
                get(audio),
            );
    }
    router
}

async fn audio(
    State(state): State<ApiState>,
    connect_info: Option<Extension<ConnectInfo<SocketAddr>>>,
    request: Request,
) -> Response {
    let service = state.openai();
    let client = match authenticate_client(service, request.headers()).await {
        Ok(client) => client,
        Err(error) => return client_access_error_response(error),
    };
    let (parts, body) = request.into_parts();
    let endpoint = parts.uri.path().to_owned();
    let path = endpoint.strip_prefix("/v1").unwrap_or(&endpoint);
    let method = match parts.method {
        Method::GET => ProviderHttpMethod::Get,
        Method::POST => ProviderHttpMethod::Post,
        Method::PATCH => ProviderHttpMethod::Patch,
        Method::DELETE => ProviderHttpMethod::Delete,
        _ => return StatusCode::METHOD_NOT_ALLOWED.into_response(),
    };
    let body = match to_bytes(body, MAX_BYTES).await {
        Ok(body) => body,
        Err(error)
            if std::error::Error::source(&error)
                .is_some_and(|source| source.is::<http_body_util::LengthLimitError>()) =>
        {
            return openai_error_response(
                StatusCode::PAYLOAD_TOO_LARGE,
                "Audio request exceeds 32 MiB",
                "invalid_request_error",
                "request_body_too_large",
            )
            .into_response();
        }
        Err(_) => return invalid("Could not read audio request body"),
    };
    let content_type = parts.headers.get(header::CONTENT_TYPE).cloned();
    let (client_ip, user_agent) = request_client_context(
        &parts.headers,
        connect_info.map(|Extension(ConnectInfo(address))| address),
    );
    let metadata = ExecutionRequestMetadata {
        client_os: crate::request_context::detect_client_os(&parts.headers),
        protocol: "audio".to_owned(),
        endpoint: endpoint.clone(),
        transport: ClientTransport::HttpJson,
        stream: false,
        client_ip,
        user_agent,
        request_host: crate::request_context::request_host(&parts.headers),
        previous_response_id: None,
    };
    let scope = client.policy().account_scope();
    let xai_only = scope
        .provider_kinds()
        .iter()
        .any(|kind| kind.as_str() == "xai_api")
        && !scope
            .provider_kinds()
            .iter()
            .any(|kind| kind.as_str() == "openai_api");

    let mut upstream = AudioRequest {
        provider: "xai_api",
        endpoint: "xai-custom-voices",
        method,
        content_type,
        body,
        query: parts.uri.query().map(str::to_owned),
        model: None,
        context: Map::new(),
    };
    let mut transcript_format = None;
    match path {
        "/audio/transcriptions" | "/audio/translations" => {
            let fields = match transcription_fields(&upstream).await {
                Ok(fields) => fields,
                Err(message) => return invalid(message),
            };
            let Some(model) = fields.model.as_deref() else {
                return invalid("Expected a multipart model field");
            };
            upstream.model = Some(model.to_owned());
            if model.trim().to_ascii_lowercase().contains("gemini") {
                return gemini_transcription(
                    service,
                    client,
                    metadata,
                    fields,
                    path == "/audio/translations",
                )
                .await;
            }
            if path == "/audio/transcriptions" && (xai_only || is_xai_model(model)) {
                let Some(format) = TranscriptFormat::parse(fields.response_format.as_deref())
                else {
                    return invalid("xAI transcription supports response_format=json or text");
                };
                transcript_format = Some(format);
                upstream.endpoint = "audio-transcriptions";
                // Grok accepts file and language as multipart fields and selects its voice model.
                let (body, content_type) = xai_transcription_body(&fields);
                upstream.body = body;
                upstream.content_type = Some(content_type);
            } else {
                upstream.provider = "openai_api";
                upstream.endpoint = if path == "/audio/transcriptions" {
                    "audio-transcriptions"
                } else {
                    "audio-translations"
                };
            }
        }
        "/audio/speech" => {
            let Some(body) = json_body(&upstream) else {
                return invalid("Expected a JSON speech request");
            };
            let Some(model) = body.get("model").and_then(Value::as_str) else {
                return invalid("Expected a speech model");
            };
            upstream.model = Some(model.to_owned());
            upstream.endpoint = "audio-speech";
            if xai_only || is_xai_model(model) {
                let Some(body) = xai_speech_body(&body) else {
                    return invalid("Expected input, voice and a supported xAI output codec");
                };
                upstream.body = body;
            } else {
                upstream.provider = "openai_api";
            }
        }
        "/tts" => {
            upstream.endpoint = "xai-tts";
            if json_body(&upstream).is_none() {
                return invalid("Expected JSON for xAI text to speech");
            }
        }
        "/stt" => {
            upstream.endpoint = "xai-stt";
            if !upstream.has_content_type("multipart/form-data") {
                return invalid("Expected multipart/form-data for xAI speech to text");
            }
        }
        "/custom-voices" if method == ProviderHttpMethod::Post => {
            if !upstream.has_content_type("multipart/form-data") {
                return invalid("Expected multipart/form-data with reference audio");
            }
        }
        "/custom-voices" => {}
        _ => {
            let Some(voice_path) = path.strip_prefix("/custom-voices/") else {
                return StatusCode::NOT_FOUND.into_response();
            };
            let (voice_id, reference_audio) = voice_path
                .strip_suffix("/audio")
                .map_or((voice_path, false), |id| (id, true));
            if voice_id.is_empty()
                || voice_id.len() > 128
                || !voice_id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
            {
                return invalid("Invalid custom voice identifier");
            }
            if method == ProviderHttpMethod::Patch && json_body(&upstream).is_none() {
                return invalid("Expected JSON custom voice metadata");
            }
            upstream
                .context
                .insert("voice_id".to_owned(), json!(voice_id));
            upstream
                .context
                .insert("reference_audio".to_owned(), json!(reference_audio));
        }
    }
    if matches!(method, ProviderHttpMethod::Get | ProviderHttpMethod::Delete)
        && !upstream.body.is_empty()
    {
        return invalid("Unexpected audio request body");
    }
    let provider = ProviderKind::new(upstream.provider).expect("static provider identifier");
    let upstream_model = match upstream
        .model
        .take()
        .map(UpstreamModelId::from_client_wire)
        .transpose()
    {
        Ok(model) => model,
        Err(_) => return invalid("Invalid audio model"),
    };
    let operation = match upstream.into_operation() {
        Ok(operation) => operation,
        Err(_) => return invalid("Invalid audio request"),
    };
    let started = match service
        .start_bound_provider_endpoint(StartProviderExecution {
            client,
            provider,
            upstream_model,
            operation,
            metadata,
        })
        .await
    {
        Ok(started) => started,
        Err(error) => return gateway_error_response(&error),
    };
    crate::provider::collect_audio_response(started, transcript_format).await
}

struct AudioRequest {
    provider: &'static str,
    endpoint: &'static str,
    method: ProviderHttpMethod,
    content_type: Option<HeaderValue>,
    body: Bytes,
    query: Option<String>,
    model: Option<String>,
    context: Map<String, Value>,
}

impl AudioRequest {
    fn has_content_type(&self, expected: &str) -> bool {
        self.content_type
            .as_ref()
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| {
                value
                    .split(';')
                    .next()
                    .is_some_and(|mime| mime.trim().eq_ignore_ascii_case(expected))
            })
    }

    fn into_operation(self) -> Result<Operation, ovload_core::validation::OperationError> {
        let headers = self
            .content_type
            .into_iter()
            .map(|value| {
                ProviderHttpHeader::new("content-type", Bytes::copy_from_slice(value.as_bytes()))
            })
            .collect();
        let payload = RawHttpPayload::new("audio", self.body)?.with_context(self.context);
        ProviderHttpRequest::new(self.endpoint, self.method, self.query, headers, payload)
            .map(Operation::ProviderHttp)
    }
}

fn json_body(request: &AudioRequest) -> Option<Map<String, Value>> {
    if !request.has_content_type("application/json") {
        return None;
    }
    serde_json::from_slice(&request.body).ok()
}

fn is_xai_model(model: &str) -> bool {
    model.starts_with("grok-") || model.starts_with("xai/") || model.starts_with("xai-")
}

fn xai_speech_body(body: &Map<String, Value>) -> Option<Bytes> {
    let codec = body
        .get("response_format")
        .map_or(Some("mp3"), Value::as_str)?;
    if !matches!(codec, "mp3" | "wav" | "pcm" | "mulaw" | "alaw") {
        return None;
    }
    let mut request = json!({
        "text": body.get("input")?.as_str()?,
        "voice_id": body.get("voice")?.as_str()?,
        "language": body.get("language").and_then(Value::as_str).unwrap_or("auto"),
        "output_format": {"codec": codec},
    });
    if let Some(speed) = body.get("speed") {
        request["speed"] = speed.clone();
    }
    serde_json::to_vec(&request).ok().map(Bytes::from)
}

struct AudioFile {
    data: Bytes,
    filename: Option<String>,
    mime: Option<String>,
}

#[derive(Default)]
struct TranscriptionFields {
    model: Option<String>,
    file: Option<AudioFile>,
    prompt: Option<String>,
    language: Option<String>,
    response_format: Option<String>,
}

async fn transcription_fields(request: &AudioRequest) -> Result<TranscriptionFields, &'static str> {
    let invalid = "Expected a valid multipart audio request with one file";
    let mut multipart_request = Request::new(Body::from(request.body.clone()));
    if let Some(content_type) = request.content_type.clone() {
        multipart_request
            .headers_mut()
            .insert(header::CONTENT_TYPE, content_type);
    }
    DefaultBodyLimit::max(MAX_BYTES).apply(&mut multipart_request);
    let mut multipart = Multipart::from_request(multipart_request, &())
        .await
        .map_err(|_| invalid)?;
    let mut fields = TranscriptionFields::default();
    while let Some(mut field) = multipart.next_field().await.map_err(|_| invalid)? {
        let target = match field.name() {
            Some("file") if fields.file.is_none() => {
                let filename = field.file_name().map(str::to_owned);
                let mime = field.content_type().map(str::to_owned);
                let data = field.bytes().await.map_err(|_| invalid)?;
                fields.file = Some(AudioFile {
                    data,
                    filename,
                    mime,
                });
                continue;
            }
            Some("file") => return Err(invalid),
            Some("model") => &mut fields.model,
            Some("prompt") => &mut fields.prompt,
            Some("language") => &mut fields.language,
            Some("response_format") => &mut fields.response_format,
            _ => continue,
        };
        if target.is_some() {
            return Err("Duplicate audio multipart field");
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = field.chunk().await.map_err(|_| invalid)? {
            if bytes.len() + chunk.len() > 16 * 1024 {
                return Err("Audio multipart text field is too large");
            }
            bytes.extend_from_slice(&chunk);
        }
        *target = Some(String::from_utf8(bytes).map_err(|_| invalid)?);
    }
    if fields.file.as_ref().is_none_or(|file| file.data.is_empty()) {
        return Err(invalid);
    }
    Ok(fields)
}

fn xai_transcription_body(fields: &TranscriptionFields) -> (Bytes, HeaderValue) {
    let file = fields.file.as_ref().expect("validated audio file");
    let boundary = format!("ovload-{}", uuid::Uuid::now_v7().simple());
    let mime = file
        .mime
        .as_deref()
        .filter(|mime| mime.starts_with("audio/") && !mime.contains(['\r', '\n']))
        .unwrap_or("application/octet-stream");
    let filename = file
        .filename
        .as_deref()
        .filter(|name| {
            name.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        })
        .unwrap_or("audio");
    let mut body = Vec::with_capacity(file.data.len() + 512);
    body.extend_from_slice(format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\nContent-Type: {mime}\r\n\r\n"
    ).as_bytes());
    body.extend_from_slice(&file.data);
    if let Some(language) = &fields.language {
        body.extend_from_slice(format!(
            "\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"language\"\r\n\r\n{language}"
        ).as_bytes());
    }
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    let content_type = HeaderValue::from_str(&format!("multipart/form-data; boundary={boundary}"))
        .expect("generated multipart boundary");
    (Bytes::from(body), content_type)
}

#[derive(Clone, Copy)]
pub(crate) enum TranscriptFormat {
    Json,
    Text,
}

impl TranscriptFormat {
    fn parse(value: Option<&str>) -> Option<Self> {
        match value {
            None | Some("json") => Some(Self::Json),
            Some("text") => Some(Self::Text),
            _ => None,
        }
    }

    pub(crate) fn response(self, transcript: String) -> Response {
        match self {
            Self::Json => Json(json!({"text": transcript})).into_response(),
            Self::Text => transcript.into_response(),
        }
    }
}

async fn gemini_transcription(
    service: &OpenAiService,
    client: AuthenticatedClient,
    metadata: ExecutionRequestMetadata,
    fields: TranscriptionFields,
    translate: bool,
) -> Response {
    let Some(format) = TranscriptFormat::parse(fields.response_format.as_deref()) else {
        return invalid("Gemini transcription supports response_format=json or text");
    };
    let Some(public_model) = fields
        .model
        .and_then(|model| PublicModelId::from_client_wire(model).ok())
    else {
        return invalid("Invalid Gemini model");
    };
    let Some(file) = fields.file else {
        return invalid("Missing audio file");
    };
    let mime = file
        .mime
        .as_deref()
        .filter(|mime| mime.starts_with("audio/"))
        .or_else(|| {
            let (_, extension) = file.filename.as_deref()?.rsplit_once('.')?;
            ovload_protocol::openai::audio::audio_mime(&extension.to_ascii_lowercase())
        });
    let Some(mime) = mime else {
        return invalid("Unknown audio file format");
    };
    let mut prompt = if translate {
        "Translate the speech in the audio to English. Return only the translation.".to_owned()
    } else {
        "Transcribe the speech in the audio verbatim. Return only the transcript.".to_owned()
    };
    if let Some(language) = fields.language.as_deref().filter(|_| !translate) {
        prompt.push_str(&format!(" Expected speech language: {language}."));
    }
    if let Some(hint) = fields.prompt {
        prompt.push_str(&format!(" Transcription context: {hint}"));
    }
    let wire = json!({
        "contents": [{"role": "user", "parts": [
            {"inlineData": {"mimeType": mime, "data": STANDARD.encode(&file.data)}},
            {"text": prompt}
        ]}],
        "generationConfig": {"candidateCount": 1}
    });
    let Value::Object(wire) = wire else {
        unreachable!()
    };
    let payload = ProtocolPayload::json_object("gemini", wire).expect("static protocol identifier");
    let execution = service.execution();
    let prepared = match execution.prepare_execution(client).await {
        Ok(prepared) => prepared,
        Err(error) => return gateway_error_response(&error),
    };
    let started = match execution
        .start_prepared(
            prepared,
            PreparedExecutionRequest {
                public_model,
                operation: Operation::Generate(GenerateRequest::from_protocol_payload(payload)),
                metadata,
            },
        )
        .await
    {
        Ok(started) => started,
        Err(error) => return gateway_error_response(&error),
    };
    collect_gemini_transcript(started, format).await
}

async fn collect_gemini_transcript(
    started: StartedExecution,
    format: TranscriptFormat,
) -> Response {
    let mut execution = PendingExecution::new(started.session);
    let session = execution
        .session_mut()
        .expect("new execution has a session");
    let response = match session.collect_uncommitted_bounded(MAX_BYTES).await {
        Err(error) => {
            let response = execution
                .record_response_status(engine_error_response(&error))
                .await;
            execution.cancel_and_finalize().await;
            response
        }
        Ok(events) => {
            let mut transcript = String::new();
            for event in events {
                let (events, _) = event.into_parts();
                for event in events {
                    if let GatewayEvent::TextDelta(delta) = event {
                        transcript.push_str(&delta.text);
                    }
                }
            }
            match session
                .commit_downstream(Some(StatusCode::OK.as_u16()))
                .await
            {
                Ok(()) if session.is_finalized() => {
                    execution.disarm();
                    format.response(transcript)
                }
                result => {
                    let response = match result {
                        Err(error) => engine_error_response(&error),
                        Ok(()) => openai_error_response(
                            StatusCode::BAD_GATEWAY,
                            "Could not deliver Gemini transcript",
                            "server_error",
                            "invalid_upstream_response",
                        )
                        .into_response(),
                    };
                    let response = execution.record_response_status(response).await;
                    execution.cancel_and_finalize().await;
                    response
                }
            }
        }
    };
    with_model_request_id(response, &started.request_id)
}

fn invalid(message: &'static str) -> Response {
    openai_error_response(
        StatusCode::BAD_REQUEST,
        message,
        "invalid_request_error",
        "invalid_audio_request",
    )
    .into_response()
}
