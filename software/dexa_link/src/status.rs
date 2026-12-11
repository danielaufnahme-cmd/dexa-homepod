//! Plain data types the HomePod reports to the companion (status, clipboard, repo sync).

use serde::{Deserialize, Serialize};

/// Answer of `GET /api/status`. Every field except `protocol` is optional so
/// the HomePod can fill in what it knows.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct HomepodStatus {
    /// Protocol version the HomePod speaks.
    #[serde(default)]
    pub protocol: u32,
    /// Device name, e.g. `homepod`.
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
    /// The text, at most [`MAX_CLIPBOARD_ENTRY_BYTES`](crate::MAX_CLIPBOARD_ENTRY_BYTES).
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
