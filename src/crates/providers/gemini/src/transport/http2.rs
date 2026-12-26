//! Gateway HTTP/2 client with public-address pinning and account-isolated connection pools.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::Bytes;
use ovload_core::account::ProviderAccountId;
use rustls_pki_types::ServerName;
use sha2::{Digest, Sha256};
use tokio::sync::Mutex;
use tokio_rustls::TlsConnector;

use crate::credential::model::GeminiChannelKind;

use super::proxy_connector::{ProxyConnectorError, resolve_and_connect_public};
use super::tls::{GeminiTlsError, gateway_tls_config};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EndpointOrigin {
    Primary,
    Failover,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct H2PoolKey {
    pub account_id: ProviderAccountId,
    pub proxy_digest: [u8; 32],
    pub channel_kind: GeminiChannelKind,
    pub origin: EndpointOrigin,
}

impl H2PoolKey {
    #[must_use]
    pub fn new(
        account_id: ProviderAccountId,
        outbound_proxy_url: Option<&str>,
        channel_kind: GeminiChannelKind,
        origin: EndpointOrigin,
    ) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(outbound_proxy_url.unwrap_or("direct").as_bytes());
        let proxy_digest: [u8; 32] = hasher.finalize().into();
        Self {
            account_id,
            proxy_digest,
            channel_kind,
            origin,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum H2DispatchError {
    #[error(transparent)]
    Connector(#[from] ProxyConnectorError),
    #[error("invalid target origin URL")]
    InvalidOrigin,
    #[error("TLS handshake failed")]
    TlsHandshake,
    #[error("HTTP/2 handshake or stream error")]
    H2Protocol,
    #[error("HTTP/2 request stream failed after send began")]
    H2Request,
}

#[derive(Clone)]
struct PooledEntry {
    identity: Arc<()>,
    sender: h2::client::SendRequest<Bytes>,
    last_used: Instant,
}

type SenderPool = Mutex<HashMap<H2PoolKey, PooledEntry>>;
type ReadySender = (Arc<()>, h2::client::SendRequest<Bytes>);

async fn send_with_fresh_fallback(
    pool: &SenderPool,
    key: &H2PoolKey,
    reused: Option<ReadySender>,
    fresh: impl Future<Output = Result<ReadySender, H2DispatchError>>,
    request: impl Fn() -> http::Request<()>,
    body: Bytes,
) -> Result<http::Response<h2::RecvStream>, H2DispatchError> {
    let end_stream = body.is_empty();
    let mut opened = None;
    if let Some((identity, mut sender)) = reused {
        match sender.send_request(request(), end_stream) {
            Ok(stream) => opened = Some((identity, stream)),
            Err(_) => evict(pool, key, &identity).await,
        }
    }
    let (identity, (response, mut stream)) = match opened {
        Some(stream) => stream,
        None => {
            let (identity, mut sender) = fresh.await?;
            match sender.send_request(request(), end_stream) {
                Ok(stream) => (identity, stream),
                Err(_) => {
                    evict(pool, key, &identity).await;
                    return Err(H2DispatchError::H2Protocol);
                }
            }
        }
    };
    let result = async {
        if !end_stream {
            stream.send_data(body, true)?;
        }
        response.await
    }.await;
    if result.is_err() {
        evict(pool, key, &identity).await;
    }
    result.map_err(|_| H2DispatchError::H2Request)
}

async fn evict(pool: &SenderPool, key: &H2PoolKey, identity: &Arc<()>) {
    let mut entries = pool.lock().await;
    if entries.get(key).is_some_and(|entry| Arc::ptr_eq(&entry.identity, identity)) {
        entries.remove(key);
    }
}

/// Each account, proxy, channel and upstream origin has its own pool key.
pub struct GatewayHttp2Transport {
    tls_config: Arc<rustls::ClientConfig>,
    pool: Arc<SenderPool>,
    max_sessions: usize,
    idle_timeout: Duration,
}

impl GatewayHttp2Transport {
    pub fn new(max_sessions: usize) -> Result<Self, GeminiTlsError> {
        let mut tls_config = gateway_tls_config()?;
        tls_config.alpn_protocols = vec![b"h2".to_vec()];
        Ok(Self {
            tls_config: Arc::new(tls_config),
            pool: Arc::default(),
            max_sessions: max_sessions.max(1),
            idle_timeout: Duration::from_secs(90),
        })
    }

    /// Open a TLS connection to a validated public address and pool its HTTP/2 sender.
    pub async fn send_direct_h2_post(
        &self,
        key: H2PoolKey,
        origin_url: &str,
        path_and_query: &str,
        headers: http::HeaderMap,
        body: Bytes,
    ) -> Result<http::Response<h2::RecvStream>, H2DispatchError> {
        let reused = self.get_pooled_sender(&key).await;
        let ready = if let Some(entry) = reused {
            match entry.sender.ready().await {
                Ok(sender) => {
                    if let Some(current) = self.pool.lock().await.get_mut(&key)
                        && Arc::ptr_eq(&current.identity, &entry.identity)
                    {
                        current.last_used = Instant::now();
                    }
                    Some((entry.identity, sender))
                }
                Err(_) => {
                    evict(&self.pool, &key, &entry.identity).await;
                    None
                }
            }
        } else {
            None
        };
        let uri = format!("{origin_url}{path_and_query}")
            .parse::<http::Uri>()
            .map_err(|_| H2DispatchError::InvalidOrigin)?;
        let request = || {
            let mut request = http::Request::new(());
            *request.method_mut() = http::Method::POST;
            *request.uri_mut() = uri.clone();
            *request.headers_mut() = headers.clone();
            request
        };
        send_with_fresh_fallback(&self.pool, &key, ready, self.connect(&key, origin_url), request, body).await
    }

    async fn connect(
        &self,
        key: &H2PoolKey,
        origin_url: &str,
    ) -> Result<ReadySender, H2DispatchError> {
        let parsed =
            url::Url::parse(origin_url).map_err(|_| H2DispatchError::InvalidOrigin)?;
        let host = parsed
            .host_str()
            .ok_or(H2DispatchError::InvalidOrigin)?
            .to_owned();
        let port = parsed.port_or_known_default().unwrap_or(443);
        let (tcp, _addr) = resolve_and_connect_public(&host, port).await?;
        let server_name =
            ServerName::try_from(host).map_err(|_| H2DispatchError::InvalidOrigin)?;
        let tls_stream = TlsConnector::from(Arc::clone(&self.tls_config))
            .connect(server_name, tcp)
            .await
            .map_err(|_| H2DispatchError::TlsHandshake)?;
        let (send_req, connection) = h2::client::handshake(tls_stream)
            .await
            .map_err(|_| H2DispatchError::H2Protocol)?;
        let identity = Arc::new(());
        self.insert_pooled_sender(
            key.clone(),
            PooledEntry {
                sender: send_req.clone(),
                identity: Arc::clone(&identity),
                last_used: Instant::now(),
            },
        )
        .await;
        let pool = Arc::downgrade(&self.pool);
        let connection_key = key.clone();
        let connection_identity = Arc::clone(&identity);
        tokio::spawn(async move {
            if let Err(error) = connection.await {
                tracing::warn!(reason = ?error.reason(), "Gemini HTTP/2 connection failed");
            }
            if let Some(pool) = pool.upgrade() {
                evict(&pool, &connection_key, &connection_identity).await;
            }
        });
        match send_req.ready().await {
            Ok(sender) => Ok((identity, sender)),
            Err(_) => {
                evict(&self.pool, key, &identity).await;
                Err(H2DispatchError::H2Protocol)
            }
        }
    }

    async fn get_pooled_sender(
        &self,
        key: &H2PoolKey,
    ) -> Option<PooledEntry> {
        let mut guard = self.pool.lock().await;
        let now = Instant::now();
        guard.retain(|_, entry| now.duration_since(entry.last_used) <= self.idle_timeout);
        guard.get(key).cloned()
    }

    async fn insert_pooled_sender(
        &self,
        key: H2PoolKey,
        entry: PooledEntry,
    ) {
        let mut guard = self.pool.lock().await;
        if !guard.contains_key(&key) && guard.len() >= self.max_sessions
            && let Some(oldest_key) = guard
                .iter()
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(k, _)| k.clone())
        {
            guard.remove(&oldest_key);
        }
        guard.insert(key, entry);
    }

    /// Build the HTTP client for this account's proxy and control-plane requests.
    pub fn build_account_reqwest_client(
        &self,
        outbound_proxy: Option<&ovload_core::account::OutboundProxy>,
    ) -> Result<reqwest::Client, reqwest::Error> {
        self.account_reqwest_client_builder(outbound_proxy)?
            .build()
    }

    pub(crate) fn rest_client_builder(
        &self,
        outbound_proxy: Option<&ovload_core::account::OutboundProxy>,
    ) -> Result<reqwest::ClientBuilder, reqwest::Error> {
        Ok(self
            .account_reqwest_client_builder(outbound_proxy)?
            .https_only(true))
    }

    fn account_reqwest_client_builder(
        &self,
        outbound_proxy: Option<&ovload_core::account::OutboundProxy>,
    ) -> Result<reqwest::ClientBuilder, reqwest::Error> {
        let mut tls = (*self.tls_config).clone();
        tls.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
        let mut builder = reqwest::Client::builder()
            .use_preconfigured_tls(tls)
            .user_agent(crate::profile::GO_HTTP_CLIENT_UA)
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(20))
            .pool_idle_timeout(self.idle_timeout);
        if let Some(proxy) = outbound_proxy {
            let proxy_url = proxy.expose_url();
            builder = builder.local_address(proxy.ip_family().local_address());
            let normalized = if let Some(rest) = proxy_url
                .strip_prefix("socks5://")
                .or_else(|| proxy_url.strip_prefix("SOCKS5://"))
            {
                std::borrow::Cow::Owned(format!("socks5h://{rest}"))
            } else {
                std::borrow::Cow::Borrowed(proxy_url)
            };
            builder = builder.proxy(reqwest::Proxy::all(normalized.as_ref())?);
        }
        Ok(builder)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::{TcpListener, TcpStream};

    #[tokio::test]
    async fn dead_sender_eviction_does_not_remove_a_replacement() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let client = TcpStream::connect(listener.local_addr().unwrap()).await.unwrap();
        let (peer, _) = listener.accept().await.unwrap();
        let (sender, connection) = h2::client::handshake(client).await.unwrap();
        let key = H2PoolKey::new(
            ProviderAccountId::new("acct_h2").unwrap(),
            None,
            GeminiChannelKind::Antigravity,
            EndpointOrigin::Primary,
        );
        let pool = SenderPool::default();
        let dead = Arc::new(());
        let entry = |identity| PooledEntry {
            identity,
            sender: sender.clone(),
            last_used: Instant::now(),
        };
        pool.lock().await.insert(key.clone(), entry(dead.clone()));
        let ready = sender.clone().ready().await.unwrap();
        drop(peer);
        let _ = tokio::time::timeout(Duration::from_secs(2), connection).await.unwrap();
        assert!(sender.clone().ready().await.is_err());
        let mut attempts = 0;
        let failure = send_with_fresh_fallback(
            &pool,
            &key,
            Some((dead.clone(), ready)),
            async {
                attempts += 1;
                assert!(!pool.lock().await.contains_key(&key));
                Ok((Arc::new(()), sender.clone()))
            },
            || http::Request::builder().method("POST").uri("https://fixture.invalid/").body(()).unwrap(),
            Bytes::new(),
        ).await;
        assert!(matches!(failure, Err(H2DispatchError::H2Protocol)));
        assert_eq!(attempts, 1);

        let replacement = Arc::new(());
        pool.lock().await.insert(key.clone(), entry(replacement.clone()));
        evict(&pool, &key, &dead).await;
        assert!(Arc::ptr_eq(&pool.lock().await[&key].identity, &replacement));
    }
}
