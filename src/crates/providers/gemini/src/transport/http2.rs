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
}

struct PooledEntry {
    sender: h2::client::SendRequest<Bytes>,
    last_used: Instant,
}

/// Each account, proxy, channel and upstream origin has its own pool key.
pub struct GatewayHttp2Transport {
    tls_config: Arc<rustls::ClientConfig>,
    pool: Mutex<HashMap<H2PoolKey, PooledEntry>>,
    max_sessions: usize,
    idle_timeout: Duration,
}

impl GatewayHttp2Transport {
    pub fn new(max_sessions: usize) -> Result<Self, GeminiTlsError> {
        Ok(Self {
            tls_config: gateway_tls_config()?,
            pool: Mutex::new(HashMap::new()),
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
        let sender = match self.get_pooled_sender(&key).await {
            Some(existing) => existing,
            None => {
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
                tokio::spawn(async move {
                    let _ = connection.await;
                });
                self.insert_pooled_sender(key, send_req.clone()).await;
                send_req
            }
        };

        let mut ready_sender = sender
            .ready()
            .await
            .map_err(|_| H2DispatchError::H2Protocol)?;
        let full_uri = format!("{origin_url}{path_and_query}");
        let mut req_builder = http::Request::builder()
            .method(http::Method::POST)
            .uri(full_uri);
        for (name, value) in &headers {
            req_builder = req_builder.header(name, value);
        }
        let request = req_builder
            .body(())
            .map_err(|_| H2DispatchError::InvalidOrigin)?;
        let (response_future, mut send_stream) = ready_sender
            .send_request(request, body.is_empty())
            .map_err(|_| H2DispatchError::H2Protocol)?;
        if !body.is_empty() {
            send_stream
                .send_data(body, true)
                .map_err(|_| H2DispatchError::H2Protocol)?;
        }
        response_future
            .await
            .map_err(|_| H2DispatchError::H2Protocol)
    }

    pub async fn get_pooled_sender(
        &self,
        key: &H2PoolKey,
    ) -> Option<h2::client::SendRequest<Bytes>> {
        let mut guard = self.pool.lock().await;
        let now = Instant::now();
        guard.retain(|_, entry| now.duration_since(entry.last_used) <= self.idle_timeout);
        guard.get_mut(key).map(|entry| {
            entry.last_used = now;
            entry.sender.clone()
        })
    }

    pub async fn insert_pooled_sender(
        &self,
        key: H2PoolKey,
        sender: h2::client::SendRequest<Bytes>,
    ) {
        let mut guard = self.pool.lock().await;
        if guard.len() >= self.max_sessions
            && let Some(oldest_key) = guard
                .iter()
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(k, _)| k.clone())
        {
            guard.remove(&oldest_key);
        }
        guard.insert(
            key,
            PooledEntry {
                sender,
                last_used: Instant::now(),
            },
        );
    }

    /// Build the HTTP client for this account's proxy and control-plane requests.
    pub fn build_account_reqwest_client(
        &self,
        outbound_proxy: Option<&ovload_core::account::OutboundProxy>,
    ) -> Result<reqwest::Client, reqwest::Error> {
        self.account_reqwest_client_builder(outbound_proxy)?
            .use_preconfigured_tls((*self.tls_config).clone())
            .build()
    }

    pub(crate) fn rest_client_builder(
        &self,
        outbound_proxy: Option<&ovload_core::account::OutboundProxy>,
    ) -> Result<reqwest::ClientBuilder, reqwest::Error> {
        let mut tls = (*self.tls_config).clone();
        tls.alpn_protocols.push(b"http/1.1".to_vec());
        Ok(self
            .account_reqwest_client_builder(outbound_proxy)?
            .use_preconfigured_tls(tls)
            .https_only(true))
    }

    fn account_reqwest_client_builder(
        &self,
        outbound_proxy: Option<&ovload_core::account::OutboundProxy>,
    ) -> Result<reqwest::ClientBuilder, reqwest::Error> {
        let mut builder = reqwest::Client::builder()
            .user_agent(crate::config::GATEWAY_USER_AGENT)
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
