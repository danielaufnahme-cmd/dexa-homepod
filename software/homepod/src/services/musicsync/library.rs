//! The `Library` service: download queue, local files, eviction and the global handle.

use super::*;

pub struct Library {
    pub(super) dir: PathBuf,
    store_path: PathBuf,
    pub(super) budget: u64,
    auto_cache: bool,
    pub(super) server: MusicServerConfig,
    pub(super) store: Mutex<Store>,
    pub(super) current: Mutex<Option<String>>,
    server_status: Mutex<(String, String)>,
    /// A sync (or other long job) is running; one at a time.
    pub(super) busy: std::sync::atomic::AtomicBool,
    pub(super) wake: tokio::sync::Notify,
    pub(super) http: reqwest::Client,
}

pub(super) static GLOBAL: OnceLock<Arc<Library>> = OnceLock::new();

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

    pub(super) fn persist(&self, s: &Store) {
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

    pub(super) fn set_server(&self, status: &str) {
        self.server_status.lock().unwrap().0 = status.to_owned();
    }

    pub(super) fn mark_changed(&self, bus: &crate::bus::Bus) {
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

    pub(super) fn add_entry(
        &self,
        track: Track,
        file: &str,
        source: &str,
        pinned: bool,
    ) -> Result<()> {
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

    pub(super) fn next_due(&self) -> Option<QueueItem> {
        let now = unix_now();
        let mut s = self.store.lock().unwrap();
        let q = s.queue.iter_mut().find(|q| q.due(now))?;
        q.start();
        let item = q.clone();
        self.persist(&s);
        Some(item)
    }

    pub(super) fn update_item(&self, id: &str, f: impl FnOnce(&mut QueueItem)) {
        let mut s = self.store.lock().unwrap();
        if let Some(q) = s.queue.iter_mut().find(|q| q.track.id == id) {
            f(q);
        }
    }

    pub(super) fn finish_item(&self, id: &str) {
        let mut s = self.store.lock().unwrap();
        s.queue.retain(|q| q.track.id != id);
        self.persist(&s);
    }

    pub(super) async fn run_item(&self, st: &Arc<ServiceState>, item: &QueueItem) -> Result<()> {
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

pub(super) fn ext_for_mime(m: &str) -> &'static str {
    match m.split(';').next().unwrap_or("").trim() {
        "audio/flac" | "audio/x-flac" => "flac",
        "audio/ogg" | "application/ogg" => "ogg",
        "audio/opus" => "opus",
        "audio/mp4" | "audio/x-m4a" | "audio/aac" => "m4a",
        "audio/wav" | "audio/x-wav" => "wav",
        _ => "mp3",
    }
}

pub(super) fn random_salt() -> String {
    use std::io::Read;
    let mut b = [0u8; 8];
    let _ = std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b));
    b.iter().map(|x| format!("{x:02x}")).collect()
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub(super) struct SyncState {
    pub(super) last: String,
}
