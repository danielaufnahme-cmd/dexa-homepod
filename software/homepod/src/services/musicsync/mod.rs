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

mod config;
mod library;
mod model;
mod names;
mod subsonic;
mod webdav;

pub use self::config::*;
pub use self::library::*;
pub use self::model::*;
pub use self::names::*;
pub use self::subsonic::*;
pub use self::webdav::*;

const AUDIO_EXT: [&str; 8] = ["mp3", "m4a", "flac", "ogg", "opus", "wav", "aac", "webm"];
const MAX_TRIES: u32 = 3;
const MIN_FREE_BYTES: u64 = 500 * 1024 * 1024;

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
                    if sync_hours > 0 && hours.is_multiple_of(sync_hours) && !lib2.server.kind.is_empty() {
                        let _ = sync_now(&st2).await;
                    }
                }
                c = cmds.recv() => match c {
                    Ok(Command::MusicPinCurrent) => {
                        if let Some(t) = st2.music.current_track() {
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
mod tests;
