//! Low-frequency read-only Grok CLI configuration requests.

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use ovload_core::account::ProviderAccountId;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::{GrokHeader, SecretValue, SelectedGrokSession, XaiWireProfileState};

const COOLDOWN: Duration = Duration::from_secs(6 * 3600);
const MAX_ACCOUNTS: usize = 4096;
const MAX_IN_FLIGHT: usize = 16;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
const ENDPOINTS: [&str; 2] = [
    "https://cli-chat-proxy.grok.com/v1/settings",
    "https://cli-chat-proxy.grok.com/v1/feedback/config",
];

pub(crate) struct CompanionRequest {
    account_id: ProviderAccountId,
    headers: Vec<GrokHeader>,
}

impl CompanionRequest {
    pub(crate) fn new(session: &SelectedGrokSession, profile: &XaiWireProfileState) -> Self {
        let profile = profile.snapshot();
        let user_agent = profile.user_agent();
        let mut headers = vec![
            GrokHeader::sensitive(
                "authorization",
                SecretValue::new(format!("Bearer {}", session.access_token().expose())),
            ),
            GrokHeader::public("x-xai-token-auth", "xai-grok-cli"),
            GrokHeader::sensitive("x-userid", session.user_id().clone()),
            GrokHeader::public("x-grok-client-version", profile.client_version),
            GrokHeader::public("x-grok-client-mode", profile.client_mode),
        ];
        if let Some(email) = session.email() {
            headers.push(GrokHeader::sensitive("x-email", email.clone()));
        }
        headers.extend([
            GrokHeader::public("accept", "*/*"),
            GrokHeader::public("user-agent", user_agent),
        ]);
        Self::from_headers(
            session.account_id().clone(),
            headers,
            profile.client_identifier,
        )
    }

    pub(crate) fn from_headers(
        account_id: ProviderAccountId,
        mut headers: Vec<GrokHeader>,
        client_identifier: String,
    ) -> Self {
        headers.push(GrokHeader::public("x-grok-client-identifier", client_identifier));
        // Keep the identity prefix and optional email in order for both entry points.
        headers.sort_by_key(|header| match header.name() {
            "x-grok-client-identifier" => 1,
            "x-grok-client-mode" => 2,
            "accept" => 3,
            "user-agent" => 4,
            _ => 0,
        });
        Self { account_id, headers }
    }
}

pub(crate) struct CompanionSync {
    accounts: Mutex<BTreeMap<ProviderAccountId, Instant>>,
    permits: Arc<Semaphore>,
}

impl Default for CompanionSync {
    fn default() -> Self {
        Self {
            accounts: Mutex::default(),
            permits: Arc::new(Semaphore::new(MAX_IN_FLIGHT)),
        }
    }
}

impl CompanionSync {
    fn reserve(&self, account: &ProviderAccountId, now: Instant) -> Option<OwnedSemaphorePermit> {
        let permit = self.permits.clone().try_acquire_owned().ok()?;
        let mut accounts = self.accounts.try_lock().ok()?;
        if accounts.get(account).is_some_and(|until| *until > now) {
            return None;
        }
        accounts.retain(|_, until| *until > now);
        if accounts.len() >= MAX_ACCOUNTS
            && let Some(oldest) = accounts
                .iter()
                .min_by_key(|(_, until)| *until)
                .map(|(id, _)| id.clone())
        {
            accounts.remove(&oldest);
        }
        accounts.insert(account.clone(), now + COOLDOWN);
        Some(permit)
    }

    pub(crate) fn spawn_if_due(&self, client: &reqwest::Client, request: CompanionRequest) {
        let Some(permit) = self.reserve(&request.account_id, Instant::now()) else {
            return;
        };
        let client = client.clone();
        tokio::spawn(async move {
            let _permit = permit;
            for endpoint in ENDPOINTS {
                let mut get = client.get(endpoint).timeout(REQUEST_TIMEOUT);
                for header in &request.headers {
                    get = get.header(header.name(), header.value().expose());
                }
                match get.send().await {
                    Ok(response) if response.status().is_success() => {}
                    Ok(response) => tracing::debug!(
                        endpoint,
                        status = %response.status(),
                        "Grok companion request rejected"
                    ),
                    Err(error) => tracing::debug!(
                        endpoint,
                        timeout = error.is_timeout(),
                        "Grok companion transport failed"
                    ),
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(index: usize) -> ProviderAccountId {
        ProviderAccountId::new(format!("acct_companion_{index}")).unwrap()
    }

    #[test]
    fn cooldown_capacity_and_concurrency_are_bounded() {
        let sync = CompanionSync::default();
        let now = Instant::now();
        let permits: Vec<_> = (0..MAX_IN_FLIGHT)
            .map(|index| sync.reserve(&account(index), now).unwrap())
            .collect();
        assert!(sync.reserve(&account(MAX_IN_FLIGHT), now).is_none());
        drop(permits);
        assert!(sync.reserve(&account(0), now).is_none());
        for index in MAX_IN_FLIGHT..=MAX_ACCOUNTS {
            assert!(sync.reserve(&account(index), now + Duration::from_secs(1)).is_some());
        }
        assert_eq!(sync.accounts.lock().unwrap().len(), MAX_ACCOUNTS);
        assert!(sync.reserve(&account(1), now + COOLDOWN).is_some());
    }

    #[tokio::test]
    async fn configuration_headers_use_verified_identity_and_the_active_profile() {
        use crate::{
            GrokModelCatalogClient, GrokModelCatalogRequest, GrokModelCatalogSession,
            GrokModelCatalogTransport, GrokModelCatalogTransportError,
            GrokModelCatalogTransportErrorKind, GrokModelCatalogTransportFuture,
        };

        fn assert_header_order(request: &CompanionRequest) {
            let names: Vec<_> = request.headers.iter()
                .map(|header| header.name().to_ascii_lowercase())
                .collect();
            assert_eq!(names, [
                "authorization", "x-xai-token-auth", "x-userid", "x-grok-client-version",
                "x-email", "x-grok-client-identifier", "x-grok-client-mode", "accept", "user-agent",
            ]);
        }

        struct CheckCatalogIdentifier;
        impl GrokModelCatalogTransport for CheckCatalogIdentifier {
            fn execute(&self, request: GrokModelCatalogRequest) -> GrokModelCatalogTransportFuture<'_> {
                let companion = request.companion_request().expect("catalog companion request");
                assert_header_order(&companion);
                let identifier = companion.headers.iter().find(|header| header.name() == "x-grok-client-identifier").unwrap();
                assert_eq!(identifier.value().expose(), "custom-client");
                Box::pin(async {
                    Err(GrokModelCatalogTransportError::new(GrokModelCatalogTransportErrorKind::Unavailable))
                })
            }
        }
        let id = account(0);
        let session = SelectedGrokSession::new(
            id.clone(),
            ovload_core::account::CredentialRevision::new(1).unwrap(),
            SecretValue::new("test-token"),
            SecretValue::new("test-user"),
            Some(SecretValue::new("test@example.invalid")),
            crate::GrokSessionBinding::new(id.as_str()).unwrap(),
            (),
        )
        .unwrap();
        let profile = XaiWireProfileState::new(crate::XaiWireProfile {
            client_identifier: "custom-client".into(),
            ..Default::default()
        });
        let request = CompanionRequest::new(&session, &profile);
        assert_header_order(&request);
        let headers: BTreeMap<_, _> = request.headers.iter()
            .map(|header| (header.name(), header.value().expose())).collect();
        assert_eq!(headers, BTreeMap::from([
            ("accept", "*/*"), ("authorization", "Bearer test-token"),
            ("user-agent", "grok-shell/1.0.116 (linux; x86_64)"),
            ("x-email", "test@example.invalid"), ("x-grok-client-identifier", "custom-client"),
            ("x-grok-client-mode", "headless"), ("x-grok-client-version", "1.0.116"),
            ("x-userid", "test-user"), ("x-xai-token-auth", "xai-grok-cli"),
        ]));
        let mut catalog_session = GrokModelCatalogSession::new(
            session.access_token().clone(), session.user_id().clone(), session.email().cloned(), profile,
        ).unwrap();
        catalog_session.companion_account = Some(id);
        assert!(GrokModelCatalogClient::new(Arc::new(CheckCatalogIdentifier))
            .fetch(&catalog_session).await.is_err());
    }

    #[tokio::test]
    async fn proxy_rejection_does_not_block_the_caller_or_skip_the_second_request() {
        use crate::{GrokEndpointPolicy, OfficialGrokEndpointPolicy};
        use ovload_core::account::OutboundProxy;
        use tokio::{
            io::{AsyncReadExt, AsyncWriteExt},
            net::TcpListener,
        };

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy = OutboundProxy::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
        let client = OfficialGrokEndpointPolicy
            .build_inference_client(None, Some(&proxy))
            .unwrap();
        let sync = CompanionSync::default();
        sync.spawn_if_due(
            &client,
            CompanionRequest {
                account_id: account(0),
                headers: Vec::new(),
            },
        );
        tokio::time::timeout(Duration::from_secs(5), async {
            for _ in ENDPOINTS {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut header = Vec::new();
                while !header.ends_with(b"\r\n\r\n") {
                    header.push(stream.read_u8().await.unwrap());
                    assert!(header.len() < 8192);
                }
                assert!(header.starts_with(b"CONNECT cli-chat-proxy.grok.com:443 HTTP/1.1"));
                stream.write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await.unwrap();
            }
        })
        .await
        .unwrap();
    }
}
