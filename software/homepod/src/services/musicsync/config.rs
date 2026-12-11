//! Settings of the music library and of the optional Subsonic / WebDAV servers.

use super::*;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct MusicLibConfig {
    /// "" = `<data_dir>/music`.
    pub library_dir: String,
    /// Size budget in GB for songs that are not pinned (0 = no limit).
    pub library_budget_gb: f64,
    /// Save every played song.
    pub auto_cache: bool,
}

impl Default for MusicLibConfig {
    fn default() -> Self {
        Self {
            library_dir: String::new(),
            library_budget_gb: 20.0,
            auto_cache: true,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct MusicServerConfig {
    /// "" (off) | "subsonic" | "webdav" | "rsync"
    pub kind: String,
    /// subsonic/webdav: base URL. rsync: `user@host:/path/to/music/`.
    pub url: String,
    pub user: String,
    /// Keep synced songs pinned (never evicted).
    pub pin_synced: bool,
    /// Sync by itself every N hours (0 = only when asked).
    pub sync_hours: u32,
}

impl Default for MusicServerConfig {
    fn default() -> Self {
        Self {
            kind: String::new(),
            url: String::new(),
            user: String::new(),
            pin_synced: true,
            sync_hours: 0,
        }
    }
}
