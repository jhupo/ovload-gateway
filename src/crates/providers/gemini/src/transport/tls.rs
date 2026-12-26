//! Native trust roots and rustls defaults for the gateway HTTP/2 client.

use std::sync::Arc;

#[derive(Debug, thiserror::Error)]
pub enum GeminiTlsError {
    #[error("failed to configure rustls aws-lc-rs client config")]
    Config,
}

pub fn gateway_tls_config() -> Result<rustls::ClientConfig, GeminiTlsError> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let mut root_store = rustls::RootCertStore::empty();
    let certs = rustls_native_certs::load_native_certs();
    for error in certs.errors {
        tracing::warn!(%error, "Could not load a native Gemini TLS trust root");
    }
    let (_, rejected) = root_store.add_parsable_certificates(certs.certs);
    if rejected != 0 {
        tracing::warn!(rejected, "Some Gemini TLS trust roots could not be parsed");
    }
    if root_store.is_empty() {
        tracing::error!("No usable Gemini TLS trust roots");
        return Err(GeminiTlsError::Config);
    }
    Ok(rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|_| GeminiTlsError::Config)?
        .with_root_certificates(root_store)
        .with_no_client_auth())
}
