//! 零 `protoc` 手写 Protobuf Wire 编码器（覆盖 `recordCodeAssistMetrics` / `recordTrajectory` / `play.googleapis.com/log`）

use super::queue::TelemetrySample;

fn write_varint(out: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        out.push((value as u8 & 0x7f) | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

fn write_tag(out: &mut Vec<u8>, field_number: u32, wire_type: u8) {
    write_varint(out, u64::from((field_number << 3) | u32::from(wire_type)));
}

fn write_string_field(out: &mut Vec<u8>, field_number: u32, value: &str) {
    if value.is_empty() {
        return;
    }
    write_tag(out, field_number, 2);
    write_varint(out, value.len() as u64);
    out.extend_from_slice(value.as_bytes());
}

fn write_uint64_field(out: &mut Vec<u8>, field_number: u32, value: u64) {
    if value == 0 {
        return;
    }
    write_tag(out, field_number, 0);
    write_varint(out, value);
}

fn write_embedded_message(out: &mut Vec<u8>, field_number: u32, payload: &[u8]) {
    write_tag(out, field_number, 2);
    write_varint(out, payload.len() as u64);
    out.extend_from_slice(payload);
}

/// 编码 `recordCodeAssistMetrics` Protobuf 线格式载荷
#[must_use]
pub fn encode_code_assist_metrics(sample: &TelemetrySample) -> Vec<u8> {
    let mut out = Vec::with_capacity(96);
    write_string_field(&mut out, 1, &sample.ephemeral_session_uuid.to_string());
    write_string_field(&mut out, 2, &sample.model_id);
    write_uint64_field(&mut out, 3, u64::from(sample.http_status));
    write_uint64_field(&mut out, 4, sample.ttfb_ms);
    write_uint64_field(&mut out, 5, sample.total_duration_ms);
    write_uint64_field(&mut out, 6, sample.request_body_bytes);
    write_uint64_field(&mut out, 7, sample.response_body_bytes);
    out
}

/// 编码 `play.googleapis.com/log` 批处理 Protobuf 线格式载荷
#[must_use]
pub fn encode_play_log_batch(samples: &[TelemetrySample]) -> Vec<u8> {
    let mut batch = Vec::with_capacity(samples.len() * 80);
    for sample in samples {
        let entry = encode_code_assist_metrics(sample);
        write_embedded_message(&mut batch, 3, &entry);
    }
    batch
}
