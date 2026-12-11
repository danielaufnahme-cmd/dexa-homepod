//! Messages the companion sends to the HomePod (`POST /api/link/event`).

use serde::{Deserialize, Serialize};

#[cfg(doc)]
use crate::ToPc;

use crate::status::{ClipEntry, DropKind, RepoSync};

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
        /// Message text, at most [`MAX_TEXT_BYTES`](crate::MAX_TEXT_BYTES).
        text: String,
    },
    /// Something dropped on the companion's drop box.
    Drop {
        /// What it is.
        kind: DropKind,
        /// The link, text or file path/name.
        content: String,
    },
    /// Clipboard history, newest first, at most [`MAX_CLIPBOARD_ENTRIES`](crate::MAX_CLIPBOARD_ENTRIES).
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
        /// Base64 (standard alphabet) PNG, at most [`MAX_SCREENSHOT_PNG_BYTES`](crate::MAX_SCREENSHOT_PNG_BYTES) raw.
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
