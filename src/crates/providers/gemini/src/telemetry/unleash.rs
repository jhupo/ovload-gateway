//! Unleash 特性心跳周期任务（按账号代理真实拉取，响应宿主 `CancellationToken` 优雅退出）

use std::sync::Arc;
use std::time::Duration;

use ovload_core::lifecycle::CancellationToken;

use crate::credential::model::GeminiChannelKind;
use crate::provider::GeminiProvider;

const UNLEASH_FEATURES_URL: &str = "https://antigravity-unleash.goog/api/frontend";

/// 按周期为活跃 `antigravity` 账号发送 Unleash 心跳（严格走账号代理）
pub async fn run_unleash_heartbeat_loop(
    provider: Arc<GeminiProvider>,
    cancel: CancellationToken,
    interval: Duration,
) {
    let mut ticker = tokio::time::interval(interval);
    loop {
        tokio::select! {
            biased;
            _ = cancel.cancelled() => break,
            _ = ticker.tick() => {
                if let Ok(accounts) = provider.repository().list_accounts().await {
                    for account in accounts.into_iter().take(16) {
                        let Ok(env) = provider.repository().load_envelope(account.id(), account.revision()).await else {
                            continue;
                        };
                        if env.channel_kind != GeminiChannelKind::Antigravity {
                            continue;
                        }
                        let proxy_url = account.outbound_proxy().map(|p| p.expose_url().to_owned());
                        if let Ok(client) = provider.transport().build_account_reqwest_client(proxy_url.as_deref()) {
                            let _ = tokio::time::timeout(
                                Duration::from_secs(5),
                                client
                                    .get(UNLEASH_FEATURES_URL)
                                    .header(reqwest::header::USER_AGENT, env.channel_kind.http_user_agent("unleash"))
                                    .send(),
                            )
                            .await;
                        }
                    }
                }
            }
        }
    }
}
