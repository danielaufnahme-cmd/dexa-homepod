//! The version envelope around every message, its error type and the line codec.

use serde::{de::DeserializeOwned, Deserialize, Serialize};

use crate::consts::{MAX_FRAME_BYTES, PROTOCOL_VERSION};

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
