//! Network & cable tester (Tools tab).
//!
//! * Link: Ethernet carrier, speed and duplex from `/sys/class/net/eth0/` (`read_eth`, testable against a fake root), the
//!   address, gateway, DNS servers and the Wi-Fi signal. Read when `Command::NetTestRefresh` arrives.
//! * Speed test (`Command::NetSpeedTest`, only on request): download then upload against `[nettest] speed_url`
//!   (default `https://speed.cloudflare.com`, paths `/__down?bytes=N` and `/__up`), bounded by `down_bytes`, `up_bytes` and
//!   `max_seconds`. https only (plain http only for 127.0.0.1).
//! * LAN scan (`Command::NetLanScan`, only on request): the neighbour table (`ip -j neigh`), after an optional ping sweep of
//!   the local /24 that runs only inside private address ranges. Vendors come from a tiny built-in OUI table.
//!
//! `Event::NetTest(NetTestView)` carries everything.

use std::net::Ipv4Addr;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{bail, Result};
use serde::Deserialize;
use serde_json::Value;

use crate::bus::{Bus, Command, Event};
use crate::services::tooltypes::{LanDevice, NetTestView, SpeedResult};
use crate::services::{netsetup, ServiceState};

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct NetTestConfig {
    pub speed_url: String,
    pub down_bytes: u64,
    pub up_bytes: u64,
    pub max_seconds: u64,
    pub eth_iface: String,
    /// Ping the local /24 before reading the neighbour table.
    pub ping_sweep: bool,
}

impl Default for NetTestConfig {
    fn default() -> Self {
        Self {
            speed_url: "https://speed.cloudflare.com".into(),
            down_bytes: 25_000_000,
            up_bytes: 8_000_000,
            max_seconds: 15,
            eth_iface: "eth0".into(),
            ping_sweep: true,
        }
    }
}

// ---------------------------------------------------------------------------------------------------- pure parts

/// (carrier, speed Mbit/s, duplex) of an interface below `root` (`/` on the device, a temp folder in tests).
pub fn read_eth(root: &Path, iface: &str) -> Option<(bool, u32, String)> {
    if iface.is_empty() || iface.contains('/') || iface.starts_with('.') {
        return None;
    }
    let dir = root.join("sys/class/net").join(iface);
    if !dir.is_dir() {
        return None;
    }
    let read = |f: &str| {
        std::fs::read_to_string(dir.join(f))
            .ok()
            .map(|s| s.trim().to_owned())
    };
    let carrier = read("carrier").as_deref() == Some("1");
    let speed = read("speed")
        .and_then(|s| s.parse::<i64>().ok())
        .filter(|s| *s > 0)
        .unwrap_or(0) as u32;
    let duplex = read("duplex")
        .filter(|d| d == "full" || d == "half")
        .unwrap_or_default();
    Some((
        carrier,
        if carrier { speed } else { 0 },
        if carrier { duplex } else { String::new() },
    ))
}

/// Name servers of a resolv.conf.
pub fn parse_resolv(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| l.trim().strip_prefix("nameserver"))
        .map(|s| s.trim().to_owned())
        .filter(|s| s.parse::<std::net::IpAddr>().is_ok())
        .collect()
}

/// (address, prefix length) of the first IPv4 address in `ip -j -4 addr show dev X`.
pub fn parse_ip_addr_json(text: &str) -> Option<(Ipv4Addr, u8)> {
    let v: Value = serde_json::from_str(text).ok()?;
    v.as_array()?
        .iter()
        .flat_map(|i| {
            i.get("addr_info")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
        })
        .find_map(|a| {
            let ip = a.get("local")?.as_str()?.parse::<Ipv4Addr>().ok()?;
            Some((ip, a.get("prefixlen")?.as_u64()? as u8))
        })
}

/// `(in_use ssid, signal%)` of the active line of `nmcli -t -f IN-USE,SSID,SIGNAL dev wifi`.
pub fn parse_nmcli_active(text: &str) -> Option<(String, u8)> {
    text.lines().find_map(|l| {
        let rest = l.strip_prefix("*:")?;
        let (ssid, sig) = rest.rsplit_once(':')?;
        Some((
            ssid.replace("\\:", ":"),
            sig.trim().parse::<u8>().ok()?.min(100),
        ))
    })
}

pub fn is_private(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    o[0] == 10 || (o[0] == 172 && (16..=31).contains(&o[1])) || (o[0] == 192 && o[1] == 168)
}

/// Hosts to ping: the /24 around `ip`, only when `ip` is private (a /24 or smaller network). Never the own address.
pub fn sweep_targets(ip: Ipv4Addr, prefix: u8) -> Option<Vec<Ipv4Addr>> {
    if !is_private(ip) || prefix < 24 {
        return None;
    }
    let o = ip.octets();
    Some(
        (1..=254u8)
            .filter(|h| *h != o[3])
            .map(|h| Ipv4Addr::new(o[0], o[1], o[2], h))
            .collect(),
    )
}

/// Neighbour table entries `(ip, mac, state)` out of `ip -j neigh`; only reachable-looking IPv4 ones with a MAC.
pub fn parse_neigh(text: &str) -> Vec<(Ipv4Addr, String, String)> {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    let mut out: Vec<(Ipv4Addr, String, String)> = items
        .iter()
        .filter_map(|n| {
            let ip = n.get("dst")?.as_str()?.parse::<Ipv4Addr>().ok()?;
            let mac = n.get("lladdr")?.as_str()?.to_lowercase();
            let state = n
                .get("state")
                .and_then(|s| s.as_array())
                .and_then(|a| a.first())
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            (!matches!(state.as_str(), "FAILED" | "INCOMPLETE") && mac.len() == 17)
                .then_some((ip, mac, state))
        })
        .collect();
    out.sort_by_key(|(ip, _, _)| *ip);
    out
}

const OUI: &[(&str, &str)] = &[
    ("b8:27:eb", "Raspberry Pi"),
    ("dc:a6:32", "Raspberry Pi"),
    ("e4:5f:01", "Raspberry Pi"),
    ("2c:cf:67", "Raspberry Pi"),
    ("d8:3a:dd", "Raspberry Pi"),
    ("24:0a:c4", "Espressif"),
    ("30:ae:a4", "Espressif"),
    ("a4:cf:12", "Espressif"),
    ("84:cc:a8", "Espressif"),
    ("3c:71:bf", "Espressif"),
    ("f4:f5:d8", "Google"),
    ("3c:5a:b4", "Google"),
    ("54:60:09", "Google"),
    ("44:65:0d", "Amazon"),
    ("f0:d2:f1", "Amazon"),
    ("68:37:e9", "Amazon"),
    ("00:0e:58", "Sonos"),
    ("5c:aa:fd", "Sonos"),
    ("94:9f:3e", "Sonos"),
    ("3c:a6:2f", "AVM (Fritz!Box)"),
    ("00:04:0e", "AVM (Fritz!Box)"),
    ("24:5a:4c", "Ubiquiti"),
    ("fc:ec:da", "Ubiquiti"),
    ("78:8a:20", "Ubiquiti"),
    ("50:c7:bf", "TP-Link"),
    ("14:cc:20", "TP-Link"),
    ("f4:f2:6d", "TP-Link"),
    ("00:03:93", "Apple"),
    ("3c:07:54", "Apple"),
    ("f0:18:98", "Apple"),
    ("ac:bc:32", "Apple"),
];

/// Vendor from the first three bytes; "Private address" for randomised (locally administered) MACs.
pub fn vendor_of(mac: &str) -> String {
    let m = mac.to_lowercase();
    if let Some((_, v)) = OUI.iter().find(|(p, _)| m.starts_with(p)) {
        return (*v).to_owned();
    }
    let first = u8::from_str_radix(m.get(0..2).unwrap_or("00"), 16).unwrap_or(0);
    if first & 0x02 != 0 {
        "Private address (phone / laptop)".into()
    } else {
        String::new()
    }
}

pub fn mbps(bytes: u64, secs: f64) -> Option<f64> {
    (secs > 0.0 && bytes > 0).then(|| (bytes as f64 * 8.0) / secs / 1e6)
}

/// The speed-test base address: https, or plain http only to the machine itself.
pub fn valid_speed_base(base: &str) -> bool {
    let Ok(u) = url::Url::parse(base) else {
        return false;
    };
    match u.scheme() {
        "https" => u.host_str().is_some(),
        "http" => matches!(u.host_str(), Some("127.0.0.1" | "localhost")),
        _ => false,
    }
}

// ---------------------------------------------------------------------------------------------------- measuring

/// Download then upload, each bounded in bytes and time. Needs no secrets and sends only random-looking zero bytes.
pub async fn run_speed(base: &str, cfg: &NetTestConfig) -> Result<SpeedResult> {
    if !valid_speed_base(base) {
        bail!("The speed test address must be https");
    }
    let base = base.trim_end_matches('/');
    let down = cfg.down_bytes.clamp(100_000, 100_000_000);
    let up = cfg.up_bytes.clamp(100_000, 50_000_000);
    let limit = Duration::from_secs(cfg.max_seconds.clamp(3, 60));
    let http = reqwest::Client::builder()
        .user_agent("homepot-nettest")
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(8))
        .build()?;
    let mut res = SpeedResult::default();
    // latency: a zero byte download
    let t = Instant::now();
    http.get(format!("{base}/__down?bytes=0"))
        .timeout(Duration::from_secs(8))
        .send()
        .await?
        .error_for_status()?;
    res.latency_ms = Some(t.elapsed().as_secs_f64() * 1000.0);
    // download
    let start = Instant::now();
    let mut resp = http
        .get(format!("{base}/__down?bytes={down}"))
        .send()
        .await?
        .error_for_status()?;
    let mut got = 0u64;
    while let Some(chunk) = tokio::time::timeout(
        limit
            .saturating_sub(start.elapsed())
            .max(Duration::from_millis(1)),
        resp.chunk(),
    )
    .await
    .ok()
    .transpose()?
    .flatten()
    {
        got += chunk.len() as u64;
        if start.elapsed() >= limit || got >= down {
            break;
        }
    }
    res.down_mbps = mbps(got, start.elapsed().as_secs_f64());
    // upload
    let start = Instant::now();
    let r = tokio::time::timeout(
        limit,
        http.post(format!("{base}/__up"))
            .body(vec![0u8; up as usize])
            .send(),
    )
    .await;
    match r {
        Ok(Ok(resp)) if resp.status().is_success() => {
            res.up_mbps = mbps(up, start.elapsed().as_secs_f64())
        }
        Ok(Ok(resp)) => res.error = format!("upload refused ({})", resp.status().as_u16()),
        Ok(Err(e)) => res.error = format!("upload failed: {e}"),
        Err(_) => res.error = "upload took too long".into(),
    }
    Ok(res)
}

async fn run_text(prog: &str, args: &[&str], secs: u64) -> Option<String> {
    let out = tokio::time::timeout(
        Duration::from_secs(secs),
        tokio::process::Command::new(prog)
            .args(args)
            .stdin(std::process::Stdio::null())
            .output(),
    )
    .await
    .ok()?
    .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

async fn ping_sweep(targets: Vec<Ipv4Addr>) {
    let sem = Arc::new(tokio::sync::Semaphore::new(32));
    let mut tasks = Vec::new();
    for ip in targets {
        let sem = sem.clone();
        tasks.push(tokio::spawn(async move {
            let _p = sem.acquire().await;
            let _ = tokio::time::timeout(
                Duration::from_secs(3),
                tokio::process::Command::new("ping")
                    .args(["-c", "1", "-W", "1", "-n", &ip.to_string()])
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status(),
            )
            .await;
        }));
    }
    for t in tasks {
        let _ = t.await;
    }
}

// ---------------------------------------------------------------------------------------------------- service

pub struct NetTestService {
    bus: Bus,
    cfg: NetTestConfig,
    view: Mutex<NetTestView>,
}

impl NetTestService {
    pub fn new(bus: Bus, config: &crate::config::Config) -> Self {
        Self {
            bus,
            cfg: config.section("nettest"),
            view: Mutex::new(NetTestView {
                speed_state: "idle".into(),
                scan_state: "idle".into(),
                ..Default::default()
            }),
        }
    }

    pub fn view(&self) -> NetTestView {
        self.view.lock().unwrap().clone()
    }

    pub fn emit(&self) {
        self.bus.emit(Event::NetTest(self.view()));
    }

    fn update(&self, f: impl FnOnce(&mut NetTestView)) {
        f(&mut self.view.lock().unwrap());
        self.emit();
    }

    /// Link facts: cable, address, gateway, DNS, Wi-Fi.
    pub async fn refresh(&self) {
        let eth = read_eth(Path::new("/"), &self.cfg.eth_iface);
        let routes = netsetup::read_routes().await.unwrap_or_default();
        let def = netsetup::default_route(&routes).cloned();
        let dev = def.as_ref().map(|r| r.dev.clone());
        let ip = match &dev {
            Some(d) if !d.is_empty() && !d.contains('/') => {
                run_text("ip", &["-j", "-4", "addr", "show", "dev", d], 5)
                    .await
                    .and_then(|t| parse_ip_addr_json(&t))
            }
            _ => None,
        };
        let dns = std::fs::read_to_string("/etc/resolv.conf")
            .map(|t| parse_resolv(&t))
            .unwrap_or_default();
        let wifi = run_text(
            "nmcli",
            &["-t", "-f", "IN-USE,SSID,SIGNAL", "dev", "wifi"],
            6,
        )
        .await
        .and_then(|t| parse_nmcli_active(&t));
        self.update(|v| {
            v.eth_present = eth.is_some();
            let (c, s, d) = eth.clone().unwrap_or_default();
            (v.eth_carrier, v.eth_speed_mbps, v.eth_duplex) = (c, s, d);
            v.ip = ip.map(|(a, p)| format!("{a}/{p}")).unwrap_or_default();
            v.gateway = def.and_then(|r| r.gateway).unwrap_or_default();
            v.dns = dns;
            (v.wifi_ssid, v.wifi_signal_pct) = match wifi {
                Some((s, p)) => (s, Some(p)),
                None => (String::new(), None),
            };
        });
    }

    pub async fn speed_test(&self) {
        if self.view().speed_state == "running" {
            return;
        }
        self.update(|v| {
            v.speed_state = "running".into();
            v.speed = SpeedResult::default();
        });
        let res = run_speed(&self.cfg.speed_url, &self.cfg).await;
        self.update(|v| match res {
            Ok(r) => {
                v.speed_state = if r.down_mbps.is_some() {
                    "done"
                } else {
                    "error"
                }
                .into();
                v.speed = r;
            }
            Err(e) => {
                v.speed_state = "error".into();
                v.speed = SpeedResult {
                    error: format!("{e}").chars().take(120).collect(),
                    ..Default::default()
                };
            }
        });
    }

    pub async fn lan_scan(&self) {
        if self.view().scan_state == "running" {
            return;
        }
        self.update(|v| v.scan_state = "running".into());
        let ip = {
            let routes = netsetup::read_routes().await.unwrap_or_default();
            match netsetup::default_route(&routes).map(|r| r.dev.clone()) {
                Some(d) if !d.is_empty() && !d.contains('/') => {
                    run_text("ip", &["-j", "-4", "addr", "show", "dev", &d], 5)
                        .await
                        .and_then(|t| parse_ip_addr_json(&t))
                }
                _ => None,
            }
        };
        if self.cfg.ping_sweep {
            if let Some(t) = ip.and_then(|(a, p)| sweep_targets(a, p)) {
                if crate::services::toolhub::binary_exists("ping") {
                    ping_sweep(t).await;
                }
            }
        }
        let neigh = run_text("ip", &["-j", "neigh"], 5)
            .await
            .map(|t| parse_neigh(&t));
        self.update(|v| match neigh {
            Some(list) => {
                v.devices = list
                    .into_iter()
                    .map(|(ip, mac, state)| LanDevice {
                        ip: ip.to_string(),
                        vendor: vendor_of(&mac),
                        mac,
                        state,
                    })
                    .collect();
                v.scan_state = "done".into();
            }
            None => {
                v.devices.clear();
                v.scan_state = "error".into();
            }
        });
    }
}

pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    let mut rx = st.bus.subscribe_commands();
    rt.spawn(async move {
        loop {
            match rx.recv().await {
                Ok(Command::NetTestRefresh) => {
                    let st = st.clone();
                    tokio::spawn(async move { st.tools.net.refresh().await });
                }
                Ok(Command::NetSpeedTest) => {
                    let st = st.clone();
                    tokio::spawn(async move { st.tools.net.speed_test().await });
                }
                Ok(Command::NetLanScan) => {
                    let st = st.clone();
                    tokio::spawn(async move { st.tools.net.lan_scan().await });
                }
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_root(files: &[(&str, &str)]) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!(
            "homepot-nettest-{}-{}",
            std::process::id(),
            files.len()
        ));
        let _ = std::fs::remove_dir_all(&root);
        for (name, text) in files {
            let p = root.join("sys/class/net/eth0").join(name);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        root
    }

    #[test]
    fn reads_the_cable_from_sysfs() {
        let up = fake_root(&[
            ("carrier", "1\n"),
            ("speed", "1000\n"),
            ("duplex", "full\n"),
        ]);
        assert_eq!(read_eth(&up, "eth0"), Some((true, 1000, "full".into())));
        let slow = fake_root(&[
            ("carrier", "1\n"),
            ("speed", "100\n"),
            ("duplex", "half\n"),
            ("x", ""),
        ]);
        assert_eq!(read_eth(&slow, "eth0"), Some((true, 100, "half".into())));
        let down = fake_root(&[
            ("carrier", "0\n"),
            ("speed", "-1\n"),
            ("duplex", "unknown\n"),
            ("a", ""),
            ("b", ""),
        ]);
        assert_eq!(read_eth(&down, "eth0"), Some((false, 0, String::new())));
        assert_eq!(read_eth(&up, "eth9"), None);
        assert_eq!(read_eth(&up, "../x"), None);
    }

    #[test]
    fn parses_address_dns_wifi_and_neighbours() {
        let ip = r#"[{"ifname":"eth0","addr_info":[{"family":"inet","local":"192.168.1.20","prefixlen":24}]}]"#;
        assert_eq!(
            parse_ip_addr_json(ip),
            Some((Ipv4Addr::new(192, 168, 1, 20), 24))
        );
        assert_eq!(parse_ip_addr_json("[]"), None);
        assert_eq!(parse_resolv("# x\nnameserver 192.168.1.1\nnameserver 2001:4860:4860::8888\nnameserver evil\nsearch lan"), ["192.168.1.1", "2001:4860:4860::8888"]);
        assert_eq!(
            parse_nmcli_active(" :Guest:40\n*:My\\:Net:72\n"),
            Some(("My:Net".into(), 72))
        );
        assert_eq!(parse_nmcli_active(" :Guest:40\n"), None);
        let neigh = r#"[{"dst":"192.168.1.5","lladdr":"B8:27:EB:11:22:33","state":["REACHABLE"]},{"dst":"192.168.1.2","lladdr":"02:aa:bb:cc:dd:ee","state":["STALE"]},{"dst":"192.168.1.9","state":["FAILED"]},{"dst":"fe80::1","lladdr":"aa:bb:cc:dd:ee:ff","state":["STALE"]}]"#;
        let n = parse_neigh(neigh);
        assert_eq!(
            n.iter().map(|x| x.0.to_string()).collect::<Vec<_>>(),
            ["192.168.1.2", "192.168.1.5"]
        );
        assert_eq!(vendor_of(&n[1].1), "Raspberry Pi");
        assert_eq!(vendor_of(&n[0].1), "Private address (phone / laptop)");
        assert_eq!(vendor_of("00:11:22:33:44:55"), "");
    }

    #[test]
    fn ping_sweep_stays_inside_private_networks() {
        let t = sweep_targets(Ipv4Addr::new(192, 168, 1, 20), 24).unwrap();
        assert_eq!(t.len(), 253);
        assert!(
            !t.contains(&Ipv4Addr::new(192, 168, 1, 20))
                && t.contains(&Ipv4Addr::new(192, 168, 1, 254))
        );
        assert!(t.iter().all(|i| is_private(*i)));
        assert!(
            sweep_targets(Ipv4Addr::new(10, 0, 0, 5), 16).is_none(),
            "a /16 is too big to sweep"
        );
        assert!(sweep_targets(Ipv4Addr::new(8, 8, 8, 8), 24).is_none());
        assert!(sweep_targets(Ipv4Addr::new(172, 32, 0, 1), 24).is_none());
        assert!(sweep_targets(Ipv4Addr::new(172, 16, 0, 1), 24).is_some());
        assert!(sweep_targets(Ipv4Addr::new(100, 64, 0, 1), 24).is_none());
    }

    #[test]
    fn speed_maths_and_address_rules() {
        assert_eq!(mbps(12_500_000, 1.0), Some(100.0));
        assert_eq!(mbps(0, 1.0), None);
        assert_eq!(mbps(100, 0.0), None);
        assert!(
            valid_speed_base("https://speed.cloudflare.com")
                && valid_speed_base("http://127.0.0.1:8123")
        );
        assert!(
            !valid_speed_base("http://speed.example.org")
                && !valid_speed_base("ftp://x")
                && !valid_speed_base("nonsense")
        );
    }

    /// A 127.0.0.1 mock plays the speed server: `/__down?bytes=N` and `/__up`.
    #[tokio::test]
    async fn speed_test_runs_against_a_local_mock() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = l.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut head = Vec::new();
                    let mut b = [0u8; 4096];
                    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                        let n = s.read(&mut b).await.unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        head.extend_from_slice(&b[..n]);
                    }
                    let text = String::from_utf8_lossy(&head).to_string();
                    if text.starts_with("GET /__down?bytes=") {
                        let n: usize = text["GET /__down?bytes=".len()..]
                            .split(' ')
                            .next()
                            .unwrap()
                            .parse()
                            .unwrap();
                        let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {n}\r\nConnection: close\r\n\r\n").as_bytes()).await;
                        let _ = s.write_all(&vec![7u8; n]).await;
                    } else {
                        let len: usize = text
                            .lines()
                            .find_map(|l| {
                                l.to_lowercase()
                                    .strip_prefix("content-length: ")
                                    .and_then(|v| v.trim().parse().ok())
                            })
                            .unwrap_or(0);
                        let have = head.len()
                            - (head.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4);
                        let mut left = len.saturating_sub(have);
                        while left > 0 {
                            let n = s.read(&mut b).await.unwrap_or(0);
                            if n == 0 {
                                break;
                            }
                            left = left.saturating_sub(n);
                        }
                        let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
                    }
                });
            }
        });
        let cfg = NetTestConfig {
            down_bytes: 500_000,
            up_bytes: 300_000,
            max_seconds: 10,
            ..Default::default()
        };
        let r = run_speed(&format!("http://127.0.0.1:{port}"), &cfg)
            .await
            .unwrap();
        assert!(
            r.down_mbps.unwrap() > 0.0 && r.up_mbps.unwrap() > 0.0 && r.latency_ms.unwrap() >= 0.0,
            "{r:?}"
        );
        assert_eq!(r.error, "");
        assert!(run_speed("http://example.org", &cfg).await.is_err());
    }
}
