//! Local network helpers. Zero-dependency: uses the UDP-connect trick to learn
//! the primary outbound IPv4 without sending any packet.

use std::net::{IpAddr, UdpSocket};

/// Primary outbound IPv4 (the IP clients would use to reach this host).
pub fn primary_ipv4() -> Option<String> {
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    // connect() does not send packets; it only resolves the route / local addr.
    sock.connect("8.8.8.8:80").ok()?;
    let local = sock.local_addr().ok()?;
    match local.ip() {
        IpAddr::V4(v4) if !v4.is_loopback() => Some(v4.to_string()),
        _ => None,
    }
}

/// Candidates for the "server IP" dropdown: loopback first (for localhost
/// testing), then the detected LAN IP.
pub fn server_ip_candidates() -> Vec<String> {
    let mut v = vec!["127.0.0.1".to_string()];
    if let Some(ip) = primary_ipv4() {
        if !v.contains(&ip) {
            v.push(ip);
        }
    }
    v
}
