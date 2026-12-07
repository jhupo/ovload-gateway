//! 账号出站代理连接与容量配置，诊断及普通管理投影不暴露凭据

use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use url::Url;

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum ProxyIpFamily {
    #[default]
    Auto,
    Ipv4Only,
    Ipv6Only,
}

impl ProxyIpFamily {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Ipv4Only => "ipv4_only",
            Self::Ipv6Only => "ipv6_only",
        }
    }

    #[must_use]
    pub const fn parse(value: &str) -> Option<Self> {
        match value.as_bytes() {
            b"auto" => Some(Self::Auto),
            b"ipv4_only" => Some(Self::Ipv4Only),
            b"ipv6_only" => Some(Self::Ipv6Only),
            _ => None,
        }
    }

    /// Local socket address for Hyper's family-filtered connection attempts.
    #[must_use]
    pub const fn local_address(self) -> Option<IpAddr> {
        match self {
            Self::Auto => None,
            Self::Ipv4Only => Some(IpAddr::V4(Ipv4Addr::UNSPECIFIED)),
            Self::Ipv6Only => Some(IpAddr::V6(Ipv6Addr::UNSPECIFIED)),
        }
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub struct OutboundProxy {
    url: Url,
    max_websocket_connections: u32,
    ip_family: ProxyIpFamily,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("invalid outbound proxy; expected http, https, socks5 or socks5h URL with a host and port")]
pub struct InvalidOutboundProxy;

impl OutboundProxy {
    pub fn parse(value: &str) -> Result<Self, InvalidOutboundProxy> {
        if value.len() > 4096 || value.chars().any(char::is_control) {
            return Err(InvalidOutboundProxy);
        }
        let url = Url::parse(value).map_err(|_| InvalidOutboundProxy)?;
        if !matches!(url.scheme(), "http" | "https" | "socks5" | "socks5h")
            || url.host_str().is_none()
            || url.port_or_known_default().is_none_or(|port| port == 0)
            || !matches!(url.path(), "" | "/")
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(InvalidOutboundProxy);
        }
        Ok(Self {
            url,
            max_websocket_connections: 0,
            ip_family: ProxyIpFamily::Auto,
        })
    }

    /// 此出口的上游 WebSocket 容量，零值表示不限制
    #[must_use]
    pub fn with_max_websocket_connections(mut self, limit: u32) -> Self {
        self.max_websocket_connections = limit;
        self
    }

    #[must_use]
    pub const fn max_websocket_connections(&self) -> u32 {
        self.max_websocket_connections
    }

    #[must_use]
    pub fn with_ip_family(mut self, family: ProxyIpFamily) -> Self {
        self.ip_family = family;
        self
    }

    #[must_use]
    pub const fn ip_family(&self) -> ProxyIpFamily {
        self.ip_family
    }

    #[must_use]
    pub fn expose_url(&self) -> &str {
        self.url.as_str()
    }

    #[must_use]
    pub fn endpoint(&self) -> String {
        let mut url = self.url.clone();
        let _ = url.set_username("");
        let _ = url.set_password(None);
        url.to_string()
    }
}

impl fmt::Debug for OutboundProxy {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("OutboundProxy(<redacted>)")
    }
}
