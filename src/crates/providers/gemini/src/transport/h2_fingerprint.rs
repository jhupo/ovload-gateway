//! 进程内纯 Rust Chromium/Electron HTTP/2 指纹传输器、公网 SSRF 锁定拨号与按账号代理隔离池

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
use super::tls::{GeminiTlsError, build_antigravity_rustls_config};

pub const CHROMIUM_H2_HEADER_TABLE_SIZE: u32 = 65_536;
pub const CHROMIUM_H2_INITIAL_WINDOW_SIZE: u32 = 6_291_456;
pub const CHROMIUM_H2_MAX_HEADER_LIST_SIZE: u32 = 262_144;
pub const CHROMIUM_H2_CONNECTION_WINDOW_SIZE: u32 = 15_728_640;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EndpointOrigin {
    SandboxCloudCodePa,
    ProdCloudCodePa,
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

/// 按 `(AccountId, ProxyDigest, ChannelKind, Origin)` 隔离的 H2 指纹传输器
pub struct HyperH2AntigravityTransport {
    tls_config: Arc<rustls::ClientConfig>,
    pool: Mutex<HashMap<H2PoolKey, PooledEntry>>,
    max_sessions: usize,
    idle_timeout: Duration,
}

impl HyperH2AntigravityTransport {
    pub fn new(max_sessions: usize) -> Result<Self, GeminiTlsError> {
        Ok(Self {
            tls_config: build_antigravity_rustls_config()?,
            pool: Mutex::new(HashMap::new()),
            max_sessions: max_sessions.max(1),
            idle_timeout: Duration::from_secs(90),
        })
    }

    #[must_use]
    pub fn tls_config(&self) -> Arc<rustls::ClientConfig> {
        Arc::clone(&self.tls_config)
    }

    /// 按 Chromium/Electron `SETTINGS` 参数执行 HTTP/2 客户端握手
    pub async fn handshake_chromium_h2<S>(
        tls_stream: S,
    ) -> Result<
        (
            h2::client::SendRequest<Bytes>,
            h2::client::Connection<S, Bytes>,
        ),
        h2::Error,
    >
    where
        S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
    {
        h2::client::Builder::new()
            .header_table_size(CHROMIUM_H2_HEADER_TABLE_SIZE)
            .enable_push(false)
            .initial_window_size(CHROMIUM_H2_INITIAL_WINDOW_SIZE)
            .max_header_list_size(CHROMIUM_H2_MAX_HEADER_LIST_SIZE)
            .initial_connection_window_size(CHROMIUM_H2_CONNECTION_WINDOW_SIZE)
            .handshake(tls_stream)
            .await
    }

    /// 直连场景：通过公网 IP 锁定拨号 + `aws-lc-rs` `X25519MLKEM768` TLS + Chromium H2 指纹池发起 POST 流请求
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
                let parsed = url::Url::parse(origin_url).map_err(|_| H2DispatchError::InvalidOrigin)?;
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
                let (send_req, connection) = Self::handshake_chromium_h2(tls_stream)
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
        let mut req_builder = http::Request::builder().method(http::Method::POST).uri(full_uri);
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

    pub async fn get_pooled_sender(&self, key: &H2PoolKey) -> Option<h2::client::SendRequest<Bytes>> {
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

    /// 代理出口场景与控制面（OAuth / Onboarding / 遥测）使用账号绑定 `reqwest::Client`（同用 `aws-lc-rs` rustls 配置）
    pub fn build_account_reqwest_client(
        &self,
        outbound_proxy_url: Option<&str>,
    ) -> Result<reqwest::Client, reqwest::Error> {
        let mut builder = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .use_preconfigured_tls((*self.tls_config).clone())
            .connect_timeout(Duration::from_secs(20))
            .pool_idle_timeout(self.idle_timeout);
        if let Some(proxy_url) = outbound_proxy_url
            .map(str::trim)
            .filter(|v| !v.is_empty())
        {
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
        builder.build()
    }
}
