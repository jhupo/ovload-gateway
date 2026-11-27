//! Imagen 3 / Gemini Flash Image `inlineData` 与宽高比纯转换

use serde_json::{Value, json};

use super::GeminiInlineData;

/// 将标准分辨率（如 `"1024x1024"`、`"1792x1024"`）归一化为 Gemini `imageConfig.aspectRatio`
#[must_use]
pub fn normalize_aspect_ratio(size: &str) -> &'static str {
    match size.trim() {
        "1792x1024" | "16:9" => "16:9",
        "1024x1792" | "9:16" => "9:16",
        "1344x1024" | "4:3" => "4:3",
        "1024x1344" | "3:4" => "3:4",
        _ => "1:1",
    }
}

/// 将 `inlineData` 编码为 OpenAI Markdown Data URI 文本块
#[must_use]
pub fn inline_data_to_markdown(image: &GeminiInlineData) -> String {
    format!("![generated_image](data:{};base64,{})", image.mime_type, image.data)
}

/// 将 `inlineData` 编码为 OpenAI `/v1/images/generations` 单条目 JSON
#[must_use]
pub fn inline_data_to_openai_image_item(image: &GeminiInlineData) -> Value {
    json!({
        "b64_json": image.data,
        "mime_type": image.mime_type,
    })
}
