//! 基于工作区锁定 `rustls` (`aws-lc-rs` `X25519MLKEM768`) 的 Electron/Chromium TLS 配置

use std::sync::Arc;

#[derive(Debug, thiserror::Error)]
pub enum GeminiTlsError {
    #[error("failed to configure rustls aws-lc-rs client config")]
    Config,
}

/// 构造优先宣告后量子混合密钥交换 `X25519MLKEM768` 与 ALPN `h2` 的 TLS 配置
pub fn build_antigravity_rustls_config() -> Result<Arc<rustls::ClientConfig>, GeminiTlsError> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let mut root_store = rustls::RootCertStore::empty();
    let certs = rustls_native_certs::load_native_certs();
    for cert in certs.certs {
        let _ = root_store.add(cert);
    }
    let mut config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|_| GeminiTlsError::Config)?
        .with_root_certificates(root_store)
        .with_no_client_auth();
    config.alpn_protocols = vec![b"h2".to_vec()];
    Ok(Arc::new(config))
}
