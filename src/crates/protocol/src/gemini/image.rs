//! Imagen and Gemini image conversions for inline data and aspect ratios.

use super::{GeminiInlineData, GeminiPart, ProtocolGeminiError};

pub(super) fn inline_media_part(
    mime: &str,
    data: &str,
    image: bool,
) -> Result<GeminiPart, ProtocolGeminiError> {
    let valid_mime = if image {
        matches!(
            mime,
            "image/jpeg" | "image/png" | "image/webp" | "image/heic" | "image/heif"
        )
    } else {
        mime == "application/pdf"
    };
    if !valid_mime
        || data.is_empty()
        || !data
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'/' | b'='))
    {
        return Err(ProtocolGeminiError::InvalidRequest(
            "unsupported inline media",
        ));
    }
    Ok(GeminiPart {
        inline_data: Some(GeminiInlineData {
            mime_type: mime.to_owned(),
            data: data.to_owned(),
        }),
        ..Default::default()
    })
}
