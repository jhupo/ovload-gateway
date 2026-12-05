//! OpenAI Images generation over the existing Gemini streaming transport.

use std::time::{SystemTime, UNIX_EPOCH};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use ovload_core::{
    error::{ProviderDiagnostic, ProviderError, ProviderErrorKind},
    event::ProtocolWireEvent,
    metering::Usage,
    operation::{ImageRequest, ImageRequestKind},
    upstream::UpstreamSendState,
};
use ovload_protocol::gemini::{
    GeminiContent, GeminiGenerationConfig, GeminiPart, GenerateContentPayload,
};
use serde_json::{Value, json};

const MAX_IMAGE_BYTES: usize = 8 * 1024 * 1024;

pub(crate) fn request_payload(
    request: &ImageRequest,
    model: &str,
) -> Result<GenerateContentPayload, ProviderError> {
    let unsupported =
        || ProviderError::new(ProviderErrorKind::Unsupported, UpstreamSendState::NotSent);
    let invalid = || {
        ProviderError::new(
            ProviderErrorKind::InvalidRequest,
            UpstreamSendState::NotSent,
        )
    };
    if request.kind() != ImageRequestKind::Generation || request.payload().protocol() != "openai" {
        return Err(unsupported());
    }
    let body: serde_json::Map<String, Value> =
        serde_json::from_slice(request.payload().body()).map_err(|_| invalid())?;
    let prompt = body
        .get("prompt")
        .and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty())
        .ok_or_else(invalid)?;
    for (field, value) in &body {
        if value.is_null() {
            continue;
        }
        match field.as_str() {
            "model" | "prompt" | "user" | "size" => {}
            "n" if value.as_u64() == Some(1) => {}
            "response_format" if value == "b64_json" => {}
            "stream" if value == false => {}
            "quality" | "background" if value == "auto" => {}
            _ => return Err(unsupported()),
        }
    }
    let image_config = match body.get("size").filter(|size| !size.is_null()) {
        None => None,
        Some(size) => match size.as_str() {
            Some("auto") => None,
            Some("1024x1024") => Some(json!({"aspectRatio": "1:1"})),
            Some("1536x1024") => Some(json!({"aspectRatio": "3:2"})),
            Some("1024x1536") => Some(json!({"aspectRatio": "2:3"})),
            _ => return Err(unsupported()),
        },
    };
    Ok(GenerateContentPayload {
        model: model.to_owned(),
        contents: vec![GeminiContent {
            role: Some("user".into()),
            parts: vec![GeminiPart {
                text: Some(prompt.to_owned()),
                ..Default::default()
            }],
        }],
        generation_config: Some(GeminiGenerationConfig {
            response_modalities: vec!["IMAGE".into()],
            image_config,
            ..Default::default()
        }),
        ..Default::default()
    })
}

#[derive(Default)]
pub(super) struct ImageOutput {
    image: Option<String>,
    stopped: bool,
    pub(super) image_output_tokens: Option<u64>,
}

impl ImageOutput {
    pub(super) fn observe(
        &mut self,
        payload: &Value,
        finish_reason: Option<&str>,
    ) -> Result<(), ProviderError> {
        if let Some(details) = payload
            .pointer("/usageMetadata/candidatesTokensDetails")
            .and_then(Value::as_array)
        {
            let mut counts = details
                .iter()
                .filter(|detail| detail["modality"] == "IMAGE")
                .filter_map(|detail| detail["tokenCount"].as_u64());
            if let Some(first) = counts.next() {
                self.image_output_tokens = counts.try_fold(first, u64::checked_add);
            }
        }
        if let Some(reason) = finish_reason {
            if reason != "STOP" {
                return Err(invalid_image_response());
            }
            self.stopped = true;
        }
        let Some(parts) = payload
            .pointer("/candidates/0/content/parts")
            .and_then(Value::as_array)
        else {
            return Ok(());
        };
        for inline in parts
            .iter()
            .filter(|part| part.get("thought").and_then(Value::as_bool) != Some(true))
            .filter_map(|part| part.get("inlineData"))
        {
            let data = inline
                .get("data")
                .and_then(Value::as_str)
                .ok_or_else(invalid_image_response)?;
            let mime = image_mime(data).ok_or_else(invalid_image_response)?;
            if inline.get("mimeType").and_then(Value::as_str) != Some(mime) {
                return Err(invalid_image_response());
            }
            match &self.image {
                Some(previous) if previous == data => {}
                Some(_) => return Err(invalid_image_response()),
                None => self.image = Some(data.to_owned()),
            }
        }
        Ok(())
    }

    pub(super) fn finish(self, usage: Option<&Usage>) -> Result<ProtocolWireEvent, ProviderError> {
        let data = self
            .image
            .filter(|_| self.stopped)
            .ok_or_else(invalid_image_response)?;
        let created = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| invalid_image_response())?
            .as_secs();
        let mut response = json!({"created": created, "data": [{"b64_json": data}]});
        if let Some(usage) = usage {
            let values = [
                ("input_tokens", usage.input_tokens),
                ("output_tokens", usage.output_tokens),
                ("total_tokens", usage.total_tokens),
            ];
            let report: serde_json::Map<_, _> = values
                .into_iter()
                .filter_map(|(key, value)| Some((key.to_owned(), Value::from(value?))))
                .collect();
            if !report.is_empty() {
                response["usage"] = Value::Object(report);
            }
            if let Some(tokens) = usage.image_output_tokens {
                response["usage"]["output_tokens_details"] = json!({"image_tokens": tokens});
            }
        }
        let body = serde_json::to_vec(&response).map_err(|_| invalid_image_response())?;
        ProtocolWireEvent::raw_json("openai", body.into()).map_err(|_| invalid_image_response())
    }
}

pub(crate) fn probe_images(wire: &[ProtocolWireEvent]) -> Vec<String> {
    let image = wire
        .iter()
        .filter(|wire| wire.protocol() == "openai")
        .find_map(|event| {
            let body = event
                .raw_json_body()
                .filter(|body| body.len() <= MAX_IMAGE_BYTES + 4096)?;
            let value: Value = serde_json::from_slice(body).ok()?;
            let data = value.pointer("/data/0/b64_json")?.as_str()?;
            let mime = image_mime(data)?;
            Some(format!("data:{mime};base64,{data}"))
        });
    image.into_iter().collect()
}

fn image_mime(data: &str) -> Option<&'static str> {
    if data.len() > MAX_IMAGE_BYTES {
        return None;
    }
    let bytes = STANDARD.decode(data).ok()?;
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else {
        None
    }
}

fn invalid_image_response() -> ProviderError {
    ProviderError::new(ProviderErrorKind::Protocol, UpstreamSendState::Sent)
        .with_retry_prohibited()
        .with_diagnostic(
            ProviderDiagnostic::new("Gemini did not return a complete, valid image")
                .with_classification("image_response", "invalid_image_response"),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use ovload_core::operation::RawJsonPayload;
    use ovload_protocol::gemini::BoundedGenerateContentStreamDecoder;

    fn request(body: Value) -> ImageRequest {
        let payload =
            RawJsonPayload::new("openai", serde_json::to_vec(&body).unwrap().into()).unwrap();
        ImageRequest::from_raw_json(ImageRequestKind::Generation, payload)
    }

    #[test]
    fn image_request_has_native_prompt_and_image_modality() {
        let image =
            request(json!({"model": "alias", "prompt": "an orange cat", "size": "1536x1024"}));
        let payload =
            serde_json::to_value(request_payload(&image, "upstream-model").unwrap()).unwrap();
        assert_eq!(payload["model"], "upstream-model");
        assert_eq!(payload["contents"][0]["parts"][0]["text"], "an orange cat");
        assert_eq!(
            payload["generationConfig"]["responseModalities"],
            json!(["IMAGE"])
        );
        assert_eq!(
            payload["generationConfig"]["imageConfig"]["aspectRatio"],
            "3:2"
        );
        assert!(request_payload(&request(json!({"prompt":"cat", "n":2})), "m").is_err());
        assert!(
            request_payload(
                &request(json!({"prompt":"cat", "response_format":"url"})),
                "m"
            )
            .is_err()
        );
    }

    #[test]
    fn chunked_sse_projects_an_openai_image_and_usage_only_on_completion() {
        let mut decoder = BoundedGenerateContentStreamDecoder::default();
        let data = "iVBORw0KGgo=";
        let frame = format!(
            "data: {}\n\n",
            json!({"response": {"candidates":[{"content":{"parts":[{"inlineData":{"mimeType":"image/png","data":data}}]}}]}})
        );
        let ending = format!(
            "data: {}\n\n",
            json!({"response": {"candidates":[{"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":2,"totalTokenCount":10,"candidatesTokensDetails":[{"modality":"IMAGE","tokenCount":8}]}}})
        );
        let mut output = ImageOutput::default();
        for segment in [
            frame.as_bytes().split_at(13).0,
            frame.as_bytes().split_at(13).1,
            ending.as_bytes(),
        ] {
            for chunk in decoder.push(segment).unwrap() {
                output
                    .observe(
                        chunk.raw_payload.as_ref().unwrap(),
                        chunk.finish_reason.as_deref(),
                    )
                    .unwrap();
            }
        }
        let (_, terminal) = decoder.finish().unwrap();
        let ovload_protocol::gemini::StreamTerminalUsage::Observed(metadata) = terminal else {
            panic!("expected usage")
        };
        let mut usage = crate::transport::billing::usage_from_metadata(&metadata);
        usage.image_output_tokens = output.image_output_tokens;
        let wire = output.finish(Some(&usage)).unwrap();
        let body: Value = serde_json::from_slice(wire.raw_json_body().unwrap()).unwrap();
        assert_eq!(body["data"][0]["b64_json"], data);
        assert_eq!(body["usage"]["total_tokens"], 10);
        assert_eq!(body["usage"]["output_tokens_details"]["image_tokens"], 8);
        assert_eq!(
            probe_images(&[wire]),
            [format!("data:image/png;base64,{data}")]
        );
    }

    #[test]
    fn rejects_missing_images_unfinished_streams_and_mime_mismatch() {
        let response = |mime| json!({"candidates":[{"content":{"parts":[{"inlineData":{"mimeType":mime,"data":"iVBORw0KGgo="}}]}}]});
        let mut output = ImageOutput::default();
        output.observe(&json!({}), Some("STOP")).unwrap();
        assert!(output.finish(None).is_err());
        let mut output = ImageOutput::default();
        output.observe(&response("image/png"), None).unwrap();
        assert!(output.finish(None).is_err());
        assert!(
            ImageOutput::default()
                .observe(&response("image/jpeg"), Some("STOP"))
                .is_err()
        );
        assert!(
            ImageOutput::default()
                .observe(&response("image/png"), Some("SAFETY"))
                .is_err()
        );
    }
}
