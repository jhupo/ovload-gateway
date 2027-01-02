// Modified for Ovload on 2026-10-27: workspace integration.

//! HTTP 入口快照与统一来源地址解析

use axum::{
    extract::ConnectInfo,
    http::{HeaderMap, Request, header::USER_AGENT},
};
use ovload_core::engine::{extensions::RequestContext, middleware::MiddlewareHeader};
use std::{
    net::{IpAddr, SocketAddr},
    sync::Arc,
};

pub(crate) fn detect_client_os(headers: &HeaderMap) -> Option<ovload_core::account::ClientOsFamily> {
    use ovload_core::account::ClientOsFamily;
    let header = |name: &str| headers.get(name)?.to_str().ok().map(|s| s.trim().to_ascii_lowercase());
    header("x-stainless-os").and_then(|os| match os.as_str() {
        "darwin" => Some(ClientOsFamily::Macos),
        other => ClientOsFamily::parse(other),
    }).or_else(|| {
        let ua = header("user-agent")?;
        if ua.contains("windows") {
            Some(ClientOsFamily::Windows)
        } else if ["mac os", "macintosh", "darwin", "macos"].iter().any(|s| ua.contains(s)) {
            Some(ClientOsFamily::Macos)
        } else if ua.contains("ubuntu") || ua.contains("linux") {
            Some(ClientOsFamily::Linux)
        } else {
            None
        }
    }).or_else(|| ClientOsFamily::parse(header("sec-ch-ua-platform")?.trim_matches('"')))
}

#[test]
fn client_os_header_priority() {
    use ovload_core::account::ClientOsFamily;
    let mut headers = HeaderMap::new();
    headers.insert("sec-ch-ua-platform", "\"Windows\"".parse().unwrap());
    assert_eq!(detect_client_os(&headers), Some(ClientOsFamily::Windows));
    headers.insert(USER_AGENT, "Ubuntu".parse().unwrap());
    assert_eq!(detect_client_os(&headers), Some(ClientOsFamily::Linux));
    headers.insert("x-stainless-os", "Darwin".parse().unwrap());
    assert_eq!(detect_client_os(&headers), Some(ClientOsFamily::Macos));
}

pub(crate) fn capture<B>(request: &Request<B>) -> Arc<RequestContext> {
    let peer_addr = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|info| info.0);
    let (client_ip, _) = request_client_context(request.headers(), peer_addr);
    Arc::new(RequestContext {
        client_os: detect_client_os(request.headers()),
        method: request.method().to_string(),
        uri: request.uri().to_string(),
        http_version: format!("{:?}", request.version()),
        headers: request
            .headers()
            .iter()
            .map(|(name, value)| {
                MiddlewareHeader::new(
                    name.as_str(),
                    bytes::Bytes::copy_from_slice(value.as_bytes()),
                )
            })
            .collect(),
        peer_addr,
        client_ip,
        request_host: request_host(request.headers()),
    })
}

pub(crate) fn request_host(headers: &HeaderMap) -> Option<String> {
    fn valid_host(value: &str) -> Option<&str> {
        let value = value.trim();
        if value.is_empty() || value.len() > 255 || value.contains('@') {
            return None;
        }
        let authority = value.parse::<axum::http::uri::Authority>().ok()?;
        let host = authority.host();
        (!host.is_empty()
            && host.bytes().all(|b| {
                b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':' | b'[' | b']')
            }))
        .then_some(value)
    }
    headers
        .get("x-forwarded-host")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(',').next())
        .and_then(valid_host)
        .or_else(|| {
            headers
                .get("host")
                .and_then(|value| value.to_str().ok())
                .and_then(valid_host)
        })
        .map(ToOwned::to_owned)
}

/// 保留宿主的来源地址解析顺序，插件仍可从入口快照自行解释转发头
pub(crate) fn request_client_context(
    headers: &HeaderMap,
    peer_address: Option<SocketAddr>,
) -> (Option<IpAddr>, Option<String>) {
    let client_ip = ["cf-connecting-ip", "x-real-ip"]
        .into_iter()
        .find_map(|name| header_ip(headers, name))
        .or_else(|| forwarded_client_ip(headers))
        .or_else(|| peer_address.map(|address| address.ip()));
    let user_agent = headers
        .get(USER_AGENT)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned);
    (client_ip, user_agent)
}

fn header_ip(headers: &HeaderMap, name: &str) -> Option<IpAddr> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .and_then(|value| value.parse().ok())
}

fn forwarded_client_ip(headers: &HeaderMap) -> Option<IpAddr> {
    let addresses = headers
        .get("x-forwarded-for")?
        .to_str()
        .ok()?
        .split(',')
        .filter_map(|value| value.trim().parse::<IpAddr>().ok())
        .collect::<Vec<_>>();
    addresses
        .iter()
        .copied()
        .find(|address| !is_private_or_loopback(*address))
        .or_else(|| addresses.first().copied())
}

const fn is_private_or_loopback(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => address.is_private() || address.is_loopback(),
        IpAddr::V6(address) => address.is_unique_local() || address.is_loopback(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_first_forwarded_host_and_falls_back_to_host() {
        let mut headers = HeaderMap::new();
        headers.insert("host", " origin.example:8443 ".parse().unwrap());
        headers.insert(
            "x-forwarded-host",
            " edge.example , proxy.example".parse().unwrap(),
        );
        assert_eq!(request_host(&headers).as_deref(), Some("edge.example"));
        headers.insert("x-forwarded-host", "example.com/path".parse().unwrap());
        assert_eq!(
            request_host(&headers).as_deref(),
            Some("origin.example:8443")
        );
        headers.insert("x-forwarded-host", "user@example.com".parse().unwrap());
        assert_eq!(
            request_host(&headers).as_deref(),
            Some("origin.example:8443")
        );
        headers.insert("x-forwarded-host", "invalid host".parse().unwrap());
        assert_eq!(
            request_host(&headers).as_deref(),
            Some("origin.example:8443")
        );
        headers.insert("host", "x".repeat(256).parse().unwrap());
        assert_eq!(request_host(&headers), None);
    }
}
