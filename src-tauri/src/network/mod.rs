mod qr;

use std::hint::black_box;
use std::io;
use std::net::{IpAddr, Ipv4Addr, UdpSocket};

use if_addrs::IfAddr;
use rand::rngs::OsRng;
use rand::TryRngCore;
use serde::Serialize;

pub use qr::qr_svg;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    pub ip: Ipv4Addr,
    pub name: String,
    pub is_virtual: bool,
}

/// "veth" also covers "vEthernet", and "vpn" covers "OpenVPN".
const VIRTUAL_NAMES: [&str; 19] = [
    "veth",
    "wsl",
    "docker",
    "vmware",
    "virtualbox",
    "hyper-v",
    "tailscale",
    "wireguard",
    "zerotier",
    "tap",
    "vpn",
    "br-",
    "nordlynx",
    "warp",
    "cloudflare",
    "anyconnect",
    "hamachi",
    "wintun",
    "fortinet",
];

/// Guesses from the adapter name, which is the friendly name on Windows.
pub fn is_virtual_name(name: &str) -> bool {
    let name = name.to_lowercase();
    VIRTUAL_NAMES.iter().any(|v| name.contains(v))
}

/// Non-loopback IPv4 interfaces as (name, address, netmask).
fn ipv4_interfaces() -> io::Result<impl Iterator<Item = (String, Ipv4Addr, Ipv4Addr)>> {
    Ok(if_addrs::get_if_addrs()?
        .into_iter()
        .filter(|i| !i.is_loopback())
        .filter_map(|i| match i.addr {
            IfAddr::V4(v4) => Some((i.name, v4.ip, v4.netmask)),
            IfAddr::V6(_) => None,
        }))
}

/// The source address the OS would use to leave the LAN. Sends no packet.
fn default_route() -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(ip) => Some(ip),
        IpAddr::V6(_) => None,
    }
}

/// Addresses a phone might reach, best first.
pub fn candidates() -> io::Result<Vec<Candidate>> {
    let list = ipv4_interfaces()?
        .map(|(name, ip, _)| Candidate {
            is_virtual: is_virtual_name(&name),
            ip,
            name,
        })
        .collect();
    Ok(rank(list, default_route()))
}

/// (address, netmask) of this PC's networks, for `is_local_peer`.
pub fn local_nets() -> Vec<(Ipv4Addr, Ipv4Addr)> {
    ipv4_interfaces()
        .into_iter()
        .flatten()
        .map(|(_, ip, mask)| (ip, mask))
        .collect()
}

pub fn rank(mut list: Vec<Candidate>, default_route: Option<Ipv4Addr>) -> Vec<Candidate> {
    list.retain(|c| !c.ip.is_loopback());
    list.sort_by_key(|c| {
        let range = match c.ip.octets() {
            [192, 168, ..] => 0,
            [10, ..] => 1,
            [172, 16..=31, ..] => 2,
            _ => 3,
        };
        // A link-local address means no DHCP, so nothing is worse.
        (
            c.ip.is_link_local(),
            c.is_virtual,
            Some(c.ip) != default_route,
            range,
        )
    });
    list
}

/// Private, link-local, loopback, or on one of this PC's subnets.
pub fn is_local_peer(peer: IpAddr, nets: &[(Ipv4Addr, Ipv4Addr)]) -> bool {
    match peer.to_canonical() {
        IpAddr::V4(ip) => {
            ip.is_loopback()
                || ip.is_private()
                || ip.is_link_local()
                || nets.iter().any(|&(net, mask)| {
                    let mask = u32::from(mask);
                    mask != 0 && u32::from(ip) & mask == u32::from(net) & mask
                })
        }
        IpAddr::V6(ip) => ip.is_loopback() || ip.is_unicast_link_local() || ip.is_unique_local(),
    }
}

/// 256 random bits from the OS.
pub fn generate_secret() -> [u8; 32] {
    let mut bytes = [0u8; 32];
    OsRng
        .try_fill_bytes(&mut bytes)
        .expect("OS random number generator");
    bytes
}

/// A new secret in the form the address carries it.
pub fn generate_token() -> String {
    base64url(&generate_secret())
}

/// RFC 4648 base64url without padding.
pub fn base64url(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity((bytes.len() * 4).div_ceil(3));
    for chunk in bytes.chunks(3) {
        let mut group = [0; 4];
        group[1..=chunk.len()].copy_from_slice(chunk);
        let group = u32::from_be_bytes(group);
        // One digit more than there are bytes.
        for i in 0..=chunk.len() {
            out.push(DIGITS[(group >> (18 - 6 * i) & 63) as usize].into());
        }
    }
    out
}

/// Constant time for equal lengths.
pub fn token_matches(a: &str, b: &str) -> bool {
    let difference = a
        .bytes()
        .zip(b.bytes())
        .fold(0, |acc, (x, y)| acc | black_box(x ^ y));
    a.len() == b.len() && difference == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(ip: &str, name: &str) -> Candidate {
        Candidate {
            ip: ip.parse().unwrap(),
            name: name.into(),
            is_virtual: is_virtual_name(name),
        }
    }

    fn order(list: &[Candidate], default_route: Option<&str>) -> Vec<String> {
        rank(list.to_vec(), default_route.map(|ip| ip.parse().unwrap()))
            .into_iter()
            .map(|c| c.ip.to_string())
            .collect()
    }

    #[test]
    fn recognises_virtual_adapters() {
        for name in [
            "vEthernet (WSL)",
            "WSL",
            "docker0",
            "VMware Network Adapter VMnet8",
            "VirtualBox Host-Only Network",
            "Hyper-V Virtual Ethernet",
            "Tailscale",
            "WireGuard Tunnel",
            "ZeroTier One [abc]",
            "TAP-Windows Adapter V9",
            "NordVPN",
            "br-1a2b3c",
            "veth12ab",
            "NordLynx",
            "CloudflareWARP",
            "Cloudflare",
            "WARP",
            "Cisco AnyConnect",
            "Hamachi",
            "OpenVPN Data Channel Offload",
            "Wintun Userspace Tunnel",
            "Fortinet Virtual Ethernet Adapter (NDIS 6.30)",
        ] {
            assert!(is_virtual_name(name), "{name}");
        }
        for name in [
            "Wi-Fi",
            "イーサネット 2",
            "Ethernet",
            "eth0",
            "wlp2s0",
            "en0",
        ] {
            assert!(!is_virtual_name(name), "{name}");
        }
    }

    #[test]
    fn wifi_beats_vethernet_that_holds_the_default_route() {
        let list = [
            candidate("192.168.50.1", "vEthernet (Default Switch)"),
            candidate("10.0.0.7", "Wi-Fi"),
        ];
        assert_eq!(
            order(&list, Some("192.168.50.1")),
            ["10.0.0.7", "192.168.50.1"]
        );
    }

    #[test]
    fn default_route_comes_first_among_physical() {
        let list = [
            candidate("192.168.1.2", "Wi-Fi"),
            candidate("10.0.0.2", "Ethernet"),
        ];
        assert_eq!(order(&list, Some("10.0.0.2")), ["10.0.0.2", "192.168.1.2"]);
        assert_eq!(order(&list, None), ["192.168.1.2", "10.0.0.2"]);
    }

    #[test]
    fn address_ranges_break_ties_and_link_local_is_last() {
        let list = [
            candidate("169.254.3.4", "a"),
            candidate("203.0.113.5", "b"),
            candidate("172.31.0.1", "c"),
            candidate("10.1.1.1", "d"),
            candidate("192.168.0.9", "e"),
            candidate("172.32.0.1", "f"),
        ];
        assert_eq!(
            order(&list, None),
            [
                "192.168.0.9",
                "10.1.1.1",
                "172.31.0.1",
                "203.0.113.5",
                "172.32.0.1",
                "169.254.3.4"
            ]
        );
    }

    #[test]
    fn link_local_is_last_even_after_virtual_adapters() {
        let list = [
            candidate("169.254.3.4", "Wi-Fi"),
            candidate("192.168.50.1", "vEthernet (WSL)"),
            candidate("10.0.0.2", "Ethernet"),
        ];
        assert_eq!(
            order(&list, Some("169.254.3.4")),
            ["10.0.0.2", "192.168.50.1", "169.254.3.4"]
        );
    }

    #[test]
    fn loopback_is_excluded() {
        let list = [
            candidate("127.0.0.1", "lo"),
            candidate("192.168.1.2", "eth0"),
        ];
        assert_eq!(order(&list, None), ["192.168.1.2"]);
    }

    #[test]
    fn enumerated_candidates_are_never_loopback() {
        // The lookup itself can fail, as it does under Wine.
        let found = candidates().unwrap_or_default();
        assert!(found.iter().all(|c| !c.ip.is_loopback()));
        assert!(local_nets().iter().all(|(ip, _)| !ip.is_loopback()));
    }

    fn local(peer: &str, nets: &[(&str, &str)]) -> bool {
        let nets: Vec<_> = nets
            .iter()
            .map(|(ip, mask)| (ip.parse().unwrap(), mask.parse().unwrap()))
            .collect();
        is_local_peer(peer.parse().unwrap(), &nets)
    }

    #[test]
    fn private_and_same_subnet_peers_are_local() {
        let public = [("203.0.113.10", "255.255.255.0")];
        for peer in [
            "192.168.1.5",
            "10.9.8.7",
            "172.16.0.1",
            "127.0.0.1",
            "169.254.1.1",
        ] {
            assert!(local(peer, &[]), "{peer}");
        }
        assert!(local("203.0.113.99", &public));
        assert!(!local("203.0.114.1", &public));
        assert!(!local("8.8.8.8", &public));
        assert!(!local("172.32.0.1", &[]));
        // A missing netmask must not let the whole internet in.
        assert!(!local("8.8.8.8", &[("203.0.113.10", "0.0.0.0")]));
    }

    #[test]
    fn handles_ipv6_and_mapped_ipv4() {
        let public = [("203.0.113.10", "255.255.255.0")];
        assert!(local("::ffff:192.168.1.5", &[]));
        assert!(local("::ffff:203.0.113.99", &public));
        assert!(!local("::ffff:8.8.8.8", &public));
        for peer in ["::1", "fe80::1", "fd12::1"] {
            assert!(local(peer, &[]), "{peer}");
        }
        assert!(!local("2001:4860:4860::8888", &public));
    }

    #[test]
    fn tokens_are_long_and_differ() {
        let a = generate_token();
        let b = generate_token();
        assert_ne!(a, b);
        // 32 bytes as base64url, which keeps the QR code coarse.
        for token in [&a, &b] {
            assert_eq!(token.len(), 43);
            assert!(token
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_'));
        }
    }

    #[test]
    fn base64url_is_that_of_rfc_4648_without_padding() {
        for (bytes, encoded) in [
            (&b""[..], ""),
            (b"f", "Zg"),
            (b"fo", "Zm8"),
            (b"foo", "Zm9v"),
            (b"foobar", "Zm9vYmFy"),
            (&[0xfb, 0xff, 0xbf], "-_-_"),
        ] {
            assert_eq!(base64url(bytes), encoded);
        }
        // The key of the vectors shared with the phone.
        let vectors = include_str!("../../../test-vectors/text-input.json");
        let vectors: serde_json::Value = serde_json::from_str(vectors).unwrap();
        let key: [u8; 32] = std::array::from_fn(|i| (i as u8).wrapping_mul(37).wrapping_add(255));
        assert_eq!(vectors["keyInUrl"], base64url(&key));
    }

    #[test]
    fn token_matching() {
        assert!(token_matches("abc123", "abc123"));
        for other in ["abc124", "bbc123", "abc12", "abc1234", ""] {
            assert!(!token_matches("abc123", other), "{other}");
        }
    }
}
