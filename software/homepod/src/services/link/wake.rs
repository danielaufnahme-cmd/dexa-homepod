//! Wake-on-LAN for the PC (`/pc-on`).

use serde::Deserialize;

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct LinkConfig {
    /// MAC address of the PC for `/pc-on` (Wake-on-LAN).
    pub pc_mac: String,
    /// Where the magic packet goes; default `255.255.255.255:9`.
    pub wol_broadcast: String,
}

pub fn parse_mac(s: &str) -> Option<[u8; 6]> {
    let parts: Vec<&str> = s.trim().split([':', '-']).collect();
    if parts.len() != 6 {
        return None;
    }
    let mut mac = [0u8; 6];
    for (b, p) in mac.iter_mut().zip(parts) {
        if p.len() != 2 {
            return None;
        }
        *b = u8::from_str_radix(p, 16).ok()?;
    }
    Some(mac)
}

/// The Wake-on-LAN packet: 6 x 0xFF, then the MAC 16 times.
pub fn magic_packet(mac: [u8; 6]) -> [u8; 102] {
    let mut p = [0xFFu8; 102];
    for i in 0..16 {
        p[6 + i * 6..12 + i * 6].copy_from_slice(&mac);
    }
    p
}

/// Wake the PC (`/pc-on`). Needs `[link] pc_mac`.
pub async fn wake_pc(config: &crate::config::Config) -> anyhow::Result<String> {
    let cfg: LinkConfig = config.section("link");
    let mac = parse_mac(&cfg.pc_mac)
        .ok_or_else(|| anyhow::anyhow!("[link] pc_mac is not set (like AA:BB:CC:DD:EE:FF)"))?;
    let target = if cfg.wol_broadcast.trim().is_empty() {
        "255.255.255.255:9"
    } else {
        cfg.wol_broadcast.trim()
    };
    let sock = tokio::net::UdpSocket::bind("0.0.0.0:0").await?;
    sock.set_broadcast(true)?;
    sock.send_to(&magic_packet(mac), target).await?;
    Ok("Wake-on-LAN packet sent. The PC needs a moment to start.".into())
}

// ------------------------------------------------------- privacy lock and later queue
