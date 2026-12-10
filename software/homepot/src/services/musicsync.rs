//! Music library on the NVMe: every played song is saved, pinned songs stay, a personal music server can be synced.
//!
//! - Files live in `[music] library_dir` (default `<data_dir>/music`); the index is `<data_dir>/state/library.json`.
//! - Every song that is played is queued for download (`auto_cache`), within a size budget. When the library is
//!   over budget the least recently played songs go first. Pinned songs are never evicted.
//! - Pins (`pin`, `pin_playlist`) and the downloads queue: one worker, progress, 3 tries with a growing wait, manual retry.
//! - `[music_server]` sync: Subsonic / Navidrome (REST, token auth), rsync over ssh, WebDAV (PROPFIND listing, new or changed files only,
//!   atomic writes into `<library>/server`, nothing local is ever deleted).
//! - Playback uses the library first (`find_local`), so a downloaded song plays with no internet.
//!
//! Idles without the NVMe, a music server or network: nothing is created until something is played or pinned.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use anyhow::{Context, Result};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::bus::{Command, Event, Track};
use crate::services::ServiceState;

const AUDIO_EXT: [&str; 8] = ["mp3", "m4a", "flac", "ogg", "opus", "wav", "aac", "webm"];
const MAX_TRIES: u32 = 3;
const MIN_FREE_BYTES: u64 = 500 * 1024 * 1024;

// ------------------------------------------------------------------ config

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

// ------------------------------------------------------------------ data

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
struct Store {
    entries: Vec<LibEntry>,
    queue: Vec<QueueItem>,
    pinned_playlists: Vec<String>,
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

// ------------------------------------------------------------------ pure helpers

/// A file name that cannot leave its folder: no separators, no control characters, no leading dot.
pub fn safe_name(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_control()
                || matches!(
                    c,
                    '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\0'
                )
            {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_start_matches('.').trim();
    let mut out: String = trimmed.chars().take(110).collect();
    if out.is_empty() {
        out = "track".into();
    }
    out
}

/// "Artist - Title [id].ext", safe.
pub fn track_file_name(t: &Track, ext: &str) -> String {
    let ext = if AUDIO_EXT.contains(&ext) { ext } else { "m4a" };
    let base = if t.artist.trim().is_empty() {
        t.title.clone()
    } else {
        format!("{} - {}", t.artist, t.title)
    };
    format!(
        "{} [{}].{ext}",
        safe_name(&base),
        safe_name(&t.id).replace(' ', "_")
    )
}

/// True when `rel` is a relative path of plain names only (no `..`, no root, no drive).
pub fn is_safe_rel(rel: &str) -> bool {
    use std::path::Component;
    !rel.is_empty()
        && Path::new(rel)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvictView {
    pub id: String,
    pub bytes: u64,
    pub pinned: bool,
    pub last_played: i64,
}

/// Which songs to delete so that `used + incoming <= budget`. Least recently played first; pinned and
/// `protect`ed (playing now) songs are never chosen. `fits` is false when that is not possible.
pub fn plan_eviction(
    entries: &[EvictView],
    budget: u64,
    incoming: u64,
    protect: &[String],
) -> (Vec<String>, bool) {
    if budget == 0 {
        return (vec![], true);
    }
    // The budget is for what can be evicted: pinned songs do not count against it.
    let mut used: u64 = entries
        .iter()
        .filter(|e| !e.pinned)
        .map(|e| e.bytes)
        .sum::<u64>()
        + incoming;
    let mut candidates: Vec<&EvictView> = entries
        .iter()
        .filter(|e| !e.pinned && !protect.contains(&e.id))
        .collect();
    candidates.sort_by_key(|e| (e.last_played, e.id.clone()));
    let mut out = Vec::new();
    for c in candidates {
        if used <= budget {
            break;
        }
        used = used.saturating_sub(c.bytes);
        out.push(c.id.clone());
    }
    (out, used <= budget)
}

// ---- MD5 (Subsonic token auth needs it: token = md5(password + salt)).

pub fn md5_hex(data: &[u8]) -> String {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
        15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    let k: Vec<u32> = (0..64)
        .map(|i| ((i as f64 + 1.0).sin().abs() * 4294967296.0) as u32)
        .collect();
    let (mut a0, mut b0, mut c0, mut d0) =
        (0x67452301u32, 0xefcdab89u32, 0x98badcfeu32, 0x10325476u32);
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&((data.len() as u64).wrapping_mul(8)).to_le_bytes());
    for chunk in msg.chunks(64) {
        let m: Vec<u32> = chunk
            .chunks(4)
            .map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]]))
            .collect();
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = match i / 16 {
                0 => ((b & c) | (!b & d), i),
                1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                2 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let f2 = f.wrapping_add(a).wrapping_add(k[i]).wrapping_add(m[g]);
            a = d;
            d = c;
            c = b;
            b = b.wrapping_add(f2.rotate_left(S[i]));
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }
    [a0, b0, c0, d0]
        .iter()
        .flat_map(|w| w.to_le_bytes())
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The auth query of a Subsonic call: `u`, `t = md5(password + salt)`, `s`, API version, client, JSON.
pub fn subsonic_auth(user: &str, password: &str, salt: &str) -> Vec<(String, String)> {
    vec![
        ("u".into(), user.into()),
        ("t".into(), md5_hex(format!("{password}{salt}").as_bytes())),
        ("s".into(), salt.into()),
        ("v".into(), "1.16.1".into()),
        ("c".into(), "homepot".into()),
        ("f".into(), "json".into()),
    ]
}

#[derive(Debug, Clone, PartialEq)]
pub struct ServerSong {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_s: f64,
    pub bytes: u64,
    pub suffix: String,
}

fn subsonic_ok(v: &Value) -> Result<&Value> {
    let r = &v["subsonic-response"];
    if r["status"] == "ok" {
        Ok(r)
    } else {
        anyhow::bail!(
            "{}",
            r["error"]["message"]
                .as_str()
                .unwrap_or("the server refused the request")
        )
    }
}

/// `getAlbumList2` answer -> album ids.
pub fn parse_album_list(v: &Value) -> Result<Vec<String>> {
    let r = subsonic_ok(v)?;
    Ok(r["albumList2"]["album"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x["id"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default())
}

/// `getAlbum` answer -> songs.
pub fn parse_album(v: &Value) -> Result<Vec<ServerSong>> {
    let r = subsonic_ok(v)?;
    let s = |x: &Value, k: &str| x[k].as_str().unwrap_or("").to_owned();
    Ok(r["album"]["song"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|x| !x["isDir"].as_bool().unwrap_or(false) && x["id"].as_str().is_some())
                .map(|x| ServerSong {
                    id: s(x, "id"),
                    title: s(x, "title"),
                    artist: s(x, "artist"),
                    album: s(x, "album"),
                    duration_s: x["duration"].as_f64().unwrap_or(0.0),
                    bytes: x["size"].as_u64().unwrap_or(0),
                    suffix: s(x, "suffix"),
                })
                .collect()
        })
        .unwrap_or_default())
}

/// rsync over ssh, no shell, no password prompt. `None` when the remote is not `[user@]host:path`.
pub fn rsync_argv(remote: &str, dest: &Path) -> Option<Vec<String>> {
    let r = remote.trim();
    let (host, path) = r.split_once(':')?;
    let ok_host = !host.is_empty()
        && !host.starts_with('-')
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '@' | '.' | '-' | '_'));
    if !ok_host || path.is_empty() || r.contains('\n') {
        return None;
    }
    let src = if r.ends_with('/') {
        r.to_owned()
    } else {
        format!("{r}/")
    };
    let mut dest_s = dest.to_string_lossy().into_owned();
    if !dest_s.ends_with('/') {
        dest_s.push('/');
    }
    let mut v: Vec<String> = [
        "rsync",
        "-rt",
        "--partial",
        "--partial-dir=.rsync-partial",
        "--timeout=60",
        "--safe-links",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    for ext in AUDIO_EXT {
        v.push(format!("--include=*.{ext}"));
    }
    v.extend(
        ["--include=*/", "--exclude=*"]
            .iter()
            .map(|s| s.to_string()),
    );
    v.push("-e".into());
    v.push("ssh -o BatchMode=yes -o ConnectTimeout=15".into());
    v.push("--".into());
    v.push(src);
    v.push(dest_s);
    Some(v)
}

/// "Artist - Title.mp3" or "Title.mp3" -> (artist, title).
pub fn split_file_title(stem: &str) -> (String, String) {
    let stem = stem.rsplit_once(" [").map(|(a, _)| a).unwrap_or(stem);
    match stem.split_once(" - ") {
        Some((a, t)) => (a.trim().to_owned(), t.trim().to_owned()),
        None => (String::new(), stem.trim().to_owned()),
    }
}

fn unix_now() -> i64 {
    chrono::Utc::now().timestamp()
}

fn free_bytes(dir: &Path) -> u64 {
    let mut p = dir;
    while !p.exists() {
        match p.parent() {
            Some(x) => p = x,
            None => return u64::MAX,
        }
    }
    let Ok(c) = std::ffi::CString::new(p.to_string_lossy().as_bytes()) else {
        return u64::MAX;
    };
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } == 0 {
        (s.f_bavail as u64).saturating_mul(s.f_frsize as u64)
    } else {
        u64::MAX
    }
}

// ------------------------------------------------------------------ service

pub struct Library {
    dir: PathBuf,
    store_path: PathBuf,
    budget: u64,
    auto_cache: bool,
    server: MusicServerConfig,
    store: Mutex<Store>,
    current: Mutex<Option<String>>,
    server_status: Mutex<(String, String)>,
    /// A sync (or other long job) is running; one at a time.
    busy: std::sync::atomic::AtomicBool,
    wake: tokio::sync::Notify,
    http: reqwest::Client,
}

static GLOBAL: OnceLock<Arc<Library>> = OnceLock::new();

pub fn global() -> Option<Arc<Library>> {
    GLOBAL.get().cloned()
}

/// The library file of a song, if it is on the disk (the music player calls this before it asks the network).
pub fn find_local(id: &str) -> Option<PathBuf> {
    global()?.find(id)
}

/// A song started playing: remember when, and save it when it is not saved yet.
pub fn note_played(track: &Track) {
    if let Some(l) = global() {
        l.note_played(track);
    }
}

impl Library {
    pub fn new_in(data_dir: &Path, cfg: &MusicLibConfig, server: MusicServerConfig) -> Self {
        let dir = if cfg.library_dir.trim().is_empty() {
            data_dir.join("music")
        } else {
            PathBuf::from(cfg.library_dir.trim())
        };
        let store_path = data_dir.join("state").join("library.json");
        let mut store: Store = std::fs::read_to_string(&store_path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        // An entry only counts while its file is really there; a download that was running starts over.
        store
            .entries
            .retain(|e| is_safe_rel(&e.file) && dir.join(&e.file).is_file());
        for q in &mut store.queue {
            if q.state == DlState::Downloading {
                q.state = DlState::Queued;
            }
        }
        let budget = (cfg.library_budget_gb.max(0.0) * 1e9) as u64;
        let status = if server.kind.is_empty() {
            "off".to_owned()
        } else {
            "idle".to_owned()
        };
        let kind = server.kind.clone();
        Self {
            dir,
            store_path,
            budget,
            auto_cache: cfg.auto_cache,
            server,
            store: Mutex::new(store),
            current: Mutex::new(None),
            server_status: Mutex::new((status, kind)),
            busy: Default::default(),
            wake: tokio::sync::Notify::new(),
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(60))
                .build()
                .unwrap_or_default(),
        }
    }

    fn persist(&self, s: &Store) {
        let _ = std::fs::create_dir_all(self.store_path.parent().unwrap_or(Path::new(".")));
        let tmp = self.store_path.with_extension("json.tmp");
        if let Ok(json) = serde_json::to_vec(s) {
            if std::fs::write(&tmp, json).is_ok() {
                let _ = std::fs::rename(&tmp, &self.store_path);
            }
        }
    }

    #[cfg(test)]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn find(&self, id: &str) -> Option<PathBuf> {
        let s = self.store.lock().unwrap();
        let e = s.entries.iter().find(|e| e.track.id == id)?;
        let p = self.dir.join(&e.file);
        p.is_file().then_some(p)
    }

    pub fn tracks(&self) -> Vec<LibEntry> {
        self.store.lock().unwrap().entries.clone()
    }

    pub fn queue(&self) -> Vec<QueueItem> {
        self.store.lock().unwrap().queue.clone()
    }

    pub fn pinned_playlists(&self) -> Vec<String> {
        self.store.lock().unwrap().pinned_playlists.clone()
    }

    /// Library songs that match every word of `query` ("" = all).
    pub fn search(&self, query: &str) -> Vec<Track> {
        let words: Vec<String> = query
            .to_lowercase()
            .split_whitespace()
            .map(str::to_owned)
            .collect();
        self.store
            .lock()
            .unwrap()
            .entries
            .iter()
            .filter(|e| {
                let hay = format!("{} {} {}", e.track.title, e.track.artist, e.track.album)
                    .to_lowercase();
                words.iter().all(|w| hay.contains(w))
            })
            .map(|e| e.track.clone())
            .collect()
    }

    pub fn info(&self) -> LibraryInfo {
        let s = self.store.lock().unwrap();
        let cur = s.queue.iter().find(|q| q.state == DlState::Downloading);
        let (server, kind) = self.server_status.lock().unwrap().clone();
        LibraryInfo {
            tracks: s.entries.len() as u32,
            pinned: s.entries.iter().filter(|e| e.pinned).count() as u32,
            bytes: s.entries.iter().map(|e| e.bytes).sum(),
            budget_bytes: self.budget,
            free_bytes: free_bytes(&self.dir),
            queued: s
                .queue
                .iter()
                .filter(|q| q.state == DlState::Queued)
                .count() as u32,
            downloading: cur.map(|q| q.track.title.clone()).unwrap_or_default(),
            failed: s
                .queue
                .iter()
                .filter(|q| q.state == DlState::Failed)
                .count() as u32,
            progress: cur
                .filter(|q| q.bytes_total > 0)
                .map(|q| (q.bytes_done as f32 / q.bytes_total as f32).clamp(0.0, 1.0))
                .unwrap_or(0.0),
            server,
            server_kind: kind,
            last_sync: crate::config::load_state::<SyncState>("music_sync").last,
            dir: self.dir.to_string_lossy().into_owned(),
        }
    }

    fn set_server(&self, status: &str) {
        self.server_status.lock().unwrap().0 = status.to_owned();
    }

    fn mark_changed(&self, bus: &crate::bus::Bus) {
        bus.emit(Event::LibraryState(self.info()));
    }

    /// Queue a download. Already saved or already queued songs only get pinned when asked.
    pub fn enqueue(
        &self,
        track: Track,
        pin: bool,
        source: &str,
        server_id: &str,
        bytes_total: u64,
    ) -> bool {
        if track.id.is_empty() || track.id.starts_with("sleep:") {
            return false;
        }
        let mut s = self.store.lock().unwrap();
        if let Some(e) = s.entries.iter_mut().find(|e| e.track.id == track.id) {
            if pin && !e.pinned {
                e.pinned = true;
                self.persist(&s);
            }
            return false;
        }
        if let Some(q) = s.queue.iter_mut().find(|q| q.track.id == track.id) {
            q.pin |= pin;
            self.persist(&s);
            return false;
        }
        s.queue
            .push(QueueItem::new(track, pin, source, server_id, bytes_total));
        self.persist(&s);
        drop(s);
        self.wake.notify_one();
        true
    }

    pub fn note_played(&self, track: &Track) {
        if track.id.starts_with("sleep:") || track.id.is_empty() {
            return;
        }
        *self.current.lock().unwrap() = Some(track.id.clone());
        let known = {
            let mut s = self.store.lock().unwrap();
            match s.entries.iter_mut().find(|e| e.track.id == track.id) {
                Some(e) => {
                    e.last_played = unix_now();
                    self.persist(&s);
                    true
                }
                None => false,
            }
        };
        if !known && self.auto_cache && !track.id.starts_with("srv:") {
            self.enqueue(track.clone(), false, "yt", "", 0);
        }
    }

    pub fn set_pinned(&self, id: &str, pinned: bool) -> bool {
        let mut s = self.store.lock().unwrap();
        let mut hit = false;
        if let Some(e) = s.entries.iter_mut().find(|e| e.track.id == id) {
            e.pinned = pinned;
            hit = true;
        }
        if let Some(q) = s.queue.iter_mut().find(|q| q.track.id == id) {
            q.pin = pinned;
            hit = true;
        }
        if hit {
            self.persist(&s);
        }
        hit
    }

    pub fn add_pinned_playlist(&self, url: &str) {
        let mut s = self.store.lock().unwrap();
        if !s.pinned_playlists.iter().any(|u| u == url) {
            s.pinned_playlists.push(url.to_owned());
            self.persist(&s);
        }
    }

    pub fn remove_pinned_playlist(&self, url: &str) {
        let mut s = self.store.lock().unwrap();
        s.pinned_playlists.retain(|u| u != url);
        self.persist(&s);
    }

    /// Delete a song from the library (its file too). Never while it plays.
    pub fn remove(&self, id: &str) -> bool {
        if self.current.lock().unwrap().as_deref() == Some(id) {
            return false;
        }
        let mut s = self.store.lock().unwrap();
        let Some(pos) = s.entries.iter().position(|e| e.track.id == id) else {
            return false;
        };
        let e = s.entries.remove(pos);
        if is_safe_rel(&e.file) {
            let _ = std::fs::remove_file(self.dir.join(&e.file));
        }
        self.persist(&s);
        true
    }

    pub fn retry_failed(&self) -> usize {
        let mut s = self.store.lock().unwrap();
        let mut n = 0;
        for q in &mut s.queue {
            if q.state == DlState::Failed {
                q.retry();
                n += 1;
            }
        }
        self.persist(&s);
        drop(s);
        self.wake.notify_one();
        n
    }

    pub fn cancel_queue(&self) -> usize {
        let mut s = self.store.lock().unwrap();
        let before = s.queue.len();
        s.queue.retain(|q| q.state == DlState::Downloading);
        self.persist(&s);
        before - s.queue.len()
    }

    /// Delete least recently played, unpinned songs until the budget holds (with `incoming` more bytes).
    pub fn enforce_budget(&self, incoming: u64) -> usize {
        let mut s = self.store.lock().unwrap();
        let views: Vec<EvictView> = s
            .entries
            .iter()
            .map(|e| EvictView {
                id: e.track.id.clone(),
                bytes: e.bytes,
                pinned: e.pinned,
                last_played: e.last_played,
            })
            .collect();
        let protect: Vec<String> = self.current.lock().unwrap().iter().cloned().collect();
        let (evict, _) = plan_eviction(&views, self.budget, incoming, &protect);
        for id in &evict {
            if let Some(pos) = s.entries.iter().position(|e| &e.track.id == id) {
                let e = s.entries.remove(pos);
                if is_safe_rel(&e.file) {
                    let _ = std::fs::remove_file(self.dir.join(&e.file));
                }
            }
        }
        if !evict.is_empty() {
            self.persist(&s);
        }
        evict.len()
    }

    fn add_entry(&self, track: Track, file: &str, source: &str, pinned: bool) -> Result<()> {
        anyhow::ensure!(is_safe_rel(file), "unsafe file name");
        let bytes = std::fs::metadata(self.dir.join(file))
            .context("downloaded file is missing")?
            .len();
        let now = unix_now();
        let mut s = self.store.lock().unwrap();
        s.entries.retain(|e| e.track.id != track.id);
        s.entries.push(LibEntry {
            track,
            file: file.to_owned(),
            bytes,
            pinned,
            last_played: now,
            added: now,
            source: source.to_owned(),
        });
        self.persist(&s);
        Ok(())
    }

    /// Scan a folder inside the library (rsync target) and add every audio file that is not listed yet.
    pub fn scan_folder(&self, sub: &str, pin: bool) -> usize {
        let root = self.dir.join(sub);
        let mut added = 0;
        let mut stack = vec![root];
        while let Some(d) = stack.pop() {
            let Ok(rd) = std::fs::read_dir(&d) else {
                continue;
            };
            for e in rd.flatten() {
                let p = e.path();
                let name = e.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') {
                    continue;
                }
                if p.is_dir() {
                    stack.push(p);
                } else if p
                    .extension()
                    .and_then(|x| x.to_str())
                    .is_some_and(|x| AUDIO_EXT.contains(&x.to_lowercase().as_str()))
                {
                    let Ok(rel) = p.strip_prefix(&self.dir) else {
                        continue;
                    };
                    let rel = rel.to_string_lossy().into_owned();
                    let id = format!("srv:{}", md5_hex(rel.as_bytes()));
                    if self
                        .store
                        .lock()
                        .unwrap()
                        .entries
                        .iter()
                        .any(|x| x.track.id == id)
                    {
                        continue;
                    }
                    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("track");
                    let (artist, title) = split_file_title(stem);
                    let album = p
                        .parent()
                        .and_then(|x| x.file_name())
                        .and_then(|s| s.to_str())
                        .unwrap_or("")
                        .to_owned();
                    let t = Track {
                        id,
                        title,
                        artist,
                        album,
                        cover_url: String::new(),
                        duration_s: 0.0,
                    };
                    if self.add_entry(t, &rel, "rsync", pin).is_ok() {
                        added += 1;
                    }
                }
            }
        }
        added
    }

    // ---- downloads

    fn next_due(&self) -> Option<QueueItem> {
        let now = unix_now();
        let mut s = self.store.lock().unwrap();
        let q = s.queue.iter_mut().find(|q| q.due(now))?;
        q.start();
        let item = q.clone();
        self.persist(&s);
        Some(item)
    }

    fn update_item(&self, id: &str, f: impl FnOnce(&mut QueueItem)) {
        let mut s = self.store.lock().unwrap();
        if let Some(q) = s.queue.iter_mut().find(|q| q.track.id == id) {
            f(q);
        }
    }

    fn finish_item(&self, id: &str) {
        let mut s = self.store.lock().unwrap();
        s.queue.retain(|q| q.track.id != id);
        self.persist(&s);
    }

    async fn run_item(&self, st: &Arc<ServiceState>, item: &QueueItem) -> Result<()> {
        if free_bytes(&self.dir) < MIN_FREE_BYTES {
            anyhow::bail!("not enough free space");
        }
        std::fs::create_dir_all(&self.dir).context("cannot create the library folder")?;
        if !item.pin {
            self.enforce_budget(item.bytes_total.max(8 << 20));
        }
        let (file, source) = match item.source.as_str() {
            "subsonic" => (self.download_subsonic(st, item).await?, "subsonic"),
            _ => {
                let p = st
                    .music
                    .download_track_to(&item.track, &self.dir)
                    .await
                    .map_err(anyhow::Error::msg)?;
                let rel = p
                    .strip_prefix(&self.dir)
                    .map(|r| r.to_string_lossy().into_owned())
                    .map_err(|_| anyhow::anyhow!("the file was written outside the library"))?;
                (rel, if item.pin { "pinned" } else { "played" })
            }
        };
        self.add_entry(item.track.clone(), &file, source, item.pin)?;
        if !item.pin {
            self.enforce_budget(0);
        }
        Ok(())
    }

    /// Resumable download of one Subsonic song into `<dir>/.part/` and then into place.
    async fn download_subsonic(&self, st: &Arc<ServiceState>, item: &QueueItem) -> Result<String> {
        let password = st
            .config
            .secret("MUSIC_SERVER_PASSWORD")
            .context("MUSIC_SERVER_PASSWORD is not set")?;
        let base = self.server.url.trim_end_matches('/');
        let mut params = subsonic_auth(&self.server.user, &password, &random_salt());
        params.push(("id".into(), item.server_id.clone()));
        let part_dir = self.dir.join(".part");
        std::fs::create_dir_all(&part_dir)?;
        let part = part_dir.join(format!("{}.part", safe_name(&item.server_id)));
        let have = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
        let mut req = self
            .http
            .get(format!("{base}/rest/download.view"))
            .query(&params)
            .timeout(Duration::from_secs(6 * 3600));
        if have > 0 {
            req = req.header("Range", format!("bytes={have}-"));
        }
        let resp = req.send().await.context("music server unreachable")?;
        let status = resp.status();
        anyhow::ensure!(status.is_success(), "music server answered {status}");
        if resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|c| c.contains("json") || c.contains("xml"))
        {
            anyhow::bail!("the server refused the download");
        }
        let resumed = status.as_u16() == 206;
        let total = resp
            .content_length()
            .map(|l| l + if resumed { have } else { 0 })
            .unwrap_or(0);
        let ext = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .map(ext_for_mime)
            .unwrap_or("mp3");
        let mut file = tokio::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .append(resumed)
            .truncate(!resumed)
            .open(&part)
            .await?;
        let mut done = if resumed { have } else { 0 };
        let mut stream = resp.bytes_stream();
        use tokio::io::AsyncWriteExt;
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.context("download interrupted")?;
            file.write_all(&chunk).await?;
            done += chunk.len() as u64;
            self.update_item(&item.track.id, |q| q.progress(done, total));
        }
        file.flush().await?;
        drop(file);
        let name = track_file_name(&item.track, ext);
        let final_path = self.dir.join(&name);
        std::fs::rename(&part, &final_path)?;
        Ok(name)
    }
}

fn ext_for_mime(m: &str) -> &'static str {
    match m.split(';').next().unwrap_or("").trim() {
        "audio/flac" | "audio/x-flac" => "flac",
        "audio/ogg" | "application/ogg" => "ogg",
        "audio/opus" => "opus",
        "audio/mp4" | "audio/x-m4a" | "audio/aac" => "m4a",
        "audio/wav" | "audio/x-wav" => "wav",
        _ => "mp3",
    }
}

fn random_salt() -> String {
    use std::io::Read;
    let mut b = [0u8; 8];
    let _ = std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b));
    b.iter().map(|x| format!("{x:02x}")).collect()
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct SyncState {
    last: String,
}

// ---- server sync

async fn subsonic_get(
    lib: &Library,
    st: &Arc<ServiceState>,
    method: &str,
    extra: &[(&str, String)],
) -> Result<Value> {
    let password = st
        .config
        .secret("MUSIC_SERVER_PASSWORD")
        .context("MUSIC_SERVER_PASSWORD is not set")?;
    let mut params = subsonic_auth(&lib.server.user, &password, &random_salt());
    for (k, v) in extra {
        params.push(((*k).to_owned(), v.clone()));
    }
    let url = format!(
        "{}/rest/{method}.view",
        lib.server.url.trim_end_matches('/')
    );
    let resp = lib
        .http
        .get(url)
        .query(&params)
        .send()
        .await
        .context("music server unreachable")?;
    anyhow::ensure!(
        resp.status().is_success(),
        "music server answered {}",
        resp.status()
    );
    resp.json()
        .await
        .context("the music server did not answer with JSON")
}

/// Queue every song of the Subsonic server that is not in the library, while the budget has room.
pub async fn sync_subsonic(lib: &Library, st: &Arc<ServiceState>) -> Result<usize> {
    let ping = subsonic_get(lib, st, "ping", &[]).await?;
    subsonic_ok(&ping)?;
    let mut queued = 0usize;
    let mut planned: u64 = 0;
    let mut offset = 0usize;
    let pin = lib.server.pin_synced;
    let room = |planned: u64, lib: &Library| -> bool {
        let used: u64 = lib
            .store
            .lock()
            .unwrap()
            .entries
            .iter()
            .map(|e| e.bytes)
            .sum();
        lib.budget == 0 || used + planned <= lib.budget
    };
    loop {
        let list = subsonic_get(
            lib,
            st,
            "getAlbumList2",
            &[
                ("type", "alphabeticalByName".into()),
                ("size", "100".into()),
                ("offset", offset.to_string()),
            ],
        )
        .await?;
        let albums = parse_album_list(&list)?;
        if albums.is_empty() {
            break;
        }
        offset += albums.len();
        for album in albums {
            let a = subsonic_get(lib, st, "getAlbum", &[("id", album)]).await?;
            for song in parse_album(&a)? {
                let id = format!("srv:{}", song.id);
                if lib.find(&id).is_some() {
                    continue;
                }
                if !room(planned + song.bytes, lib) {
                    lib.set_server("budget full: raise library_budget_gb to sync more");
                    return Ok(queued);
                }
                planned += song.bytes;
                let t = Track {
                    id,
                    title: song.title,
                    artist: song.artist,
                    album: song.album,
                    cover_url: String::new(),
                    duration_s: song.duration_s,
                };
                if lib.enqueue(t, pin, "subsonic", &song.id, song.bytes) {
                    queued += 1;
                }
            }
        }
        if offset > 20_000 {
            break;
        }
    }
    Ok(queued)
}

pub async fn sync_rsync(lib: &Library) -> Result<usize> {
    let dest = lib.dir.join("server");
    std::fs::create_dir_all(&dest)?;
    let argv = rsync_argv(&lib.server.url, &dest)
        .context("[music_server] url must look like user@host:/path/to/music/")?;
    let out = tokio::time::timeout(
        Duration::from_secs(6 * 3600),
        tokio::process::Command::new(&argv[0])
            .args(&argv[1..])
            .stdin(std::process::Stdio::null())
            .kill_on_drop(true)
            .output(),
    )
    .await
    .context("rsync took too long")?
    .context("rsync is not installed")?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        anyhow::bail!(
            "rsync failed: {}",
            err.lines().last().unwrap_or("unknown error")
        );
    }
    Ok(lib.scan_folder("server", lib.server.pin_synced))
}

// ------------------------------------------------------------------ WebDAV

/// Largest file taken from a WebDAV server.
const DAV_MAX_FILE_BYTES: u64 = 1024 * 1024 * 1024;
const DAV_MAX_DEPTH: usize = 24;
const DAV_MAX_ENTRIES: usize = 200_000;
const DAV_MAX_LISTING_BYTES: usize = 32 * 1024 * 1024;
const DAV_STATE_FILE: &str = ".webdav_state.json";
const PROPFIND_BODY: &str = r#"<?xml version="1.0" encoding="utf-8"?><d:propfind xmlns:d="DAV:"><d:prop><d:resourcetype/><d:getcontentlength/><d:getetag/><d:getlastmodified/></d:prop></d:propfind>"#;

/// One item of a PROPFIND answer. `rel` is the decoded, checked path below the base URL.
#[derive(Debug, Clone, PartialEq)]
struct DavEntry {
    rel: Vec<String>,
    is_dir: bool,
    size: Option<u64>,
    etag: String,
    modified: String,
}

/// What was recorded about a downloaded file (to skip it next time).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct DavSeen {
    size: u64,
    etag: String,
    modified: String,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct DavReport {
    pub downloaded: usize,
    pub unchanged: usize,
    pub rejected: usize,
    pub too_large: usize,
    pub failed: usize,
}

impl DavReport {
    pub fn summary(&self) -> String {
        let mut s = format!(
            "{} new songs downloaded, {} unchanged",
            self.downloaded, self.unchanged
        );
        for (n, what) in [
            (self.too_large, "too large"),
            (self.rejected, "rejected paths"),
            (self.failed, "failed"),
        ] {
            if n > 0 {
                s.push_str(&format!(", {n} {what}"));
            }
        }
        s
    }
}

fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let h = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(h, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn xml_unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// Inner text of every element whose local name (namespace prefix ignored) is `local`.
fn xml_elems<'a>(s: &'a str, local: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some(i) = s[pos..].find('<') {
        let start = pos + i + 1;
        let Some(end) = s[start..].find('>') else {
            break;
        };
        let tag = &s[start..start + end];
        pos = start + end + 1;
        if tag.starts_with('/') || tag.starts_with('?') || tag.starts_with('!') {
            continue;
        }
        let name = tag
            .split(|c: char| c.is_whitespace() || c == '/')
            .next()
            .unwrap_or("");
        let short = name.rsplit(':').next().unwrap_or(name);
        if !short.eq_ignore_ascii_case(local) {
            continue;
        }
        if tag.ends_with('/') {
            out.push("");
            continue;
        }
        let close = format!("</{name}>");
        match s[pos..].find(&close) {
            Some(c) => {
                out.push(&s[pos..pos + c]);
                pos += c + close.len();
            }
            None => break,
        }
    }
    out
}

fn has_elem(s: &str, local: &str) -> bool {
    !xml_elems(s, local).is_empty()
}

/// Turns a server `href` into the checked path below `base`. `None` = not acceptable (`..`, other host,
/// outside the base path, odd characters).
fn dav_rel_path(href: &str, base: &url::Url) -> Option<Vec<String>> {
    let href = xml_unescape(href.trim());
    let raw_path = href.split(['?', '#']).next().unwrap_or("");
    // Looked at before the URL parser can quietly resolve `..` away.
    let raw_path = match raw_path.find("://") {
        Some(i) => raw_path[i + 3..]
            .find('/')
            .map(|j| &raw_path[i + 3 + j..])
            .unwrap_or("/"),
        None => raw_path,
    };
    for seg in raw_path.split('/') {
        let d = percent_decode(seg)?;
        if d == ".." || d.contains(['/', '\\', '\0']) {
            return None;
        }
    }
    let full = base.join(&href).ok()?;
    if full.scheme() != base.scheme()
        || full.host_str() != base.host_str()
        || full.port_or_known_default() != base.port_or_known_default()
    {
        return None;
    }
    let seg = |u: &url::Url| -> Option<Vec<String>> {
        u.path()
            .split('/')
            .filter(|s| !s.is_empty())
            .map(percent_decode)
            .collect()
    };
    let (b, f) = (seg(base)?, seg(&full)?);
    if f.len() < b.len() || f[..b.len()] != b[..] {
        return None;
    }
    let rel = f[b.len()..].to_vec();
    if rel
        .iter()
        .any(|s| s == ".." || s == "." || s.is_empty() || s.contains(['/', '\\', '\0']))
    {
        return None;
    }
    Some(rel)
}

/// Parse a 207 Multi-Status body. Items with a bad path are counted in the second value.
fn parse_propfind(body: &str, base: &url::Url) -> (Vec<DavEntry>, usize) {
    let mut out = Vec::new();
    let mut rejected = 0;
    for resp in xml_elems(body, "response") {
        let Some(href) = xml_elems(resp, "href").first().copied() else {
            continue;
        };
        let Some(rel) = dav_rel_path(href, base) else {
            rejected += 1;
            continue;
        };
        // Use the propstat that carries the properties (status 200); ignore 404 ones.
        let props = xml_elems(resp, "propstat")
            .into_iter()
            .find(|p| {
                xml_elems(p, "status")
                    .first()
                    .is_none_or(|s| s.contains(" 200"))
            })
            .unwrap_or(resp);
        let text = |name: &str| {
            xml_elems(props, name)
                .first()
                .map(|t| xml_unescape(t.trim()))
                .unwrap_or_default()
        };
        let rtype = xml_elems(props, "resourcetype")
            .first()
            .copied()
            .unwrap_or("");
        out.push(DavEntry {
            rel,
            is_dir: has_elem(rtype, "collection"),
            size: text("getcontentlength").parse().ok(),
            etag: text("getetag"),
            modified: text("getlastmodified"),
        });
    }
    (out, rejected)
}

fn dav_unchanged(local_len: Option<u64>, seen: Option<&DavSeen>, e: &DavEntry) -> bool {
    let (Some(len), Some(seen)) = (local_len, seen) else {
        return false;
    };
    if len != seen.size || e.size.is_some_and(|s| s != seen.size) {
        return false;
    }
    if !e.etag.is_empty() {
        seen.etag == e.etag
    } else {
        !e.modified.is_empty() && seen.modified == e.modified
    }
}

async fn dav_request(
    http: &reqwest::Client,
    method: reqwest::Method,
    url: &url::Url,
    user: &str,
    password: &str,
) -> Result<reqwest::Response> {
    let mut req = http.request(method, url.clone());
    if !user.is_empty() {
        req = req.basic_auth(user, Some(password));
    }
    req.send()
        .await
        .map_err(|e| anyhow::anyhow!("music server request failed: {}", e.without_url()))
}

async fn dav_list(
    http: &reqwest::Client,
    base: &url::Url,
    url: &url::Url,
    user: &str,
    password: &str,
) -> Result<(Vec<DavEntry>, usize)> {
    let method = reqwest::Method::from_bytes(b"PROPFIND")?;
    let mut req = http
        .request(method, url.clone())
        .header("Depth", "1")
        .header("Content-Type", "application/xml")
        .body(PROPFIND_BODY);
    if !user.is_empty() {
        req = req.basic_auth(user, Some(password));
    }
    let resp = req
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("music server request failed: {}", e.without_url()))?;
    let status = resp.status();
    if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
        anyhow::bail!("music server refused the login (HTTP {})", status.as_u16());
    }
    anyhow::ensure!(
        status.as_u16() == 207,
        "music server answered HTTP {} to the file listing",
        status.as_u16()
    );
    let mut body = Vec::new();
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        body.extend_from_slice(
            &chunk.map_err(|e| anyhow::anyhow!("listing interrupted: {}", e.without_url()))?,
        );
        anyhow::ensure!(
            body.len() <= DAV_MAX_LISTING_BYTES,
            "the server's file listing is too big"
        );
    }
    Ok(parse_propfind(&String::from_utf8_lossy(&body), base))
}

/// Download `url` to `target` through a temp file in the same folder, then rename. `Ok(false)` = over the cap.
async fn dav_download(
    http: &reqwest::Client,
    url: &url::Url,
    user: &str,
    password: &str,
    target: &Path,
    max: u64,
) -> Result<bool> {
    let resp = dav_request(http, reqwest::Method::GET, url, user, password).await?;
    anyhow::ensure!(
        resp.status().is_success(),
        "HTTP {}",
        resp.status().as_u16()
    );
    if resp.content_length().is_some_and(|l| l > max) {
        return Ok(false);
    }
    let parent = target.parent().context("no parent folder")?;
    let name = target
        .file_name()
        .and_then(|n| n.to_str())
        .context("bad file name")?;
    let tmp = parent.join(format!(".{name}.part"));
    let result: Result<bool> = async {
        use std::io::Write;
        let mut f = std::fs::File::create(&tmp)?;
        let mut got = 0u64;
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk =
                chunk.map_err(|e| anyhow::anyhow!("download interrupted: {}", e.without_url()))?;
            got += chunk.len() as u64;
            if got > max {
                return Ok(false);
            }
            f.write_all(&chunk)?;
        }
        f.sync_all()?;
        Ok(true)
    }
    .await;
    match result {
        Ok(true) => {
            std::fs::rename(&tmp, target)?;
            Ok(true)
        }
        other => {
            let _ = std::fs::remove_file(&tmp); // our own half-written temp file
            other
        }
    }
}

/// Mirror the audio files below `base_url` into `dest` (new or changed ones only; nothing local is ever removed).
pub async fn webdav_sync(
    http: &reqwest::Client,
    base_url: &str,
    user: &str,
    password: &str,
    dest: &Path,
    max_file: u64,
) -> Result<DavReport> {
    let mut base =
        url::Url::parse(base_url.trim()).context("[music_server] url is not a valid URL")?;
    anyhow::ensure!(
        matches!(base.scheme(), "http" | "https"),
        "[music_server] url must start with http:// or https://"
    );
    anyhow::ensure!(
        base.username().is_empty() && base.password().is_none(),
        "[music_server] url must not contain a login (use user and MUSIC_SERVER_PASSWORD)"
    );
    if !base.path().ends_with('/') {
        base.set_path(&format!("{}/", base.path()));
    }
    std::fs::create_dir_all(dest)?;
    let root = dest.canonicalize()?;
    let state_path = dest.join(DAV_STATE_FILE);
    let mut seen: std::collections::HashMap<String, DavSeen> = std::fs::read(&state_path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let mut report = DavReport::default();
    let mut stack: Vec<(Vec<String>, usize)> = vec![(Vec::new(), 0)];
    let mut total = 0usize;
    while let Some((dir_rel, depth)) = stack.pop() {
        let mut dir_url = base.clone();
        if !dir_rel.is_empty() {
            let mut segs = dir_url
                .path_segments_mut()
                .map_err(|_| anyhow::anyhow!("bad URL"))?;
            segs.pop_if_empty().extend(dir_rel.iter());
            segs.push("");
        }
        let (entries, rejected) = match dav_list(http, &base, &dir_url, user, password).await {
            Ok(r) => r,
            Err(e) if !dir_rel.is_empty() => {
                tracing::info!("music server folder skipped: {e:#}");
                report.failed += 1;
                continue;
            }
            Err(e) => return Err(e),
        };
        report.rejected += rejected;
        for e in entries {
            if e.rel == dir_rel {
                continue;
            }
            total += 1;
            anyhow::ensure!(total <= DAV_MAX_ENTRIES, "the server has too many files");
            // Depth 1 lists direct children only; anything else is a stray entry.
            if e.rel.len() != dir_rel.len() + 1 || e.rel[..dir_rel.len()] != dir_rel[..] {
                report.rejected += 1;
                continue;
            }
            if e.is_dir {
                if depth < DAV_MAX_DEPTH {
                    stack.push((e.rel, depth + 1));
                }
                continue;
            }
            let name = e.rel.last().map(String::as_str).unwrap_or("");
            if !AUDIO_EXT
                .iter()
                .any(|x| name.to_lowercase().ends_with(&format!(".{x}")))
            {
                continue;
            }
            if e.size.is_some_and(|s| s > max_file) {
                report.too_large += 1;
                continue;
            }
            let key = e.rel.join("/");
            let target = e.rel.iter().fold(dest.to_path_buf(), |p, s| p.join(s));
            let local_len = std::fs::metadata(&target)
                .ok()
                .filter(|m| m.is_file())
                .map(|m| m.len());
            if dav_unchanged(local_len, seen.get(&key), &e) {
                report.unchanged += 1;
                continue;
            }
            let mut file_url = base.clone();
            if let Ok(mut segs) = file_url.path_segments_mut() {
                segs.pop_if_empty().extend(e.rel.iter());
            }
            let parent = target.parent().context("no parent folder")?;
            let one: Result<bool> = async {
                std::fs::create_dir_all(parent)?;
                anyhow::ensure!(
                    parent.canonicalize()?.starts_with(&root),
                    "path leaves the music folder"
                );
                dav_download(http, &file_url, user, password, &target, max_file).await
            }
            .await;
            match one {
                Ok(true) => {
                    let size = std::fs::metadata(&target).map(|m| m.len()).unwrap_or(0);
                    seen.insert(
                        key,
                        DavSeen {
                            size,
                            etag: e.etag,
                            modified: e.modified,
                        },
                    );
                    report.downloaded += 1;
                }
                Ok(false) => report.too_large += 1,
                Err(err) => {
                    tracing::info!("music server file failed: {err:#}");
                    report.failed += 1;
                }
            }
        }
    }
    let tmp = dest.join(format!("{DAV_STATE_FILE}.tmp"));
    std::fs::write(&tmp, serde_json::to_vec(&seen)?)?;
    std::fs::rename(&tmp, &state_path)?;
    Ok(report)
}

pub async fn sync_webdav(lib: &Library, st: &Arc<ServiceState>) -> Result<DavReport> {
    let password = st
        .config
        .secret("MUSIC_SERVER_PASSWORD")
        .unwrap_or_default();
    let dest = lib.dir.join("server");
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(6 * 3600))
        .connect_timeout(Duration::from_secs(20))
        .build()?;
    let report = webdav_sync(
        &http,
        &lib.server.url,
        &lib.server.user,
        &password,
        &dest,
        DAV_MAX_FILE_BYTES,
    )
    .await?;
    lib.scan_folder("server", lib.server.pin_synced);
    Ok(report)
}

/// Run a server sync now (one at a time). Returns what to tell the user.
pub async fn sync_now(st: &Arc<ServiceState>) -> Result<String> {
    use std::sync::atomic::Ordering;
    let lib = global().context("the music library is not running")?;
    anyhow::ensure!(
        !lib.server.kind.is_empty(),
        "No music server is set in config.toml ([music_server])"
    );
    if lib.busy.swap(true, Ordering::SeqCst) {
        anyhow::bail!("A sync is already running");
    }
    lib.set_server("syncing");
    lib.mark_changed(&st.bus);
    let result = match lib.server.kind.as_str() {
        "subsonic" => sync_subsonic(&lib, st)
            .await
            .map(|n| format!("{n} new songs queued")),
        "rsync" => sync_rsync(&lib)
            .await
            .map(|n| format!("{n} new songs added")),
        "webdav" => sync_webdav(&lib, st).await.map(|r| r.summary()),
        other => Err(anyhow::anyhow!("Unknown music server kind '{other}'")),
    };
    lib.busy.store(false, Ordering::SeqCst);
    let msg = match &result {
        Ok(m) => {
            lib.set_server("idle");
            let _ = crate::config::save_state(
                "music_sync",
                &SyncState {
                    last: chrono::Local::now().format("%Y-%m-%d %H:%M").to_string(),
                },
            );
            m.clone()
        }
        Err(e) => {
            lib.set_server(&format!("error: {e}"));
            e.to_string()
        }
    };
    lib.mark_changed(&st.bus);
    result.map(|_| msg)
}

/// Pin a playlist link: every song is queued, pinned; the link is kept for re-syncing.
pub async fn pin_playlist(st: &Arc<ServiceState>, url: &str) -> Result<usize> {
    let lib = global().context("the music library is not running")?;
    let tracks = st.music.playlist_tracks(url).await?;
    anyhow::ensure!(!tracks.is_empty(), "That playlist has no songs");
    lib.add_pinned_playlist(url.trim());
    let n = tracks
        .into_iter()
        .filter(|t| lib.enqueue(t.clone(), true, "yt", "", 0))
        .count();
    lib.mark_changed(&st.bus);
    Ok(n)
}

/// Pin one song (it is saved and never evicted).
pub fn pin_track(st: &Arc<ServiceState>, track: Track) -> Result<()> {
    let lib = global().context("the music library is not running")?;
    if !lib.set_pinned(&track.id, true) {
        lib.enqueue(track, true, "yt", "", 0);
    }
    lib.mark_changed(&st.bus);
    Ok(())
}

pub async fn play_library(st: &Arc<ServiceState>, query: Option<&str>) -> Result<String> {
    let lib = global().context("the music library is not running")?;
    let mut tracks = lib.search(query.unwrap_or(""));
    if tracks.is_empty() && query.is_some() {
        tracks = lib.search("");
    }
    anyhow::ensure!(!tracks.is_empty(), "The offline library is empty.");
    let n = tracks.len();
    let first = st.music.play_tracks(tracks, 0).await?;
    Ok(format!(
        "Playing {} by {} from the offline library ({n} songs).",
        first.title, first.artist
    ))
}

pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    let cfg: MusicLibConfig = st.config.section("music");
    let server: MusicServerConfig = st.config.section("music_server");
    let sync_hours = server.sync_hours;
    let lib = Arc::new(Library::new_in(&st.data_dir, &cfg, server));
    let _ = GLOBAL.set(lib.clone());
    let lib = GLOBAL.get().cloned().unwrap_or(lib);
    lib.mark_changed(&st.bus);

    // The download worker.
    let (st1, lib1) = (st.clone(), lib.clone());
    rt.spawn(async move {
        loop {
            let Some(item) = lib1.next_due() else {
                let _ = tokio::time::timeout(Duration::from_secs(30), lib1.wake.notified()).await;
                continue;
            };
            lib1.mark_changed(&st1.bus);
            let id = item.track.id.clone();
            match lib1.run_item(&st1, &item).await {
                Ok(()) => lib1.finish_item(&id),
                Err(e) => {
                    tracing::info!("library download failed for '{}': {e:#}", item.track.title);
                    lib1.update_item(&id, |q| q.fail(&e.to_string(), unix_now()));
                    let s = lib1.store.lock().unwrap();
                    lib1.persist(&s);
                }
            }
            lib1.mark_changed(&st1.bus);
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
    });

    // Commands and the optional timed sync.
    let (st2, lib2) = (st.clone(), lib.clone());
    let mut cmds = st.bus.subscribe_commands();
    rt.spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(3600));
        let mut hours = 0u32;
        loop {
            tokio::select! {
                _ = tick.tick() => {
                    hours += 1;
                    if sync_hours > 0 && hours % sync_hours == 0 && !lib2.server.kind.is_empty() {
                        let _ = sync_now(&st2).await;
                    }
                }
                c = cmds.recv() => match c {
                    Ok(Command::MusicPinCurrent) => {
                        if let (Some(t), _) = st2.music.current_track_and_lyrics() {
                            let _ = pin_track(&st2, t);
                            st2.bus.emit(Event::Toast("Saved for offline".into()));
                        }
                    }
                    Ok(Command::MusicUnpin(id)) => {
                        lib2.set_pinned(&id, false);
                        lib2.mark_changed(&st2.bus);
                    }
                    Ok(Command::MusicPinPlaylist(url)) => {
                        let st3 = st2.clone();
                        tokio::spawn(async move {
                            let msg = match pin_playlist(&st3, &url).await {
                                Ok(n) => format!("Saving {n} songs for offline"),
                                Err(e) => format!("Playlist: {e}"),
                            };
                            st3.bus.emit(Event::Toast(msg));
                        });
                    }
                    Ok(Command::MusicSync) => {
                        let st3 = st2.clone();
                        tokio::spawn(async move {
                            if let Err(e) = sync_now(&st3).await {
                                st3.bus.emit(Event::Toast(format!("Music sync: {e}")));
                            }
                        });
                    }
                    Ok(Command::MusicRetryDownloads) => {
                        lib2.retry_failed();
                        lib2.mark_changed(&st2.bus);
                    }
                    Ok(Command::UiReady) => lib2.mark_changed(&st2.bus),
                    Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(_) => break,
                },
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: &str) -> Track {
        Track {
            id: id.into(),
            title: format!("T {id}"),
            artist: "A".into(),
            album: "Al".into(),
            cover_url: String::new(),
            duration_s: 100.0,
        }
    }

    fn ev(id: &str, bytes: u64, pinned: bool, played: i64) -> EvictView {
        EvictView {
            id: id.into(),
            bytes,
            pinned,
            last_played: played,
        }
    }

    #[test]
    fn md5_known_vectors() {
        assert_eq!(md5_hex(b""), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(md5_hex(b"abc"), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(
            md5_hex(b"The quick brown fox jumps over the lazy dog"),
            "9e107d9d372bb6826bd81d3542a419d6"
        );
        // The example of the Subsonic API doc: password "sesame", salt "c19b2d".
        assert_eq!(md5_hex(b"sesamec19b2d"), "26719a1196d2a940705a59634eb18eab");
    }

    #[test]
    fn subsonic_auth_never_sends_the_password() {
        let p = subsonic_auth("joe", "sesame", "c19b2d");
        assert!(p.contains(&("t".into(), "26719a1196d2a940705a59634eb18eab".into())));
        assert!(p.contains(&("s".into(), "c19b2d".into())));
        assert!(p.iter().all(|(k, v)| k != "p" && v != "sesame"));
    }

    #[test]
    fn parses_subsonic_answers() {
        let list: Value = serde_json::json!({"subsonic-response": {"status": "ok", "albumList2": {"album": [{"id": "a1"}, {"id": "a2"}]}}});
        assert_eq!(parse_album_list(&list).unwrap(), ["a1", "a2"]);
        let album: Value = serde_json::json!({"subsonic-response": {"status": "ok", "album": {"song": [
            {"id": "s1", "title": "One", "artist": "X", "album": "Y", "duration": 200, "size": 5000000, "suffix": "mp3"},
            {"id": "d1", "isDir": true}
        ]}}});
        let songs = parse_album(&album).unwrap();
        assert_eq!(songs.len(), 1);
        assert_eq!(songs[0].bytes, 5_000_000);
        let bad: Value = serde_json::json!({"subsonic-response": {"status": "failed", "error": {"message": "Wrong username or password"}}});
        assert!(parse_album_list(&bad)
            .unwrap_err()
            .to_string()
            .contains("Wrong username"));
    }

    #[test]
    fn file_names_cannot_traverse() {
        for bad in [
            "../../etc/passwd",
            "a/b",
            "..\\x",
            "\0",
            ".hidden",
            "  ",
            "",
            "con:",
        ] {
            let n = safe_name(bad);
            assert!(
                !n.contains('/')
                    && !n.contains('\\')
                    && !n.starts_with('.')
                    && !n.is_empty()
                    && !n.contains(':'),
                "{bad:?} -> {n:?}"
            );
        }
        let t = Track {
            id: "../x/y".into(),
            title: "../../evil".into(),
            artist: "a/b".into(),
            ..track("1")
        };
        let n = track_file_name(&t, "mp3");
        assert!(!n.contains('/') && n.ends_with(".mp3"));
        assert!(track_file_name(&t, "exe").ends_with(".m4a"));
        assert!(is_safe_rel("server/Album/a.mp3"));
        for bad in ["", "../a", "/etc/passwd", "a/../../b", "./a/.."] {
            assert!(!is_safe_rel(bad), "{bad:?}");
        }
    }

    #[test]
    fn eviction_is_least_recently_played_and_spares_pins() {
        let e = [
            ev("old", 40, false, 1),
            ev("pin", 40, true, 0),
            ev("mid", 40, false, 5),
            ev("new", 40, false, 9),
            ev("playing", 40, false, 0),
        ];
        // Budget 100 for the 4 unpinned (160 now): free 60+ => oldest first, but "playing" is protected.
        let (out, fits) = plan_eviction(&e, 100, 0, &["playing".into()]);
        assert_eq!(out, ["old", "mid"]);
        assert!(fits);
        // Incoming data counts.
        let (out, _) = plan_eviction(&e, 100, 40, &["playing".into()]);
        assert_eq!(out, ["old", "mid", "new"]);
        // Nothing evictable but pinned: does not fit, evicts nothing pinned.
        let (out, fits) = plan_eviction(
            &[ev("p", 500, true, 0), ev("q", 500, true, 0)],
            100,
            10,
            &[],
        );
        assert!(out.is_empty());
        assert!(fits, "pinned songs do not count against the budget");
        let (out, fits) = plan_eviction(&[ev("a", 50, false, 0)], 10, 0, &["a".into()]);
        assert!(out.is_empty() && !fits);
        assert_eq!(
            plan_eviction(&e, 0, 1 << 40, &[]),
            (vec![], true),
            "0 = no limit"
        );
    }

    #[test]
    fn download_state_machine_retries_then_fails_then_retries_by_hand() {
        let mut q = QueueItem::new(track("1"), true, "yt", "", 0);
        assert!(q.due(0));
        q.start();
        assert_eq!(q.state, DlState::Downloading);
        assert!(!q.due(1000));
        q.progress(50, 100);
        assert_eq!((q.bytes_done, q.bytes_total), (50, 100));
        q.fail("net down", 1000);
        assert_eq!((q.state, q.tries, q.not_before), (DlState::Queued, 1, 1030));
        assert!(!q.due(1029) && q.due(1030));
        q.start();
        q.fail("net down", 2000);
        assert_eq!(q.not_before, 2000 + 120);
        q.start();
        q.fail("net down", 3000);
        assert_eq!(q.state, DlState::Failed);
        assert!(!q.due(i64::MAX));
        q.retry();
        assert_eq!((q.state, q.tries, q.not_before), (DlState::Queued, 0, 0));
        assert!(q.error.is_empty());
    }

    #[test]
    fn rsync_argv_is_safe() {
        let a = rsync_argv("me@nas.lan:/music", Path::new("/data/music/server")).unwrap();
        assert_eq!(a[0], "rsync");
        assert!(a.contains(&"--partial".to_string()));
        let e = a.iter().position(|x| x == "-e").unwrap();
        assert_eq!(a[e + 1], "ssh -o BatchMode=yes -o ConnectTimeout=15");
        let n = a.len();
        assert_eq!(a[n - 3], "--");
        assert_eq!(a[n - 2], "me@nas.lan:/music/");
        assert_eq!(a[n - 1], "/data/music/server/");
        assert!(!a.iter().any(|x| x == "--delete"));
        for bad in [
            "-oProxyCommand=x:/a",
            "nas",
            "host:",
            "a b:/x",
            "host:/x\nrm",
        ] {
            assert!(rsync_argv(bad, Path::new("/d")).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn file_titles() {
        assert_eq!(
            split_file_title("Artist - Song [abc123]"),
            ("Artist".into(), "Song".into())
        );
        assert_eq!(
            split_file_title("Just a title"),
            ("".into(), "Just a title".into())
        );
    }

    fn lib(tag: &str, budget_gb: f64) -> (Library, PathBuf) {
        let dir = std::env::temp_dir().join(format!("homepot-lib-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cfg = MusicLibConfig {
            library_budget_gb: budget_gb,
            ..Default::default()
        };
        (
            Library::new_in(&dir, &cfg, MusicServerConfig::default()),
            dir,
        )
    }

    #[test]
    fn library_lifecycle_pin_evict_restart() {
        let (l, dir) = lib("life", 0.0);
        std::fs::create_dir_all(l.dir()).unwrap();
        for (id, played) in [("a", 1i64), ("b", 2), ("c", 3)] {
            std::fs::write(l.dir().join(format!("{id}.mp3")), vec![0u8; 100]).unwrap();
            l.add_entry(track(id), &format!("{id}.mp3"), "played", false)
                .unwrap();
            l.store
                .lock()
                .unwrap()
                .entries
                .iter_mut()
                .find(|e| e.track.id == id)
                .unwrap()
                .last_played = played;
        }
        assert!(l.set_pinned("a", true));
        assert!(l.find("a").is_some() && l.find("zzz").is_none());
        let mut l2 = l;
        l2.budget = 150; // room for one unpinned song of 100 bytes
        *l2.current.lock().unwrap() = Some("c".into());
        let n = l2.enforce_budget(0);
        assert_eq!(n, 1, "b goes: a is pinned, c is playing");
        assert!(l2.find("a").is_some() && l2.find("c").is_some() && l2.find("b").is_none());
        assert!(!l2.dir.join("b.mp3").exists());
        // Playing track cannot be removed by hand either.
        assert!(!l2.remove("c"));
        assert!(l2.remove("a"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn enqueue_dedups_and_queue_survives_restart() {
        let (l, dir) = lib("queue", 1.0);
        assert!(l.enqueue(track("x"), false, "yt", "", 0));
        assert!(
            !l.enqueue(track("x"), true, "yt", "", 0),
            "already queued: only pins"
        );
        assert!(l.queue()[0].pin);
        assert!(!l.enqueue(track("sleep:rain"), false, "yt", "", 0));
        l.next_due().unwrap();
        assert_eq!(l.queue()[0].state, DlState::Downloading);
        let again = Library::new_in(
            &dir,
            &MusicLibConfig::default(),
            MusicServerConfig::default(),
        );
        assert_eq!(
            again.queue()[0].state,
            DlState::Queued,
            "a download that was running starts over (resumes)"
        );
        assert_eq!(again.cancel_queue(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn scan_folder_adds_audio_only_and_stays_inside() {
        let (l, dir) = lib("scan", 0.0);
        let sub = l.dir().join("server/Album");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join("Artist - Song.mp3"), b"x").unwrap();
        std::fs::write(sub.join("cover.jpg"), b"x").unwrap();
        std::fs::write(sub.join(".hidden.mp3"), b"x").unwrap();
        assert_eq!(l.scan_folder("server", true), 1);
        assert_eq!(l.scan_folder("server", true), 0, "incremental");
        let t = &l.tracks()[0];
        assert_eq!(
            (
                t.track.artist.as_str(),
                t.track.title.as_str(),
                t.track.album.as_str()
            ),
            ("Artist", "Song", "Album")
        );
        assert!(t.pinned && t.file.starts_with("server/"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---- WebDAV

    fn multistatus(items: &[(&str, bool, Option<u64>, &str)]) -> String {
        let mut s = String::from("<?xml version=\"1.0\"?><D:multistatus xmlns:D=\"DAV:\">");
        for (href, dir, size, etag) in items {
            s.push_str("<D:response><D:href>");
            s.push_str(href);
            s.push_str("</D:href><D:propstat><D:prop>");
            s.push_str(if *dir {
                "<D:resourcetype><D:collection/></D:resourcetype>"
            } else {
                "<D:resourcetype/>"
            });
            if let Some(n) = size {
                s.push_str(&format!("<D:getcontentlength>{n}</D:getcontentlength>"));
            }
            s.push_str(&format!("<D:getetag>{etag}</D:getetag><D:getlastmodified>Mon, 01 Jan 2024 10:00:00 GMT</D:getlastmodified>"));
            s.push_str("</D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>");
        }
        s.push_str("</D:multistatus>");
        s
    }

    struct FakeDav {
        base: String,
        seen: Arc<Mutex<Vec<(String, String, bool)>>>, // method, path, had Authorization
    }

    /// Tiny HTTP server on 127.0.0.1: `routes` maps "METHOD /path" to (status, body).
    fn fake_dav(routes: Vec<(&'static str, u16, Vec<u8>)>) -> FakeDav {
        use std::io::{BufRead, BufReader, Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}/music/", l.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen2 = seen.clone();
        std::thread::spawn(move || {
            for conn in l.incoming() {
                let Ok(mut c) = conn else { break };
                let mut r = BufReader::new(c.try_clone().unwrap());
                let mut line = String::new();
                if r.read_line(&mut line).unwrap_or(0) == 0 {
                    continue;
                }
                let mut parts = line.split_whitespace();
                let (method, path) = (
                    parts.next().unwrap_or("").to_owned(),
                    parts.next().unwrap_or("").to_owned(),
                );
                let (mut len, mut auth) = (0usize, false);
                loop {
                    let mut h = String::new();
                    r.read_line(&mut h).unwrap();
                    if h.trim().is_empty() {
                        break;
                    }
                    let low = h.to_lowercase();
                    if let Some(v) = low.strip_prefix("content-length:") {
                        len = v.trim().parse().unwrap_or(0);
                    }
                    auth |= low.starts_with("authorization: basic ");
                }
                let mut body = vec![0u8; len];
                let _ = r.read_exact(&mut body);
                seen2
                    .lock()
                    .unwrap()
                    .push((method.clone(), path.clone(), auth));
                let key = format!("{method} {path}");
                let (status, out) = routes
                    .iter()
                    .find(|(k, _, _)| *k == key)
                    .map(|(_, s, b)| (*s, b.clone()))
                    .unwrap_or((404, b"nope".to_vec()));
                let status_text = if status == 207 {
                    "Multi-Status"
                } else if status == 200 {
                    "OK"
                } else {
                    "Not Found"
                };
                let _ = write!(c, "HTTP/1.1 {status} {status_text}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", out.len());
                let _ = c.write_all(&out);
            }
        });
        FakeDav { base, seen }
    }

    fn base_url() -> url::Url {
        url::Url::parse("http://h:8080/music/").unwrap()
    }

    #[test]
    fn parses_propfind_listing() {
        let xml = multistatus(&[
            ("/music/", true, None, "\"d\""),
            ("/music/Album%20One/", true, None, "\"a\""),
            ("/music/Artist%20-%20Song.mp3", false, Some(1234), "\"e1\""),
        ]);
        let (e, rejected) = parse_propfind(&xml, &base_url());
        assert_eq!(rejected, 0);
        assert_eq!(e.len(), 3);
        assert!(e[0].rel.is_empty() && e[0].is_dir);
        assert_eq!(e[1].rel, ["Album One"]);
        assert!(e[1].is_dir);
        assert_eq!(e[2].rel, ["Artist - Song.mp3"]);
        assert_eq!(
            (e[2].size, e[2].etag.as_str(), e[2].is_dir),
            (Some(1234), "\"e1\"", false)
        );
        assert_eq!(e[2].modified, "Mon, 01 Jan 2024 10:00:00 GMT");
        // No prefix at all and an absolute href are fine too.
        let plain = "<multistatus xmlns=\"DAV:\"><response><href>http://h:8080/music/x.flac</href><propstat><prop><getcontentlength>5</getcontentlength></prop></propstat></response></multistatus>";
        let (e, _) = parse_propfind(plain, &base_url());
        assert_eq!(
            (e[0].rel.clone(), e[0].size),
            (vec!["x.flac".to_owned()], Some(5))
        );
    }

    #[test]
    fn rejects_traversal_and_foreign_hrefs() {
        let b = base_url();
        for bad in [
            "/music/../etc/passwd",
            "/music/a/%2e%2e/b.mp3",
            "/music/%2E%2E/x.mp3",
            "/other/x.mp3",
            "/x.mp3",
            "http://evil.example/music/x.mp3",
            "http://h:9999/music/x.mp3",
            "/music/a%2Fb.mp3",
            "/music/a%5Cb.mp3",
            "../x.mp3",
        ] {
            assert_eq!(dav_rel_path(bad, &b), None, "{bad}");
        }
        assert_eq!(
            dav_rel_path("/music/a/b%20c.mp3", &b),
            Some(vec!["a".into(), "b c.mp3".into()])
        );
        let xml = multistatus(&[
            ("/music/../secret.mp3", false, Some(1), "\"x\""),
            ("/music/ok.mp3", false, Some(1), "\"y\""),
        ]);
        let (e, rejected) = parse_propfind(&xml, &b);
        assert_eq!((e.len(), rejected), (1, 1));
    }

    #[test]
    fn unchanged_rule_uses_size_and_etag_or_date() {
        let e = DavEntry {
            rel: vec![],
            is_dir: false,
            size: Some(10),
            etag: "\"a\"".into(),
            modified: "m".into(),
        };
        let seen = DavSeen {
            size: 10,
            etag: "\"a\"".into(),
            modified: "m".into(),
        };
        assert!(dav_unchanged(Some(10), Some(&seen), &e));
        assert!(
            !dav_unchanged(Some(9), Some(&seen), &e),
            "local file changed"
        );
        assert!(!dav_unchanged(None, Some(&seen), &e), "file missing");
        assert!(!dav_unchanged(Some(10), None, &e), "never seen");
        assert!(!dav_unchanged(
            Some(10),
            Some(&seen),
            &DavEntry {
                etag: "\"b\"".into(),
                ..e.clone()
            }
        ));
        assert!(!dav_unchanged(
            Some(10),
            Some(&seen),
            &DavEntry {
                size: Some(11),
                ..e.clone()
            }
        ));
        let no_etag = DavEntry {
            etag: String::new(),
            ..e.clone()
        };
        let seen2 = DavSeen {
            etag: String::new(),
            ..seen.clone()
        };
        assert!(dav_unchanged(Some(10), Some(&seen2), &no_etag));
        assert!(!dav_unchanged(
            Some(10),
            Some(&seen2),
            &DavEntry {
                modified: "n".into(),
                ..no_etag
            }
        ));
    }

    #[tokio::test]
    async fn webdav_downloads_skips_unchanged_and_never_deletes() {
        let root = multistatus(&[
            ("/music/", true, None, "\"r\""),
            ("/music/Album/", true, None, "\"a\""),
            ("/music/top.mp3", false, Some(5), "\"t1\""),
            ("/music/notes.txt", false, Some(3), "\"n\""),
            ("/music/../escape.mp3", false, Some(4), "\"x\""),
            ("/music/big.flac", false, Some(5000), "\"b\""),
        ]);
        let album = multistatus(&[
            ("/music/Album/", true, None, "\"a\""),
            ("/music/Album/song%20one.flac", false, Some(7), "\"s1\""),
        ]);
        let srv = fake_dav(vec![
            ("PROPFIND /music/", 207, root.into_bytes()),
            ("PROPFIND /music/Album/", 207, album.into_bytes()),
            ("GET /music/top.mp3", 200, b"hello".to_vec()),
            ("GET /music/Album/song%20one.flac", 200, b"1234567".to_vec()),
            ("GET /music/big.flac", 200, vec![0u8; 5000]),
            ("GET /escape.mp3", 200, b"evil".to_vec()),
        ]);
        let dir = std::env::temp_dir().join(format!("dav-sync-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let dest = dir.join("server");
        let http = reqwest::Client::new();

        let r = webdav_sync(&http, &srv.base, "joe", "s3cret", &dest, 1000)
            .await
            .unwrap();
        assert_eq!(
            (r.downloaded, r.unchanged, r.rejected, r.too_large, r.failed),
            (2, 0, 1, 1, 0),
            "{r:?}"
        );
        assert_eq!(std::fs::read(dest.join("top.mp3")).unwrap(), b"hello");
        assert_eq!(
            std::fs::read(dest.join("Album/song one.flac")).unwrap(),
            b"1234567"
        );
        assert!(!dest.join("notes.txt").exists() && !dest.join("big.flac").exists());
        assert!(!dir.join("escape.mp3").exists() && !dest.join("escape.mp3").exists());
        // No temp files left behind.
        let leftovers: Vec<_> = std::fs::read_dir(&dest)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".part"))
            .collect();
        assert!(leftovers.is_empty());
        assert!(
            srv.seen.lock().unwrap().iter().all(|(_, _, auth)| *auth),
            "login not sent"
        );
        assert!(
            !srv.seen
                .lock()
                .unwrap()
                .iter()
                .any(|(_, p, _)| p.contains("escape")),
            "traversal href was requested"
        );

        // Second run: same ETags, so nothing is fetched again; local-only files stay.
        std::fs::write(dest.join("mine.mp3"), b"local only").unwrap();
        let gets_before = srv
            .seen
            .lock()
            .unwrap()
            .iter()
            .filter(|(m, _, _)| m == "GET")
            .count();
        let r = webdav_sync(&http, &srv.base, "joe", "s3cret", &dest, 1000)
            .await
            .unwrap();
        assert_eq!((r.downloaded, r.unchanged), (0, 2), "{r:?}");
        let gets_after = srv
            .seen
            .lock()
            .unwrap()
            .iter()
            .filter(|(m, _, _)| m == "GET")
            .count();
        assert_eq!(
            gets_before, gets_after,
            "unchanged files were downloaded again"
        );
        assert!(dest.join("mine.mp3").exists());
        assert!(!r.summary().contains("s3cret"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn webdav_login_failure_is_an_error() {
        let srv = fake_dav(vec![("PROPFIND /music/", 401, b"no".to_vec())]);
        let dir = std::env::temp_dir().join(format!("dav-auth-{}", std::process::id()));
        let e = webdav_sync(
            &reqwest::Client::new(),
            &srv.base,
            "joe",
            "pw-secret",
            &dir.join("server"),
            1000,
        )
        .await
        .unwrap_err();
        assert!(e.to_string().contains("refused the login"), "{e}");
        assert!(!format!("{e:#}").contains("pw-secret"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
