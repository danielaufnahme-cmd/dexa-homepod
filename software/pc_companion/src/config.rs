//! Companion configuration (`~/.config/dexa-companion/config.toml`, mode 600).
//!
//! Everything the HomePod may trigger is defined here, on the PC: macros,
//! monitor numbers, repositories. The pairing token lives here too and is
//! never logged (see [`Secret`]).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// A string that never shows up in `Debug` output or logs.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secret(String);

impl Secret {
    /// Wrap a value (tests only; real tokens come from the file).
    #[cfg(test)]
    pub fn new(s: impl Into<String>) -> Self {
        Secret(s.into())
    }
    /// The raw value; only for the request header.
    pub fn expose(&self) -> &str {
        &self.0
    }
    /// True if no token is configured.
    pub fn is_empty(&self) -> bool {
        self.0.trim().is_empty()
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.is_empty() {
            "Secret(<unset>)"
        } else {
            "Secret(<hidden>)"
        })
    }
}

/// Which `ddcutil` display a named output maps to. Fill in from `ddcutil detect`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DdcTarget {
    /// `ddcutil --display N`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<u32>,
    /// `ddcutil --bus N` (used when `display` is not set)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bus: Option<u32>,
}

/// `[monitor]`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MonitorCfg {
    /// Night-light temperature used when the request has none.
    pub night_light_temperature: u32,
    /// Output name (as in `hyprctl monitors`) to ddcutil number.
    pub outputs: BTreeMap<String, DdcTarget>,
}

impl Default for MonitorCfg {
    fn default() -> Self {
        let mut outputs = BTreeMap::new();
        // Samsung Odyssey G65B and AOC Q27B35E: numbers come from `ddcutil detect`.
        outputs.insert("DP-4".to_string(), DdcTarget::default());
        outputs.insert("HDMI-A-2".to_string(), DdcTarget::default());
        MonitorCfg {
            night_light_temperature: 4500,
            outputs,
        }
    }
}

/// `[clipboard]`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClipboardCfg {
    /// Sync the last 20 text entries to the HomePod.
    pub sync: bool,
    /// Let the HomePod put text on this PC's clipboard ("send back", `wl-copy`).
    pub receive: bool,
}
impl Default for ClipboardCfg {
    fn default() -> Self {
        Self {
            sync: true,
            receive: true,
        }
    }
}

/// `[open_url]`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OpenUrlCfg {
    /// Let the HomePod open http/https links here (`xdg-open`). A notification is shown every time.
    pub enabled: bool,
}
impl Default for OpenUrlCfg {
    fn default() -> Self {
        Self { enabled: true }
    }
}

/// `[mic_watch]`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MicWatchCfg {
    /// Tell the HomePod when an application captures the microphone (call sign).
    pub enabled: bool,
    /// Seconds between checks.
    pub interval_secs: u64,
    /// Applications that do not count (lower-case parts of the app name or binary).
    pub ignore: Vec<String>,
}
impl Default for MicWatchCfg {
    fn default() -> Self {
        Self {
            enabled: true,
            interval_secs: 4,
            ignore: [
                "pavucontrol",
                "volume control",
                "dexa",
                "wireplumber",
                "speech-dispatcher",
                "easyeffects",
            ]
            .map(String::from)
            .to_vec(),
        }
    }
}

/// `[screenshot]`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScreenshotCfg {
    /// Allow the HomePod to request an active-window screenshot.
    pub enabled: bool,
}
impl Default for ScreenshotCfg {
    fn default() -> Self {
        Self { enabled: true }
    }
}

/// `[restart]`
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RestartCfg {
    /// Allow the HomePod to reboot this PC (`systemctl reboot`). Default off.
    pub enabled: bool,
}

/// `[notes]`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotesCfg {
    /// Folder for voice notes.
    pub inbox: String,
}
impl Default for NotesCfg {
    fn default() -> Self {
        Self {
            inbox: "~/Notes/Inbox".into(),
        }
    }
}

/// `[[macro]]`: one entry of the macro deck.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MacroDef {
    /// Id the HomePod refers to.
    pub id: String,
    /// Label shown in logs.
    #[serde(default)]
    pub label: String,
    /// argv, run directly (no shell).
    pub command: Vec<String>,
}

/// `[[repo]]`: one git repository for sync on USB-C plug-in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RepoCfg {
    /// Path of the working tree (`~/` allowed).
    pub path: String,
    /// `git pull --ff-only` when behind (default off).
    #[serde(default)]
    pub auto_pull: bool,
    /// `git push` when ahead (default off).
    #[serde(default)]
    pub auto_push: bool,
}

/// The whole config file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Shared pairing token, sent as a header on every request.
    pub token: Secret,
    /// LAN / Tailscale base URL.
    pub lan_url: String,
    /// USB-C gadget base URL.
    pub usb_url: String,
    /// Seconds between telemetry pushes.
    pub telemetry_interval_secs: u64,
    /// Seconds between link probes.
    pub probe_interval_secs: u64,
    /// Clipboard sync.
    pub clipboard: ClipboardCfg,
    /// Open links sent by the HomePod.
    pub open_url: OpenUrlCfg,
    /// Microphone-in-use watch.
    pub mic_watch: MicWatchCfg,
    /// Screenshot switch.
    pub screenshot: ScreenshotCfg,
    /// Restart switch.
    pub restart: RestartCfg,
    /// Voice note inbox.
    pub notes: NotesCfg,
    /// Monitor bridge.
    pub monitor: MonitorCfg,
    /// Macro deck.
    #[serde(rename = "macro")]
    pub macros: Vec<MacroDef>,
    /// Git repositories.
    #[serde(rename = "repo")]
    pub repos: Vec<RepoCfg>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            token: Secret::default(),
            lan_url: dexa_link::DEFAULT_LAN_URL.into(),
            usb_url: dexa_link::DEFAULT_USB_URL.into(),
            telemetry_interval_secs: 5,
            probe_interval_secs: 5,
            clipboard: ClipboardCfg::default(),
            open_url: OpenUrlCfg::default(),
            mic_watch: MicWatchCfg::default(),
            screenshot: ScreenshotCfg::default(),
            restart: RestartCfg::default(),
            notes: NotesCfg::default(),
            monitor: MonitorCfg::default(),
            macros: Vec::new(),
            repos: Vec::new(),
        }
    }
}

/// Template written on first start (the token must be filled in by the user).
pub const TEMPLATE: &str = r#"# Dexa companion config. Keep this file private (mode 600): it holds the pairing token.

# Pairing token, must equal the one configured on the HomePod.
token = ""
# USB-C link is tried first, then this host (LAN or Tailscale name).
usb_url = "http://10.55.0.1:8080"
lan_url = "http://homepot:8080"
telemetry_interval_secs = 5
probe_interval_secs = 5

[clipboard]
sync = true          # last 20 text entries; secrets are skipped
receive = true       # the HomePod may put text on this clipboard (wl-copy)

[open_url]
enabled = true       # the HomePod may open http/https links here (xdg-open); a notification is shown each time

[mic_watch]
enabled = true       # tell the HomePod when an app records the microphone (call sign)
interval_secs = 4
# ignore = ["pavucontrol", "volume control", "dexa", "wireplumber", "speech-dispatcher", "easyeffects"]

[screenshot]
enabled = true       # active-window screenshot on request (shows a notification)

[restart]
enabled = false      # allow the HomePod to reboot this PC

[notes]
inbox = "~/Notes/Inbox"

[monitor]
night_light_temperature = 4500
# Numbers from `ddcutil detect` (use `display` or `bus`). Unset = brightness refused.
[monitor.outputs.DP-4]        # Samsung Odyssey G65B
# display = 1
[monitor.outputs.HDMI-A-2]    # AOC Q27B35E
# display = 2

# Macro deck: the HomePod can only name an id. Built-ins: lock, audio_switch,
# screenshot_to_qr, restart. A [[macro]] with the same id replaces the built-in.
# [[macro]]
# id = "music_pause"
# label = "Pause music"
# command = ["playerctl", "pause"]

# Git sync when the USB-C link appears.
# [[repo]]
# path = "~/Projects/dexa_homepot"
# auto_pull = false
# auto_push = false
"#;

/// Path of the config file (`DEXA_COMPANION_CONFIG` overrides it).
pub fn config_path() -> PathBuf {
    if let Some(p) = std::env::var_os("DEXA_COMPANION_CONFIG") {
        return PathBuf::from(p);
    }
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("dexa-companion")
        .join("config.toml")
}

/// Expand a leading `~/`.
pub fn expand_tilde(p: &str) -> PathBuf {
    if p == "~" {
        return dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
    }
    if let Some(rest) = p.strip_prefix("~/") {
        return dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(rest);
    }
    PathBuf::from(p)
}

/// Parse a config file's text.
pub fn parse(text: &str) -> Result<Config, String> {
    toml::from_str(text).map_err(|e| e.to_string())
}

/// Load the config; a missing file gives the defaults. Never creates files.
pub fn load(path: &Path) -> Result<Config, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => parse(&text).map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// Write `text` to `path` with mode 600 (directory 700), replacing the file.
pub fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    f.write_all(text.as_bytes())?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
}

/// Create the template config if there is none. Returns true if it was created.
pub fn ensure_template(path: &Path) -> std::io::Result<bool> {
    if path.exists() {
        return Ok(false);
    }
    write_private(path, TEMPLATE)?;
    Ok(true)
}

/// Save a config (used by the settings page). Comments are not preserved.
pub fn save(path: &Path, cfg: &Config) -> Result<(), String> {
    let text = toml::to_string_pretty(cfg).map_err(|e| e.to_string())?;
    write_private(path, &text).map_err(|e| e.to_string())
}

/// Warn text if the file is readable by group/others.
pub fn permission_warning(path: &Path) -> Option<String> {
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(path).ok()?.permissions().mode();
    (mode & 0o077 != 0).then(|| {
        format!(
            "{} is readable by others (mode {:o}); run chmod 600",
            path.display(),
            mode & 0o777
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_parses_and_has_safe_defaults() {
        let c = parse(TEMPLATE).unwrap();
        assert!(!c.restart.enabled);
        assert!(c.macros.is_empty());
        assert!(c.repos.is_empty());
        assert_eq!(c.usb_url, "http://10.55.0.1:8080");
        assert!(c.monitor.outputs.contains_key("DP-4"));
        assert!(c.monitor.outputs.contains_key("HDMI-A-2"));
        assert!(c.open_url.enabled && c.mic_watch.enabled && c.clipboard.receive);
    }

    #[test]
    fn new_switches_can_be_turned_off() {
        let c = parse(
            "[open_url]\nenabled=false\n[mic_watch]\nenabled=false\n[clipboard]\nreceive=false\n",
        )
        .unwrap();
        assert!(
            !c.open_url.enabled && !c.mic_watch.enabled && !c.clipboard.receive && c.clipboard.sync
        );
    }

    #[test]
    fn empty_file_gives_defaults() {
        assert_eq!(parse("").unwrap(), Config::default());
    }

    #[test]
    fn macros_and_repos_parse() {
        let c = parse(
            r#"
[[macro]]
id = "pause"
label = "Pause"
command = ["playerctl", "pause"]
[[repo]]
path = "~/x"
auto_pull = true
"#,
        )
        .unwrap();
        assert_eq!(c.macros[0].command, vec!["playerctl", "pause"]);
        assert!(c.repos[0].auto_pull && !c.repos[0].auto_push);
    }

    #[test]
    fn save_roundtrips() {
        let mut c = Config::default();
        c.token = Secret::new("t");
        c.macros.push(MacroDef {
            id: "a".into(),
            label: "A".into(),
            command: vec!["true".into()],
        });
        c.repos.push(RepoCfg {
            path: "/r".into(),
            auto_pull: false,
            auto_push: true,
        });
        let text = toml::to_string_pretty(&c).unwrap();
        assert_eq!(parse(&text).unwrap(), c);
    }

    #[test]
    fn token_never_in_debug_output() {
        let c = Config {
            token: Secret::new("hunter2-secret"),
            ..Config::default()
        };
        assert!(!format!("{c:?}").contains("hunter2"));
    }

    #[test]
    fn private_file_mode() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("dexa-cfg-test-{}", std::process::id()));
        let p = dir.join("c.toml");
        write_private(&p, "token = \"x\"").unwrap();
        assert_eq!(
            std::fs::metadata(&p).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert!(permission_warning(&p).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
