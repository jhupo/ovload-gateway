//! Best-effort Cloud Code companion requests for active OAuth accounts.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ovload_core::account::ProviderAccountId;
use secrecy::SecretString;
use serde_json::json;
use tokio::sync::Semaphore;
use uuid::Uuid;

use crate::config::{
    DAILY_CLOUDCODE_PA_ORIGIN, PROD_CLOUDCODE_PA_ORIGIN, SANDBOX_CLOUDCODE_PA_ORIGIN,
};

use super::rpc::{RpcFailure, cloudcode_post, cloudcode_request};

const COMPANION_SYNC_COOLDOWN: Duration = Duration::from_secs(6 * 60 * 60);
const MAX_ACCOUNTS: usize = 4096;
const MAX_TRAJECTORIES: usize = 4096;
const MAX_IN_FLIGHT: usize = 16;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const FETCH_CONFIG_URL: &str = "https://aicode.googleapis.com/v1alpha:fetchConfig";

pub(crate) struct CompanionSync {
    permits: Arc<Semaphore>,
    accounts: Mutex<HashMap<ProviderAccountId, Instant>>,
    trajectories: Mutex<VecDeque<(ProviderAccountId, Uuid)>>,
}

impl Default for CompanionSync {
    fn default() -> Self {
        Self {
            permits: Arc::new(Semaphore::new(MAX_IN_FLIGHT)),
            accounts: Mutex::default(),
            trajectories: Mutex::default(),
        }
    }
}

impl CompanionSync {
    pub(crate) fn spawn_sync_if_due(
        &self,
        account: &ProviderAccountId,
        client: &reqwest::Client,
        origin: &str,
        project: &str,
        token: &SecretString,
        user_agent: &'static str,
    ) {
        if !is_builtin_origin(origin) {
            return;
        }
        let Ok(permit) = Arc::clone(&self.permits).try_acquire_owned() else {
            return;
        };
        if !self.reserve_account(account, Instant::now()) {
            return;
        }
        let (client, origin, token) = (client.clone(), origin.to_owned(), token.clone());
        let project = project.to_owned();
        tokio::spawn(async move {
            let _permit = permit;
            for (rpc, request) in companion_requests(&client, &origin, &project, &token, user_agent) {
                send(rpc, request).await;
            }
        });
    }

    pub(crate) fn spawn_trajectory_acl(
        &self,
        account: &ProviderAccountId,
        client: &reqwest::Client,
        origin: &str,
        trajectory_id: Uuid,
        token: &SecretString,
        user_agent: &'static str,
    ) {
        if !is_builtin_origin(origin) {
            return;
        }
        let Ok(permit) = Arc::clone(&self.permits).try_acquire_owned() else {
            return;
        };
        if !self.reserve_trajectory(account, trajectory_id) {
            return;
        }
        let request = cloudcode_post(client, &format!("{origin}/v1internal:writeTrajectoryAcls"), token, user_agent, &json!({"trajectoryId": trajectory_id.to_string()}));
        tokio::spawn(async move {
            let _permit = permit;
            send("writeTrajectoryAcls", request).await;
        });
    }

    fn reserve_account(&self, account: &ProviderAccountId, now: Instant) -> bool {
        let mut accounts = self.accounts.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        accounts.retain(|_, at| now.saturating_duration_since(*at) < COMPANION_SYNC_COOLDOWN);
        if accounts.contains_key(account) {
            return false;
        }
        if accounts.len() == MAX_ACCOUNTS
            && let Some(oldest) = accounts.iter().min_by_key(|(_, at)| **at).map(|(id, _)| id.clone())
        {
            accounts.remove(&oldest);
        }
        accounts.insert(account.clone(), now);
        true
    }

    fn reserve_trajectory(&self, account: &ProviderAccountId, id: Uuid) -> bool {
        let mut entries = self.trajectories.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let key = (account.clone(), id);
        if entries.contains(&key) {
            return false;
        }
        if entries.len() == MAX_TRAJECTORIES {
            entries.pop_front();
        }
        entries.push_back(key);
        true
    }
}

fn companion_requests(
    client: &reqwest::Client,
    origin: &str,
    project: &str,
    token: &SecretString,
    user_agent: &str,
) -> [(&'static str, reqwest::RequestBuilder); 4] {
    let post = |rpc| {
        let url = format!("{origin}/v1internal:{rpc}");
        let request = cloudcode_post(client, &url, token, user_agent, &json!({"project": project}));
        (rpc, request)
    };
    [
        post("fetchAdminControls"),
        post("fetchUserInfo"),
        post("listExperiments"),
        (
            "fetchConfig",
            cloudcode_request(client, reqwest::Method::GET, FETCH_CONFIG_URL, token, user_agent),
        ),
    ]
}

fn is_builtin_origin(origin: &str) -> bool {
    matches!(origin, DAILY_CLOUDCODE_PA_ORIGIN | SANDBOX_CLOUDCODE_PA_ORIGIN | PROD_CLOUDCODE_PA_ORIGIN)
}

async fn send(rpc: &'static str, request: reqwest::RequestBuilder) {
    match request.timeout(REQUEST_TIMEOUT).send().await {
        Ok(response) if !response.status().is_success() => {
            tracing::debug!(rpc, status = response.status().as_u16(), "Gemini companion request rejected");
        }
        Err(error) => {
            let failure = RpcFailure::transport(rpc, error);
            tracing::debug!(rpc, kind = failure.kind, "Gemini companion transport failed");
        }
        Ok(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn account_reservations_evict_oldest_at_capacity() {
        let sync = CompanionSync::default();
        let now = Instant::now();
        let oldest = ProviderAccountId::new("acct_oldest").unwrap();
        assert!(sync.reserve_account(&oldest, now));
        for i in 1..=MAX_ACCOUNTS {
            let account = ProviderAccountId::new(format!("acct_{i}")).unwrap();
            assert!(sync.reserve_account(&account, now + Duration::from_secs(1)));
        }
        let accounts = sync.accounts.lock().unwrap();
        assert_eq!(accounts.len(), MAX_ACCOUNTS);
        assert!(!accounts.contains_key(&oldest));
    }

    #[test]
    fn saturation_skips_both_background_tasks_without_reserving_work() {
        let sync = CompanionSync::default();
        let permits: Vec<_> = (0..MAX_IN_FLIGHT)
            .map(|_| Arc::clone(&sync.permits).try_acquire_owned().unwrap())
            .collect();
        let client = reqwest::Client::new();
        let token = SecretString::from("fixture".to_owned());
        let account = ProviderAccountId::new("acct_fixture").unwrap();
        let ua = crate::profile::UA_LINUX_X64;
        sync.spawn_sync_if_due(&account, &client, DAILY_CLOUDCODE_PA_ORIGIN, "fixture", &token, ua);
        sync.spawn_trajectory_acl(&account, &client, DAILY_CLOUDCODE_PA_ORIGIN, Uuid::nil(), &token, ua);
        assert!(sync.accounts.lock().unwrap().is_empty());
        assert!(sync.trajectories.lock().unwrap().is_empty());
        drop(permits);
        assert_eq!(sync.permits.available_permits(), MAX_IN_FLIGHT);
    }

    #[test]
    fn companion_requests_use_the_active_profile_without_telemetry() {
        let client = reqwest::Client::new();
        let token = SecretString::from("fixture".to_owned());
        let ua = crate::profile::UA_MACOS_ARM64;
        let requests = companion_requests(&client, DAILY_CLOUDCODE_PA_ORIGIN, "fixture-project", &token, ua);
        assert_eq!(requests.each_ref().map(|(rpc, _)| *rpc), [
            "fetchAdminControls", "fetchUserInfo", "listExperiments", "fetchConfig",
        ]);
        for (rpc, request) in requests {
            let request = request.build().unwrap();
            let headers = request.headers();
            assert_eq!(headers["user-agent"], ua);
            assert_eq!(headers["x-aicode-account-track"], "consumer");
            assert_eq!(headers["accept-encoding"], "gzip");
            assert!(headers["authorization"].is_sensitive());
            if rpc == "fetchConfig" {
                assert_eq!(request.method(), reqwest::Method::GET);
                assert_eq!(request.url().as_str(), FETCH_CONFIG_URL);
                assert!(request.body().is_none());
            } else {
                assert_eq!(request.method(), reqwest::Method::POST);
                assert_eq!(request.url().path(), format!("/v1internal:{rpc}"));
                let body = request.body().and_then(reqwest::Body::as_bytes).unwrap();
                assert_eq!(serde_json::from_slice::<Value>(body).unwrap(), json!({"project": "fixture-project"}));
            }
        }
    }

    #[test]
    fn companion_reservations_are_account_scoped_and_expire() {
        let sync = CompanionSync::default();
        let first = ProviderAccountId::new("acct_first").unwrap();
        let second = ProviderAccountId::new("acct_second").unwrap();
        let now = Instant::now();
        assert!(sync.reserve_account(&first, now));
        assert!(!sync.reserve_account(&first, now));
        assert!(sync.reserve_account(&second, now));
        assert!(sync.reserve_account(&first, now + COMPANION_SYNC_COOLDOWN));
        let trajectory = Uuid::from_u128(1);
        assert!(sync.reserve_trajectory(&first, trajectory));
        assert!(!sync.reserve_trajectory(&first, trajectory));
        assert!(sync.reserve_trajectory(&second, trajectory));
        assert!(is_builtin_origin(DAILY_CLOUDCODE_PA_ORIGIN));
        assert!(!is_builtin_origin("https://fixture.invalid"));
    }
}
