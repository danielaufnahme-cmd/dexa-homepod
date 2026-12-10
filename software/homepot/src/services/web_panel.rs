//! Local Web Control Panel (`http://homepot:8080`) (#12).
//!
//! Lightweight async HTTP server built directly on `tokio::net::TcpListener`.
//! Bound to `0.0.0.0:8080`, but a central source-address check (`access`) answers 403 to everyone who is not on
//! this machine or on the Tailscale network (plus the optional `[web] allowed_networks`), see below.
//!
//! - `GET/POST /api/settings`            display, clock, night mode and audio settings
//! - `GET /api/wallpapers`, `GET /api/wallpapers/thumb`, `POST /api/wallpapers/select`
//! - `POST /api/wallpaper`               custom JPG/PNG upload
//! - `GET/POST /api/vision`              camera, Face ID toggles and gesture mapper
//! - `GET/DELETE /api/faces`, `GET /api/faces/photo`,
//!   `POST /api/faces/enroll`, `POST /api/faces/enroll-camera`
//! - `GET /api/camera/snapshot`          live camera preview
//! - `GET /api/status`                   device health
//! - `POST /api/update/request`          2-step OTA update (confirmed on the touchscreen)

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use crate::bus::{Bus, Command, DisplayMode, Event};
use crate::services::vision::{self, is_safe_file_name, FaceCheck, VisionPatch};
use crate::services::ServiceState;

const DEFAULT_BIND: &str = "0.0.0.0:8080";
const MAX_BODY_BYTES: usize = 6 * 1024 * 1024; // 6 MB max (for wallpaper uploads)
const DASHBOARD_HTML: &str = include_str!("web_panel.html");
const PACK_HTML: &str = include_str!("panel_pack.html");
const PACK_JS: &str = include_str!("panel_pack.js");

/// The panel page: the base page with the feature-pack sections and script put in.
fn dashboard() -> &'static str {
    static PAGE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    PAGE.get_or_init(|| {
        DASHBOARD_HTML
            .replacen("<!--PACK_SECTIONS-->", PACK_HTML, 1)
            .replacen("/*PACK_JS*/", PACK_JS, 1)
    })
}
/// The panel's typeface (the same Public Sans the touchscreen uses).
const PANEL_FONT: &[u8] = include_bytes!("../../assets/fonts/PublicSans.ttf");

#[derive(Debug, Serialize, Deserialize)]
struct SettingsPatch {
    use_24h: Option<bool>,
    fahrenheit: Option<bool>,
    city: Option<String>,
    brightness: Option<f32>,
    wallpaper_dim: Option<f32>,
    night_mode: Option<bool>,
    auto_night_mode: Option<bool>,
    night_start_hour: Option<u8>,
    night_end_hour: Option<u8>,
    display_mode: Option<String>,
    sound_guard: Option<bool>,
    eq_preset: Option<String>,
    volume: Option<f32>,
}

/// Exact names only. Anything else is an error, never a silent fallback to another mode.
fn parse_display_mode(raw: &str) -> Option<DisplayMode> {
    match raw {
        "TouchWake" => Some(DisplayMode::TouchWake),
        "AlwaysOn" => Some(DisplayMode::AlwaysOn),
        "Off" => Some(DisplayMode::Off),
        _ => None,
    }
}

pub fn spawn(bus: Bus, st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    let bind_addr = std::env::var("HOMEPOT_WEB_BIND").unwrap_or_else(|_| DEFAULT_BIND.to_owned());
    let access = Arc::new(access::Access::from_config(&st.config));
    rt.spawn(async move {
        let listener = match TcpListener::bind(&bind_addr).await {
            Ok(l) => {
                tracing::info!("Homepot Web Control Panel listening on http://{bind_addr}");
                l
            }
            Err(e) => {
                tracing::warn!("Web Control Panel bind failed on {bind_addr}: {e}");
                return;
            }
        };

        loop {
            match listener.accept().await {
                Ok((stream, peer)) => {
                    let b = bus.clone();
                    let s = st.clone();
                    let a = access.clone();
                    tokio::spawn(async move {
                        let _ = handle_conn(stream, peer.ip(), b, s, a).await;
                    });
                }
                Err(e) => {
                    tracing::warn!("web_panel accept error: {e}");
                }
            }
        }
    });
}

/// Runs the actual OTA update ONLY after the user taps "Confirm Update" on the physical touchscreen.
pub fn spawn_confirmed_ota_update(bus: Bus, rt: &tokio::runtime::Handle) {
    rt.spawn(async move {
        bus.emit(Event::UpdateStatus("Updating software...".into()));
        bus.emit(Event::Toast("Updating Dexa HomePod...".into()));

        let status = tokio::process::Command::new("sh")
            .arg("-c")
            .arg("git pull --ff-only && cargo build --release")
            .status()
            .await;

        match status {
            Ok(s) if s.success() => {
                bus.emit(Event::UpdateStatus("Update complete! Restarting...".into()));
                bus.emit(Event::Toast("Update complete!".into()));
            }
            Ok(s) => {
                let msg = format!("Update failed (exit {})", s.code().unwrap_or(-1));
                bus.emit(Event::UpdateStatus(msg.clone()));
                bus.emit(Event::Toast(msg));
            }
            Err(e) => {
                let msg = format!("Update error: {e}");
                bus.emit(Event::UpdateStatus(msg.clone()));
                bus.emit(Event::Toast(msg));
            }
        }
    });
}

// ---------------------------------------------------------------- wallpapers

/// Where the wallpaper presets come from.
struct WallpaperSource {
    dir: PathBuf,
    /// Pre-built thumbnails (same file names). `None`: thumbnails are made on demand.
    thumbs: Option<PathBuf>,
    files: Vec<String>,
}

fn is_image_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [".jpg", ".jpeg", ".png", ".webp"]
        .iter()
        .any(|ext| lower.ends_with(ext))
}

fn list_images(dir: &Path) -> Vec<String> {
    let mut files: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| is_safe_file_name(n) && is_image_name(n))
        .collect();
    files.sort_by_key(|n| n.to_ascii_lowercase());
    files
}

fn bundled_wallpaper_dir() -> Option<PathBuf> {
    let mut candidates = vec![
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/wallpapers"),
        PathBuf::from("homepot/assets/wallpapers"),
        PathBuf::from("software/homepot/assets/wallpapers"),
        PathBuf::from("assets/wallpapers"),
        PathBuf::from("/opt/homepot/assets/wallpapers"),
    ];
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
    {
        candidates.push(dir.join("assets/wallpapers"));
    }
    candidates.into_iter().find(|p| p.is_dir())
}

/// Drop files that repeat an earlier one: same name without extension, or same content.
fn dedup_images(dir: &Path, files: Vec<String>) -> Vec<String> {
    use std::hash::{Hash, Hasher};
    let mut stems = HashSet::new();
    let mut hashes = HashSet::new();
    files
        .into_iter()
        .filter(|name| {
            let stem = Path::new(name)
                .file_stem()
                .map(|s| s.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            if !stems.insert(stem) {
                return false;
            }
            match std::fs::read(dir.join(name)) {
                Ok(bytes) => {
                    let mut h = std::collections::hash_map::DefaultHasher::new();
                    bytes.hash(&mut h);
                    hashes.insert(h.finish())
                }
                Err(_) => false,
            }
        })
        .collect()
}

/// The bundled presets, or (if they are not installed) the user's own wallpaper folder.
fn wallpaper_source_from(bundled: Option<PathBuf>, pictures: Option<PathBuf>) -> WallpaperSource {
    if let Some(dir) = bundled {
        let files = list_images(&dir);
        if !files.is_empty() {
            let thumbs = Some(dir.join("thumbs")).filter(|t| t.is_dir());
            return WallpaperSource { dir, thumbs, files };
        }
    }
    let dir = pictures.unwrap_or_default();
    let files = dedup_images(&dir, list_images(&dir));
    WallpaperSource {
        dir,
        thumbs: None,
        files,
    }
}

fn wallpaper_source() -> WallpaperSource {
    wallpaper_source_from(
        bundled_wallpaper_dir(),
        dirs::picture_dir().map(|p| p.join("wallpapers")),
    )
}

/// Path of a preset by file name. `None` for anything that is not in the list.
fn wallpaper_file(src: &WallpaperSource, name: &str) -> Option<PathBuf> {
    (is_safe_file_name(name) && src.files.iter().any(|f| f == name)).then(|| src.dir.join(name))
}

fn make_thumbnail(bytes: &[u8]) -> Option<Vec<u8>> {
    let img = image::load_from_memory(bytes).ok()?;
    let small = img
        .resize_to_fill(320, 192, image::imageops::FilterType::Triangle)
        .to_rgb8();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 80)
        .encode_image(&small)
        .ok()?;
    Some(out)
}

async fn wallpaper_thumb(st: &ServiceState, name: &str) -> Option<Vec<u8>> {
    let src = tokio::task::spawn_blocking(wallpaper_source).await.ok()?;
    let full = wallpaper_file(&src, name)?;
    if let Some(thumbs) = &src.thumbs {
        if let Ok(bytes) = tokio::fs::read(thumbs.join(name)).await {
            return Some(bytes);
        }
    }
    let cache = st
        .data_dir
        .join("cache")
        .join("wallpaper-thumbs")
        .join(format!("{name}.jpg"));
    if let Ok(bytes) = tokio::fs::read(&cache).await {
        return Some(bytes);
    }
    let bytes = tokio::fs::read(&full).await.ok()?;
    let thumb = tokio::task::spawn_blocking(move || make_thumbnail(&bytes))
        .await
        .ok()??;
    if let Some(dir) = cache.parent() {
        let _ = tokio::fs::create_dir_all(dir).await;
    }
    let _ = tokio::fs::write(&cache, &thumb).await;
    Some(thumb)
}

/// Save `bytes` as the live wallpaper and tell the screen to reload it.
/// `preset` is the preset's file name, or `None` for a custom upload.
async fn apply_wallpaper(
    st: &ServiceState,
    bus: &Bus,
    bytes: &[u8],
    preset: Option<&str>,
) -> std::io::Result<()> {
    tokio::fs::create_dir_all(&st.data_dir).await?;
    let path = st.data_dir.join("wallpaper.jpg");
    let tmp = st.data_dir.join("wallpaper.jpg.tmp");
    tokio::fs::write(&tmp, bytes).await?;
    tokio::fs::rename(&tmp, &path).await?;
    let _ = tokio::fs::write(st.data_dir.join("wallpaper.name"), preset.unwrap_or("")).await;
    let p = path.to_string_lossy().to_string();
    bus.send(Command::ReloadWallpaper(p.clone()));
    bus.emit(Event::WallpaperChanged(p));
    Ok(())
}

// -------------------------------------------------------------- who may connect

/// Source-address check for the whole panel ("Tailscale only"). The address is the one of the TCP connection;
/// `X-Forwarded-For` or any other header is never looked at.
///
/// Allowed from anywhere that is: this machine (127.0.0.0/8, ::1), Tailscale (100.64.0.0/10, fd7a:115c:a1e0::/48)
/// and the networks of `[web] allowed_networks`. IPv4-mapped IPv6 addresses (`::ffff:a.b.c.d`) count as the IPv4
/// address. Two things stay open from every address, each with its own protection:
/// * PC companion link requests that carry the valid `X-Dexa-Token` (`link::token_authorized`);
/// * while the Wi-Fi setup hotspot is up, a client of the hotspot network 192.168.4.0/24 may use exactly the pages
///   of the setup portal (`setup_request`).
pub mod access {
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

        pub fn contains(&self, ip: IpAddr) -> bool {
            match (self.addr, canonical(ip)) {
                (IpAddr::V4(n), IpAddr::V4(a)) => {
                    u32::from(a) & mask_v4(self.prefix) == u32::from(n)
                }
                (IpAddr::V6(n), IpAddr::V6(a)) => {
                    u128::from(a) & mask_v6(self.prefix) == u128::from(n)
                }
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

    pub struct Access {
        extra: Vec<Cidr>,
        logged: Mutex<HashMap<IpAddr, Instant>>,
    }

    impl Access {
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
        pub fn allows(&self, peer: IpAddr, req: &Request, st: &ServiceState) -> bool {
            address_allowed(peer, &self.extra)
                || crate::services::link::token_authorized(req)
                || (st.net.is_active()
                    && hotspot_net().contains(peer)
                    && setup_request(&req.method, &req.path))
        }

        /// Log a refusal, at most once a minute per address.
        pub fn log_denied(&self, peer: IpAddr, req: &Request) {
            if self.should_log(peer, Instant::now()) {
                tracing::warn!("web panel: refused {} {} from {} (not loopback, Tailscale or an allowed network)", req.method, req.path, canonical(peer));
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
    mod tests {
        use super::*;

        fn ip(s: &str) -> IpAddr {
            s.parse().unwrap()
        }

        #[test]
        fn address_table() {
            let allowed = [
                "127.0.0.1",
                "127.255.255.255",
                "::1",
                "100.64.0.0",
                "100.64.0.1",
                "100.100.1.2",
                "100.127.255.255",
                "::ffff:100.64.0.1",
                "::ffff:127.0.0.1",
                "fd7a:115c:a1e0::1",
                "fd7a:115c:a1e0:ffff:ffff:ffff:ffff:ffff",
            ];
            let denied = [
                "100.63.255.255",
                "100.128.0.0",
                "192.168.1.10",
                "10.0.0.1",
                "8.8.8.8",
                "0.0.0.0",
                "::",
                "::2",
                "fd7a:115c:a1e1::1",
                "fd7a:115c:a1df::1",
                "fe80::1",
                "::ffff:192.168.1.10",
                "::ffff:100.63.255.255",
                "::ffff:100.128.0.0",
                "2001:db8::1",
                // IPv4-compatible (not mapped) is not the IPv4 address
                "::100.64.0.1",
            ];
            for a in allowed {
                assert!(address_allowed(ip(a), &[]), "{a} should be allowed");
            }
            for a in denied {
                assert!(!address_allowed(ip(a), &[]), "{a} should be denied");
            }
        }

        #[test]
        fn extra_networks_are_added() {
            let extra = [
                parse_cidr("192.168.1.0/24").unwrap(),
                parse_cidr("fd00:1::/64").unwrap(),
            ];
            assert!(address_allowed(ip("192.168.1.77"), &extra));
            assert!(address_allowed(ip("::ffff:192.168.1.77"), &extra));
            assert!(!address_allowed(ip("192.168.2.1"), &extra));
            assert!(address_allowed(ip("fd00:1::5"), &extra));
            assert!(!address_allowed(ip("fd00:2::5"), &extra));
            assert!(address_allowed(ip("100.64.0.9"), &extra));
        }

        #[test]
        fn cidr_parsing() {
            assert_eq!(
                parse_cidr("192.168.1.77/24").unwrap(),
                parse_cidr("192.168.1.0/24").unwrap()
            );
            assert!(parse_cidr("10.1.2.3").unwrap().contains(ip("10.1.2.3")));
            assert!(!parse_cidr("10.1.2.3").unwrap().contains(ip("10.1.2.4")));
            for bad in [
                "",
                "banana",
                "192.168.1.0/33",
                "192.168.1.0/x",
                "192.168.1.0/",
                "fd00::/129",
                "0.0.0.0/0",
                "::/0",
                "::ffff:10.0.0.0/104",
                "300.1.1.1/8",
                "10.0.0.0/-1",
            ] {
                assert!(parse_cidr(bad).is_err(), "{bad:?} should be refused");
            }
            assert!(parse_cidr("0.0.0.0/0")
                .unwrap_err()
                .contains("every address"));
        }

        #[test]
        fn setup_pages_are_exactly_the_portal() {
            for (m, p) in [
                ("GET", "/"),
                ("GET", "/setup"),
                ("GET", "/api/wifi/scan"),
                ("POST", "/api/wifi/connect"),
                ("GET", "/generate_204"),
                ("GET", "/hotspot-detect.html"),
            ] {
                assert!(setup_request(m, p), "{m} {p}");
            }
            for (m, p) in [
                ("GET", "/api/settings"),
                ("GET", "/api/status"),
                ("POST", "/api/settings"),
                ("GET", "/api/faces/photo"),
                ("GET", "/api/camera/snapshot"),
                ("POST", "/api/wifi/scan"),
                ("GET", "/api/wifi/connect"),
                ("DELETE", "/api/faces"),
                ("POST", "/"),
                ("GET", "/fonts/PublicSans.ttf"),
                ("POST", "/setup"),
            ] {
                assert!(!setup_request(m, p), "{m} {p}");
            }
        }

        #[test]
        fn refusals_are_logged_once_a_minute_per_address() {
            let a = for_test(&[]);
            let t0 = Instant::now();
            assert!(a.should_log(ip("8.8.8.8"), t0));
            assert!(!a.should_log(ip("8.8.8.8"), t0 + Duration::from_secs(5)));
            assert!(
                !a.should_log(ip("::ffff:8.8.8.8"), t0 + Duration::from_secs(59)),
                "mapped form is the same address"
            );
            assert!(
                a.should_log(ip("8.8.4.4"), t0 + Duration::from_secs(5)),
                "another address logs on its own"
            );
            assert!(a.should_log(ip("8.8.8.8"), t0 + Duration::from_secs(61)));
        }

        #[test]
        fn the_log_table_stays_bounded() {
            let a = for_test(&[]);
            let t0 = Instant::now();
            for i in 0..LOG_TABLE_MAX as u32 {
                assert!(a.should_log(IpAddr::V4(Ipv4Addr::from(0x0800_0000 + i)), t0));
            }
            assert!(
                !a.should_log(ip("9.9.9.9"), t0),
                "table full of fresh entries: quiet"
            );
            assert!(
                a.should_log(ip("9.9.9.9"), t0 + Duration::from_secs(61)),
                "old entries are dropped"
            );
            assert!(a.logged.lock().unwrap().len() <= LOG_TABLE_MAX);
        }
    }
}

// ---------------------------------------------------------------------- http

pub(super) struct Request {
    pub method: String,
    pub path: String,
    pub query: HashMap<String, String>,
    pub body: Vec<u8>,
    /// Header names in lower case.
    pub headers: HashMap<String, String>,
}

impl Request {
    pub fn param(&self, key: &str) -> &str {
        self.query.get(key).map(String::as_str).unwrap_or("")
    }

    /// A request header by lower-case name.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).map(String::as_str)
    }
}

async fn read_request(stream: &mut TcpStream) -> anyhow::Result<Option<Request>> {
    let mut buf = Vec::with_capacity(4096);
    let mut tmp = [0u8; 8192];

    let header_end = loop {
        let n = stream.read(&mut tmp).await?;
        if n == 0 {
            return Ok(None);
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
        if buf.len() > 64 * 1024 {
            return Ok(None);
        }
    };

    let head_str = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let mut lines = head_str.lines();
    let req_line = lines.next().unwrap_or("");
    let mut parts = req_line.split_whitespace();
    let method = parts.next().unwrap_or("GET").to_owned();
    let raw_path = parts.next().unwrap_or("/");
    let (path, query_str) = raw_path.split_once('?').unwrap_or((raw_path, ""));
    let query = url::form_urlencoded::parse(query_str.as_bytes())
        .into_owned()
        .collect();

    let mut content_len: usize = 0;
    let mut headers = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_owned());
            if k.trim().eq_ignore_ascii_case("content-length") {
                content_len = v.trim().parse().unwrap_or(0);
            }
        }
    }
    if content_len > MAX_BODY_BYTES {
        respond_json(
            stream,
            "413 Payload Too Large",
            &json!({"error": "File is too large (max 6 MB)"}),
        )
        .await?;
        return Ok(None);
    }

    let mut body = buf[header_end..].to_vec();
    while body.len() < content_len {
        let n = stream.read(&mut tmp).await?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&tmp[..n]);
    }
    body.truncate(content_len);

    Ok(Some(Request {
        method,
        path: path.to_owned(),
        query,
        body,
        headers,
    }))
}

pub(super) async fn respond(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    body: &[u8],
) -> anyhow::Result<()> {
    respond_with(stream, status, content_type, "no-store", body).await
}

pub(super) async fn respond_with(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    cache: &str,
    body: &[u8],
) -> anyhow::Result<()> {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: {cache}\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(body).await?;
    Ok(())
}

pub(super) async fn respond_json(
    stream: &mut TcpStream,
    status: &str,
    value: &serde_json::Value,
) -> anyhow::Result<()> {
    respond(
        stream,
        status,
        "application/json",
        value.to_string().as_bytes(),
    )
    .await
}

pub(super) async fn bad_request(stream: &mut TcpStream, msg: &str) -> anyhow::Result<()> {
    respond_json(stream, "400 Bad Request", &json!({"error": msg})).await
}

pub(super) async fn ok(stream: &mut TcpStream) -> anyhow::Result<()> {
    respond_json(stream, "200 OK", &json!({"ok": true})).await
}

/// Enroll a Face ID user. Every failure here is a rejected request: no user is created.
async fn enroll_face(
    stream: &mut TcpStream,
    st: &Arc<ServiceState>,
    name: &str,
    role: &str,
    image: Vec<u8>,
) -> anyhow::Result<()> {
    if name.trim().is_empty() {
        return bad_request(stream, "A name is required").await;
    }
    if image.is_empty() || image::guess_format(&image).is_err() {
        return bad_request(stream, "A valid face photo (JPG or PNG) is required").await;
    }
    let checked = vision::check_face(&image, &st.data_dir.join("vision")).await;
    if checked == FaceCheck::NotFound {
        return bad_request(
            stream,
            "No face found in the photo. Use a clear, front-facing picture.",
        )
        .await;
    }
    let st2 = st.clone();
    let (name, role) = (name.to_owned(), role.to_owned());
    let result =
        tokio::task::spawn_blocking(move || st2.vision.enroll(&name, &role, &image)).await?;
    match result {
        Ok(user) => {
            respond_json(
                stream,
                "200 OK",
                &json!({"ok": true, "user": user, "face_checked": checked == FaceCheck::Found}),
            )
            .await
        }
        Err(e) => bad_request(stream, &e.to_string()).await,
    }
}

/// `peer` is the address of the TCP connection itself (never a header); tests pass their own.
async fn handle_conn(
    mut stream: TcpStream,
    peer: std::net::IpAddr,
    bus: Bus,
    st: Arc<ServiceState>,
    access: Arc<access::Access>,
) -> anyhow::Result<()> {
    let Some(req) = read_request(&mut stream).await? else {
        return Ok(());
    };
    let stream = &mut stream;

    // Tailscale-only: one check before every route. See `access::Access::allows`.
    if !access.allows(peer, &req, &st) {
        access.log_denied(peer, &req);
        return respond_json(
            stream,
            "403 Forbidden",
            &json!({"error": "forbidden: this panel is only reachable over Tailscale"}),
        )
        .await;
    }

    // PC link (token-protected) endpoints answer before the panel's own routes.
    if super::link::early(&req, stream, &st).await? {
        return Ok(());
    }

    // Privacy lock: protected areas answer 423 until Face ID or the PIN opens them.
    if let Some(area) = super::lock::path_area(&req.path) {
        if !super::lock::allowed(area) {
            return respond_json(
                stream,
                "423 Locked",
                &json!({"error": "Locked: use Face ID or your PIN", "area": area.name()}),
            )
            .await;
        }
    }

    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/") if st.net.is_active() => {
            respond(
                stream,
                "200 OK",
                "text/html; charset=utf-8",
                super::netsetup::SETUP_HTML.as_bytes(),
            )
            .await?;
        }
        ("GET", "/") => {
            respond(
                stream,
                "200 OK",
                "text/html; charset=utf-8",
                dashboard().as_bytes(),
            )
            .await?;
        }
        ("GET", "/fonts/PublicSans.ttf") => {
            respond_with(stream, "200 OK", "font/ttf", "max-age=86400", PANEL_FONT).await?;
        }
        ("GET", "/api/settings") => {
            let s = st.settings.snapshot();
            let payload = json!({
                "use_24h": s.ui.use_24h,
                "fahrenheit": s.ui.fahrenheit,
                "city": s.ui.city,
                "brightness": s.ui.brightness,
                "wallpaper_dim": s.ui.wallpaper_dim,
                "night_mode": s.night_mode,
                "auto_night_mode": s.auto_night_mode,
                "night_start_hour": s.night_start_hour,
                "night_end_hour": s.night_end_hour,
                "display_mode": format!("{:?}", s.display_mode),
                "sound_guard": s.sound_guard,
                "eq_preset": s.eq_preset,
                "volume": st.music.current_volume(),
            });
            respond_json(stream, "200 OK", &payload).await?;
        }
        ("POST", "/api/settings") => {
            let Ok(patch) = serde_json::from_slice::<SettingsPatch>(&req.body) else {
                return bad_request(stream, "invalid json").await;
            };
            // Check the screen mode before anything is applied: an unknown value is refused,
            // it never turns into some other mode.
            let display_mode = match patch.display_mode.as_deref() {
                None => None,
                Some(raw) => match parse_display_mode(raw) {
                    Some(mode) => Some(mode),
                    None => return bad_request(stream, "unknown display_mode").await,
                },
            };
            let current = st.settings.snapshot();
            let city_opt = patch
                .city
                .as_deref()
                .map(str::trim)
                .filter(|c| !c.is_empty() && *c != current.ui.city);
            if patch.use_24h.is_some()
                || patch.fahrenheit.is_some()
                || city_opt.is_some()
                || patch.brightness.is_some()
                || patch.wallpaper_dim.is_some()
            {
                let _ = st
                    .settings
                    .update_ui(
                        patch.use_24h,
                        patch.fahrenheit,
                        city_opt,
                        patch.brightness,
                        patch.wallpaper_dim,
                    )
                    .await;
            }
            // Only real changes are applied, so saving one setting never re-sends the others.
            if let Some(v) = patch.night_mode.filter(|v| *v != current.night_mode) {
                bus.send(Command::SetNightMode(v));
            }
            if patch.auto_night_mode.is_some()
                || patch.night_start_hour.is_some()
                || patch.night_end_hour.is_some()
            {
                let _ = st.settings.set_auto_night_mode(
                    patch.auto_night_mode,
                    patch.night_start_hour.or(Some(current.night_start_hour)),
                    patch.night_end_hour.or(Some(current.night_end_hour)),
                );
            }
            if let Some(v) = patch.sound_guard.filter(|v| *v != current.sound_guard) {
                let _ = st.settings.set_sound_guard(v);
            }
            if let Some(eq) = patch.eq_preset.filter(|eq| *eq != current.eq_preset) {
                let _ = st.settings.set_eq_preset(&eq);
            }
            if let Some(mode) = display_mode.filter(|m| *m != current.display_mode) {
                bus.send(Command::SetDisplayMode(mode));
            }
            if let Some(vol) = patch.volume {
                bus.send(Command::SetVolume(vol.clamp(0.0, 1.0)));
            }
            ok(stream).await?;
        }
        ("GET", "/api/vision") => {
            let json = serde_json::to_string(&st.vision.snapshot()).unwrap_or_else(|_| "{}".into());
            respond(stream, "200 OK", "application/json", json.as_bytes()).await?;
        }
        ("POST", "/api/vision") => match serde_json::from_slice::<VisionPatch>(&req.body) {
            Ok(patch) => match st.vision.apply_patch(patch) {
                Ok(()) => ok(stream).await?,
                Err(e) => {
                    respond_json(
                        stream,
                        "500 Internal Server Error",
                        &json!({"error": e.to_string()}),
                    )
                    .await?
                }
            },
            Err(_) => bad_request(stream, "invalid vision json").await?,
        },
        ("GET", "/api/camera/snapshot") => match st.vision.fresh_camera_frame() {
            Some(bytes) => respond(stream, "200 OK", "image/jpeg", &bytes).await?,
            None => {
                respond(
                    stream,
                    "404 Not Found",
                    "text/plain",
                    b"No live camera frame",
                )
                .await?
            }
        },
        ("GET", "/api/faces") => {
            let users = st.vision.snapshot().users;
            let camera = st.vision.fresh_camera_frame().is_some();
            respond_json(
                stream,
                "200 OK",
                &json!({"users": users, "camera_available": camera}),
            )
            .await?;
        }
        ("GET", "/api/faces/photo") => {
            let bytes = match st.vision.face_photo_path(req.param("id")) {
                Some(path) => tokio::fs::read(path).await.ok(),
                None => None,
            };
            match bytes {
                Some(b) => respond(stream, "200 OK", "image/jpeg", &b).await?,
                None => respond(stream, "404 Not Found", "text/plain", b"No such user").await?,
            }
        }
        ("DELETE", "/api/faces") => match st.vision.remove_user(req.param("id")) {
            Ok(true) => ok(stream).await?,
            Ok(false) => {
                respond_json(stream, "404 Not Found", &json!({"error": "No such user"})).await?
            }
            Err(e) => {
                respond_json(
                    stream,
                    "500 Internal Server Error",
                    &json!({"error": e.to_string()}),
                )
                .await?
            }
        },
        ("POST", "/api/faces/enroll") => {
            // Name and role in the query string, the photo itself as the request body.
            enroll_face(
                stream,
                &st,
                req.param("name"),
                req.param("role"),
                req.body.clone(),
            )
            .await?;
        }
        ("POST", "/api/faces/enroll-camera") => {
            if req.param("name").trim().is_empty() {
                return bad_request(stream, "A name is required").await;
            }
            match st.vision.fresh_camera_frame() {
                Some(frame) => {
                    enroll_face(stream, &st, req.param("name"), req.param("role"), frame).await?
                }
                None => {
                    bad_request(
                        stream,
                        "No live camera frame. Connect the camera or upload a face photo.",
                    )
                    .await?
                }
            }
        }
        ("GET", "/api/wallpapers") => {
            let src = tokio::task::spawn_blocking(wallpaper_source).await?;
            let current = tokio::fs::read_to_string(st.data_dir.join("wallpaper.name"))
                .await
                .unwrap_or_default();
            let custom = current.is_empty() && st.data_dir.join("wallpaper.jpg").is_file();
            respond_json(
                stream,
                "200 OK",
                &json!({"wallpapers": src.files, "current": current, "custom": custom}),
            )
            .await?;
        }
        ("GET", "/api/wallpapers/thumb") => {
            let name = req.param("file");
            if !is_safe_file_name(name) {
                return bad_request(stream, "invalid file name").await;
            }
            match wallpaper_thumb(&st, name).await {
                Some(bytes) => {
                    respond_with(stream, "200 OK", "image/jpeg", "max-age=3600", &bytes).await?
                }
                None => {
                    respond(stream, "404 Not Found", "text/plain", b"No such wallpaper").await?
                }
            }
        }
        ("POST", "/api/wallpapers/select") => {
            let name = match serde_json::from_slice::<serde_json::Value>(&req.body) {
                Ok(v) => v
                    .get("file")
                    .and_then(|f| f.as_str())
                    .unwrap_or("")
                    .to_owned(),
                Err(_) => req.param("file").to_owned(),
            };
            if !is_safe_file_name(&name) {
                return bad_request(stream, "invalid file name").await;
            }
            let src = tokio::task::spawn_blocking(wallpaper_source).await?;
            let Some(path) = wallpaper_file(&src, &name) else {
                return respond_json(
                    stream,
                    "404 Not Found",
                    &json!({"error": "No such wallpaper"}),
                )
                .await;
            };
            let applied = match tokio::fs::read(&path).await {
                Ok(bytes) => apply_wallpaper(&st, &bus, &bytes, Some(&name)).await,
                Err(e) => Err(e),
            };
            match applied {
                Ok(()) => ok(stream).await?,
                Err(e) => {
                    respond_json(
                        stream,
                        "500 Internal Server Error",
                        &json!({"error": e.to_string()}),
                    )
                    .await?
                }
            }
        }
        ("POST", "/api/wallpaper") => {
            if req.body.len() < 128 || image::guess_format(&req.body).is_err() {
                return bad_request(stream, "Not a JPG or PNG image").await;
            }
            match apply_wallpaper(&st, &bus, &req.body, None).await {
                Ok(()) => ok(stream).await?,
                Err(_) => {
                    respond_json(
                        stream,
                        "500 Internal Server Error",
                        &json!({"error": "write failed"}),
                    )
                    .await?
                }
            }
        }
        ("GET", "/api/status") => {
            let dir = st.data_dir.clone();
            let s = tokio::task::spawn_blocking(move || {
                crate::services::health::read_system_status(&dir)
            })
            .await?;
            let payload = json!({
                "version": env!("CARGO_PKG_VERSION"),
                "cpu_temp_c": s.cpu_temp_c,
                "rss_mb": s.rss_mb,
                "wifi_link_pct": s.wifi_link_pct,
                "disk_free_mb": s.disk_free_mb,
                "disk_total_mb": s.disk_total_mb,
                "uptime_s": s.uptime_s,
                "load_1m": s.load_1m,
                // Mistakes found in config.toml at start-up (the defaults are used for those); empty = fine.
                "config_problems": st.config.problems,
            });
            respond_json(stream, "200 OK", &payload).await?;
        }
        ("POST", "/api/update/request") => {
            // 2-Step OTA Update: pop up confirmation on the physical touchscreen!
            bus.emit(Event::WakeScreen);
            bus.send(Command::RequestUpdate {
                version: "latest (git main)".into(),
                summary: "Tap Confirm Update on the Dexa HomePod screen to pull and install."
                    .into(),
            });
            respond_json(
                stream,
                "200 OK",
                &json!({"ok": true, "status": "waiting_for_screen_confirmation"}),
            )
            .await?;
        }
        _ => {
            if !super::web_api::route(&req, stream, &bus, &st).await?
                && !super::web_media::route(&req, stream, &st).await?
                && !super::web_tools::route(&req, stream, &st).await?
                && !super::web_school::route(&req, stream, &st).await?
            {
                respond(stream, "404 Not Found", "text/plain", b"Not Found").await?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_mode_is_never_guessed() {
        assert_eq!(
            parse_display_mode("TouchWake"),
            Some(DisplayMode::TouchWake)
        );
        assert_eq!(parse_display_mode("AlwaysOn"), Some(DisplayMode::AlwaysOn));
        assert_eq!(parse_display_mode("Off"), Some(DisplayMode::Off));
        for bad in [
            "",
            "off",
            "Off (Screen Black)",
            "undefined",
            "TouchWake (Recommended)",
        ] {
            assert_eq!(parse_display_mode(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn wallpaper_names_cannot_leave_the_folder() {
        let dir = std::env::temp_dir().join(format!("homepot-wp-{}", std::process::id()));
        let thumbs = dir.join("thumbs");
        std::fs::create_dir_all(&thumbs).unwrap();
        std::fs::write(dir.join("forest.jpg"), b"one").unwrap();
        std::fs::write(dir.join("notes.txt"), b"x").unwrap();

        let src = wallpaper_source_from(Some(dir.clone()), None);
        assert_eq!(src.files, vec!["forest.jpg".to_string()]);
        assert!(src.thumbs.is_some());
        assert!(wallpaper_file(&src, "forest.jpg").is_some());
        for bad in [
            "../forest.jpg",
            "thumbs/forest.jpg",
            "/etc/passwd",
            "..",
            "notes.txt",
            "",
            ".hidden.jpg",
        ] {
            assert!(wallpaper_file(&src, bad).is_none(), "{bad:?}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn fallback_folder_is_deduplicated() {
        let dir = std::env::temp_dir().join(format!("homepot-wp-fallback-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.jpg"), b"same bytes").unwrap();
        std::fs::write(dir.join("a.png"), b"other bytes").unwrap(); // same name, other type
        std::fs::write(dir.join("b.jpg"), b"same bytes").unwrap(); // same content
        std::fs::write(dir.join("c.jpg"), b"unique").unwrap();

        let src = wallpaper_source_from(None, Some(dir.clone()));
        assert_eq!(src.files, vec!["a.jpg".to_string(), "c.jpg".to_string()]);
        assert!(src.thumbs.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---- the real request path with an injected peer address (the tests themselves connect from loopback)

    /// Send `raw` to `handle_conn` as if it came from `peer`; returns the full answer text.
    async fn ask_as(
        st: &Arc<ServiceState>,
        access: &Arc<access::Access>,
        peer: &str,
        raw: &str,
    ) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let raw = raw.to_owned();
        let client = tokio::spawn(async move {
            let mut c = TcpStream::connect(addr).await.unwrap();
            c.write_all(raw.as_bytes()).await.unwrap();
            let mut out = Vec::new();
            let _ = c.read_to_end(&mut out).await;
            String::from_utf8_lossy(&out).into_owned()
        });
        let (server, _) = listener.accept().await.unwrap();
        let _ = handle_conn(
            server,
            peer.parse().unwrap(),
            Bus::new(),
            st.clone(),
            access.clone(),
        )
        .await;
        client.await.unwrap()
    }

    fn get(path: &str, extra_headers: &str) -> String {
        format!("GET {path} HTTP/1.1\r\nHost: homepot\r\n{extra_headers}\r\n")
    }

    fn test_state(tag: &str) -> (Arc<ServiceState>, std::path::PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("homepot-webaccess-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        (
            ServiceState::new_for_test(
                Bus::new(),
                Arc::new(crate::config::Config::default()),
                dir.clone(),
            ),
            dir,
        )
    }

    #[tokio::test]
    async fn only_loopback_tailscale_and_listed_networks_reach_the_panel() {
        let (st, dir) = test_state("peers");
        let access = Arc::new(access::for_test(&["192.168.1.0/24"]));
        let ok_page = get("/api/settings", "");
        for peer in [
            "127.0.0.1",
            "::1",
            "100.64.0.1",
            "100.127.255.255",
            "::ffff:100.64.0.1",
            "fd7a:115c:a1e0::7",
            "192.168.1.20",
            "::ffff:192.168.1.20",
        ] {
            let text = ask_as(&st, &access, peer, &ok_page).await;
            assert!(text.starts_with("HTTP/1.1 200"), "{peer}: {text}");
        }
        for peer in [
            "100.63.255.255",
            "100.128.0.0",
            "8.8.8.8",
            "192.168.2.20",
            "::ffff:8.8.8.8",
            "2001:db8::1",
            "fe80::1",
        ] {
            let text = ask_as(&st, &access, peer, &ok_page).await;
            assert!(text.starts_with("HTTP/1.1 403"), "{peer}: {text}");
            assert!(text.contains("Tailscale"), "{text}");
            assert!(
                !text.contains("use_24h"),
                "a refused request must not leak data: {text}"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn headers_cannot_change_the_address() {
        let (st, dir) = test_state("headers");
        let access = Arc::new(access::for_test(&[]));
        let spoof = get("/api/settings", "X-Forwarded-For: 100.64.0.1\r\nForwarded: for=127.0.0.1\r\nX-Real-IP: 127.0.0.1\r\nHost: 127.0.0.1\r\n");
        let text = ask_as(&st, &access, "8.8.8.8", &spoof).await;
        assert!(text.starts_with("HTTP/1.1 403"), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn the_check_runs_before_the_lock_and_the_routes() {
        let (st, dir) = test_state("order");
        let access = Arc::new(access::for_test(&[]));
        // A privacy-locked path, a write route, a media route and an unknown path: all 403 from outside, none 404/423/400.
        for raw in [
            get("/api/faces", ""),
            get("/api/camera/snapshot", ""),
            get("/nonexistent", ""),
            "POST /api/settings HTTP/1.1\r\nContent-Length: 2\r\n\r\n{}".to_owned(),
            "POST /api/update/request HTTP/1.1\r\nContent-Length: 0\r\n\r\n".to_owned(),
        ] {
            let text = ask_as(&st, &access, "203.0.113.9", &raw).await;
            assert!(text.starts_with("HTTP/1.1 403"), "{raw}: {text}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn link_paths_need_the_valid_token_from_outside() {
        let (st, dir) = test_state("link");
        let access = Arc::new(access::for_test(&[]));
        // No hub / no valid token: refused by the address check (403), exactly like any other path.
        for raw in [
            get("/api/status", "X-Dexa-Token: wrong\r\n"),
            get("/api/link/stream", "X-Dexa-Token: wrong\r\n"),
            get("/api/status", ""),
        ] {
            let text = ask_as(&st, &access, "203.0.113.9", &raw).await;
            assert!(text.starts_with("HTTP/1.1 403"), "{raw}: {text}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn the_wifi_setup_portal_is_open_to_hotspot_clients_only_while_it_runs() {
        let (st, dir) = test_state("setup");
        let access = Arc::new(access::for_test(&[]));
        // Hotspot down: nothing is open to the hotspot subnet.
        let text = ask_as(&st, &access, "192.168.4.12", &get("/setup", "")).await;
        assert!(text.starts_with("HTTP/1.1 403"), "{text}");

        st.net.set_active_for_test(true);
        let text = ask_as(&st, &access, "192.168.4.12", &get("/setup", "")).await;
        assert!(
            text.starts_with("HTTP/1.1 200") && text.contains("Wi-Fi setup"),
            "{text}"
        );
        let text = ask_as(&st, &access, "192.168.4.12", &get("/api/wifi/scan", "")).await;
        assert!(
            text.starts_with("HTTP/1.1 200") && text.contains("networks"),
            "{text}"
        );
        let text = ask_as(&st, &access, "192.168.4.12", &get("/generate_204", "")).await;
        assert!(
            text.starts_with("HTTP/1.1 302") && text.contains("Location: /setup"),
            "{text}"
        );
        let connect = "POST /api/wifi/connect HTTP/1.1\r\nContent-Length: 2\r\n\r\n{}";
        let text = ask_as(&st, &access, "192.168.4.12", connect).await;
        assert!(
            text.starts_with("HTTP/1.1 400"),
            "reaches the route, which refuses the empty body: {text}"
        );
        // Everything else stays closed to the same client, and the setup pages stay closed to other networks.
        for p in [
            "/api/settings",
            "/api/faces",
            "/api/camera/snapshot",
            "/api/status",
            "/fonts/PublicSans.ttf",
        ] {
            let text = ask_as(&st, &access, "192.168.4.12", &get(p, "")).await;
            assert!(text.starts_with("HTTP/1.1 403"), "{p}: {text}");
        }
        let text = ask_as(
            &st,
            &access,
            "192.168.4.12",
            "POST /api/update/request HTTP/1.1\r\nContent-Length: 0\r\n\r\n",
        )
        .await;
        assert!(text.starts_with("HTTP/1.1 403"), "{text}");
        let text = ask_as(&st, &access, "192.168.1.12", &get("/setup", "")).await;
        assert!(text.starts_with("HTTP/1.1 403"), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
