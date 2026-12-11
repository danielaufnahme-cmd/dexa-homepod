//! Messages the HomePod pushes to the companion on the long-lived stream.

use serde::{Deserialize, Serialize};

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
        /// The text, at most [`MAX_CLIPBOARD_ENTRY_BYTES`](crate::MAX_CLIPBOARD_ENTRY_BYTES).
        text: String,
    },
    /// Open a web link on the PC (`xdg-open`). Only `http://` and `https://`
    /// are accepted; the PC shows a notification every time.
    OpenUrl {
        /// The link, at most [`MAX_URL_BYTES`](crate::MAX_URL_BYTES).
        url: String,
    },
}

fn default_night_temp() -> u32 {
    4500
}
