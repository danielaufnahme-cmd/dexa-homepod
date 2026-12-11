//! Offline travel music cache (#2): tracks downloaded to `<data_dir>/music_cache/` on the MicroSD
//! card so favorites and playlists keep playing with no internet.
//!
//! This file is the index (what is cached, the running download job); the downloading itself is
//! done by `MusicService::cache_tracks`, which owns the YouTube client.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::bus::Track;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CachedTrack {
    #[serde(flatten)]
    pub track: Track,
    /// File name inside the cache folder.
    pub file: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct CacheJob {
    pub running: bool,
    pub total: usize,
    pub done: usize,
    /// Title being downloaded right now.
    pub current: String,
    pub errors: Vec<String>,
}

pub struct MusicCache {
    dir: PathBuf,
    index: Mutex<Vec<CachedTrack>>,
    job: Mutex<CacheJob>,
}

impl MusicCache {
    pub fn new_in(data_dir: &Path) -> Self {
        let dir = data_dir.join("music_cache");
        let mut index: Vec<CachedTrack> = std::fs::read_to_string(dir.join("index.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        // An entry only counts while its file is really there.
        index.retain(|c| dir.join(&c.file).is_file());
        Self {
            dir,
            index: Mutex::new(index),
            job: Mutex::new(CacheJob::default()),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn persist(&self, index: &[CachedTrack]) {
        let _ = std::fs::create_dir_all(&self.dir);
        if let Ok(json) = serde_json::to_string_pretty(index) {
            let tmp = self.dir.join("index.json.tmp");
            if std::fs::write(&tmp, json).is_ok() {
                let _ = std::fs::rename(tmp, self.dir.join("index.json"));
            }
        }
    }

    pub fn list(&self) -> Vec<CachedTrack> {
        self.index.lock().unwrap().clone()
    }

    pub fn total_bytes(&self) -> u64 {
        self.index.lock().unwrap().iter().map(|c| c.bytes).sum()
    }

    pub fn contains(&self, id: &str) -> bool {
        self.index.lock().unwrap().iter().any(|c| c.track.id == id)
    }

    /// The cached audio file of a track, if it is on the card.
    pub fn find(&self, id: &str) -> Option<PathBuf> {
        let index = self.index.lock().unwrap();
        let path = self
            .dir
            .join(&index.iter().find(|c| c.track.id == id)?.file);
        path.is_file().then_some(path)
    }

    /// Register a downloaded file (it must already be inside the cache folder).
    pub fn add(&self, track: Track, file_path: &Path) -> anyhow::Result<()> {
        let file = file_path
            .strip_prefix(&self.dir)
            .map_err(|_| anyhow::anyhow!("downloaded file is outside the cache folder"))?
            .to_string_lossy()
            .into_owned();
        let bytes = std::fs::metadata(file_path)?.len();
        let mut index = self.index.lock().unwrap();
        index.retain(|c| c.track.id != track.id);
        index.push(CachedTrack { track, file, bytes });
        self.persist(&index);
        Ok(())
    }

    pub fn remove(&self, id: &str) -> bool {
        let mut index = self.index.lock().unwrap();
        let Some(pos) = index.iter().position(|c| c.track.id == id) else {
            return false;
        };
        let gone = index.remove(pos);
        let _ = std::fs::remove_file(self.dir.join(&gone.file));
        self.persist(&index);
        true
    }

    /// Cached tracks whose title, artist or album contains every word of `query` ("" = all).
    pub fn search(&self, query: &str) -> Vec<Track> {
        let words: Vec<String> = query
            .to_lowercase()
            .split_whitespace()
            .map(str::to_owned)
            .collect();
        self.index
            .lock()
            .unwrap()
            .iter()
            .filter(|c| {
                let hay = format!("{} {} {}", c.track.title, c.track.artist, c.track.album)
                    .to_lowercase();
                words.iter().all(|w| hay.contains(w))
            })
            .map(|c| c.track.clone())
            .collect()
    }

    pub fn job(&self) -> CacheJob {
        self.job.lock().unwrap().clone()
    }

    /// Mark a job as started. False if one is already running.
    pub fn begin_job(&self, total: usize) -> bool {
        let mut job = self.job.lock().unwrap();
        if job.running {
            return false;
        }
        *job = CacheJob {
            running: true,
            total,
            ..Default::default()
        };
        true
    }

    pub fn update_job(&self, f: impl FnOnce(&mut CacheJob)) {
        f(&mut self.job.lock().unwrap());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: &str, title: &str, artist: &str) -> Track {
        Track {
            id: id.into(),
            title: title.into(),
            artist: artist.into(),
            ..Default::default()
        }
    }

    #[test]
    fn cache_index_add_search_remove_and_reload() {
        let dir = std::env::temp_dir().join(format!("homepod-mcache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cache = MusicCache::new_in(&dir);
        std::fs::create_dir_all(cache.dir()).unwrap();

        let f1 = cache.dir().join("one.mp3");
        let f2 = cache.dir().join("two.mp3");
        std::fs::write(&f1, vec![0u8; 100]).unwrap();
        std::fs::write(&f2, vec![0u8; 50]).unwrap();
        cache
            .add(track("a", "Blue in Green", "Miles Davis"), &f1)
            .unwrap();
        cache
            .add(track("b", "So What", "Miles Davis"), &f2)
            .unwrap();
        assert!(cache
            .add(track("c", "Outside", "X"), Path::new("/tmp/elsewhere.mp3"))
            .is_err());

        assert_eq!(cache.total_bytes(), 150);
        assert_eq!(cache.find("a").unwrap(), f1);
        assert_eq!(cache.search("").len(), 2);
        assert_eq!(cache.search("miles green").len(), 1);
        assert!(cache.search("coltrane").is_empty());

        // A file that vanished is not offered after a restart.
        std::fs::remove_file(&f2).unwrap();
        let again = MusicCache::new_in(&dir);
        assert_eq!(again.list().len(), 1);
        assert!(again.remove("a"));
        assert!(!f1.exists());
        assert!(!again.remove("a"));

        assert!(again.begin_job(3));
        assert!(!again.begin_job(1), "only one job at a time");
        again.update_job(|j| j.running = false);
        assert!(again.begin_job(1));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
