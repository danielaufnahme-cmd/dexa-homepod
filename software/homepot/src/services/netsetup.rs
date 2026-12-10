//! Auto-hotspot Wi-Fi setup for hotels and travel (#1).
//!
//! If no known Wi-Fi network has connected 20 seconds after start, Homepot opens a temporary
//! `Homepot-Setup` access point (`deploy/hotspot.sh`, NetworkManager), shows a Wi-Fi QR code and
//! instructions on the touchscreen, and serves a small Wi-Fi picker at `http://192.168.4.1:8080/setup`.
//!
//! Without `nmcli` (desktop development) none of this runs. `HOMEPOT_FAKE_HOTSPOT=1` shows the
//! card and the picker with made-up networks and never touches the network.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result};
use serde::Serialize;
use tokio::process::Command as TokioCommand;

use crate::bus::{Bus, Event, WifiSetupInfo};

pub const SETUP_SSID: &str = "Homepot-Setup";
pub const SETUP_URL: &str = "http://192.168.4.1:8080";
const CONNECT_GRACE: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WifiNetwork {
    pub ssid: String,
    pub signal: u8,
    pub secured: bool,
}

/// Text of a Wi-Fi QR code (`WIFI:T:WPA;S:...;P:...;;`) with the special characters escaped.
pub fn wifi_qr_payload(ssid: &str, password: &str) -> String {
    fn esc(s: &str) -> String {
        let mut out = String::with_capacity(s.len());
        for c in s.chars() {
            if matches!(c, '\\' | ';' | ',' | ':' | '"') {
                out.push('\\');
            }
            out.push(c);
        }
        out
    }
    format!("WIFI:T:WPA;S:{};P:{};;", esc(ssid), esc(password))
}

/// Render `payload` as a black-on-white QR code PNG (8 px modules, 4-module quiet zone).
pub fn write_qr_png(payload: &str, path: &Path) -> Result<()> {
    let code = qrcode::QrCode::new(payload.as_bytes())
        .map_err(|e| anyhow::anyhow!("encode QR code: {e}"))?;
    let n = code.width();
    let colors = code.to_colors();
    const SCALE: usize = 8;
    const QUIET: usize = 4;
    let side = ((n + 2 * QUIET) * SCALE) as u32;
    let mut img = image::GrayImage::from_pixel(side, side, image::Luma([255u8]));
    for (i, color) in colors.iter().enumerate() {
        if *color == qrcode::Color::Dark {
            let (mx, my) = (i % n + QUIET, i / n + QUIET);
            for dy in 0..SCALE {
                for dx in 0..SCALE {
                    img.put_pixel(
                        (mx * SCALE + dx) as u32,
                        (my * SCALE + dy) as u32,
                        image::Luma([0u8]),
                    );
                }
            }
        }
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    img.save(path)
        .with_context(|| format!("write {}", path.display()))
}

/// Parse `nmcli -t -f SSID,SIGNAL,SECURITY device wifi list` (":" inside a name is written "\:").
pub fn parse_nmcli_wifi(text: &str) -> Vec<WifiNetwork> {
    let mut nets: Vec<WifiNetwork> = Vec::new();
    for line in text.lines() {
        let mut fields: Vec<String> = vec![String::new()];
        let mut chars = line.chars();
        while let Some(c) = chars.next() {
            match c {
                '\\' => fields.last_mut().unwrap().extend(chars.next()),
                ':' => fields.push(String::new()),
                _ => fields.last_mut().unwrap().push(c),
            }
        }
        if fields.len() < 3 || fields[0].is_empty() || fields[0] == SETUP_SSID {
            continue;
        }
        let signal = fields[1].parse::<u8>().unwrap_or(0).min(100);
        let secured = !fields[2].trim().is_empty() && fields[2].trim() != "--";
        match nets.iter_mut().find(|n| n.ssid == fields[0]) {
            Some(n) => n.signal = n.signal.max(signal),
            None => nets.push(WifiNetwork {
                ssid: fields[0].clone(),
                signal,
                secured,
            }),
        }
    }
    nets.sort_by(|a, b| b.signal.cmp(&a.signal));
    nets
}

/// An 8-character password that stays the same on this device (kept in `state/hotspot.txt`).
fn hotspot_password(data_dir: &Path) -> String {
    let path = data_dir.join("state").join("hotspot.txt");
    if let Ok(p) = std::fs::read_to_string(&path) {
        let p = p.trim();
        if p.len() >= 8 && p.chars().all(|c| c.is_ascii_alphanumeric()) {
            return p.to_owned();
        }
    }
    use std::hash::{BuildHasher, Hasher};
    // RandomState is seeded from the OS; easy-to-read letters and digits only.
    const ALPHABET: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";
    let mut pass = String::new();
    while pass.len() < 8 {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_usize(pass.len());
        pass.push(ALPHABET[(h.finish() % ALPHABET.len() as u64) as usize] as char);
    }
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(&path, &pass);
    pass
}

fn resolve_hotspot_script() -> Option<PathBuf> {
    [
        "deploy/hotspot.sh",
        "software/deploy/hotspot.sh",
        "../deploy/hotspot.sh",
        "/opt/homepot/hotspot.sh",
    ]
    .into_iter()
    .map(PathBuf::from)
    .find(|p| p.is_file())
}

async fn run_ok(program: &str, args: &[&str]) -> Result<String> {
    let out = tokio::time::timeout(
        Duration::from_secs(45),
        TokioCommand::new(program).args(args).output(),
    )
    .await
    .context("timed out")??;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        anyhow::bail!("{}", String::from_utf8_lossy(&out.stderr).trim().to_owned())
    }
}

/// `Some(true)` = a Wi-Fi (or wired) connection is up, `None` = NetworkManager is not there.
async fn network_connected() -> Option<bool> {
    let out = run_ok("nmcli", &["-t", "-f", "TYPE,STATE", "device"])
        .await
        .ok()?;
    Some(
        out.lines()
            .any(|l| matches!(l.trim(), "wifi:connected" | "ethernet:connected")),
    )
}

pub struct NetSetup {
    bus: Bus,
    data_dir: PathBuf,
    fake: bool,
    info: Mutex<WifiSetupInfo>,
    networks: Mutex<Vec<WifiNetwork>>,
}

impl NetSetup {
    pub fn new_in(bus: Bus, data_dir: PathBuf) -> Self {
        Self {
            bus,
            data_dir,
            fake: std::env::var("HOMEPOT_FAKE_HOTSPOT").is_ok_and(|v| v == "1"),
            info: Mutex::new(WifiSetupInfo::default()),
            networks: Mutex::new(Vec::new()),
        }
    }

    pub fn snapshot(&self) -> WifiSetupInfo {
        self.info.lock().unwrap().clone()
    }

    pub fn is_active(&self) -> bool {
        self.info.lock().unwrap().active
    }

    /// Tests: pretend the setup hotspot is up or down.
    #[cfg(test)]
    pub fn set_active_for_test(&self, active: bool) {
        self.info.lock().unwrap().active = active;
    }

    pub fn emit(&self) {
        self.bus.emit(Event::WifiSetup(self.snapshot()));
    }

    /// Networks seen just before the hotspot started (the radio cannot scan while it is one).
    pub fn networks(&self) -> Vec<WifiNetwork> {
        self.networks.lock().unwrap().clone()
    }

    fn set_info(&self, info: WifiSetupInfo) {
        *self.info.lock().unwrap() = info;
        self.emit();
    }

    async fn scan(&self) {
        let found = if self.fake {
            vec![
                WifiNetwork {
                    ssid: "Hotel Guest".into(),
                    signal: 82,
                    secured: false,
                },
                WifiNetwork {
                    ssid: "Room 214".into(),
                    signal: 61,
                    secured: true,
                },
            ]
        } else {
            match run_ok(
                "nmcli",
                &[
                    "-t",
                    "-f",
                    "SSID,SIGNAL,SECURITY",
                    "device",
                    "wifi",
                    "list",
                    "--rescan",
                    "yes",
                ],
            )
            .await
            {
                Ok(text) => parse_nmcli_wifi(&text),
                Err(_) => Vec::new(),
            }
        };
        *self.networks.lock().unwrap() = found;
    }

    /// Start the access point and show the setup card.
    pub async fn start_hotspot(&self) -> Result<()> {
        let password = hotspot_password(&self.data_dir);
        self.scan().await;
        if !self.fake {
            let script = resolve_hotspot_script().context("deploy/hotspot.sh not found")?;
            let script = script.to_string_lossy().into_owned();
            run_ok("sh", &[&script, "up", SETUP_SSID, &password])
                .await
                .context("start hotspot")?;
        }
        let qr_path = self.data_dir.join("state").join("wifi_qr.png");
        let qr_ok = write_qr_png(&wifi_qr_payload(SETUP_SSID, &password), &qr_path).is_ok();
        self.set_info(WifiSetupInfo {
            active: true,
            ssid: SETUP_SSID.into(),
            password,
            url: SETUP_URL.into(),
            qr_path: if qr_ok {
                qr_path.to_string_lossy().into_owned()
            } else {
                String::new()
            },
        });
        self.bus.emit(Event::WakeScreen);
        tracing::info!("wifi setup: hotspot '{SETUP_SSID}' is up, portal at {SETUP_URL}/setup");
        Ok(())
    }

    pub async fn stop_hotspot(&self) {
        if !self.fake {
            if let Some(script) = resolve_hotspot_script() {
                let _ = run_ok("sh", &[&script.to_string_lossy(), "down"]).await;
            }
        }
        self.set_info(WifiSetupInfo::default());
    }

    pub fn check_credentials(ssid: &str, password: &str) -> Result<()> {
        let ssid = ssid.trim();
        anyhow::ensure!(!ssid.is_empty() && ssid.len() <= 32, "Pick a Wi-Fi network");
        anyhow::ensure!(
            password.is_empty() || (8..=63).contains(&password.len()),
            "Wi-Fi passwords are 8 to 63 characters"
        );
        Ok(())
    }

    /// Leave hotspot mode and join `ssid`. If that fails the hotspot comes back.
    pub async fn connect(&self, ssid: &str, password: &str) -> Result<()> {
        Self::check_credentials(ssid, password)?;
        let ssid = ssid.trim();
        if self.fake {
            self.set_info(WifiSetupInfo::default());
            self.bus.emit(Event::Toast(format!("Connected to {ssid}")));
            return Ok(());
        }
        self.stop_hotspot().await;
        tokio::time::sleep(Duration::from_secs(2)).await;
        let mut args = vec!["device", "wifi", "connect", ssid];
        if !password.is_empty() {
            args.extend(["password", password]);
        }
        match run_ok("nmcli", &args).await {
            Ok(_) => {
                self.bus.emit(Event::Toast(format!("Connected to {ssid}")));
                Ok(())
            }
            Err(e) => {
                tracing::warn!("wifi setup: joining '{ssid}' failed: {e}");
                self.bus
                    .emit(Event::Toast(format!("Could not join {ssid}")));
                let _ = self.start_hotspot().await;
                Err(e)
            }
        }
    }
}

pub fn spawn(svc: Arc<NetSetup>, rt: &tokio::runtime::Handle) {
    rt.spawn(async move {
        if svc.fake {
            let _ = svc.start_hotspot().await;
            return;
        }
        // No NetworkManager (desktop) = nothing to set up.
        if network_connected().await.is_none() {
            return;
        }
        let deadline = tokio::time::Instant::now() + CONNECT_GRACE;
        while tokio::time::Instant::now() < deadline {
            if network_connected().await == Some(true) {
                return;
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        tracing::info!("wifi setup: no known network after 20 s, starting the setup hotspot");
        if let Err(e) = svc.start_hotspot().await {
            tracing::warn!("wifi setup: could not start the hotspot: {e:#}");
        }
    });
}

// ===================================================================================================
// Network overview and control for the web panel: which link carries the default route, the Dexa hotspot,
// ad-block, Tailscale exit node and the USB-C gadget link. All through `/usr/local/bin/homepod-hotspot`
// (argv only); without that binary every action answers "not available on this machine".
// ===================================================================================================

pub const HOTSPOT_BIN: &str = "/usr/local/bin/homepod-hotspot";
pub const DEFAULT_HOTSPOT_SSID: &str = "Dexa-HomePod";
const USB_IFACE: &str = "usb0";
const NOT_AVAILABLE: &str = "not available on this machine";

#[derive(Debug, Clone, serde::Deserialize, Default)]
#[serde(default)]
pub struct HotspotConfig {
    pub ssid: String,
    pub password: String,
}

/// One line of `ip -j route`.
#[derive(Debug, Clone, PartialEq)]
pub struct Route {
    pub dst: String,
    pub dev: String,
    pub gateway: Option<String>,
    pub metric: u32,
}

/// Parse `ip -j route` output. Entries without a device are skipped; garbage gives an empty list.
pub fn parse_ip_route_json(text: &str) -> Vec<Route> {
    let Ok(serde_json::Value::Array(items)) = serde_json::from_str::<serde_json::Value>(text)
    else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|r| {
            Some(Route {
                dst: r["dst"].as_str()?.to_owned(),
                dev: r["dev"].as_str()?.to_owned(),
                gateway: r["gateway"].as_str().map(str::to_owned),
                metric: r["metric"].as_u64().unwrap_or(0).min(u64::from(u32::MAX)) as u32,
            })
        })
        .collect()
}

/// The default route that wins: the lowest metric.
pub fn default_route(routes: &[Route]) -> Option<&Route> {
    routes
        .iter()
        .filter(|r| r.dst == "default")
        .min_by_key(|r| r.metric)
}

/// "ethernet" | "wifi" | "usb" | "vpn" | "other" from the interface name.
pub fn link_kind(dev: &str) -> &'static str {
    match dev {
        d if d.starts_with("eth") || d.starts_with("en") => "ethernet",
        d if d.starts_with("wl") => "wifi",
        d if d.starts_with("usb") => "usb",
        d if d.starts_with("tailscale") || d.starts_with("tun") || d.starts_with("wg") => "vpn",
        _ => "other",
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Failover {
    /// Which kind of link carries the default route now ("none" without one).
    pub active: String,
    pub dev: String,
    pub gateway: Option<String>,
    pub ethernet_up: bool,
    pub wifi_up: bool,
    /// Wi-Fi carries the traffic although a cable is known (cable out or down).
    pub on_backup: bool,
}

pub fn failover_state(routes: &[Route], ethernet_up: bool, wifi_up: bool) -> Failover {
    let route = default_route(routes);
    let active = route.map_or("none", |r| link_kind(&r.dev));
    Failover {
        active: active.to_owned(),
        dev: route.map(|r| r.dev.clone()).unwrap_or_default(),
        gateway: route.and_then(|r| r.gateway.clone()),
        ethernet_up,
        wifi_up,
        on_backup: active == "wifi" && !ethernet_up,
    }
}

fn operstate_up(dev: &str) -> bool {
    std::fs::read_to_string(format!("/sys/class/net/{dev}/operstate"))
        .is_ok_and(|s| matches!(s.trim(), "up" | "unknown"))
        && std::fs::read_to_string(format!("/sys/class/net/{dev}/carrier"))
            .map_or(true, |c| c.trim() != "0")
}

fn any_iface_up(kind: &str) -> bool {
    std::fs::read_dir("/sys/class/net").is_ok_and(|d| {
        d.filter_map(Result::ok).any(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            link_kind(&n) == kind && operstate_up(&n)
        })
    })
}

async fn run_plain(program: &str, args: &[&str], secs: u64) -> Result<String> {
    let out = tokio::time::timeout(
        Duration::from_secs(secs),
        TokioCommand::new(program)
            .args(args)
            .kill_on_drop(true)
            .output(),
    )
    .await
    .context("timed out")?
    .with_context(|| format!("could not run {program}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        anyhow::bail!("{}", err.trim().lines().last().unwrap_or("failed"))
    }
}

/// Routes of this machine (read only), or None when `ip` is not there.
pub async fn read_routes() -> Option<Vec<Route>> {
    run_plain("ip", &["-j", "route"], 5)
        .await
        .ok()
        .map(|t| parse_ip_route_json(&t))
}

/// Address of the default gateway, for the watchdog.
pub async fn default_gateway() -> Option<String> {
    let routes = read_routes().await?;
    default_route(&routes)?.gateway.clone()
}

pub fn hotspot_available() -> bool {
    Path::new(HOTSPOT_BIN).is_file()
}

/// Run `homepod-hotspot <args>`. Subcommands other than up/down need root: not root = through `sudo -n`.
async fn hotspot_cmd(args: &[&str]) -> Result<String> {
    if !hotspot_available() {
        anyhow::bail!("{NOT_AVAILABLE}");
    }
    let needs_root = !matches!(args.first().copied(), Some("up" | "down"));
    let is_root = unsafe { libc::geteuid() } == 0;
    if needs_root && !is_root {
        let mut full = vec!["-n", HOTSPOT_BIN];
        full.extend_from_slice(args);
        run_plain("sudo", &full, 90).await
    } else {
        run_plain(HOTSPOT_BIN, args, 90).await
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Client {
    pub mac: String,
    pub ip: Option<String>,
    /// The host name the device gave the DHCP server (empty when unknown).
    pub name: String,
}

/// A host name from the DHCP leases is untrusted text: keep printable ASCII word characters, at most 32.
fn clean_host_name(raw: &str) -> String {
    if raw == "-" || raw == "*" {
        return String::new();
    }
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .take(32)
        .collect()
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct HotspotStatus {
    pub on: bool,
    pub clients: Vec<Client>,
    pub adblock: Option<bool>,
    pub adblock_entries: Option<u64>,
    pub exit_node: Option<bool>,
}

/// Parse the text of `homepod-hotspot status`.
pub fn parse_hotspot_status(text: &str) -> HotspotStatus {
    let mut st = HotspotStatus::default();
    let mut in_clients = false;
    let mut clients: Vec<Client> = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("Hotspot:") {
            st.on = rest.trim_start().starts_with("ON");
        } else if t.starts_with("Clients on") {
            in_clients = true;
        } else if let Some(rest) = t.strip_prefix("Ad-block:") {
            in_clients = false;
            let rest = rest.trim();
            st.adblock = Some(rest.starts_with("on"));
            st.adblock_entries = rest
                .split(|c: char| !c.is_ascii_digit())
                .find(|w| !w.is_empty())
                .and_then(|w| w.parse().ok());
        } else if let Some(rest) = t.strip_prefix("Tailscale exit node:") {
            in_clients = false;
            st.exit_node = Some(rest.trim().starts_with("advertised"));
        } else if in_clients && line.starts_with("  ") && !t.is_empty() {
            let words: Vec<&str> = t.split_whitespace().collect();
            let (ip, mac, name) = match words.as_slice() {
                [mac] => (None, *mac, String::new()),
                [ip, mac] => (Some(*ip), *mac, String::new()),
                [ip, mac, name, ..] => (Some(*ip), *mac, clean_host_name(name)),
                [] => continue,
            };
            if !mac.contains(':') {
                continue;
            }
            let mac = mac.to_lowercase();
            match clients.iter_mut().find(|c| c.mac == mac) {
                Some(c) => {
                    c.ip = c.ip.take().or(ip.map(str::to_owned));
                    if c.name.is_empty() {
                        c.name = name;
                    }
                }
                None => clients.push(Client {
                    mac,
                    ip: ip.map(str::to_owned),
                    name,
                }),
            }
        }
    }
    st.clients = clients;
    st
}

pub async fn hotspot_status() -> Result<HotspotStatus> {
    Ok(parse_hotspot_status(&hotspot_cmd(&["status"]).await?))
}

/// The name and password the Dexa hotspot uses: `[hotspot]` in the config, else the default name and the
/// password this device keeps in `state/hotspot.txt`.
pub fn hotspot_credentials(config: &crate::config::Config, data_dir: &Path) -> (String, String) {
    let cfg: HotspotConfig = config.section("hotspot");
    let ssid = Some(cfg.ssid.trim().to_owned())
        .filter(|s| !s.is_empty() && s.len() <= 32)
        .unwrap_or_else(|| DEFAULT_HOTSPOT_SSID.to_owned());
    let pass = Some(cfg.password)
        .filter(|p| (8..=63).contains(&p.len()))
        .unwrap_or_else(|| hotspot_password(data_dir));
    (ssid, pass)
}

/// Turn the hotspot on or off. Off also clears the on-device setup card if the setup hotspot was the one running.
pub async fn hotspot_toggle(
    net: &NetSetup,
    config: &crate::config::Config,
    data_dir: &Path,
    on: bool,
) -> Result<String> {
    if !hotspot_available() {
        anyhow::bail!("{NOT_AVAILABLE}");
    }
    if on {
        let (ssid, pass) = hotspot_credentials(config, data_dir);
        hotspot_cmd(&["up", &ssid, &pass]).await?;
        Ok(format!("Hotspot '{ssid}' is on."))
    } else {
        if net.is_active() {
            net.stop_hotspot().await;
        } else {
            hotspot_cmd(&["down"]).await?;
        }
        Ok("Hotspot is off.".into())
    }
}

pub async fn adblock(action: &str) -> Result<String> {
    anyhow::ensure!(
        matches!(action, "on" | "off" | "refresh"),
        "action must be on, off or refresh"
    );
    Ok(hotspot_cmd(&["adblock", action]).await?.trim().to_owned())
}

pub async fn exit_node(on: bool) -> Result<String> {
    Ok(hotspot_cmd(&["exit-node", if on { "on" } else { "off" }])
        .await?
        .trim()
        .to_owned())
}

/// The USB-C gadget link (the PC plugged into the HomePod).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct UsbLink {
    /// `usb0` exists at all (gadget mode on this device).
    pub present: bool,
    pub up: bool,
    /// The PC companion is connected over that network (10.55.0.x).
    pub peer: bool,
}

pub fn usb_state() -> UsbLink {
    let present = Path::new("/sys/class/net").join(USB_IFACE).exists();
    let up = present && operstate_up(USB_IFACE);
    let peer = up && crate::services::link::hub().is_some_and(|h| h.peer_on_usb());
    UsbLink { present, up, peer }
}

/// The git project sync goes to the PC when the USB link comes up (and not again while it stays up).
pub fn usb_just_came_up(was_ready: bool, usb: &UsbLink) -> bool {
    !was_ready && usb.up && usb.peer
}

/// Everything the Network tab shows, as JSON.
pub async fn overview(
    net: &NetSetup,
    config: &crate::config::Config,
    data_dir: &Path,
) -> serde_json::Value {
    let routes = read_routes().await;
    let failover = routes
        .as_ref()
        .map(|r| failover_state(r, any_iface_up("ethernet"), any_iface_up("wifi")));
    let available = hotspot_available();
    let (ssid, pass) = hotspot_credentials(config, data_dir);
    let status = if available {
        hotspot_status().await.map_err(|e| e.to_string())
    } else {
        Err(NOT_AVAILABLE.to_owned())
    };
    let (status_json, status_err) = match status {
        Ok(s) => (serde_json::to_value(s).ok(), None),
        Err(e) => (None, Some(e)),
    };
    serde_json::json!({
        "route": failover,
        "hotspot": {
            "available": available,
            "status": status_json,
            "error": status_err,
            "ssid": ssid,
            "password": pass,
            "qr_payload": wifi_qr_payload(&ssid, &pass),
            "setup_mode": net.is_active(),
        },
        "usb": usb_state(),
        "note": if available { "" } else { NOT_AVAILABLE },
    })
}

/// Watch the USB link; when the PC shows up over it, ask the PC for a git project sync.
pub fn spawn_usb_watch(st: Arc<crate::services::ServiceState>, rt: &tokio::runtime::Handle) {
    rt.spawn(async move {
        if !Path::new("/sys/class/net").join(USB_IFACE).exists() {
            tracing::info!("net: no usb0 on this machine (USB-C gadget link idle)");
            return;
        }
        let mut ready = false;
        loop {
            let usb = usb_state();
            if usb_just_came_up(ready, &usb) {
                if let Some(hub) = crate::services::link::hub() {
                    match hub.request_git_sync() {
                        Ok(_) => st.bus.emit(Event::Toast(
                            "USB link up: syncing git projects on the PC".into(),
                        )),
                        Err(e) => tracing::info!("net: git sync not sent: {e}"),
                    }
                }
            }
            ready = usb.up && usb.peer;
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    });
}

/// The captive-portal page (`GET /setup`): pick a network, type its password.
pub const SETUP_HTML: &str = include_str!("netsetup.html");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qr_payload_escapes_special_characters() {
        assert_eq!(
            wifi_qr_payload("Homepot-Setup", "abc23456"),
            "WIFI:T:WPA;S:Homepot-Setup;P:abc23456;;"
        );
        assert_eq!(
            wifi_qr_payload("a;b", r"p:w\d"),
            r"WIFI:T:WPA;S:a\;b;P:p\:w\\d;;"
        );
    }

    #[test]
    fn nmcli_list_is_parsed_deduplicated_and_sorted() {
        let text = "Cafe\\:Bar:54:WPA2\nHotel Guest:80:\nHotel Guest:91:--\n:40:WPA2\nHomepot-Setup:99:WPA2\n";
        let nets = parse_nmcli_wifi(text);
        assert_eq!(nets.len(), 2);
        assert_eq!(
            nets[0],
            WifiNetwork {
                ssid: "Hotel Guest".into(),
                signal: 91,
                secured: false
            }
        );
        assert_eq!(
            nets[1],
            WifiNetwork {
                ssid: "Cafe:Bar".into(),
                signal: 54,
                secured: true
            }
        );
    }

    #[test]
    fn route_json_is_parsed_and_the_lowest_metric_wins() {
        let text = r#"[{"dst":"default","gateway":"192.168.1.1","dev":"wlan0","protocol":"dhcp","metric":600},
            {"dst":"default","gateway":"192.168.1.1","dev":"eth0","metric":100},
            {"dst":"192.168.1.0/24","dev":"eth0","scope":"link"},{"gateway":"x"}]"#;
        let routes = parse_ip_route_json(text);
        assert_eq!(routes.len(), 3, "the entry without dst and dev is skipped");
        let d = default_route(&routes).unwrap();
        assert_eq!(
            (d.dev.as_str(), d.gateway.as_deref(), d.metric),
            ("eth0", Some("192.168.1.1"), 100)
        );
        assert!(parse_ip_route_json("not json").is_empty());
        assert!(parse_ip_route_json("{}").is_empty());
        assert!(default_route(&parse_ip_route_json("[]")).is_none());
        assert!(default_route(&parse_ip_route_json(
            r#"[{"dst":"10.0.0.0/8","dev":"eth0"}]"#
        ))
        .is_none());
    }

    #[test]
    fn failover_says_which_link_carries_traffic() {
        let routes = parse_ip_route_json(
            r#"[{"dst":"default","gateway":"10.0.0.1","dev":"wlan0","metric":600}]"#,
        );
        let f = failover_state(&routes, false, true);
        assert_eq!(
            (f.active.as_str(), f.dev.as_str(), f.on_backup),
            ("wifi", "wlan0", true)
        );
        assert!(
            !failover_state(&routes, true, true).on_backup
                || failover_state(&routes, true, true).active == "wifi"
        );
        let cable = parse_ip_route_json(
            r#"[{"dst":"default","gateway":"10.0.0.1","dev":"enp3s0","metric":100}]"#,
        );
        let f = failover_state(&cable, true, true);
        assert_eq!((f.active.as_str(), f.on_backup), ("ethernet", false));
        let none = failover_state(&[], false, false);
        assert_eq!((none.active.as_str(), none.dev.as_str()), ("none", ""));
        for (dev, kind) in [
            ("eth0", "ethernet"),
            ("wlan0", "wifi"),
            ("usb0", "usb"),
            ("tailscale0", "vpn"),
            ("docker0", "other"),
        ] {
            assert_eq!(link_kind(dev), kind);
        }
    }

    #[test]
    fn hotspot_status_text_is_parsed() {
        let text = "Hotspot: ON (wlan0)\nClients on wlan0:\n  AA:BB:CC:00:11:22\n  192.168.4.12  aa:bb:cc:00:11:22  pixel-7\n  192.168.4.30  de:ad:be:ef:00:01  -\nAd-block: on (84213 entries)\nTailscale exit node: advertised\n";
        let st = parse_hotspot_status(text);
        assert!(st.on);
        assert_eq!(
            st.clients,
            vec![
                Client {
                    mac: "aa:bb:cc:00:11:22".into(),
                    ip: Some("192.168.4.12".into()),
                    name: "pixel-7".into()
                },
                Client {
                    mac: "de:ad:be:ef:00:01".into(),
                    ip: Some("192.168.4.30".into()),
                    name: String::new()
                }
            ]
        );
        assert_eq!(
            (st.adblock, st.adblock_entries, st.exit_node),
            (Some(true), Some(84213), Some(true))
        );
        let off = parse_hotspot_status(
            "Hotspot: off\nClients on wlan0:\nAd-block: off\nTailscale exit node: not advertised\n",
        );
        assert!(!off.on && off.clients.is_empty());
        assert_eq!((off.adblock, off.exit_node), (Some(false), Some(false)));
        assert_eq!(parse_hotspot_status(""), HotspotStatus::default());
        // A hostile host name is cleaned, and a bare MAC line followed by a full line merges.
        let evil = parse_hotspot_status("Hotspot: ON (wlan0)\nClients on wlan0:\n  192.168.4.9  aa:aa:aa:aa:aa:aa  <b>x;rm -rf</b>\n");
        assert_eq!(evil.clients[0].name, "bxrm");
        assert_eq!(clean_host_name(&"a".repeat(80)).len(), 32);
    }

    #[test]
    fn wifi_qr_payload_handles_every_special_character() {
        assert_eq!(
            wifi_qr_payload("My \"Wi;Fi\"", "a,b:c;d\\e"),
            r#"WIFI:T:WPA;S:My \"Wi\;Fi\";P:a\,b\:c\;d\\e;;"#
        );
        assert_eq!(
            wifi_qr_payload("Dexa-HomePod", "abcd2345"),
            "WIFI:T:WPA;S:Dexa-HomePod;P:abcd2345;;"
        );
    }

    #[test]
    fn git_sync_triggers_once_when_usb_comes_up() {
        let up = UsbLink {
            present: true,
            up: true,
            peer: true,
        };
        assert!(usb_just_came_up(false, &up));
        assert!(!usb_just_came_up(true, &up), "not again while it stays up");
        assert!(
            !usb_just_came_up(
                false,
                &UsbLink {
                    present: true,
                    up: true,
                    peer: false
                }
            ),
            "cable but no PC yet"
        );
        assert!(!usb_just_came_up(false, &UsbLink::default()));
    }

    #[tokio::test]
    async fn fake_hotspot_writes_a_qr_code_and_connecting_closes_it() {
        let dir = std::env::temp_dir().join(format!("homepot-netsetup-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut svc = NetSetup::new_in(Bus::new(), dir.clone());
        svc.fake = true;
        svc.start_hotspot().await.unwrap();
        let info = svc.snapshot();
        assert!(info.active);
        assert_eq!(info.password.len(), 8);
        let png = std::fs::read(&info.qr_path).unwrap();
        let img = image::load_from_memory(&png).unwrap();
        assert!(img.width() >= 200 && img.width() == img.height());
        assert_eq!(hotspot_password(&dir), info.password, "password is stable");
        assert_eq!(svc.networks().len(), 2);

        assert!(svc.connect("", "").await.is_err());
        assert!(svc.connect("Room 214", "short").await.is_err());
        assert!(svc.is_active());
        svc.connect("Room 214", "longenough").await.unwrap();
        assert!(!svc.is_active());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
