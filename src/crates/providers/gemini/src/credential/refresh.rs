//! 按 `ProviderAccountId` 分片的单飞 OAuth 刷新锁（防并发 401 刷新风暴）

use std::collections::HashMap;
use std::sync::Arc;

use ovload_core::account::ProviderAccountId;
use tokio::sync::Mutex;

/// 为每个账号提供独立异步互斥锁，确保并发 401 仅触发一次真实 OAuth 刷新
#[derive(Default)]
pub struct GeminiCredentialRefresher {
    account_locks: Mutex<HashMap<ProviderAccountId, Arc<Mutex<()>>>>,
}

impl GeminiCredentialRefresher {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn lock_for_account(&self, account_id: &ProviderAccountId) -> Arc<Mutex<()>> {
        let mut map = self.account_locks.lock().await;
        Arc::clone(
            map.entry(account_id.clone())
                .or_insert_with(|| Arc::new(Mutex::new(()))),
        )
    }
}
