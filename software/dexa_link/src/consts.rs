//! Protocol constants: version, ports, paths and size limits shared by both sides.

#[cfg(doc)]
use crate::{Frame, HomepodStatus, ToHomepod, ToPc};

/// Current protocol version. Receivers reject frames with a different major.
pub const PROTOCOL_VERSION: u32 = 1;

/// HTTP port the HomePod serves on.
pub const HOMEPOD_PORT: u16 = 8080;
/// Base URL of the USB-C gadget link.
pub const DEFAULT_USB_URL: &str = "http://10.55.0.1:8080";
/// Default LAN / Tailscale base URL.
pub const DEFAULT_LAN_URL: &str = "http://homepod:8080";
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

/// A link to open on the PC, in bytes.
pub const MAX_URL_BYTES: usize = 2048;
