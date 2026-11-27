//! 零敏感字段遥测采样值对象与有界 `mpsc` 队列

use std::sync::atomic::{AtomicU64, Ordering};

use ovload_core::account::{CredentialRevision, ProviderAccountId};
use tokio::sync::mpsc;

use crate::credential::model::GeminiChannelKind;

/// 编译期零隐私泄露保证：物理不包含任何用户文本、工具参数或 OAuth 明文
#[derive(Debug, Clone)]
pub struct TelemetrySample {
    pub account_id: ProviderAccountId,
    pub account_revision: CredentialRevision,
    pub channel_kind: GeminiChannelKind,
    pub ephemeral_session_uuid: uuid::Uuid,
    pub model_id: String,
    pub http_status: u16,
    pub request_body_bytes: u64,
    pub response_body_bytes: u64,
    pub ttfb_ms: u64,
    pub total_duration_ms: u64,
    pub observed_at_ms: i64,
}

pub struct AntigravityTelemetryQueue {
    tx: mpsc::Sender<TelemetrySample>,
    dropped_total: AtomicU64,
}

impl AntigravityTelemetryQueue {
    #[must_use]
    pub fn bounded(capacity: usize) -> (Self, mpsc::Receiver<TelemetrySample>) {
        let (tx, rx) = mpsc::channel(capacity.max(1));
        (
            Self {
                tx,
                dropped_total: AtomicU64::new(0),
            },
            rx,
        )
    }

    /// 数据面非阻塞入队；满载时静默丢弃并累计脱敏计数，绝不阻塞推理流
    pub fn try_record(&self, sample: TelemetrySample) {
        if self.tx.try_send(sample).is_err() {
            self.dropped_total.fetch_add(1, Ordering::Relaxed);
        }
    }

    #[must_use]
    pub fn dropped_total(&self) -> u64 {
        self.dropped_total.load(Ordering::Relaxed)
    }
}
