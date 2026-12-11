//! Validation and encoding helpers: open-URL check, screenshot base64, clipboard capping.

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;

use crate::consts::{
    MAX_CLIPBOARD_ENTRIES, MAX_CLIPBOARD_ENTRY_BYTES, MAX_SCREENSHOT_PNG_BYTES, MAX_URL_BYTES,
};
use crate::frame::LinkError;
use crate::status::ClipEntry;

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
