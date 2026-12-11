//! Library data: entries, download queue, stored state and the info shown on screen.

use super::*;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LibEntry {
    #[serde(flatten)]
    pub track: Track,
    /// File name inside the library folder (may contain a sub folder for rsync'd music).
    pub file: String,
    pub bytes: u64,
    pub pinned: bool,
    /// Unix seconds.
    pub last_played: i64,
    pub added: i64,
    /// "played" | "pinned" | "subsonic" | "rsync"
    pub source: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DlState {
    Queued,
    Downloading,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QueueItem {
    pub track: Track,
    pub state: DlState,
    pub tries: u32,
    pub pin: bool,
    /// "yt" | "subsonic"
    pub source: String,
    /// Subsonic song id (when `source == "subsonic"`).
    #[serde(default)]
    pub server_id: String,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub error: String,
    /// Unix seconds before which the item waits (retry back-off).
    pub not_before: i64,
}

impl QueueItem {
    pub fn new(track: Track, pin: bool, source: &str, server_id: &str, bytes_total: u64) -> Self {
        Self {
            track,
            state: DlState::Queued,
            tries: 0,
            pin,
            source: source.into(),
            server_id: server_id.into(),
            bytes_done: 0,
            bytes_total,
            error: String::new(),
            not_before: 0,
        }
    }
    pub fn start(&mut self) {
        self.state = DlState::Downloading;
        self.error.clear();
    }
    pub fn progress(&mut self, done: u64, total: u64) {
        self.bytes_done = done;
        if total > 0 {
            self.bytes_total = total;
        }
    }
    /// A failed try: wait 30 s, 2 min, ... and queue again, or give up after `MAX_TRIES`.
    pub fn fail(&mut self, error: &str, now: i64) {
        self.tries += 1;
        self.error = error.chars().take(200).collect();
        if self.tries >= MAX_TRIES {
            self.state = DlState::Failed;
        } else {
            self.state = DlState::Queued;
            self.not_before = now + 30 * 4i64.pow(self.tries - 1);
        }
    }
    /// The user asked again.
    pub fn retry(&mut self) {
        if self.state == DlState::Failed {
            self.state = DlState::Queued;
            self.tries = 0;
            self.not_before = 0;
            self.error.clear();
        }
    }
    pub fn due(&self, now: i64) -> bool {
        self.state == DlState::Queued && self.not_before <= now
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Store {
    pub(super) entries: Vec<LibEntry>,
    pub(super) queue: Vec<QueueItem>,
    pub(super) pinned_playlists: Vec<String>,
}

/// What the screen and the panel show.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LibraryInfo {
    pub tracks: u32,
    pub pinned: u32,
    pub bytes: u64,
    /// 0 = no limit.
    pub budget_bytes: u64,
    pub free_bytes: u64,
    pub queued: u32,
    pub downloading: String,
    pub failed: u32,
    /// Progress of the download running now, 0..=1 (0 when unknown).
    pub progress: f32,
    /// "off" | "idle" | "syncing" | "error: ..." | "not implemented"
    pub server: String,
    pub server_kind: String,
    pub last_sync: String,
    pub dir: String,
}
