//! Common audio formats in OpenAI-style requests.

pub fn audio_mime(format: &str) -> Option<&'static str> {
    match format {
        "wav" => Some("audio/wav"),
        "mp3" => Some("audio/mp3"),
        "ogg" => Some("audio/ogg"),
        "webm" => Some("audio/webm"),
        "flac" => Some("audio/flac"),
        "aac" => Some("audio/aac"),
        "m4a" => Some("audio/mp4"),
        _ => None,
    }
}

pub(crate) fn input_audio(audio: &serde_json::Value) -> Option<(&str, &str)> {
    let format = audio.get("format")?.as_str()?;
    audio_mime(format)?;
    let data = audio.get("data")?.as_str()?;
    let unpadded = data.trim_end_matches('=');
    let padding = data.len() - unpadded.len();
    (!unpadded.is_empty()
        && padding <= 2
        && unpadded.len() % 4 != 1
        && (padding == 0 || data.len().is_multiple_of(4))
        && unpadded
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"+/".contains(&byte)))
    .then_some((data, format))
}
