//! 受 `WorkerSupervisor` 监管的遥测消费与限时优雅排空协程（按账号代理真实 POST 上报）

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use ovload_core::account::ProviderAccountId;
use ovload_core::lifecycle::CancellationToken;
use tokio::sync::mpsc;

use crate::provider::GeminiProvider;

use super::queue::TelemetrySample;
use super::wire::encode_play_log_batch;

const PLAY_LOG_ENDPOINT: &str = "https://play.googleapis.com/log?format=json_proto3";

/// 聚合发送遥测批次；强制走采样对应账号的出口代理，停机时在宽限期内排空队列
pub async fn run_telemetry_dispatcher_loop(
    provider: Arc<GeminiProvider>,
    mut rx: mpsc::Receiver<TelemetrySample>,
    cancel: CancellationToken,
) {
    let mut batch: Vec<TelemetrySample> = Vec::with_capacity(64);
    let mut flush_tick = tokio::time::interval(Duration::from_secs(5));
    loop {
        tokio::select! {
            biased;
            _ = cancel.cancelled() => {
                while let Ok(sample) = rx.try_recv() {
                    batch.push(sample);
                    if batch.len() >= 128 {
                        flush_batch(&provider, &mut batch).await;
                    }
                }
                flush_batch(&provider, &mut batch).await;
                break;
            }
            maybe_sample = rx.recv() => {
                let Some(sample) = maybe_sample else {
                    flush_batch(&provider, &mut batch).await;
                    break;
                };
                batch.push(sample);
                if batch.len() >= 64 {
                    flush_batch(&provider, &mut batch).await;
                }
            }
            _ = flush_tick.tick() => {
                flush_batch(&provider, &mut batch).await;
            }
        }
    }
}

fn partition_samples_by_account(
    samples: Vec<TelemetrySample>,
) -> BTreeMap<ProviderAccountId, Vec<TelemetrySample>> {
    let mut grouped: BTreeMap<ProviderAccountId, Vec<TelemetrySample>> = BTreeMap::new();
    for sample in samples {
        grouped
            .entry(sample.account_id.clone())
            .or_default()
            .push(sample);
    }
    grouped
}

async fn flush_batch(provider: &GeminiProvider, batch: &mut Vec<TelemetrySample>) {
    if batch.is_empty() {
        return;
    }
    let grouped = partition_samples_by_account(std::mem::take(batch));
    for (account_id, account_samples) in grouped {
        let Some(first) = account_samples.first() else {
            continue;
        };
        // 账号查询失败或已被删除时直接跳过上报，绝不回退为宿主机直连出口
        let Ok(account) = provider.repository().get_account(&account_id).await else {
            continue;
        };
        let proxy_url = account
            .outbound_proxy()
            .map(|proxy| proxy.expose_url().to_owned());
        let Ok(client) = provider
            .transport()
            .build_account_reqwest_client(proxy_url.as_deref())
        else {
            continue;
        };
        let payload = encode_play_log_batch(&account_samples);
        let _ = tokio::time::timeout(
            Duration::from_secs(5),
            client
                .post(PLAY_LOG_ENDPOINT)
                .header(reqwest::header::CONTENT_TYPE, "application/x-protobuf")
                .header(
                    reqwest::header::USER_AGENT,
                    first.channel_kind.http_user_agent(&first.model_id),
                )
                .body(payload)
                .send(),
        )
        .await;
    }
}

#[cfg(test)]
mod tests {
    use ovload_core::account::{CredentialRevision, ProviderAccountId};

    use super::*;
    use crate::credential::model::GeminiChannelKind;

    fn sample(account_id: &str, model_id: &str) -> TelemetrySample {
        TelemetrySample {
            account_id: ProviderAccountId::new(account_id.to_owned()).unwrap(),
            account_revision: CredentialRevision::new(1).unwrap(),
            channel_kind: GeminiChannelKind::Antigravity,
            ephemeral_session_uuid: uuid::Uuid::nil(),
            model_id: model_id.to_owned(),
            http_status: 200,
            request_body_bytes: 128,
            response_body_bytes: 256,
            ttfb_ms: 50,
            total_duration_ms: 100,
            observed_at_ms: 1_700_000_000_000,
        }
    }

    #[test]
    fn partition_samples_by_account_isolates_mixed_accounts() {
        let grouped = partition_samples_by_account(vec![
            sample("acct_a", "gemini-2.5-pro"),
            sample("acct_b", "gemini-2.5-flash"),
            sample("acct_a", "gemini-3-pro"),
        ]);
        assert_eq!(grouped.len(), 2);
        let a_id = ProviderAccountId::new("acct_a".to_owned()).unwrap();
        let b_id = ProviderAccountId::new("acct_b".to_owned()).unwrap();
        assert_eq!(grouped[&a_id].len(), 2);
        assert_eq!(grouped[&b_id].len(), 1);
        assert!(grouped[&a_id].iter().all(|s| s.account_id == a_id));
        assert!(grouped[&b_id].iter().all(|s| s.account_id == b_id));
    }
}
