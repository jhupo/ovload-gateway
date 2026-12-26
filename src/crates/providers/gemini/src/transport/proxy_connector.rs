//! Public-address validation and account-bound proxy dialing.

use std::net::{IpAddr, SocketAddr};

use tokio::net::TcpStream;

#[derive(Debug, thiserror::Error)]
pub enum ProxyConnectorError {
    #[error("target host missing or invalid")]
    InvalidHost,
    #[error("DNS resolution returned no addresses")]
    DnsEmpty,
    #[error("resolved IP address is blocked by SSRF policy")]
    PrivateIpBlocked,
    #[error("TCP dial failed")]
    DialFailed,
}

/// Reject private, loopback, link-local, and other non-public addresses.
#[must_use]
pub fn is_public_routable_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let octets = v4.octets();
            !v4.is_private()
                && !v4.is_loopback()
                && !v4.is_link_local()
                && !v4.is_broadcast()
                && !v4.is_documentation()
                && !v4.is_unspecified()
                && !v4.is_multicast()
                && !(octets[0] == 100 && (octets[1] & 0b1100_0000) == 64)
                && !(octets[0] == 198 && matches!(octets[1], 18 | 19))
                && octets[0] < 224
        }
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_public_routable_ip(IpAddr::V4(mapped));
            }
            !v6.is_loopback()
                && !v6.is_unspecified()
                && !v6.is_multicast()
                && (v6.segments()[0] & 0xfe00) != 0xfc00
                && (v6.segments()[0] & 0xffc0) != 0xfe80
                && !matches!(v6.segments(), [0x2001, 0x0db8, ..])
        }
    }
}

/// Resolve and pin a validated public address to avoid DNS rebinding.
pub(crate) async fn resolve_public(
    host: &str,
    port: u16,
) -> Result<Vec<SocketAddr>, ProxyConnectorError> {
    if host.is_empty() {
        return Err(ProxyConnectorError::InvalidHost);
    }
    let resolved: Vec<SocketAddr> = tokio::net::lookup_host((host, port))
        .await
        .map_err(|_| ProxyConnectorError::DnsEmpty)?
        .take(65)
        .collect();
    if resolved.is_empty() {
        return Err(ProxyConnectorError::DnsEmpty);
    }
    if resolved.len() > 64
        || resolved
            .iter()
            .any(|addr| !is_public_routable_ip(addr.ip()))
    {
        return Err(ProxyConnectorError::PrivateIpBlocked);
    }
    Ok(resolved)
}

pub async fn resolve_and_connect_public(
    host: &str,
    port: u16,
) -> Result<(TcpStream, SocketAddr), ProxyConnectorError> {
    let resolved = resolve_public(host, port).await?;
    let mut last_err = ProxyConnectorError::DialFailed;
    for addr in resolved {
        match TcpStream::connect(addr).await {
            Ok(stream) => {
                let _ = stream.set_nodelay(true);
                return Ok((stream, addr));
            }
            Err(_) => {
                last_err = ProxyConnectorError::DialFailed;
            }
        }
    }
    Err(last_err)
}
