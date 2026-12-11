//! Who may reach the web panel: loopback, Tailscale and `[web] allowed_networks`.
//!
//! Source-address check for the whole panel ("Tailscale only"). The address is the one of the TCP connection;
//! `X-Forwarded-For` or any other header is never looked at.
//!
//! Allowed from anywhere that is: this machine (127.0.0.0/8, ::1), Tailscale (100.64.0.0/10, fd7a:115c:a1e0::/48)
//! and the networks of `[web] allowed_networks`. IPv4-mapped IPv6 addresses (`::ffff:a.b.c.d`) count as the IPv4
//! address. Two things stay open from every address, each with its own protection:
//! * PC companion link requests that carry the valid `X-Dexa-Token` (`link::token_authorized`);
//! * while the Wi-Fi setup hotspot is up, a client of the hotspot network 192.168.4.0/24 may use exactly the pages
//!   of the setup portal (`setup_request`).

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Deserialize;

use super::{Request, ServiceState};
use crate::config::Config;

/// `[web]` in config.toml.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct WebConfig {
    /// Extra networks (CIDR, for example the Ethernet subnet "192.168.1.0/24") that may use the panel.
    /// Empty = only this machine and Tailscale.
    pub allowed_networks: Vec<String>,
}

/// An IP network. The address is stored with its host bits cleared and IPv4-mapped IPv6 turned into IPv4.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cidr {
    addr: IpAddr,
    prefix: u8,
}

fn canonical(ip: IpAddr) -> IpAddr {
    ip.to_canonical()
}

fn mask_v4(prefix: u8) -> u32 {
    if prefix == 0 {
        0
    } else {
        u32::MAX << (32 - u32::from(prefix))
    }
}
fn mask_v6(prefix: u8) -> u128 {
    if prefix == 0 {
        0
    } else {
        u128::MAX << (128 - u32::from(prefix))
    }
}

impl Cidr {
    fn new(addr: IpAddr, prefix: u8) -> Self {
        let addr = match canonical(addr) {
            IpAddr::V4(a) => IpAddr::V4(Ipv4Addr::from(u32::from(a) & mask_v4(prefix))),
            IpAddr::V6(a) => IpAddr::V6(Ipv6Addr::from(u128::from(a) & mask_v6(prefix))),
        };
        Self { addr, prefix }
    }

    /// Is `ip` inside this network?
    pub fn contains(&self, ip: IpAddr) -> bool {
        match (self.addr, canonical(ip)) {
            (IpAddr::V4(n), IpAddr::V4(a)) => u32::from(a) & mask_v4(self.prefix) == u32::from(n),
            (IpAddr::V6(n), IpAddr::V6(a)) => u128::from(a) & mask_v6(self.prefix) == u128::from(n),
            _ => false,
        }
    }
}

/// `"192.168.1.0/24"`, `"fd00::/8"`. A bare address means that one host. Errors say what is wrong.
pub fn parse_cidr(text: &str) -> Result<Cidr, String> {
    let t = text.trim();
    let (addr_text, prefix_text) = match t.split_once('/') {
        Some((a, p)) => (a, Some(p)),
        None => (t, None),
    };
    let addr: IpAddr = addr_text
        .parse()
        .map_err(|_| format!("\"{t}\" is not a network like 192.168.1.0/24"))?;
    // A mapped address (::ffff:a.b.c.d) is an IPv4 address: a prefix on it would be counted from the IPv6 start.
    if matches!(addr, IpAddr::V6(_)) && matches!(canonical(addr), IpAddr::V4(_)) {
        return Err(format!(
            "\"{t}\": write IPv4-mapped networks as plain IPv4, for example 192.168.1.0/24"
        ));
    }
    let max: u8 = if addr.is_ipv4() { 32 } else { 128 };
    let prefix = match prefix_text {
        None => max,
        Some(p) => p
            .parse::<u8>()
            .map_err(|_| format!("\"{t}\": the part after / must be a number"))?,
    };
    if prefix > max {
        return Err(format!("\"{t}\": the prefix must be 0 to {max}"));
    }
    if prefix == 0 {
        return Err(format!("\"{t}\": /0 would let every address in"));
    }
    Ok(Cidr::new(addr, prefix))
}

/// Always allowed: this machine and Tailscale (CGNAT range 100.64.0.0/10 and the Tailscale IPv6 ULA /48).
pub fn builtin_networks() -> [Cidr; 4] {
    [
        Cidr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 0)), 8),
        Cidr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), 128),
        Cidr::new(IpAddr::V4(Ipv4Addr::new(100, 64, 0, 0)), 10),
        Cidr::new(
            IpAddr::V6(Ipv6Addr::new(0xfd7a, 0x115c, 0xa1e0, 0, 0, 0, 0, 0)),
            48,
        ),
    ]
}

/// The Wi-Fi setup hotspot's network (`deploy/hotspot.sh`: 192.168.4.1/24).
fn hotspot_net() -> Cidr {
    Cidr::new(IpAddr::V4(Ipv4Addr::new(192, 168, 4, 0)), 24)
}

/// Exactly what the Wi-Fi setup page uses (`netsetup.html`) plus the captive-portal probes: those are plain GETs
/// outside `/api/` and `/fonts/`, which the portal only ever answers with a redirect to `/setup`.
pub fn setup_request(method: &str, path: &str) -> bool {
    match (method, path) {
        ("GET", "/" | "/setup" | "/api/wifi/scan") | ("POST", "/api/wifi/connect") => true,
        ("GET", p) => !p.starts_with("/api/") && !p.starts_with("/fonts/"),
        _ => false,
    }
}

/// Only the address rule: loopback, Tailscale, or one of `extra`.
pub fn address_allowed(ip: IpAddr, extra: &[Cidr]) -> bool {
    builtin_networks()
        .iter()
        .chain(extra)
        .any(|n| n.contains(ip))
}

const LOG_EVERY: Duration = Duration::from_secs(60);
const LOG_TABLE_MAX: usize = 256;

/// Decides which peers may reach the panel: this machine, Tailscale and the listed networks.
pub struct Access {
    extra: Vec<Cidr>,
    logged: Mutex<HashMap<IpAddr, Instant>>,
}

impl Access {
    /// An access check that also allows the `extra` networks.
    pub fn new(extra: Vec<Cidr>) -> Self {
        Self {
            extra,
            logged: Mutex::new(HashMap::new()),
        }
    }

    /// Bad entries are skipped here (config validation reports them at start-up).
    pub fn from_config(config: &Config) -> Self {
        let cfg: WebConfig = config.section("web");
        let mut extra = Vec::new();
        for entry in &cfg.allowed_networks {
            match parse_cidr(entry) {
                Ok(c) => extra.push(c),
                Err(e) => {
                    tracing::warn!("web panel: [web] allowed_networks entry ignored: {e}")
                }
            }
        }
        Self::new(extra)
    }

    /// May this connection talk to the panel at all?
    pub(super) fn allows(&self, peer: IpAddr, req: &Request, st: &ServiceState) -> bool {
        address_allowed(peer, &self.extra)
            || crate::services::link::token_authorized(req)
            || (st.net.is_active()
                && hotspot_net().contains(peer)
                && setup_request(&req.method, &req.path))
    }

    /// Log a refusal, at most once a minute per address.
    pub(super) fn log_denied(&self, peer: IpAddr, req: &Request) {
        if self.should_log(peer, Instant::now()) {
            tracing::warn!(
                "web panel: refused {} {} from {} (not loopback, Tailscale or an allowed network)",
                req.method,
                req.path,
                canonical(peer)
            );
        }
    }

    fn should_log(&self, peer: IpAddr, now: Instant) -> bool {
        let peer = canonical(peer);
        let mut seen = self.logged.lock().unwrap();
        if seen.len() >= LOG_TABLE_MAX {
            seen.retain(|_, t| now.duration_since(*t) < LOG_EVERY);
            if seen.len() >= LOG_TABLE_MAX {
                return false; // a flood from many addresses: stay quiet rather than grow
            }
        }
        match seen.get(&peer) {
            Some(t) if now.duration_since(*t) < LOG_EVERY => false,
            _ => {
                seen.insert(peer, now);
                true
            }
        }
    }
}

#[cfg(test)]
pub(super) fn for_test(extra: &[&str]) -> Access {
    Access::new(extra.iter().map(|c| parse_cidr(c).unwrap()).collect())
}

#[cfg(test)]
mod tests;
