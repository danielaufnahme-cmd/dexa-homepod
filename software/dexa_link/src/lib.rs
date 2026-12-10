//! Wire protocol between the Dexa HomePod and the PC companion.
//!
//! Types only: no I/O, no async. See `README.md` for the endpoints and the
//! message flow.
//!
//! * PC -> HomePod: [`ToHomepod`] frames, `POST /api/link/event`.
//! * HomePod -> PC: [`ToPc`] frames, one JSON object per line on the long-lived
//!   `GET /api/link/stream` response.
//!
//! Every message travels inside a [`Frame`] that carries the protocol version
//! [`PROTOCOL_VERSION`]. Unknown fields are ignored, so adding an optional
//! field is not a breaking change; adding or changing a variant bumps the
//! version.
//!
//! Version handling: new variants are additive and keep `PROTOCOL_VERSION` at 1.
//! A receiver that does not know a variant logs "malformed frame" and carries
//! on (companion: `ignoring bad frame`; HomePod: answers 400 to that one POST),
//! so old and new builds keep working together; the new feature just does
//! nothing until both sides are updated. Added after 1.0: [`ToHomepod::MicInUse`],
//! [`ToPc::SetClipboard`], [`ToPc::OpenUrl`].

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use serde::{de::DeserializeOwned, Deserialize, Serialize};

/// Current protocol version. Receivers reject frames with a different major.
pub const PROTOCOL_VERSION: u32 = 1;

/// HTTP port the HomePod serves on.
pub const HOMEPOD_PORT: u16 = 8080;
/// Base URL of the USB-C gadget link.
pub const DEFAULT_USB_URL: &str = "http://10.55.0.1:8080";
/// Default LAN / Tailscale base URL.
pub const DEFAULT_LAN_URL: &str = "http://homepot:8080";
/// Header carrying the shared pairing token on every request.
pub const TOKEN_HEADER: &str = "X-Dexa-Token";

/// `GET` -> [`HomepodStatus`] (JSON). Also the reachability probe.
pub const PATH_STATUS: &str = "/api/status";
/// `POST` a [`Frame<ToHomepod>`] as JSON. Answer: `204` (or `200`).
pub const PATH_EVENT: &str = "/api/link/event";
/// `GET`: endless stream of [`Frame<ToPc>`], newline-delimited JSON.
pub const PATH_STREAM: &str = "/api/link/stream";

/// Clipboard history length.
pub const MAX_CLIPBOARD_ENTRIES: usize = 20;
/// One clipboard entry, in bytes (longer entries are not synced).
pub const MAX_CLIPBOARD_ENTRY_BYTES: usize = 4 * 1024;
/// Chat / drop text, in bytes.
pub const MAX_TEXT_BYTES: usize = 8 * 1024;
/// Voice note Markdown, in bytes.
pub const MAX_MARKDOWN_BYTES: usize = 64 * 1024;
/// Screenshot PNG, in raw bytes (before base64).
pub const MAX_SCREENSHOT_PNG_BYTES: usize = 4 * 1024 * 1024;
/// One whole frame on the wire (a base64 screenshot fits), in bytes.
pub const MAX_FRAME_BYTES: usize = 8 * 1024 * 1024;

/// Version envelope around every message.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Frame<T> {
    /// Protocol version of the sender.
    pub v: u32,
    /// The message.
    pub msg: T,
}

impl<T> Frame<T> {
    /// Wrap a message with the current protocol version.
    pub fn new(msg: T) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            msg,
        }
    }
}

/// Errors from [`encode_line`] / [`decode_line`].
#[derive(Debug, Clone, PartialEq)]
pub enum LinkError {
    /// The line is longer than [`MAX_FRAME_BYTES`].
    TooLarge(usize),
    /// Not valid JSON for the expected message type.
    Malformed(String),
    /// The sender speaks another protocol version.
    Version(u32),
}

impl std::fmt::Display for LinkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LinkError::TooLarge(n) => write!(f, "frame too large ({n} bytes)"),
            LinkError::Malformed(e) => write!(f, "malformed frame: {e}"),
            LinkError::Version(v) => write!(f, "unsupported protocol version {v}"),
        }
    }
}

impl std::error::Error for LinkError {}

/// Serialize a frame as one line of JSON (no trailing newline).
pub fn encode_line<T: Serialize>(frame: &Frame<T>) -> Result<String, LinkError> {
    let s = serde_json::to_string(frame).map_err(|e| LinkError::Malformed(e.to_string()))?;
    if s.len() > MAX_FRAME_BYTES {
        return Err(LinkError::TooLarge(s.len()));
    }
    Ok(s)
}

/// Parse one line of JSON into a frame, checking size and version.
pub fn decode_line<T: DeserializeOwned>(line: &str) -> Result<Frame<T>, LinkError> {
    let line = line.trim();
    if line.len() > MAX_FRAME_BYTES {
        return Err(LinkError::TooLarge(line.len()));
    }
    let frame: Frame<T> =
        serde_json::from_str(line).map_err(|e| LinkError::Malformed(e.to_string()))?;
    if frame.v != PROTOCOL_VERSION {
        return Err(LinkError::Version(frame.v));
    }
    Ok(frame)
}

// ---------------------------------------------------------------- status ----

/// Answer of `GET /api/status`. Every field except `protocol` is optional so
/// the HomePod can fill in what it knows.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct HomepodStatus {
    /// Protocol version the HomePod speaks.
    #[serde(default)]
    pub protocol: u32,
    /// Device name, e.g. `homepot`.
    #[serde(default)]
    pub name: Option<String>,
    /// Software version string.
    #[serde(default)]
    pub version: Option<String>,
    /// Battery charge, 0..=100.
    #[serde(default)]
    pub battery_percent: Option<u8>,
    /// True while charging.
    #[serde(default)]
    pub charging: Option<bool>,
    /// Current track, if any.
    #[serde(default)]
    pub now_playing: Option<NowPlaying>,
}

/// Track information shown in the companion status view.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NowPlaying {
    /// Track title.
    pub title: String,
    /// Artist, if known.
    #[serde(default)]
    pub artist: Option<String>,
    /// True while playing, false when paused.
    #[serde(default)]
    pub playing: bool,
}

// ------------------------------------------------------------ PC -> Pod ----

/// What was dropped on the companion's drop box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DropKind {
    /// A web link.
    Link,
    /// Plain text.
    Text,
    /// A file *reference* (path or name on the PC); contents are not sent.
    File,
}

/// One clipboard history entry (text only).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClipEntry {
    /// The text, at most [`MAX_CLIPBOARD_ENTRY_BYTES`].
    pub text: String,
}

/// Sync state of one git repository.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RepoSync {
    /// Repository path as configured on the PC.
    pub path: String,
    /// Current branch (`HEAD` when detached).
    #[serde(default)]
    pub branch: String,
    /// Commits ahead of upstream.
    #[serde(default)]
    pub ahead: u32,
    /// Commits behind upstream.
    #[serde(default)]
    pub behind: u32,
    /// Number of changed / untracked files.
    #[serde(default)]
    pub dirty: u32,
    /// What the companion did: `none`, `pulled`, `pushed` or `pulled+pushed`.
    #[serde(default)]
    pub action: String,
    /// Error text if fetch/pull/push failed.
    #[serde(default)]
    pub error: Option<String>,
}

/// Messages sent by the companion to the HomePod (`POST /api/link/event`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ToHomepod {
    /// Sent once when the companion connects.
    Hello {
        /// Companion version string.
        version: String,
    },
    /// Periodic PC health numbers.
    Telemetry {
        /// CPU temperature in degrees C.
        cpu_temp_c: Option<f32>,
        /// GPU temperature in degrees C.
        gpu_temp_c: Option<f32>,
        /// RAM in use, MiB.
        ram_used_mb: u64,
        /// RAM installed, MiB.
        ram_total_mb: u64,
        /// 1 / 5 / 15 minute load average.
        load: [f32; 3],
        /// GPU memory in use, MiB (0 when unknown; absent from older companions).
        #[serde(default)]
        vram_used_mb: u64,
        /// GPU memory installed, MiB (0 when unknown).
        #[serde(default)]
        vram_total_mb: u64,
    },
    /// A command wrapped with `dexa-companion notify` finished.
    JobDone {
        /// The command line, for display only (arguments joined by spaces).
        command: String,
        /// Exit code (128 + signal when killed by a signal).
        exit_code: i32,
        /// Run time in milliseconds.
        duration_ms: u64,
    },
    /// A chat message typed on the PC.
    Chat {
        /// Message text, at most [`MAX_TEXT_BYTES`].
        text: String,
    },
    /// Something dropped on the companion's drop box.
    Drop {
        /// What it is.
        kind: DropKind,
        /// The link, text or file path/name.
        content: String,
    },
    /// Clipboard history, newest first, at most [`MAX_CLIPBOARD_ENTRIES`].
    Clipboard {
        /// The entries.
        entries: Vec<ClipEntry>,
    },
    /// Result of a [`ToPc::Macro`] request.
    MacroResult {
        /// The macro id that was requested.
        id: String,
        /// True if it ran and exited 0.
        ok: bool,
        /// Short output or error text.
        #[serde(default)]
        message: String,
    },
    /// Result of a [`ToPc::Restart`] request.
    RestartResult {
        /// True if the restart was started.
        ok: bool,
        /// Short explanation, e.g. "restart is disabled in the config".
        #[serde(default)]
        message: String,
    },
    /// Result of a monitor brightness or night-light request.
    ControlResult {
        /// `brightness` or `night_light`.
        what: String,
        /// True on success.
        ok: bool,
        /// Short explanation.
        #[serde(default)]
        message: String,
    },
    /// Answer to a [`ToPc::Screenshot`] request.
    ScreenshotReply {
        /// Echo of the request id.
        request_id: u64,
        /// True if `png_base64` is set.
        ok: bool,
        /// Base64 (standard alphabet) PNG, at most [`MAX_SCREENSHOT_PNG_BYTES`] raw.
        #[serde(default)]
        png_base64: Option<String>,
        /// Error text when `ok` is false.
        #[serde(default)]
        error: Option<String>,
    },
    /// Answer to a [`ToPc::GitSync`] request, also sent on USB-C plug-in.
    GitSyncResult {
        /// Echo of the request id (0 for the automatic run on plug-in).
        request_id: u64,
        /// One entry per configured repository.
        repos: Vec<RepoSync>,
    },
    /// An application on the PC started or stopped capturing the microphone
    /// (a call). Sent on every change and again after a reconnect.
    MicInUse {
        /// True while at least one capture stream is running.
        active: bool,
    },
}

// ------------------------------------------------------------ Pod -> PC ----

/// Messages sent by the HomePod on the long-lived stream.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ToPc {
    /// Keep-alive, sent every ~15 s so dead links are noticed.
    Ping,
    /// A chat message typed on the HomePod.
    Chat {
        /// Message text.
        text: String,
    },
    /// Run a macro defined in the PC's own config. The HomePod can only name
    /// an id; it can never send a command line.
    Macro {
        /// Macro id, e.g. `lock`.
        id: String,
    },
    /// Restart the PC. Refused unless enabled in the PC config.
    Restart,
    /// Set the brightness of one monitor.
    Brightness {
        /// Output name, e.g. `DP-4`.
        output: String,
        /// 0..=100.
        percent: u8,
    },
    /// Night light (gammastep) on or off.
    NightLight {
        /// Switch on or off.
        on: bool,
        /// Colour temperature in Kelvin (used when `on`).
        #[serde(default = "default_night_temp")]
        temperature: u32,
    },
    /// Take a screenshot of the active window.
    Screenshot {
        /// Id echoed in the reply.
        request_id: u64,
    },
    /// A dictated note, to be filed in the inbox folder.
    VoiceNote {
        /// Note text in Markdown.
        markdown: String,
        /// Creation time, ISO-8601 (`2026-12-09T10:15:00Z`).
        created: String,
    },
    /// Fetch / status (and optional pull/push) of the configured repositories.
    GitSync {
        /// Id echoed in the reply.
        request_id: u64,
    },
    /// Knob turned: signed number of detents (positive = clockwise).
    Wheel {
        /// Detents since the last event.
        delta: i32,
    },
    /// HomePod volume changed.
    Volume {
        /// 0..=100.
        percent: u8,
    },
    /// Put text on the PC clipboard (`wl-copy`, text on stdin). Refused unless
    /// enabled in the PC config.
    SetClipboard {
        /// The text, at most [`MAX_CLIPBOARD_ENTRY_BYTES`].
        text: String,
    },
    /// Open a web link on the PC (`xdg-open`). Only `http://` and `https://`
    /// are accepted; the PC shows a notification every time.
    OpenUrl {
        /// The link, at most [`MAX_URL_BYTES`].
        url: String,
    },
}

/// A link to open on the PC, in bytes.
pub const MAX_URL_BYTES: usize = 2048;

/// Is `url` safe to hand to `xdg-open`? Only `http`/`https` with a host, no
/// whitespace or control characters, at most [`MAX_URL_BYTES`]. Used by both
/// sides (the HomePod before sending, the PC before running).
pub fn valid_open_url(url: &str) -> bool {
    if url.is_empty()
        || url.len() > MAX_URL_BYTES
        || url.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return false;
    }
    let lower = url.to_ascii_lowercase();
    let rest = if let Some(r) = lower.strip_prefix("https://") {
        r
    } else if let Some(r) = lower.strip_prefix("http://") {
        r
    } else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    !host.is_empty() && !host.starts_with('-') && !host.starts_with('@') && !host.starts_with(':')
}

fn default_night_temp() -> u32 {
    4500
}

// --------------------------------------------------------------- helpers ----

/// Encode PNG bytes as base64, refusing anything over [`MAX_SCREENSHOT_PNG_BYTES`].
pub fn encode_png(png: &[u8]) -> Result<String, LinkError> {
    if png.len() > MAX_SCREENSHOT_PNG_BYTES {
        return Err(LinkError::TooLarge(png.len()));
    }
    Ok(B64.encode(png))
}

/// Decode a base64 screenshot, refusing anything over the cap.
pub fn decode_png(b64: &str) -> Result<Vec<u8>, LinkError> {
    if b64.len() > MAX_SCREENSHOT_PNG_BYTES / 3 * 4 + 8 {
        return Err(LinkError::TooLarge(b64.len()));
    }
    B64.decode(b64)
        .map_err(|e| LinkError::Malformed(e.to_string()))
}

/// Keep at most [`MAX_CLIPBOARD_ENTRIES`] entries, drop entries over the size
/// cap and empty ones. Order (newest first) is preserved.
pub fn cap_clipboard(entries: Vec<ClipEntry>) -> Vec<ClipEntry> {
    entries
        .into_iter()
        .filter(|e| !e.text.trim().is_empty() && e.text.len() <= MAX_CLIPBOARD_ENTRY_BYTES)
        .take(MAX_CLIPBOARD_ENTRIES)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip_pc<T>(msg: T)
    where
        T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug + Clone,
    {
        let line = encode_line(&Frame::new(msg.clone())).unwrap();
        assert!(!line.contains('\n'));
        let back: Frame<T> = decode_line(&line).unwrap();
        assert_eq!(back.msg, msg);
        assert_eq!(back.v, PROTOCOL_VERSION);
    }

    #[test]
    fn every_to_homepod_message_roundtrips() {
        roundtrip_pc(ToHomepod::Hello {
            version: "0.1.0".into(),
        });
        roundtrip_pc(ToHomepod::Telemetry {
            cpu_temp_c: Some(51.5),
            gpu_temp_c: None,
            ram_used_mb: 9000,
            ram_total_mb: 32000,
            load: [0.5, 0.4, 0.3],
            vram_used_mb: 4096,
            vram_total_mb: 16384,
        });
        roundtrip_pc(ToHomepod::JobDone {
            command: "make".into(),
            exit_code: 2,
            duration_ms: 1234,
        });
        roundtrip_pc(ToHomepod::Chat {
            text: "hi \"there\"\nline2".into(),
        });
        roundtrip_pc(ToHomepod::Drop {
            kind: DropKind::Link,
            content: "https://x.y".into(),
        });
        roundtrip_pc(ToHomepod::Clipboard {
            entries: vec![ClipEntry { text: "a".into() }],
        });
        roundtrip_pc(ToHomepod::MacroResult {
            id: "lock".into(),
            ok: true,
            message: String::new(),
        });
        roundtrip_pc(ToHomepod::RestartResult {
            ok: false,
            message: "disabled".into(),
        });
        roundtrip_pc(ToHomepod::ControlResult {
            what: "brightness".into(),
            ok: true,
            message: "".into(),
        });
        roundtrip_pc(ToHomepod::ScreenshotReply {
            request_id: 7,
            ok: true,
            png_base64: Some(encode_png(&[1, 2, 3]).unwrap()),
            error: None,
        });
        roundtrip_pc(ToHomepod::MicInUse { active: true });
        roundtrip_pc(ToHomepod::MicInUse { active: false });
        roundtrip_pc(ToHomepod::GitSyncResult {
            request_id: 0,
            repos: vec![RepoSync {
                path: "/home/a/b".into(),
                branch: "main".into(),
                ahead: 1,
                behind: 2,
                dirty: 3,
                action: "none".into(),
                error: None,
            }],
        });
    }

    #[test]
    fn every_to_pc_message_roundtrips() {
        roundtrip_pc(ToPc::Ping);
        roundtrip_pc(ToPc::Chat {
            text: "hallo".into(),
        });
        roundtrip_pc(ToPc::Macro { id: "lock".into() });
        roundtrip_pc(ToPc::Restart);
        roundtrip_pc(ToPc::Brightness {
            output: "DP-4".into(),
            percent: 40,
        });
        roundtrip_pc(ToPc::NightLight {
            on: true,
            temperature: 3700,
        });
        roundtrip_pc(ToPc::Screenshot { request_id: 9 });
        roundtrip_pc(ToPc::VoiceNote {
            markdown: "# Idee".into(),
            created: "2026-12-09T10:15:00Z".into(),
        });
        roundtrip_pc(ToPc::GitSync { request_id: 3 });
        roundtrip_pc(ToPc::Wheel { delta: -3 });
        roundtrip_pc(ToPc::Volume { percent: 55 });
        roundtrip_pc(ToPc::SetClipboard {
            text: "line1\nline2 \"q\"".into(),
        });
        roundtrip_pc(ToPc::OpenUrl {
            url: "https://example.org/a?b=c".into(),
        });
    }

    #[test]
    fn wire_format_is_stable() {
        let line = encode_line(&Frame::new(ToPc::Brightness {
            output: "DP-4".into(),
            percent: 30,
        }))
        .unwrap();
        assert_eq!(
            line,
            r#"{"v":1,"msg":{"type":"brightness","output":"DP-4","percent":30}}"#
        );
        let m: Frame<ToPc> = decode_line(r#"{"v":1,"msg":{"type":"ping"}}"#).unwrap();
        assert_eq!(m.msg, ToPc::Ping);
    }

    #[test]
    fn night_light_temperature_has_default() {
        let m: Frame<ToPc> =
            decode_line(r#"{"v":1,"msg":{"type":"night_light","on":true}}"#).unwrap();
        assert_eq!(
            m.msg,
            ToPc::NightLight {
                on: true,
                temperature: 4500
            }
        );
    }

    #[test]
    fn wrong_version_and_garbage_are_rejected() {
        assert_eq!(
            decode_line::<ToPc>(r#"{"v":2,"msg":{"type":"ping"}}"#).unwrap_err(),
            LinkError::Version(2)
        );
        assert!(matches!(
            decode_line::<ToPc>("not json"),
            Err(LinkError::Malformed(_))
        ));
        assert!(matches!(
            decode_line::<ToPc>(r#"{"v":1,"msg":{"type":"run_shell","cmd":"x"}}"#),
            Err(LinkError::Malformed(_))
        ));
    }

    #[test]
    fn new_variants_have_a_stable_wire_format_and_old_builds_reject_them_cleanly() {
        let l = encode_line(&Frame::new(ToHomepod::MicInUse { active: true })).unwrap();
        assert_eq!(l, r#"{"v":1,"msg":{"type":"mic_in_use","active":true}}"#);
        let l = encode_line(&Frame::new(ToPc::OpenUrl {
            url: "https://a.b".into(),
        }))
        .unwrap();
        assert_eq!(
            l,
            r#"{"v":1,"msg":{"type":"open_url","url":"https://a.b"}}"#
        );
        let l = encode_line(&Frame::new(ToPc::SetClipboard { text: "x".into() })).unwrap();
        assert_eq!(l, r#"{"v":1,"msg":{"type":"set_clipboard","text":"x"}}"#);
        // The protocol version did not change, and every older message still parses.
        assert_eq!(PROTOCOL_VERSION, 1);
        assert!(
            decode_line::<ToHomepod>(r#"{"v":1,"msg":{"type":"hello","version":"0.1"}}"#).is_ok()
        );
        // A build that predates a variant sees an unknown type: a clean Malformed error, no panic.
        assert!(matches!(
            decode_line::<ToPc>(r#"{"v":1,"msg":{"type":"open_url_v9","url":"x"}}"#),
            Err(LinkError::Malformed(_))
        ));
    }

    #[test]
    fn open_url_validation() {
        for ok in [
            "http://a.b",
            "https://example.org/x?y=1#z",
            "HTTPS://Example.org",
            "http://10.0.0.1:8080/",
        ] {
            assert!(valid_open_url(ok), "{ok}");
        }
        for bad in [
            "",
            "ftp://a.b",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "xdg-open://x",
            "https://",
            "https:///x",
            "http://a b",
            "https://a.b/\nx",
            "-oFoo",
            "--version",
            "https://@evil",
            "mailto:a@b.c",
            "//a.b",
            "https://a.b/\u{7}",
        ] {
            assert!(!valid_open_url(bad), "{bad:?}");
        }
        assert!(!valid_open_url(&format!(
            "https://a.b/{}",
            "x".repeat(MAX_URL_BYTES)
        )));
    }

    #[test]
    fn oversize_frames_are_rejected() {
        let big = "x".repeat(MAX_FRAME_BYTES + 1);
        assert!(matches!(
            decode_line::<ToPc>(&big),
            Err(LinkError::TooLarge(_))
        ));
    }

    #[test]
    fn png_cap_and_base64() {
        assert_eq!(
            decode_png(&encode_png(b"\x89PNG").unwrap()).unwrap(),
            b"\x89PNG"
        );
        let too_big = vec![0u8; MAX_SCREENSHOT_PNG_BYTES + 1];
        assert!(matches!(encode_png(&too_big), Err(LinkError::TooLarge(_))));
        assert!(decode_png("!!!").is_err());
    }

    #[test]
    fn clipboard_is_capped() {
        let mut v: Vec<ClipEntry> = (0..30)
            .map(|i| ClipEntry {
                text: format!("e{i}"),
            })
            .collect();
        v.insert(
            0,
            ClipEntry {
                text: "x".repeat(MAX_CLIPBOARD_ENTRY_BYTES + 1),
            },
        );
        v.insert(1, ClipEntry { text: "  ".into() });
        let c = cap_clipboard(v);
        assert_eq!(c.len(), MAX_CLIPBOARD_ENTRIES);
        assert_eq!(c[0].text, "e0");
    }

    #[test]
    fn status_tolerates_missing_and_extra_fields() {
        let s: HomepodStatus = serde_json::from_str(r#"{"protocol":1,"future":true}"#).unwrap();
        assert_eq!(s.protocol, 1);
        assert!(s.battery_percent.is_none());
        let s: HomepodStatus = serde_json::from_str(
            r#"{"protocol":1,"battery_percent":80,"charging":true,"now_playing":{"title":"T","playing":true}}"#,
        )
        .unwrap();
        assert_eq!(s.now_playing.unwrap().title, "T");
    }
}
