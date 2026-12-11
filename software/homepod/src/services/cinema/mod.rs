//! Offline Movies / Series player (Tools tab), playing through `mpv`.
//!
//! * Library: `[movies] movies_dir` (default `/var/lib/homepod/Movies`) and `series_dir` (`/var/lib/homepod/Series`);
//!   when a default folder does not exist (a dev PC) `<data_dir>/Movies` and `<data_dir>/Series` are used. Series are read
//!   from `Show/Season 2/file`, `Show/S02/file` or `S02E05` / `2x05` in the file name (`parse_episode`, pure).
//! * Playback: `mpv --hwdec=auto --fs --input-ipc-server=…` started with an argument list (no shell); the JSON IPC socket gives
//!   position, duration, pause, volume and the subtitle / audio tracks, and takes pause, seek, volume, track and stop.
//!   Resume positions and watched marks live in `<data_dir>/state/cinema.json`.
//! * Delete (`Command::CinemaDelete`): a movie, an episode or a whole series is removed from the library folders
//!   ([`library_file`] refuses anything outside them, so a USB drive is never touched) with its resume marks.
//! * Import from a USB drive: services/usbimport.rs copies into these folders.
//! * mpv's own input (keyboard, and a CEC remote that the kernel exposes as a keyboard) works besides these commands.
//!
//! DISPLAY HAND-OVER (honest note): the touchscreen UI (Slint, linuxkms) holds the DRM master of the screen, and a second
//! process (mpv `--vo=drm`) cannot take it while the UI keeps it. This module therefore (1) emits `Event::DisplayHandover
//! { to_player: true }` before mpv starts and `{ false }` after it exits, (2) waits `[movies] handover_wait_ms` (default
//! 1500), and (3) runs the optional `[movies] pre_play` / `post_play` argument lists (e.g. a script that stops and starts the
//! UI service). Without such a hand-over, play from Desktop Mode (a Wayland/X session): mpv then draws as a normal
//! full-screen window and needs none of this (`vo = "gpu"`, `output_name` = the monitor name).
//!
//! DEVICE HAND-OVER (`handover` below): on the device, with the speaker UI on screen and no `pre_play` hook, the UI
//! cannot let go of the display in-process. So the app writes a request file and starts the existing Desktop Mode helper
//! (`sudo -n homepod-desktop --from-service`, the one sudo rule that already exists). The helper stops this service,
//! starts MangoWC, plays the file with mpv as the desktop user under a time limit, writes `/run/homepod-movie/result`
//! and ALWAYS brings the speaker UI back (see `deploy/desktop/homepod-desktop`, `movie_*`). If the helper never takes
//! over (rule missing, helper broken) the app notices after `HANDOVER_WAIT`, removes the request and keeps the screen.
//! After the restart the app reads the result and updates the resume mark.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::bus::{Bus, Command, Event};
use crate::services::tooltypes::{
    CinemaItem, CinemaLibrary, CinemaPlayback, CinemaSeason, CinemaShow, CinemaTrack,
};
use crate::services::ServiceState;

mod library;
mod mpv;
mod resume;
mod service;
mod session;

pub use self::library::*;
pub use self::mpv::*;
pub use self::resume::*;
pub use self::service::*;

const NOT_AVAILABLE: &str = "mpv is not available on this machine";
const VIDEO_EXT: &[&str] = &[
    "mkv", "mp4", "m4v", "avi", "mov", "webm", "ts", "mpg", "mpeg", "wmv", "flv",
];
const MAX_FILES: usize = 5000;
const MAX_DEPTH: usize = 5;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct MoviesConfig {
    pub movies_dir: String,
    pub series_dir: String,
    /// "" = mpv's default, "drm" (straight to the screen), "gpu", …
    pub vo: String,
    /// "auto" | "hdmi" | "dsi": which screen mpv fills.
    pub output: String,
    /// Overrides the connector / monitor name chosen by `output` (e.g. "HDMI-A-1").
    pub output_name: String,
    pub audio_device: String,
    pub slang: String,
    pub alang: String,
    pub autonext: bool,
    pub handover_wait_ms: u64,
    /// Longest one movie may play in the Desktop Mode hand-over (minutes); then the speaker UI is forced back.
    pub handover_max_minutes: u64,
    /// Argument lists run before / after playback (no shell), for the display hand-over.
    pub pre_play: Vec<String>,
    pub post_play: Vec<String>,
}

impl Default for MoviesConfig {
    fn default() -> Self {
        Self {
            movies_dir: "/var/lib/homepod/Movies".into(),
            series_dir: "/var/lib/homepod/Series".into(),
            vo: String::new(),
            output: "auto".into(),
            output_name: String::new(),
            audio_device: String::new(),
            slang: String::new(),
            alang: String::new(),
            autonext: true,
            handover_wait_ms: 1500,
            handover_max_minutes: 480,
            pre_play: Vec::new(),
            post_play: Vec::new(),
        }
    }
}

// ---------------------------------------------------------------------------------------------------- device hand-over

pub mod handover;

pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    if !st.tools.cinema.available() {
        tracing::info!("cinema: {NOT_AVAILABLE}");
    }
    let st0 = st.clone();
    rt.spawn_blocking(move || {
        st0.tools.cinema.reconcile(Path::new(handover::RESULT_PATH));
        st0.tools.cinema.scan()
    });
    let mut rx = st.bus.subscribe_commands();
    rt.spawn(async move {
        loop {
            match rx.recv().await {
                Ok(Command::CinemaScan) => {
                    let st2 = st.clone();
                    tokio::task::spawn_blocking(move || st2.tools.cinema.scan());
                }
                Ok(Command::CinemaPlay { id }) => {
                    if let Err(e) = st.tools.cinema.play(&id) {
                        st.bus.emit(Event::Toast(format!("Cinema: {e}")));
                    }
                }
                Ok(Command::CinemaCtl { action, value }) => match action.as_str() {
                    "stop" => st.tools.cinema.stop(),
                    "next" => {
                        if let Err(e) = st.tools.cinema.next() {
                            st.bus.emit(Event::Toast(format!("Cinema: {e}")));
                        }
                    }
                    _ => {
                        if let Err(e) = st.tools.cinema.ctl(&action, value) {
                            st.bus.emit(Event::Toast(format!("Cinema: {e}")));
                        }
                    }
                },
                Ok(Command::CinemaWatched { id, watched }) => {
                    st.tools.cinema.set_watched(&id, watched)
                }
                Ok(Command::CinemaDelete { id }) => {
                    let st2 = st.clone();
                    tokio::task::spawn_blocking(move || {
                        let msg = match st2.tools.cinema.delete(&id) {
                            Ok(name) => format!("Deleted {name} from this device"),
                            Err(e) => format!("Could not delete: {e:#}"),
                        };
                        st2.bus.emit(Event::Toast(msg));
                    });
                }
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
}

#[cfg(test)]
mod tests;
