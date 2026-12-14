use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use provider_gemini::transport::proxy_connector::is_public_routable_ip;

#[test]
fn blocks_private_loopback_and_cloud_metadata_ips() {
    assert!(!is_public_routable_ip(IpAddr::V4(Ipv4Addr::LOCALHOST)));
    assert!(!is_public_routable_ip(IpAddr::V4(Ipv4Addr::new(
        10, 0, 0, 1
    ))));
    assert!(!is_public_routable_ip(IpAddr::V4(Ipv4Addr::new(
        169, 254, 169, 254
    ))));
    assert!(!is_public_routable_ip(IpAddr::V6(Ipv6Addr::LOCALHOST)));
    assert!(is_public_routable_ip(IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8))));
}
