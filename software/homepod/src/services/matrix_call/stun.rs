//! STUN binding client: finds our public address, plus the local interface addresses offered as candidates.

use super::MAX_HOST_IPS;
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;
use tokio::net::UdpSocket;

pub(super) const STUN_MAGIC: u32 = 0x2112_A442;

pub(super) fn stun_txid() -> [u8; 12] {
    use std::hash::{BuildHasher, Hasher};
    let mut id = [0u8; 12];
    for (n, chunk) in id.chunks_mut(8).enumerate() {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(n as u64);
        h.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0),
        );
        chunk.copy_from_slice(&h.finish().to_be_bytes()[..chunk.len()]);
    }
    id
}

pub fn stun_binding_request(txid: &[u8; 12]) -> Vec<u8> {
    let mut m = Vec::with_capacity(20);
    m.extend_from_slice(&0x0001u16.to_be_bytes());
    m.extend_from_slice(&0u16.to_be_bytes());
    m.extend_from_slice(&STUN_MAGIC.to_be_bytes());
    m.extend_from_slice(txid);
    m
}

/// The mapped address of a Binding success response to `txid` (XOR-MAPPED-ADDRESS, or MAPPED-ADDRESS).
pub fn parse_stun_response(msg: &[u8], txid: &[u8; 12]) -> Option<SocketAddr> {
    if msg.len() < 20
        || u16::from_be_bytes([msg[0], msg[1]]) != 0x0101
        || msg[4..8] != STUN_MAGIC.to_be_bytes()
        || &msg[8..20] != txid
    {
        return None;
    }
    let len = (u16::from_be_bytes([msg[2], msg[3]]) as usize).min(msg.len() - 20);
    let attrs = &msg[20..20 + len];
    let mut pos = 0;
    let mut plain = None;
    while pos + 4 <= attrs.len() {
        let typ = u16::from_be_bytes([attrs[pos], attrs[pos + 1]]);
        let alen = u16::from_be_bytes([attrs[pos + 2], attrs[pos + 3]]) as usize;
        let Some(v) = attrs.get(pos + 4..pos + 4 + alen) else {
            break;
        };
        if (typ == 0x0020 || typ == 0x0001) && v.len() >= 8 {
            let xor = typ == 0x0020;
            let port =
                u16::from_be_bytes([v[2], v[3]]) ^ if xor { (STUN_MAGIC >> 16) as u16 } else { 0 };
            let ip: Option<IpAddr> = match v[1] {
                1 => {
                    let raw = u32::from_be_bytes([v[4], v[5], v[6], v[7]])
                        ^ if xor { STUN_MAGIC } else { 0 };
                    Some(IpAddr::from(raw.to_be_bytes()))
                }
                2 if v.len() >= 20 => {
                    let mut b = [0u8; 16];
                    b.copy_from_slice(&v[4..20]);
                    if xor {
                        let mut key = [0u8; 16];
                        key[..4].copy_from_slice(&STUN_MAGIC.to_be_bytes());
                        key[4..].copy_from_slice(txid);
                        for (x, k) in b.iter_mut().zip(key) {
                            *x ^= k;
                        }
                    }
                    Some(IpAddr::from(b))
                }
                _ => None,
            };
            if let Some(ip) = ip {
                let a = SocketAddr::new(ip, port);
                if xor {
                    return Some(a);
                }
                plain = Some(a);
            }
        }
        pos += 4 + alen.div_ceil(4) * 4;
    }
    plain
}

/// Ask the STUN servers for our public address as seen from `sock` (all at once, at most ~1.5 s).
pub(super) async fn discover_public(
    sock: &UdpSocket,
    targets: &[(String, u16)],
) -> Option<SocketAddr> {
    let mut sent: Vec<[u8; 12]> = Vec::new();
    for (host, port) in targets.iter().take(4) {
        let Ok(Ok(addrs)) = tokio::time::timeout(
            Duration::from_secs(2),
            tokio::net::lookup_host((host.as_str(), *port)),
        )
        .await
        else {
            tracing::info!("matrix call: cannot resolve the STUN server {host}");
            continue;
        };
        for addr in addrs.filter(|a| a.is_ipv4()).take(1) {
            let id = stun_txid();
            if sock.send_to(&stun_binding_request(&id), addr).await.is_ok() {
                sent.push(id);
            }
        }
    }
    if sent.is_empty() {
        return None;
    }
    let deadline = tokio::time::Instant::now() + Duration::from_millis(1500);
    let mut buf = [0u8; 600];
    while let Ok(Ok((n, _))) = tokio::time::timeout_at(deadline, sock.recv_from(&mut buf)).await {
        if let Some(a) = sent
            .iter()
            .find_map(|id| parse_stun_response(&buf[..n], id))
        {
            return Some(a);
        }
    }
    None
}

/// Up, non-loopback, non-link-local IPv4 addresses of this device.
pub(super) fn local_ipv4s() -> Vec<IpAddr> {
    let mut out = Vec::new();
    // SAFETY: getifaddrs/freeifaddrs as documented; every pointer is checked before use.
    unsafe {
        let mut ifap: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut ifap) != 0 {
            return out;
        }
        let mut cur = ifap;
        while !cur.is_null() {
            let ifa = &*cur;
            let up = ifa.ifa_flags & (libc::IFF_UP as u32) != 0
                && ifa.ifa_flags & (libc::IFF_LOOPBACK as u32) == 0;
            if up
                && !ifa.ifa_addr.is_null()
                && i32::from((*ifa.ifa_addr).sa_family) == libc::AF_INET
            {
                let sin = &*(ifa.ifa_addr as *const libc::sockaddr_in);
                let ip = std::net::Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr));
                if !ip.is_link_local() && !ip.is_unspecified() && !out.contains(&IpAddr::V4(ip)) {
                    out.push(IpAddr::V4(ip));
                }
            }
            cur = ifa.ifa_next;
        }
        libc::freeifaddrs(ifap);
    }
    out.truncate(MAX_HOST_IPS);
    out
}
