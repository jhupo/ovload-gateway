//! Per-account OAuth refresh locks.

use std::collections::HashMap;
use std::sync::{Arc, Weak};

use ovload_core::account::ProviderAccountId;
use tokio::sync::Mutex;

/// Serialize concurrent OAuth refreshes for each account.
#[derive(Default)]
pub struct GeminiCredentialRefresher {
    account_locks: Mutex<HashMap<ProviderAccountId, Weak<Mutex<()>>>>,
}

impl GeminiCredentialRefresher {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn lock_for_account(&self, account_id: &ProviderAccountId) -> Arc<Mutex<()>> {
        let mut map = self.account_locks.lock().await;
        map.retain(|_, lock| lock.strong_count() != 0);
        if let Some(lock) = map.get(account_id).and_then(Weak::upgrade) {
            return lock;
        }
        let lock = Arc::new(Mutex::new(()));
        map.insert(account_id.clone(), Arc::downgrade(&lock));
        lock
    }
}
