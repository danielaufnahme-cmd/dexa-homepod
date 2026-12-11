//! Data carried by the "Tools tab" events (`Event::Term*`, `Tunnels`, `Cinema*`, `UsbDrives`, `HotspotState`,
//! `Mixer`). Plain serde structs so the touchscreen and the web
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
    /// The owner's own quick commands for this server (older files have none: `serde(default)`).
    pub commands: Vec<SavedCommand>,
}

/// One saved quick command of an SSH server: run on the server as one remote command line.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedCommand {
    /// 1, 2, … per server (0 = new, the service picks the number).
    pub id: u32,
    pub name: String,
    pub command: String,
}

/// The outcome of one quick command (`Event::SshQuick`). `running` = started, the output follows.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct QuickResult {
    pub server: u64,
    /// "b:uptime" (built-in) or "u:3" (saved command 3).
    pub cmd: String,
    pub title: String,
    pub running: bool,
    /// stdout, then stderr; control characters removed, at most 64 KB.
    pub output: String,
    pub truncated: bool,
    /// None: no exit code (timed out, could not start).
    pub exit_code: Option<i32>,
    pub duration_ms: u64,
    /// Why there is no normal result ("timed out after 20 s", "ssh is not available …"); "" otherwise.
    pub error: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TunnelView {
    pub spec: TunnelSpec,
    pub running: bool,
    pub pid: Option<u32>,
    pub last_error: String,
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

/// One video file of a USB drive that can be imported (services/usbimport.rs).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UsbImportEntry {
    /// "<device>:<path relative to the mount>": what `Command::UsbImportStart` takes.
    pub id: String,
    pub device: String,
    /// The drive's label (or its device).
    pub drive: String,
    /// File name.
    pub name: String,
    /// Folder on the drive ("" = the top).
    pub folder: String,
    /// Goes to the series folder (else the movies folder).
    pub series: bool,
    /// Where it goes: "Movies" or "Series › Show › Season 1".
    pub target: String,
    pub size_bytes: u64,
}

/// The video files on the listed USB drives and the room in the library.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UsbImportList {
    pub scanning: bool,
    pub entries: Vec<UsbImportEntry>,
    /// Free bytes on the disk of the movies folder and of the series folder.
    pub free_movies: u64,
    pub free_series: u64,
    /// Both folders are on one disk.
    pub same_disk: bool,
    /// Room that must stay free after the copy.
    pub margin: u64,
    pub error: String,
}

/// A running (or just finished) import.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UsbImportProgress {
    pub running: bool,
    /// The file being copied now.
    pub file: String,
    /// 1-based number of that file, and how many there are.
    pub index: u32,
    pub count: u32,
    pub file_frac: f32,
    pub total_frac: f32,
    pub done_bytes: u64,
    pub total_bytes: u64,
    /// The result line when it is over ("" while running).
    pub message: String,
    pub ok: bool,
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
