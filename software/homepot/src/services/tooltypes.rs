//! Data carried by the "Tools tab" events (`Event::Term*`, `Tunnels`, `QrScan*`, `Cinema*`, `Wiki*`, `SpecialChars`,
//! `UsbDrives`, `HotspotState`, `NetTest`, `DbLevel`, `Mixer`). Plain serde structs so the touchscreen and the web
//! panel can both use them. Colours: 0..=255 is the xterm palette index, `DEFAULT_COLOR` (256) = the theme colour.

use serde::{Deserialize, Serialize};

pub const DEFAULT_COLOR: u16 = 256;

// ---- 1. terminal -----------------------------------------------------------------------------------------------

/// A run of characters with one style on one screen row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TermRun {
    pub text: String,
    pub fg: u16,
    pub bg: u16,
    pub bold: bool,
    pub underline: bool,
    pub inverse: bool,
}

/// The visible terminal screen (what the UI draws). `lines.len() == rows`; trailing blank default cells are trimmed.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TermScreen {
    /// A session is running.
    pub open: bool,
    pub cols: u16,
    pub rows: u16,
    pub cursor_row: u16,
    pub cursor_col: u16,
    pub cursor_visible: bool,
    pub title: String,
    pub lines: Vec<Vec<TermRun>>,
    /// Lines of scrollback above the screen, and how far the view is scrolled back (0 = live).
    pub scrollback_len: u32,
    pub scroll_offset: u32,
    /// Why the screen is empty / closed ("" = none): "locked", "no shell", "closed", "idle timeout".
    pub note: String,
}

// ---- 2. tunnels ------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ForwardSpec {
    /// "local" | "remote" | "dynamic"
    pub kind: String,
    /// "[address:]port"; the address defaults to 127.0.0.1.
    pub bind: String,
    /// "host:port" (empty for dynamic).
    pub target: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TunnelSpec {
    pub id: u64,
    pub name: String,
    pub host: String,
    pub user: String,
    pub port: u16,
    pub forwards: Vec<ForwardSpec>,
    /// Private key file ("" = ssh default / agent). Only the path is stored, never a password.
    pub key_path: String,
    /// Must be true before any forward may listen on a non-loopback address.
    pub expose: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TunnelView {
    pub spec: TunnelSpec,
    pub running: bool,
    pub pid: Option<u32>,
    pub last_error: String,
}

// ---- 3. QR scan ------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QrAction {
    /// "open_recipe" | "open_pc" | "open_url" | "add_package" | "copy"
    pub id: String,
    pub label: String,
}

// ---- 4. cinema -------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CinemaItem {
    /// Path relative to its library folder; stable key for resume marks.
    pub id: String,
    /// "movie" | "episode"
    pub kind: String,
    pub title: String,
    pub show: String,
    pub season: u32,
    pub episode: u32,
    pub path: String,
    pub position_s: f64,
    pub duration_s: f64,
    pub watched: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CinemaSeason {
    pub number: u32,
    pub episodes: Vec<CinemaItem>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CinemaShow {
    pub name: String,
    pub seasons: Vec<CinemaSeason>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CinemaLibrary {
    /// mpv is installed on this machine.
    pub available: bool,
    pub movies_dir: String,
    pub series_dir: String,
    pub movies: Vec<CinemaItem>,
    pub shows: Vec<CinemaShow>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CinemaTrack {
    pub id: i64,
    pub title: String,
    pub lang: String,
    pub selected: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CinemaPlayback {
    /// "stopped" | "loading" | "playing" | "paused"
    pub state: String,
    pub item: Option<CinemaItem>,
    pub position_s: f64,
    pub duration_s: f64,
    pub volume: f64,
    pub subtitle_tracks: Vec<CinemaTrack>,
    pub audio_tracks: Vec<CinemaTrack>,
    pub error: String,
}

// ---- 5. wiki ---------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WikiPackView {
    pub id: String,
    pub name: String,
    /// "zim" | "html" | "man"
    pub format: String,
    pub source_url: String,
    /// Exact size from a HEAD request (None until asked / unknown).
    pub size_bytes: Option<u64>,
    /// "123.4 MB" for an exact size, "about 3 GB" for the built-in estimate.
    pub size_text: String,
    pub size_exact: bool,
    /// "remote" | "downloading" | "partial" | "ready" | "error" | "system" (read from this machine's own docs)
    pub state: String,
    pub downloaded_bytes: u64,
    /// 0.0..=1.0 while downloading / partial.
    pub progress: f32,
    pub note: String,
    /// The source URL could not be confirmed when this catalogue was written.
    pub unverified: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WikiHit {
    pub title: String,
    pub snippet: String,
}

// ---- 6. special characters -------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CharGroup {
    pub name: String,
    pub chars: Vec<String>,
}

// ---- 7. USB drives ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UsbDriveView {
    /// Partition device, e.g. `/dev/sda1`: what `Command::UsbEject` takes.
    pub device: String,
    pub label: String,
    pub size: String,
    pub mountpoint: String,
    /// The whole disk it belongs to, e.g. `/dev/sda`.
    pub disk: String,
}

// ---- 8. hotspot ------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct HotspotClient {
    pub ip: String,
    pub mac: String,
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct HotspotView {
    /// `homepod-hotspot` exists on this machine.
    pub available: bool,
    pub on: bool,
    pub ssid: String,
    pub clients: u32,
    /// The connected devices (from `homepod-hotspot status`).
    pub client_list: Vec<HotspotClient>,
    pub adblock: Option<bool>,
    pub exit_node: Option<bool>,
    pub error: String,
}

// ---- 9. network tester -----------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LanDevice {
    pub ip: String,
    pub mac: String,
    pub vendor: String,
    pub state: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SpeedResult {
    pub down_mbps: Option<f64>,
    pub up_mbps: Option<f64>,
    pub latency_ms: Option<f64>,
    pub error: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NetTestView {
    pub eth_present: bool,
    pub eth_carrier: bool,
    /// Mbit/s, 0 = unknown.
    pub eth_speed_mbps: u32,
    /// "full" | "half" | ""
    pub eth_duplex: String,
    pub ip: String,
    pub gateway: String,
    pub dns: Vec<String>,
    /// 0..=100, None = no Wi-Fi link.
    pub wifi_signal_pct: Option<u8>,
    pub wifi_ssid: String,
    /// "idle" | "running" | "done" | "error"
    pub speed_state: String,
    pub speed: SpeedResult,
    pub scan_state: String,
    pub devices: Vec<LanDevice>,
}

// ---- 10. dB meter ----------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DbReading {
    /// Estimated dB(A), fast time weighting (125 ms).
    pub db_a_fast: f32,
    /// Slow time weighting (1 s).
    pub db_a_slow: f32,
    pub min: f32,
    pub max: f32,
    pub avg: f32,
    pub calibrated: bool,
    /// "estimate" until calibrated.
    pub label: String,
}

// ---- 11. mixer -------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MixerStream {
    pub id: u32,
    pub name: String,
    /// 0..=100 (can be above 100 when boosted).
    pub volume_pct: u32,
    pub muted: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MixerOutput {
    pub name: String,
    pub percent: u8,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MixerView {
    pub streams: Vec<MixerStream>,
    pub pipewire_available: bool,
    /// Brightness of the monitor on the Pi's HDMI (ddcutil); None = not available.
    pub monitor_brightness: Option<u8>,
    pub monitor_available: bool,
    pub night_light_available: bool,
    pub night_light_on: bool,
    pub night_light_temp: u32,
    /// The main PC (through the link).
    pub pc_connected: bool,
    pub pc_outputs: Vec<MixerOutput>,
    pub pc_night_light_on: bool,
    pub pc_night_light_temp: u32,
}
