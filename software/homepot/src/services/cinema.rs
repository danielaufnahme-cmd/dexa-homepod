//! Offline Movies / Series player (Tools tab), playing through `mpv`.
//!
//! * Library: `[movies] movies_dir` (default `/var/lib/homepot/Movies`) and `series_dir` (`/var/lib/homepot/Series`);
//!   when a default folder does not exist (a dev PC) `<data_dir>/Movies` and `<data_dir>/Series` are used. Series are read
//!   from `Show/Season 2/file`, `Show/S02/file` or `S02E05` / `2x05` in the file name (`parse_episode`, pure).
//! * Playback: `mpv --hwdec=auto --fs --input-ipc-server=…` started with an argument list (no shell); the JSON IPC socket gives
//!   position, duration, pause, volume and the subtitle / audio tracks, and takes pause, seek, volume, track and stop.
//!   Resume positions and watched marks live in `<data_dir>/state/cinema.json`.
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

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::bus::{Bus, Command, Event};
use crate::services::tooltypes::{
    CinemaItem, CinemaLibrary, CinemaPlayback, CinemaSeason, CinemaShow, CinemaTrack,
};
use crate::services::ServiceState;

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
            movies_dir: "/var/lib/homepot/Movies".into(),
            series_dir: "/var/lib/homepot/Series".into(),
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

// ---------------------------------------------------------------------------------------------------- parsing (pure)

pub fn is_video(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| VIDEO_EXT.contains(&e.to_ascii_lowercase().as_str()))
}

const TAGS: &[&str] = &[
    "1080p", "720p", "2160p", "480p", "4k", "bluray", "brrip", "web-dl", "webrip", "hdtv", "x264",
    "x265", "h264", "h265", "hevc", "dvdrip", "remux",
];

/// "The.Matrix.1999.1080p.BluRay" -> "The Matrix 1999"; "Some Film (2001)" stays as it is.
pub fn clean_title(stem: &str) -> String {
    let spaced: String = if stem.contains(' ') {
        stem.to_owned()
    } else {
        stem.replace(['.', '_'], " ")
    };
    let mut out: Vec<&str> = Vec::new();
    for w in spaced.split_whitespace() {
        if TAGS.contains(&w.to_ascii_lowercase().as_str()) {
            break;
        }
        out.push(w);
    }
    let t = out.join(" ");
    let t = t.trim_matches(|c: char| c == '-' || c == ' ').to_owned();
    if t.is_empty() {
        stem.to_owned()
    } else {
        t
    }
}

/// (season, episode, byte range of the marker) of `S02E05`, `s2e5` or `2x05` in a file stem.
pub fn find_season_episode(stem: &str) -> Option<(u32, u32, std::ops::Range<usize>)> {
    let b = stem.as_bytes();
    let digits = |from: usize| -> (u32, usize) {
        let mut i = from;
        let mut v: u32 = 0;
        while i < b.len() && b[i].is_ascii_digit() && i - from < 4 {
            v = v * 10 + (b[i] - b'0') as u32;
            i += 1;
        }
        (v, i)
    };
    for i in 0..b.len() {
        let prev_ok = i == 0 || !b[i - 1].is_ascii_alphanumeric();
        if !prev_ok {
            continue;
        }
        if (b[i] == b's' || b[i] == b'S') && b.get(i + 1).is_some_and(u8::is_ascii_digit) {
            let (s, j) = digits(i + 1);
            if j < b.len()
                && (b[j] == b'e' || b[j] == b'E')
                && b.get(j + 1).is_some_and(u8::is_ascii_digit)
            {
                let (e, k) = digits(j + 1);
                if s <= 99 && e <= 999 {
                    return Some((s, e, i..k));
                }
            }
        }
        if b[i].is_ascii_digit() {
            let (s, j) = digits(i);
            if j < b.len()
                && (b[j] == b'x' || b[j] == b'X')
                && b.get(j + 1).is_some_and(u8::is_ascii_digit)
                && j - i <= 2
            {
                let (e, k) = digits(j + 1);
                let next_digit = b.get(k).is_some_and(u8::is_ascii_digit);
                if s <= 99 && e <= 999 && !next_digit && k - (j + 1) <= 3 && k - (j + 1) >= 2 {
                    return Some((s, e, i..k));
                }
            }
        }
    }
    None
}

/// "Season 2", "season02", "S02", "Staffel 3", "Specials" -> season number.
pub fn parse_season_dir(name: &str) -> Option<u32> {
    let l = name.trim().to_lowercase();
    if l == "specials" || l == "special" {
        return Some(0);
    }
    for p in [
        "season",
        "staffel",
        "serie",
        "série",
        "sezona",
        "saison",
        "temporada",
        "s",
    ] {
        if let Some(rest) = l.strip_prefix(p) {
            let rest = rest.trim_start_matches([' ', '_', '.', '-']);
            if !rest.is_empty() && rest.len() <= 3 && rest.bytes().all(|c| c.is_ascii_digit()) {
                return rest.parse().ok();
            }
        }
    }
    None
}

/// An item of the Series folder from its path relative to that folder.
pub fn parse_episode(rel: &Path) -> Option<CinemaItem> {
    let parts: Vec<String> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    let file = parts.last()?;
    if !is_video(file) {
        return None;
    }
    let stem = Path::new(file).file_stem()?.to_string_lossy().into_owned();
    let marker = find_season_episode(&stem);
    let dir_season = parts.iter().rev().skip(1).find_map(|p| parse_season_dir(p));
    let (mut season, mut episode, mut title_part) = match &marker {
        Some((s, e, r)) => (*s, *e, stem[r.end..].to_owned()),
        None => (dir_season.unwrap_or(1), 0, stem.clone()),
    };
    if marker.is_none() {
        // "E05", "Episode 5" or a leading "05 - Title"
        let l = stem.to_lowercase();
        let lead: String = l.chars().take_while(char::is_ascii_digit).collect();
        if let Some(i) = l
            .find("episode ")
            .map(|i| i + 8)
            .or_else(|| l.find(" e").map(|i| i + 2))
        {
            let n: String = l[i..].chars().take_while(char::is_ascii_digit).collect();
            episode = n.parse().unwrap_or(0);
        } else if !lead.is_empty() && lead.len() <= 3 {
            episode = lead.parse().unwrap_or(0);
            title_part = stem[lead.len()..]
                .trim_start_matches(|c: char| c == ' ' || c == '-' || c == '.' || c == '_')
                .to_owned();
        }
    } else if let Some(ds) = dir_season {
        season = if season == 0 { ds } else { season };
    }
    let show = if parts.len() >= 2 {
        let first = &parts[0];
        if parse_season_dir(first).is_some() {
            find_show_from_name(&stem)
        } else {
            clean_title(first)
        }
    } else {
        find_show_from_name(&stem)
    };
    let mut title = clean_title(title_part.trim());
    if title.is_empty() || title == show {
        title = if episode > 0 {
            format!("Episode {episode}")
        } else {
            clean_title(&stem)
        };
    }
    Some(CinemaItem {
        id: format!("s:{}", parts.join("/")),
        kind: "episode".into(),
        title,
        show,
        season,
        episode,
        ..Default::default()
    })
}

fn find_show_from_name(stem: &str) -> String {
    match find_season_episode(stem) {
        Some((_, _, r)) if r.start > 0 => clean_title(&stem[..r.start]),
        _ => "Unsorted".into(),
    }
}

pub fn parse_movie(rel: &Path) -> Option<CinemaItem> {
    let file = rel.file_name()?.to_string_lossy().into_owned();
    if !is_video(&file) {
        return None;
    }
    let stem = Path::new(&file).file_stem()?.to_string_lossy().into_owned();
    let id: Vec<String> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    Some(CinemaItem {
        id: format!("m:{}", id.join("/")),
        kind: "movie".into(),
        title: clean_title(&stem),
        ..Default::default()
    })
}

/// Video files below `root` (relative paths), bounded in depth and count; symlinked folders are not followed.
pub fn list_videos(root: &Path) -> Vec<PathBuf> {
    fn walk(dir: &Path, rel: &Path, depth: usize, out: &mut Vec<PathBuf>) {
        if depth > MAX_DEPTH || out.len() >= MAX_FILES {
            return;
        }
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<_> = rd.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let name = e.file_name();
            if name.to_string_lossy().starts_with('.') {
                continue;
            }
            let Ok(ft) = e.file_type() else { continue };
            let rel2 = rel.join(&name);
            if ft.is_dir() {
                walk(&e.path(), &rel2, depth + 1, out);
            } else if (ft.is_file() || ft.is_symlink()) && is_video(&name.to_string_lossy()) {
                out.push(rel2);
            }
        }
    }
    let mut out = Vec::new();
    walk(root, Path::new(""), 0, &mut out);
    out
}

pub fn build_library(movies_root: &Path, series_root: &Path) -> CinemaLibrary {
    let mut movies: Vec<CinemaItem> = list_videos(movies_root)
        .iter()
        .filter_map(|p| parse_movie(p))
        .collect();
    for m in &mut movies {
        m.path = movies_root
            .join(m.id.trim_start_matches("m:"))
            .to_string_lossy()
            .into_owned();
    }
    movies.sort_by_key(|m| m.title.to_lowercase());
    let mut shows: Vec<CinemaShow> = Vec::new();
    for p in list_videos(series_root) {
        let Some(mut item) = parse_episode(&p) else {
            continue;
        };
        item.path = series_root.join(&p).to_string_lossy().into_owned();
        let show = match shows
            .iter_mut()
            .position(|s| s.name.eq_ignore_ascii_case(&item.show))
        {
            Some(i) => &mut shows[i],
            None => {
                shows.push(CinemaShow {
                    name: item.show.clone(),
                    seasons: Vec::new(),
                });
                shows.last_mut().unwrap()
            }
        };
        match show.seasons.iter_mut().find(|s| s.number == item.season) {
            Some(s) => s.episodes.push(item),
            None => show.seasons.push(CinemaSeason {
                number: item.season,
                episodes: vec![item],
            }),
        }
    }
    for s in &mut shows {
        s.seasons.sort_by_key(|x| x.number);
        for se in &mut s.seasons {
            se.episodes.sort_by(|a, b| {
                (a.episode, a.title.to_lowercase()).cmp(&(b.episode, b.title.to_lowercase()))
            });
        }
    }
    shows.sort_by_key(|s| s.name.to_lowercase());
    CinemaLibrary {
        available: false,
        movies_dir: movies_root.to_string_lossy().into(),
        series_dir: series_root.to_string_lossy().into(),
        movies,
        shows,
    }
}

/// The episode after `id` in the same show (next in the season, else the first of the next season).
pub fn next_episode(lib: &CinemaLibrary, id: &str) -> Option<CinemaItem> {
    for show in &lib.shows {
        let flat: Vec<&CinemaItem> = show
            .seasons
            .iter()
            .flat_map(|s| s.episodes.iter())
            .collect();
        if let Some(i) = flat.iter().position(|e| e.id == id) {
            return flat.get(i + 1).map(|e| (*e).clone());
        }
    }
    None
}

// ---------------------------------------------------------------------------------------------------- resume marks

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Mark {
    pub position_s: f64,
    pub duration_s: f64,
    pub watched: bool,
}

/// Update a mark from a playback position: near the end (last 5 %, or the last 90 s) = watched, position cleared.
pub fn update_mark(mark: &mut Mark, position_s: f64, duration_s: f64) {
    if duration_s > 0.0 {
        mark.duration_s = duration_s;
    }
    let d = mark.duration_s;
    if d > 60.0 && (position_s >= d * 0.95 || position_s >= d - 90.0) {
        mark.watched = true;
        mark.position_s = 0.0;
    } else if position_s >= 5.0 {
        mark.position_s = position_s;
    }
}

/// Where to resume: only when it is worth it (past 10 s and not watched).
pub fn resume_point(mark: Option<&Mark>) -> f64 {
    mark.filter(|m| !m.watched && m.position_s > 10.0)
        .map_or(0.0, |m| (m.position_s - 3.0).max(0.0))
}

// ---------------------------------------------------------------------------------------------------- mpv

fn safe_arg(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 120
        && !s.starts_with('-')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "/_:.,-".contains(c))
}

/// The mpv argument list for one file (never run through a shell).
pub fn build_mpv_argv(path: &str, start_s: f64, ipc: &str, cfg: &MoviesConfig) -> Vec<String> {
    let mut a: Vec<String> = [
        "--hwdec=auto",
        "--fs",
        "--no-terminal",
        "--idle=no",
        "--keep-open=no",
        "--save-position-on-quit=no",
        "--input-default-bindings=yes",
        "--sub-auto=fuzzy",
    ]
    .map(String::from)
    .to_vec();
    a.push(format!("--input-ipc-server={ipc}"));
    if start_s > 0.0 {
        a.push(format!("--start={:.1}", start_s));
    }
    if safe_arg(&cfg.vo) {
        a.push(format!("--vo={}", cfg.vo));
    }
    let name = if !cfg.output_name.is_empty() {
        cfg.output_name.clone()
    } else {
        match cfg.output.as_str() {
            "hdmi" => "HDMI-A-1".into(),
            "dsi" => "DSI-1".into(),
            _ => String::new(),
        }
    };
    if safe_arg(&name) {
        if cfg.vo == "drm" {
            a.push(format!("--drm-connector={name}"));
        } else {
            a.push(format!("--fs-screen-name={name}"));
        }
    }
    if safe_arg(&cfg.audio_device) {
        a.push(format!("--audio-device={}", cfg.audio_device));
    }
    if safe_arg(&cfg.slang) {
        a.push(format!("--slang={}", cfg.slang));
    }
    if safe_arg(&cfg.alang) {
        a.push(format!("--alang={}", cfg.alang));
    }
    a.push("--".into());
    a.push(path.to_owned());
    a
}

#[derive(Debug, PartialEq)]
pub enum MpvMsg {
    Prop(String, Value),
    EndFile(String),
    Other,
}

/// One line of mpv's JSON IPC.
pub fn parse_mpv_line(line: &str) -> MpvMsg {
    let Ok(v) = serde_json::from_str::<Value>(line) else {
        return MpvMsg::Other;
    };
    match v.get("event").and_then(Value::as_str) {
        Some("property-change") => MpvMsg::Prop(
            v.get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            v.get("data").cloned().unwrap_or(Value::Null),
        ),
        Some("end-file") => MpvMsg::EndFile(
            v.get("reason")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
        ),
        _ => MpvMsg::Other,
    }
}

pub fn parse_tracks(list: &Value) -> (Vec<CinemaTrack>, Vec<CinemaTrack>) {
    let (mut subs, mut audio) = (Vec::new(), Vec::new());
    for t in list.as_array().into_iter().flatten() {
        let track = CinemaTrack {
            id: t.get("id").and_then(Value::as_i64).unwrap_or(0),
            title: t
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("")
                .chars()
                .take(60)
                .collect(),
            lang: t
                .get("lang")
                .and_then(Value::as_str)
                .unwrap_or("")
                .chars()
                .take(8)
                .collect(),
            selected: t.get("selected").and_then(Value::as_bool).unwrap_or(false),
        };
        match t.get("type").and_then(Value::as_str) {
            Some("sub") => subs.push(track),
            Some("audio") => audio.push(track),
            _ => {}
        }
    }
    (subs, audio)
}

/// Apply one observed property. Returns true when something visible changed.
pub fn apply_prop(pb: &mut CinemaPlayback, name: &str, data: &Value) -> bool {
    match name {
        "time-pos" => data
            .as_f64()
            .is_some_and(|v| std::mem::replace(&mut pb.position_s, v) != v),
        "duration" => data
            .as_f64()
            .is_some_and(|v| std::mem::replace(&mut pb.duration_s, v) != v),
        "volume" => data
            .as_f64()
            .is_some_and(|v| std::mem::replace(&mut pb.volume, v) != v),
        "pause" => match data.as_bool() {
            Some(p) => {
                let s = if p { "paused" } else { "playing" };
                pb.state != s && {
                    pb.state = s.into();
                    true
                }
            }
            None => false,
        },
        "track-list" => {
            let (s, a) = parse_tracks(data);
            let changed = pb.subtitle_tracks != s || pb.audio_tracks != a;
            pb.subtitle_tracks = s;
            pb.audio_tracks = a;
            changed
        }
        _ => false,
    }
}

/// mpv IPC command for a UI action; None = unknown or out of range.
pub fn ctl_to_mpv(action: &str, value: f64) -> Option<Value> {
    Some(match action {
        "toggle" => json!({"command": ["cycle", "pause"]}),
        "pause" => json!({"command": ["set_property", "pause", true]}),
        "play" => json!({"command": ["set_property", "pause", false]}),
        "seek" if value.abs() <= 36_000.0 => json!({"command": ["seek", value, "relative"]}),
        "seek_abs" if (0.0..=360_000.0).contains(&value) => {
            json!({"command": ["seek", value, "absolute"]})
        }
        "volume" if (0.0..=130.0).contains(&value) => {
            json!({"command": ["set_property", "volume", value]})
        }
        "subtitle" => {
            json!({"command": ["set_property", "sid", if value < 0.0 { Value::from("no") } else { Value::from(value as i64) }]})
        }
        "audio" if value >= 1.0 => json!({"command": ["set_property", "aid", value as i64]}),
        "subtitle_next" => json!({"command": ["cycle", "sub"]}),
        "audio_next" => json!({"command": ["cycle", "audio"]}),
        _ => return None,
    })
}

// ---------------------------------------------------------------------------------------------------- device hand-over

/// The state machine of the device hand-over, apart from mpv itself. Everything here is pure or goes through
/// [`handover::Backend`], so tests run it with a fake. The other half (mpv under a time limit, result file, return of the
/// UI) is the shell part of `deploy/desktop/homepod-desktop` and has its own test.
pub mod handover {
    use std::io;
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use super::{is_video, safe_arg};

    /// Where the root helper reads the request: fixed, because it cannot know a custom data dir.
    pub const DEVICE_DATA_DIR: &str = "/var/lib/homepot";
    pub const REQUEST_REL: &str = "state/cinema-request";
    /// Written by the root helper into a root-owned folder (the homepot-owned state dir would allow symlink tricks).
    pub const RESULT_PATH: &str = "/run/homepod-movie/result";
    /// How long the app waits for the helper to stop it; still alive after this = the hand-over did not happen.
    pub const HANDOVER_WAIT: Duration = Duration::from_secs(30);

    /// What `play` does with a title.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum Strategy {
        /// mpv runs next to this app (dev PC, a Wayland/X session, or the user's own `pre_play` hand-over).
        Direct,
        /// Hand the display to the Desktop Mode helper (device, speaker UI on screen).
        DesktopSession,
        /// Do nothing; the text is the toast.
        Refused(&'static str),
    }

    #[derive(Debug, Clone, Copy)]
    pub struct StrategyInput {
        pub device_build: bool,
        pub has_display_session: bool,
        pub custom_hooks: bool,
        pub helper_installed: bool,
        pub device_data_dir: bool,
        pub desktop_lock_open: bool,
    }

    pub fn choose(i: StrategyInput) -> Strategy {
        if !i.device_build || i.has_display_session || i.custom_hooks {
            Strategy::Direct
        } else if !i.helper_installed || !i.device_data_dir {
            Strategy::Refused("Movies need Desktop Mode, which is not set up on this device")
        } else if !i.desktop_lock_open {
            Strategy::Refused("The privacy lock is closed. Unlock Dexa first.")
        } else {
            Strategy::DesktopSession
        }
    }

    /// One movie for the helper. Rendered as `key=value` lines (no JSON: the helper is a shell script).
    #[derive(Debug, Clone, PartialEq)]
    pub struct MovieRequest {
        pub token: String,
        pub issued: u64,
        pub file: String,
        pub start_s: f64,
        pub max_seconds: u64,
        pub audio_device: String,
        pub alang: String,
        pub slang: String,
    }

    impl MovieRequest {
        /// The file text; refuses anything the helper would refuse (it re-checks every value).
        pub fn render(&self) -> Result<String, String> {
            let clean = |s: &str| !s.contains(['\n', '\r', '\0']);
            if !self.file.starts_with('/') || !clean(&self.file) || !is_video(&self.file) {
                return Err("That file cannot be handed over".into());
            }
            if self.token.is_empty()
                || !self.token.chars().all(|c| c.is_ascii_alphanumeric())
                || self.token.len() > 40
            {
                return Err("Bad hand-over token".into());
            }
            for v in [&self.audio_device, &self.alang, &self.slang] {
                if !v.is_empty() && !safe_arg(v) {
                    return Err(
                        "A player setting has characters the hand-over does not allow".into(),
                    );
                }
            }
            if !(30..=86_400).contains(&self.max_seconds) {
                return Err("Bad time limit".into());
            }
            Ok(format!(
                "token={}\nissued={}\nfile={}\nstart={:.1}\nmax_seconds={}\naudio_device={}\nalang={}\nslang={}\n",
                self.token, self.issued, self.file, self.start_s.max(0.0).min(999_999.0), self.max_seconds, self.audio_device, self.alang, self.slang
            ))
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum ResultStatus {
        Ok,
        Crashed,
        Timeout,
        Failed,
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct MovieResult {
        pub token: String,
        pub status: ResultStatus,
        pub exit: i32,
        pub elapsed_s: u64,
    }

    pub fn parse_result(text: &str) -> Option<MovieResult> {
        let (mut token, mut status, mut exit, mut elapsed) = (None, None, 0, 0);
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            match k {
                "token" => token = Some(v.trim().to_owned()),
                "status" => {
                    status = match v.trim() {
                        "ok" => Some(ResultStatus::Ok),
                        "crashed" => Some(ResultStatus::Crashed),
                        "timeout" => Some(ResultStatus::Timeout),
                        "failed" => Some(ResultStatus::Failed),
                        _ => None,
                    }
                }
                "exit" => exit = v.trim().parse().unwrap_or(0),
                "elapsed" => elapsed = v.trim().parse().unwrap_or(0),
                _ => {}
            }
        }
        Some(MovieResult {
            token: token.filter(|t| !t.is_empty())?,
            status: status?,
            exit,
            elapsed_s: elapsed,
        })
    }

    /// What the app does after the restart with the helper's result: where to resume (if the movie was watched at all)
    /// and what to tell the user.
    #[derive(Debug, Clone, PartialEq)]
    pub struct Outcome {
        pub position_s: Option<f64>,
        pub toast: Option<String>,
    }

    pub fn outcome(start_s: f64, r: &MovieResult) -> Outcome {
        match r.status {
            ResultStatus::Ok => Outcome {
                position_s: Some(start_s + r.elapsed_s as f64),
                toast: None,
            },
            ResultStatus::Timeout => Outcome {
                position_s: Some(start_s + r.elapsed_s as f64),
                toast: Some("The movie hit the time limit and the screen came back".into()),
            },
            ResultStatus::Crashed => Outcome {
                position_s: (r.elapsed_s >= 30).then_some(start_s + r.elapsed_s as f64),
                toast: Some(format!(
                    "The movie player stopped unexpectedly (code {})",
                    r.exit
                )),
            },
            ResultStatus::Failed => Outcome {
                position_s: None,
                toast: Some("Desktop Mode did not start, so the movie did not play".into()),
            },
        }
    }

    /// The side effects of a hand-over request. The real one touches the file system and `sudo`; tests use a fake.
    pub trait Backend: Send + Sync {
        fn write_request(&self, text: &str) -> io::Result<()>;
        fn remove_request(&self);
        /// Start the helper detached (it stops this very service).
        fn launch_helper(&self) -> io::Result<()>;
        /// Has the helper taken over (this process is about to be stopped)? Never true in the real thing: the helper
        /// kills the caller. A fake can flip it to test the success path.
        fn helper_took_over(&self) -> bool;
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum Handoff {
        TookOver,
        /// Nothing changed on screen: the request is removed and the speaker UI still owns the display.
        NotTaken(String),
    }

    /// request -> helper launched -> wait for the takeover. Any failure removes the request again, so the speaker UI
    /// keeps the display and nothing stale can start a movie later.
    pub async fn hand_over(
        b: &dyn Backend,
        req: &MovieRequest,
        wait: Duration,
        poll: Duration,
    ) -> Handoff {
        let text = match req.render() {
            Ok(t) => t,
            Err(e) => return Handoff::NotTaken(e),
        };
        if let Err(e) = b.write_request(&text) {
            b.remove_request();
            return Handoff::NotTaken(format!("Could not write the movie request: {e}"));
        }
        if let Err(e) = b.launch_helper() {
            b.remove_request();
            return Handoff::NotTaken(format!("Desktop Mode did not start: {e}"));
        }
        let deadline = tokio::time::Instant::now() + wait;
        while tokio::time::Instant::now() < deadline {
            if b.helper_took_over() {
                return Handoff::TookOver;
            }
            tokio::time::sleep(poll).await;
        }
        b.remove_request();
        Handoff::NotTaken(
            "Desktop Mode did not take over the screen (is the helper's sudo rule installed?)"
                .into(),
        )
    }

    /// The real backend.
    pub struct SystemBackend {
        pub request_path: PathBuf,
    }

    impl SystemBackend {
        pub fn new(data_dir: &Path) -> Self {
            Self {
                request_path: data_dir.join(REQUEST_REL),
            }
        }
    }

    impl Backend for SystemBackend {
        fn write_request(&self, text: &str) -> io::Result<()> {
            if let Some(d) = self.request_path.parent() {
                std::fs::create_dir_all(d)?;
            }
            let tmp = self.request_path.with_extension("tmp");
            std::fs::write(&tmp, text)?;
            std::fs::rename(&tmp, &self.request_path)
        }

        fn remove_request(&self) {
            let _ = std::fs::remove_file(&self.request_path);
            let _ = std::fs::remove_file(self.request_path.with_extension("tmp"));
        }

        fn launch_helper(&self) -> io::Result<()> {
            use std::process::{Command as Proc, Stdio};
            let argv = crate::services::desktop::start_argv();
            let mut c = Proc::new(argv[0]);
            c.args(&argv[1..])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            #[cfg(unix)]
            {
                use std::os::unix::process::CommandExt;
                c.process_group(0);
            }
            // UNVERIFIED on hardware: sudo -n really starts the helper from the service (NoNewPrivileges=false), the
            // helper stops homepot, MangoWC comes up on the DSI display and mpv draws there.
            c.spawn().map(|_| ())
        }

        fn helper_took_over(&self) -> bool {
            false
        }
    }
}

// ---------------------------------------------------------------------------------------------------- service

#[derive(Default, Serialize, Deserialize)]
struct Stored {
    marks: HashMap<String, Mark>,
    /// A movie handed to the Desktop Mode helper: read back after the restart (`reconcile`).
    #[serde(default)]
    pending: Option<Pending>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Pending {
    token: String,
    id: String,
    start_s: f64,
}

struct Playing {
    gen: u64,
    id: String,
    tx: tokio::sync::mpsc::UnboundedSender<Value>,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
}

pub struct CinemaService {
    bus: Bus,
    cfg: MoviesConfig,
    path: PathBuf,
    movies_root: PathBuf,
    series_root: PathBuf,
    sock: PathBuf,
    stored: Mutex<Stored>,
    library: Mutex<CinemaLibrary>,
    pb: Mutex<CinemaPlayback>,
    playing: Mutex<Option<Playing>>,
    gen: Mutex<u64>,
    rt: tokio::runtime::Handle,
    data_dir: PathBuf,
}

/// The player program. `HOMEPOT_MPV` replaces it (tests use a fake player; nothing else sets it).
fn mpv_bin() -> String {
    std::env::var("HOMEPOT_MPV")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "mpv".into())
}

/// The configured folder, or `<data_dir>/<fallback>` when the (default) folder is not there.
pub fn pick_dir(configured: &str, data_dir: &Path, fallback: &str) -> PathBuf {
    let p = PathBuf::from(configured);
    if p.is_dir() || (!configured.is_empty() && !configured.starts_with("/var/lib/homepot/")) {
        p
    } else {
        data_dir.join(fallback)
    }
}

impl CinemaService {
    pub fn new_in(
        bus: Bus,
        config: &crate::config::Config,
        data_dir: &Path,
        rt: tokio::runtime::Handle,
    ) -> Self {
        let cfg: MoviesConfig = config.section("movies");
        let path = data_dir.join("state").join("cinema.json");
        let stored = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let sock_dir = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .unwrap_or_else(std::env::temp_dir);
        Self {
            bus,
            movies_root: pick_dir(&cfg.movies_dir, data_dir, "Movies"),
            series_root: pick_dir(&cfg.series_dir, data_dir, "Series"),
            cfg,
            path,
            sock: sock_dir.join(format!("homepot-mpv-{}.sock", std::process::id())),
            stored: Mutex::new(stored),
            library: Mutex::new(CinemaLibrary::default()),
            pb: Mutex::new(CinemaPlayback {
                state: "stopped".into(),
                volume: 100.0,
                ..Default::default()
            }),
            playing: Mutex::new(None),
            gen: Mutex::new(0),
            rt,
            data_dir: data_dir.to_path_buf(),
        }
    }

    pub fn available(&self) -> bool {
        let bin = mpv_bin();
        // `binary_exists` wants a bare program name; a test's fake player is a path.
        if bin.contains('/') {
            Path::new(&bin).is_file()
        } else {
            crate::services::toolhub::binary_exists(&bin)
        }
    }

    fn save(&self) {
        if let Some(d) = self.path.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let tmp = self.path.with_extension("json.tmp");
        if let Ok(text) = serde_json::to_string(&*self.stored.lock().unwrap()) {
            if std::fs::write(&tmp, text).is_ok() {
                let _ = std::fs::rename(&tmp, &self.path);
            }
        }
    }

    /// Re-read both folders (blocking file system walk).
    pub fn scan(&self) {
        let lib = build_library(&self.movies_root, &self.series_root);
        *self.library.lock().unwrap() = lib;
        self.emit_library();
    }

    /// The library with resume marks applied.
    pub fn library_view(&self) -> CinemaLibrary {
        let mut lib = self.library.lock().unwrap().clone();
        lib.available = self.available();
        let marks = &self.stored.lock().unwrap().marks;
        let apply = |i: &mut CinemaItem| {
            if let Some(m) = marks.get(&i.id) {
                i.position_s = m.position_s;
                i.duration_s = m.duration_s;
                i.watched = m.watched;
            }
        };
        lib.movies.iter_mut().for_each(apply);
        lib.shows
            .iter_mut()
            .flat_map(|s| s.seasons.iter_mut())
            .flat_map(|s| s.episodes.iter_mut())
            .for_each(apply);
        lib
    }

    pub fn emit_library(&self) {
        self.bus.emit(Event::CinemaLibrary(self.library_view()));
    }

    pub fn emit_playback(&self) {
        self.bus
            .emit(Event::CinemaPlayback(self.pb.lock().unwrap().clone()));
    }

    pub fn find_item(&self, id: &str) -> Option<CinemaItem> {
        let lib = self.library_view();
        lib.movies.iter().find(|m| m.id == id).cloned().or_else(|| {
            lib.shows
                .iter()
                .flat_map(|s| s.seasons.iter())
                .flat_map(|s| s.episodes.iter())
                .find(|e| e.id == id)
                .cloned()
        })
    }

    pub fn set_watched(&self, id: &str, watched: bool) {
        if self.find_item(id).is_none() {
            return;
        }
        {
            let mut g = self.stored.lock().unwrap();
            let m = g.marks.entry(id.to_owned()).or_default();
            m.watched = watched;
            if watched || !watched {
                m.position_s = 0.0;
            }
        }
        self.save();
        self.emit_library();
    }

    pub fn play(self: &Arc<Self>, id: &str) -> Result<()> {
        if !self.available() {
            bail!("{NOT_AVAILABLE}");
        }
        let Some(item) = self.find_item(id) else {
            bail!("That title is not in the library")
        };
        if !Path::new(&item.path).is_file() {
            bail!("The file is gone");
        }
        self.stop();
        let start = resume_point(self.stored.lock().unwrap().marks.get(id));
        match self.strategy() {
            handover::Strategy::Refused(why) => bail!("{why}"),
            handover::Strategy::DesktopSession => {
                return self.play_via_desktop_helper(
                    item,
                    start,
                    Arc::new(handover::SystemBackend::new(&self.data_dir)),
                )
            }
            handover::Strategy::Direct => {}
        }
        let argv = build_mpv_argv(&item.path, start, &self.sock.to_string_lossy(), &self.cfg);
        let gen = {
            let mut g = self.gen.lock().unwrap();
            *g += 1;
            *g
        };
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let (stop_tx, stop_rx) = tokio::sync::oneshot::channel();
        *self.playing.lock().unwrap() = Some(Playing {
            gen,
            id: id.to_owned(),
            tx,
            stop: Some(stop_tx),
        });
        *self.pb.lock().unwrap() = CinemaPlayback {
            state: "loading".into(),
            item: Some(item),
            volume: 100.0,
            ..Default::default()
        };
        self.emit_playback();
        let me = self.clone();
        self.rt
            .spawn(async move { me.run(gen, argv, rx, stop_rx).await });
        Ok(())
    }

    /// How this machine can show a movie right now (see the module notes).
    fn strategy(&self) -> handover::Strategy {
        handover::choose(handover::StrategyInput {
            device_build: cfg!(feature = "pi"),
            has_display_session: ["WAYLAND_DISPLAY", "DISPLAY"]
                .iter()
                .any(|k| std::env::var_os(k).is_some_and(|v| !v.is_empty())),
            custom_hooks: !self.cfg.pre_play.is_empty(),
            helper_installed: Path::new(crate::services::desktop::HELPER).exists(),
            device_data_dir: self.data_dir == Path::new(handover::DEVICE_DATA_DIR),
            desktop_lock_open: crate::services::lock::allowed(crate::services::lock::Area::Desktop),
        })
    }

    /// Device path: hand the display to the Desktop Mode helper. If the helper does not take over, nothing changed on
    /// screen and the playback state goes back to stopped with the reason.
    fn play_via_desktop_helper(
        self: &Arc<Self>,
        item: CinemaItem,
        start: f64,
        backend: Arc<dyn handover::Backend>,
    ) -> Result<()> {
        let issued = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let token = format!("{issued}{}", std::process::id());
        let req = handover::MovieRequest {
            token: token.clone(),
            issued,
            file: item.path.clone(),
            start_s: start,
            max_seconds: self.cfg.handover_max_minutes.clamp(1, 1440) * 60,
            audio_device: self.cfg.audio_device.clone(),
            alang: self.cfg.alang.clone(),
            slang: self.cfg.slang.clone(),
        };
        req.render().map_err(|e| anyhow::anyhow!(e))?;
        self.stored.lock().unwrap().pending = Some(Pending {
            token,
            id: item.id.clone(),
            start_s: start,
        });
        self.save();
        *self.pb.lock().unwrap() = CinemaPlayback {
            state: "loading".into(),
            item: Some(item),
            volume: 100.0,
            ..Default::default()
        };
        self.emit_playback();
        self.bus.emit(Event::DisplayHandover { to_player: true });
        let me = self.clone();
        self.rt.spawn(async move {
            let outcome = handover::hand_over(
                &*backend,
                &req,
                handover::HANDOVER_WAIT,
                Duration::from_millis(250),
            )
            .await;
            if let handover::Handoff::NotTaken(why) = outcome {
                me.stored.lock().unwrap().pending = None;
                me.save();
                me.bus.emit(Event::DisplayHandover { to_player: false });
                *me.pb.lock().unwrap() = CinemaPlayback {
                    state: "stopped".into(),
                    error: why.clone(),
                    volume: 100.0,
                    ..Default::default()
                };
                me.emit_playback();
                me.bus.emit(Event::Toast(format!("Cinema: {why}")));
            }
            // TookOver: this process is being stopped by the helper; the result is read after the restart.
        });
        Ok(())
    }

    /// After a restart: apply the result the Desktop Mode helper left for the movie it was given.
    pub fn reconcile(&self, result_path: &Path) {
        let pending = self.stored.lock().unwrap().pending.take();
        let Some(p) = pending else { return };
        // A stale request must never start a movie later.
        let _ = std::fs::remove_file(self.data_dir.join(handover::REQUEST_REL));
        let result = std::fs::read_to_string(result_path)
            .ok()
            .and_then(|t| handover::parse_result(&t))
            .filter(|r| r.token == p.token);
        if let Some(r) = result {
            let o = handover::outcome(p.start_s, &r);
            if let Some(pos) = o.position_s {
                update_mark(
                    self.stored
                        .lock()
                        .unwrap()
                        .marks
                        .entry(p.id.clone())
                        .or_default(),
                    pos,
                    0.0,
                );
            }
            if let Some(t) = o.toast {
                self.bus.emit(Event::Toast(format!("Cinema: {t}")));
            }
        }
        self.save();
        self.emit_library();
    }

    async fn hook(&self, argv: &[String]) {
        let Some((prog, args)) = argv.split_first() else {
            return;
        };
        let child = tokio::process::Command::new(prog)
            .args(args)
            .stdin(std::process::Stdio::null())
            .kill_on_drop(true)
            .spawn();
        match child {
            Ok(mut c) => {
                if tokio::time::timeout(Duration::from_secs(10), c.wait())
                    .await
                    .is_err()
                {
                    tracing::warn!("cinema: hand-over hook {prog} took longer than 10 s");
                }
            }
            Err(e) => tracing::warn!("cinema: hand-over hook {prog}: {e}"),
        }
    }

    async fn run(
        self: Arc<Self>,
        gen: u64,
        argv: Vec<String>,
        mut rx: tokio::sync::mpsc::UnboundedReceiver<Value>,
        mut stop_rx: tokio::sync::oneshot::Receiver<()>,
    ) {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let _ = std::fs::remove_file(&self.sock);
        self.hook(&self.cfg.pre_play).await;
        self.bus.emit(Event::DisplayHandover { to_player: true });
        tokio::time::sleep(Duration::from_millis(self.cfg.handover_wait_ms.min(10_000))).await;
        let spawned = tokio::process::Command::new(mpv_bin())
            .args(&argv)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .spawn();
        let mut child = match spawned {
            Ok(c) => c,
            Err(e) => {
                self.finish(gen, false, &format!("mpv failed to start: {e}"))
                    .await;
                return;
            }
        };
        let mut ended_naturally = false;
        // Connect to the IPC socket while watching that mpv is still alive.
        let mut stream = None;
        for _ in 0..80 {
            if let Ok(s) = tokio::net::UnixStream::connect(&self.sock).await {
                stream = Some(s);
                break;
            }
            tokio::select! {
                _ = child.wait() => break,
                _ = tokio::time::sleep(Duration::from_millis(100)) => {}
            }
        }
        if let Some(s) = stream {
            let (r, mut w) = s.into_split();
            let mut lines = BufReader::new(r).lines();
            for (i, prop) in ["time-pos", "duration", "pause", "volume", "track-list"]
                .iter()
                .enumerate()
            {
                let _ = w
                    .write_all(
                        format!(
                            "{}\n",
                            json!({"command": ["observe_property", i + 1, prop]})
                        )
                        .as_bytes(),
                    )
                    .await;
            }
            let mut last_emit = std::time::Instant::now() - Duration::from_secs(5);
            let mut last_save = std::time::Instant::now();
            loop {
                tokio::select! {
                    _ = &mut stop_rx => { let _ = w.write_all(b"{\"command\":[\"quit\"]}\n").await; let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await; break; }
                    _ = child.wait() => break,
                    cmd = rx.recv() => if let Some(c) = cmd { let _ = w.write_all(format!("{c}\n").as_bytes()).await; },
                    line = lines.next_line() => match line {
                        Ok(Some(l)) => match parse_mpv_line(&l) {
                            MpvMsg::Prop(name, data) => {
                                let (changed, pos, dur) = {
                                    let mut pb = self.pb.lock().unwrap();
                                    let c = apply_prop(&mut pb, &name, &data);
                                    if pb.state == "loading" && name == "duration" { pb.state = "playing".into(); }
                                    (c, pb.position_s, pb.duration_s)
                                };
                                if changed && (name != "time-pos" || last_emit.elapsed() >= Duration::from_millis(900)) {
                                    last_emit = std::time::Instant::now();
                                    self.emit_playback();
                                }
                                if last_save.elapsed() >= Duration::from_secs(5) {
                                    last_save = std::time::Instant::now();
                                    self.remember(gen, pos, dur);
                                }
                            }
                            MpvMsg::EndFile(reason) => ended_naturally = reason == "eof",
                            MpvMsg::Other => {}
                        },
                        _ => break,
                    },
                }
            }
        } else {
            let _ = child.kill().await;
        }
        let _ = child.wait().await;
        let (pos, dur) = {
            let pb = self.pb.lock().unwrap();
            (pb.position_s, pb.duration_s)
        };
        self.remember(gen, if ended_naturally { dur } else { pos }, dur);
        let next = if ended_naturally && self.cfg.autonext {
            self.playing
                .lock()
                .unwrap()
                .as_ref()
                .filter(|p| p.gen == gen)
                .and_then(|p| next_episode(&self.library_view(), &p.id))
        } else {
            None
        };
        self.finish(gen, ended_naturally, "").await;
        if let Some(n) = next {
            if let Err(e) = self.play(&n.id) {
                self.bus.emit(Event::Toast(format!("Next episode: {e}")));
            }
        }
    }

    fn remember(&self, gen: u64, pos: f64, dur: f64) {
        let id = self
            .playing
            .lock()
            .unwrap()
            .as_ref()
            .filter(|p| p.gen == gen)
            .map(|p| p.id.clone());
        if let Some(id) = id {
            update_mark(
                self.stored.lock().unwrap().marks.entry(id).or_default(),
                pos,
                dur,
            );
            self.save();
        }
    }

    async fn finish(&self, gen: u64, _natural: bool, error: &str) {
        let mine = {
            let mut g = self.playing.lock().unwrap();
            let mine = g.as_ref().is_some_and(|p| p.gen == gen);
            if mine {
                *g = None;
            }
            mine
        };
        let _ = std::fs::remove_file(&self.sock);
        if !mine {
            return; // a newer playback already took over
        }
        self.hook(&self.cfg.post_play).await;
        self.bus.emit(Event::DisplayHandover { to_player: false });
        *self.pb.lock().unwrap() = CinemaPlayback {
            state: "stopped".into(),
            error: error.to_owned(),
            volume: 100.0,
            ..Default::default()
        };
        self.emit_playback();
        self.emit_library();
    }

    pub fn stop(&self) {
        let tx = self
            .playing
            .lock()
            .unwrap()
            .as_mut()
            .and_then(|p| p.stop.take());
        if let Some(tx) = tx {
            let _ = tx.send(());
        }
    }

    pub fn ctl(&self, action: &str, value: f64) -> Result<()> {
        let g = self.playing.lock().unwrap();
        let Some(p) = g.as_ref() else {
            bail!("Nothing is playing")
        };
        let Some(cmd) = ctl_to_mpv(action, value) else {
            bail!("Unknown or out-of-range control")
        };
        let _ = p.tx.send(cmd);
        Ok(())
    }

    pub fn playback(&self) -> CinemaPlayback {
        self.pb.lock().unwrap().clone()
    }

    pub fn next(self: &Arc<Self>) -> Result<()> {
        let id = self.playing.lock().unwrap().as_ref().map(|p| p.id.clone());
        let Some(id) = id else {
            bail!("Nothing is playing")
        };
        let Some(n) = next_episode(&self.library_view(), &id) else {
            bail!("There is no next episode")
        };
        self.play(&n.id)
    }
}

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
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ep(p: &str) -> CinemaItem {
        parse_episode(Path::new(p)).unwrap_or_else(|| panic!("not parsed: {p}"))
    }

    #[test]
    fn season_episode_markers() {
        assert_eq!(
            find_season_episode("Show.S02E05.720p").map(|(s, e, _)| (s, e)),
            Some((2, 5))
        );
        assert_eq!(
            find_season_episode("show s1e12").map(|(s, e, _)| (s, e)),
            Some((1, 12))
        );
        assert_eq!(
            find_season_episode("Show 3x07 Title").map(|(s, e, _)| (s, e)),
            Some((3, 7))
        );
        assert_eq!(find_season_episode("Film 1920x1080"), None);
        assert_eq!(find_season_episode("Passengers"), None);
        assert_eq!(find_season_episode("Seven"), None);
    }

    #[test]
    fn season_directories() {
        assert_eq!(parse_season_dir("Season 2"), Some(2));
        assert_eq!(parse_season_dir("season02"), Some(2));
        assert_eq!(parse_season_dir("S03"), Some(3));
        assert_eq!(parse_season_dir("Staffel 4"), Some(4));
        assert_eq!(parse_season_dir("Specials"), Some(0));
        assert_eq!(parse_season_dir("Sopranos"), None);
        assert_eq!(parse_season_dir("Season"), None);
    }

    #[test]
    fn episodes_from_folders_and_file_names() {
        let a = ep("Breaking Bad/Season 2/Breaking.Bad.S02E05.Breakage.720p.mkv");
        assert_eq!(
            (a.show.as_str(), a.season, a.episode),
            ("Breaking Bad", 2, 5)
        );
        assert_eq!(a.title, "Breakage");
        assert_eq!(
            a.id,
            "s:Breaking Bad/Season 2/Breaking.Bad.S02E05.Breakage.720p.mkv"
        );
        let b = ep("The Show/S01/03 - Pilot.mp4");
        assert_eq!(
            (b.show.as_str(), b.season, b.episode, b.title.as_str()),
            ("The Show", 1, 3, "Pilot")
        );
        let c = ep("Lone.Show.S03E10.mkv");
        assert_eq!(
            (c.show.as_str(), c.season, c.episode, c.title.as_str()),
            ("Lone Show", 3, 10, "Episode 10")
        );
        let d = ep("Anime/Season 1/Episode 7.mkv");
        assert_eq!((d.season, d.episode), (1, 7));
        assert!(parse_episode(Path::new("Show/notes.txt")).is_none());
        assert_eq!(
            clean_title("The.Matrix.1999.1080p.BluRay.x264"),
            "The Matrix 1999"
        );
        assert_eq!(clean_title("Some Film (2001)"), "Some Film (2001)");
    }

    #[test]
    fn scans_a_fake_library_and_finds_the_next_episode() {
        let dir = std::env::temp_dir().join(format!("homepot-cinema-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (m, s) = (dir.join("Movies"), dir.join("Series"));
        for f in [
            "Movies/The.Matrix.1999.1080p.mkv",
            "Movies/sub/Alien (1979).mp4",
            "Movies/readme.txt",
            "Series/Show A/Season 1/Show.A.S01E02.mkv",
            "Series/Show A/Season 1/Show.A.S01E01.mkv",
            "Series/Show A/Season 2/Show.A.S02E01.mkv",
            "Series/Show B/b.1x01.avi",
            "Series/.hidden/x.mkv",
        ] {
            let p = dir.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b"").unwrap();
        }
        let lib = build_library(&m, &s);
        assert_eq!(
            lib.movies
                .iter()
                .map(|x| x.title.as_str())
                .collect::<Vec<_>>(),
            ["Alien (1979)", "The Matrix 1999"]
        );
        assert_eq!(lib.shows.len(), 2);
        let a = &lib.shows[0];
        assert_eq!((a.name.as_str(), a.seasons.len()), ("Show A", 2));
        assert_eq!(
            a.seasons[0]
                .episodes
                .iter()
                .map(|e| e.episode)
                .collect::<Vec<_>>(),
            [1, 2]
        );
        assert!(a.seasons[0].episodes[0].path.ends_with("Show.A.S01E01.mkv"));
        assert_eq!(
            next_episode(&lib, &a.seasons[0].episodes[1].id)
                .unwrap()
                .season,
            2
        );
        assert!(next_episode(&lib, &a.seasons[1].episodes[0].id).is_none());
        assert!(next_episode(&lib, "m:x").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resume_and_watched_marks() {
        let mut m = Mark::default();
        update_mark(&mut m, 2.0, 7200.0);
        assert_eq!(m.position_s, 0.0);
        update_mark(&mut m, 1800.0, 7200.0);
        assert_eq!((m.position_s, m.watched), (1800.0, false));
        assert_eq!(resume_point(Some(&m)), 1797.0);
        update_mark(&mut m, 7150.0, 7200.0);
        assert!(m.watched);
        assert_eq!(m.position_s, 0.0);
        assert_eq!(resume_point(Some(&m)), 0.0);
        assert_eq!(resume_point(None), 0.0);
        let short = Mark {
            position_s: 5.0,
            ..Default::default()
        };
        assert_eq!(resume_point(Some(&short)), 0.0);
    }

    #[test]
    fn mpv_argv_is_exact() {
        let cfg = MoviesConfig::default();
        let a = build_mpv_argv("/m/film.mkv", 12.34, "/run/x.sock", &cfg);
        assert_eq!(&a[..3], ["--hwdec=auto", "--fs", "--no-terminal"]);
        assert!(a.contains(&"--input-ipc-server=/run/x.sock".to_string()));
        assert!(a.contains(&"--start=12.3".to_string()));
        assert_eq!(&a[a.len() - 2..], ["--", "/m/film.mkv"]);
        assert!(!a.iter().any(|x| x.starts_with("--vo")
            || x.starts_with("--drm")
            || x.starts_with("--fs-screen")));
        let drm = MoviesConfig {
            vo: "drm".into(),
            output: "hdmi".into(),
            ..Default::default()
        };
        let a = build_mpv_argv("/m/f.mkv", 0.0, "/s", &drm);
        assert!(
            a.contains(&"--vo=drm".to_string())
                && a.contains(&"--drm-connector=HDMI-A-1".to_string())
        );
        assert!(!a.iter().any(|x| x.starts_with("--start")));
        let evil = MoviesConfig {
            vo: "gpu --script=/tmp/x.lua".into(),
            output_name: "-x".into(),
            slang: "--sub-file=/etc/passwd".into(),
            ..Default::default()
        };
        let a = build_mpv_argv("/m/f.mkv", 0.0, "/s", &evil);
        assert!(!a.iter().any(|x| x.contains("script")
            || x.contains("sub-file")
            || x.starts_with("--fs-screen")));
        // a file name starting with "-" cannot become an option
        assert_eq!(
            &build_mpv_argv("-evil.mkv", 0.0, "/s", &cfg)[a.len() - 2..][0],
            "--"
        );
    }

    #[test]
    fn parses_ipc_lines_and_controls() {
        assert_eq!(
            parse_mpv_line(r#"{"event":"property-change","id":1,"name":"time-pos","data":12.5}"#),
            MpvMsg::Prop("time-pos".into(), json!(12.5))
        );
        assert_eq!(
            parse_mpv_line(r#"{"event":"end-file","reason":"eof"}"#),
            MpvMsg::EndFile("eof".into())
        );
        assert_eq!(parse_mpv_line(r#"{"error":"success"}"#), MpvMsg::Other);
        assert_eq!(parse_mpv_line("garbage"), MpvMsg::Other);
        let mut pb = CinemaPlayback::default();
        assert!(apply_prop(&mut pb, "time-pos", &json!(3.0)));
        assert!(!apply_prop(&mut pb, "time-pos", &json!(3.0)));
        assert!(apply_prop(&mut pb, "pause", &json!(true)) && pb.state == "paused");
        let tracks = json!([{"id":1,"type":"video"},{"id":1,"type":"audio","lang":"eng","selected":true},{"id":2,"type":"sub","title":"English","lang":"en"}]);
        assert!(apply_prop(&mut pb, "track-list", &tracks));
        assert_eq!((pb.audio_tracks.len(), pb.subtitle_tracks.len()), (1, 1));
        assert!(pb.audio_tracks[0].selected);
        assert_eq!(
            ctl_to_mpv("seek", -10.0).unwrap(),
            json!({"command":["seek",-10.0,"relative"]})
        );
        assert!(ctl_to_mpv("seek", 1e9).is_none());
        assert!(ctl_to_mpv("volume", 300.0).is_none());
        assert!(ctl_to_mpv("rm -rf", 0.0).is_none());
        assert_eq!(ctl_to_mpv("subtitle", -1.0).unwrap()["command"][2], "no");
    }

    #[test]
    fn default_dirs_fall_back_to_the_data_dir() {
        let d = Path::new("/data");
        assert_eq!(
            pick_dir("/var/lib/homepot/Nope-Does-Not-Exist", d, "Movies"),
            PathBuf::from("/data/Movies")
        );
        assert_eq!(
            pick_dir("/mnt/disk/Films", d, "Movies"),
            PathBuf::from("/mnt/disk/Films")
        );
    }

    // ------------------------------------------------------------------------------------ device hand-over

    use super::handover::{
        self, Backend, Handoff, MovieRequest, ResultStatus, Strategy, StrategyInput,
    };
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    fn req() -> MovieRequest {
        MovieRequest {
            token: "17123".into(),
            issued: 1_700_000_000,
            file: "/var/lib/homepot/Movies/A Movie (2020).mkv".into(),
            start_s: 61.26,
            max_seconds: 600,
            audio_device: String::new(),
            alang: "de".into(),
            slang: String::new(),
        }
    }

    #[test]
    fn strategy_follows_the_machine() {
        let base = StrategyInput {
            device_build: true,
            has_display_session: false,
            custom_hooks: false,
            helper_installed: true,
            device_data_dir: true,
            desktop_lock_open: true,
        };
        assert_eq!(handover::choose(base), Strategy::DesktopSession);
        assert_eq!(
            handover::choose(StrategyInput {
                device_build: false,
                ..base
            }),
            Strategy::Direct,
            "dev PC"
        );
        assert_eq!(
            handover::choose(StrategyInput {
                has_display_session: true,
                ..base
            }),
            Strategy::Direct,
            "already in a Wayland/X session"
        );
        assert_eq!(
            handover::choose(StrategyInput {
                custom_hooks: true,
                ..base
            }),
            Strategy::Direct,
            "the user's own pre_play hand-over"
        );
        assert!(matches!(
            handover::choose(StrategyInput {
                helper_installed: false,
                ..base
            }),
            Strategy::Refused(_)
        ));
        assert!(matches!(
            handover::choose(StrategyInput {
                device_data_dir: false,
                ..base
            }),
            Strategy::Refused(_)
        ));
        assert!(
            matches!(handover::choose(StrategyInput { desktop_lock_open: false, ..base }), Strategy::Refused(t) if t.contains("lock"))
        );
    }

    #[test]
    fn the_request_text_is_exact_and_refuses_unsafe_values() {
        assert_eq!(
            req().render().unwrap(),
            "token=17123\nissued=1700000000\nfile=/var/lib/homepot/Movies/A Movie (2020).mkv\nstart=61.3\nmax_seconds=600\naudio_device=\nalang=de\nslang=\n"
        );
        for bad in [
            MovieRequest {
                file: "relative.mkv".into(),
                ..req()
            },
            MovieRequest {
                file: "/x/a.mkv\nfile=/etc/passwd".into(),
                ..req()
            },
            MovieRequest {
                file: "/x/a.sh".into(),
                ..req()
            },
            MovieRequest {
                token: "a b".into(),
                ..req()
            },
            MovieRequest {
                alang: "de;rm".into(),
                ..req()
            },
            MovieRequest {
                slang: "--x".into(),
                ..req()
            },
            MovieRequest {
                max_seconds: 5,
                ..req()
            },
        ] {
            assert!(bad.render().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn result_files_parse_and_decide_what_the_app_does() {
        let r = handover::parse_result("token=17123\nstatus=ok\nexit=0\nelapsed=300\n").unwrap();
        assert_eq!((r.status, r.elapsed_s), (ResultStatus::Ok, 300));
        assert_eq!(handover::outcome(60.0, &r).position_s, Some(360.0));
        assert!(handover::outcome(60.0, &r).toast.is_none());
        let crashed =
            handover::parse_result("token=1\nstatus=crashed\nexit=139\nelapsed=4\n").unwrap();
        let o = handover::outcome(0.0, &crashed);
        assert_eq!(
            o.position_s, None,
            "a crash after 4 s is not a watched position"
        );
        assert!(o.toast.unwrap().contains("139"));
        let timeout =
            handover::parse_result("token=1\nstatus=timeout\nexit=124\nelapsed=600\n").unwrap();
        assert_eq!(handover::outcome(0.0, &timeout).position_s, Some(600.0));
        assert!(handover::outcome(0.0, &timeout)
            .toast
            .unwrap()
            .contains("time limit"));
        let failed =
            handover::parse_result("token=unknown\nstatus=failed\nexit=0\nelapsed=0\n").unwrap();
        assert!(handover::outcome(0.0, &failed).toast.is_some());
        for bad in [
            "",
            "status=ok\n",
            "token=1\nstatus=weird\n",
            "token=\nstatus=ok\n",
        ] {
            assert!(handover::parse_result(bad).is_none(), "{bad:?}");
        }
    }

    #[derive(Default)]
    struct Fake {
        fail_write: bool,
        fail_launch: bool,
        takes_over_after_polls: Option<usize>,
        polls: AtomicUsize,
        present: AtomicBool,
        launched: AtomicBool,
    }
    impl Backend for Fake {
        fn write_request(&self, text: &str) -> std::io::Result<()> {
            assert!(text.contains("token=17123"));
            if self.fail_write {
                return Err(std::io::Error::other("disk full"));
            }
            self.present.store(true, Ordering::SeqCst);
            Ok(())
        }
        fn remove_request(&self) {
            self.present.store(false, Ordering::SeqCst);
        }
        fn launch_helper(&self) -> std::io::Result<()> {
            assert!(
                self.present.load(Ordering::SeqCst),
                "the request is on disk before the helper starts"
            );
            self.launched.store(true, Ordering::SeqCst);
            if self.fail_launch {
                Err(std::io::Error::other("sudo: a password is required"))
            } else {
                Ok(())
            }
        }
        fn helper_took_over(&self) -> bool {
            let n = self.polls.fetch_add(1, Ordering::SeqCst) + 1;
            self.takes_over_after_polls.is_some_and(|k| n >= k)
        }
    }
    const WAIT: Duration = Duration::from_millis(120);
    const POLL: Duration = Duration::from_millis(10);

    #[tokio::test]
    async fn hand_over_succeeds_when_the_helper_takes_the_screen() {
        let f = Fake {
            takes_over_after_polls: Some(3),
            ..Default::default()
        };
        assert_eq!(
            handover::hand_over(&f, &req(), WAIT, POLL).await,
            Handoff::TookOver
        );
        assert!(f.launched.load(Ordering::SeqCst));
        assert!(
            f.present.load(Ordering::SeqCst),
            "the helper reads and deletes it, not the app"
        );
    }

    #[tokio::test]
    async fn every_failed_hand_over_leaves_the_speaker_ui_in_charge_and_no_request_behind() {
        for f in [
            Fake {
                fail_write: true,
                ..Default::default()
            },
            Fake {
                fail_launch: true,
                ..Default::default()
            },
            Fake::default(),
        ] {
            let h = handover::hand_over(&f, &req(), WAIT, POLL).await;
            assert!(
                matches!(h, Handoff::NotTaken(ref why) if !why.is_empty()),
                "{h:?}"
            );
            assert!(
                !f.present.load(Ordering::SeqCst),
                "a stale request would start a movie later"
            );
        }
        // The helper that never takes over says why.
        let h = handover::hand_over(&Fake::default(), &req(), WAIT, POLL).await;
        assert!(matches!(h, Handoff::NotTaken(why) if why.contains("sudo rule")));
        // A bad request never reaches the disk or the helper.
        let f = Fake::default();
        let bad = MovieRequest {
            file: "x.sh".into(),
            ..req()
        };
        assert!(matches!(
            handover::hand_over(&f, &bad, WAIT, POLL).await,
            Handoff::NotTaken(_)
        ));
        assert!(!f.launched.load(Ordering::SeqCst));
    }

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("homepot-cinema-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn service(dir: &Path) -> (Arc<CinemaService>, tokio::sync::broadcast::Receiver<Event>) {
        let bus = Bus::new();
        let rx = bus.subscribe();
        let cfg = crate::config::Config::from_toml_str("").unwrap();
        (
            Arc::new(CinemaService::new_in(
                bus,
                &cfg,
                dir,
                tokio::runtime::Handle::current(),
            )),
            rx,
        )
    }

    #[tokio::test]
    async fn after_the_restart_the_result_updates_the_resume_mark_and_clears_the_request() {
        let dir = tmp("reconcile");
        std::fs::create_dir_all(dir.join("state")).unwrap();
        let (svc, mut rx) = service(&dir);
        let backend = handover::SystemBackend::new(&dir);
        backend.write_request("token=1\n").unwrap();
        svc.stored.lock().unwrap().pending = Some(Pending {
            token: "99".into(),
            id: "movie:a".into(),
            start_s: 100.0,
        });
        let result = dir.join("result");
        std::fs::write(&result, "token=99\nstatus=crashed\nexit=139\nelapsed=200\n").unwrap();
        svc.reconcile(&result);
        assert!(svc.stored.lock().unwrap().pending.is_none());
        assert!(!backend.request_path.exists(), "no stale request");
        assert_eq!(
            svc.stored.lock().unwrap().marks["movie:a"].position_s,
            300.0
        );
        let mut toast = String::new();
        while let Ok(e) = rx.try_recv() {
            if let Event::Toast(t) = e {
                toast = t;
            }
        }
        assert!(toast.contains("stopped unexpectedly"), "{toast}");
        // A result for another movie (old token) changes nothing.
        svc.stored.lock().unwrap().pending = Some(Pending {
            token: "100".into(),
            id: "movie:b".into(),
            start_s: 0.0,
        });
        svc.reconcile(&result);
        assert!(!svc.stored.lock().unwrap().marks.contains_key("movie:b"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Direct path, player dies at once: the display still comes back (post hook, DisplayHandover false, state stopped).
    #[tokio::test]
    async fn a_crashing_player_still_hands_the_display_back() {
        let dir = tmp("crash");
        std::fs::create_dir_all(dir.join("Movies")).unwrap();
        std::fs::write(dir.join("Movies/Crash Test (2020).mkv"), b"x").unwrap();
        let fake = dir.join("fake-mpv");
        std::fs::write(&fake, "#!/bin/sh\nexit 3\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        std::env::set_var("HOMEPOT_MPV", &fake);
        let (svc, mut rx) = service(&dir);
        svc.scan();
        let id = svc.library_view().movies[0].id.clone();
        svc.play(&id).unwrap();
        let mut seen = Vec::new();
        let ended = tokio::time::timeout(Duration::from_secs(20), async {
            while let Ok(e) = rx.recv().await {
                if let Event::DisplayHandover { to_player } = e {
                    seen.push(to_player);
                    if !to_player {
                        break;
                    }
                }
            }
        })
        .await;
        std::env::remove_var("HOMEPOT_MPV");
        assert!(ended.is_ok(), "the display never came back: {seen:?}");
        assert_eq!(seen, vec![true, false]);
        assert_eq!(svc.playback().state, "stopped");
        assert!(svc.playing.lock().unwrap().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ------------------------------------------------------------------------------------ the shell half

    /// Runs the movie functions of `deploy/desktop/homepod-desktop` with stub `systemctl`, `runuser`, `pkill`, `pgrep` and a
    /// fake mpv. Returns (result file text, log of the stubs). The UI must come back in every case.
    #[cfg(unix)]
    fn run_movie_script(
        tag: &str,
        mpv_body: &str,
        request: Option<&str>,
        with_socket: bool,
        issued_offset: i64,
    ) -> (String, String) {
        use std::os::unix::fs::PermissionsExt;
        use std::os::unix::net::UnixListener;
        let t = tmp(tag);
        let bin = t.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let stub = |name: &str, body: &str| {
            let p = bin.join(name);
            std::fs::write(&p, format!("#!/bin/bash\n{body}\n")).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        let log = t.join("log");
        stub(
            "systemctl",
            &format!("echo \"systemctl $*\" >>{}", log.display()),
        );
        stub("pkill", &format!("echo \"pkill $*\" >>{}", log.display()));
        stub("pgrep", "exit 1");
        stub("runuser", "shift 3; exec \"$@\"");
        stub("mpv", mpv_body);
        let run = t.join("run");
        std::fs::create_dir_all(&run).unwrap();
        let _listener = with_socket.then(|| UnixListener::bind(run.join("wayland-0")).unwrap());
        let movie = t.join("film.mkv");
        std::fs::write(&movie, b"x").unwrap();
        let reqf = t.join("request");
        if let Some(r) = request {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs() as i64
                + issued_offset;
            std::fs::write(
                &reqf,
                r.replace("@FILE@", &movie.to_string_lossy())
                    .replace("@NOW@", &now.to_string()),
            )
            .unwrap();
        }
        let script = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../deploy/desktop/homepod-desktop"
        );
        let out = std::process::Command::new("bash")
            .arg("-c")
            .arg(format!("set -euo pipefail; export HOMEPOD_DESKTOP_SOURCE_ONLY=1; source {script}; USER_NAME=tester; movie_session_main"))
            .env("PATH", format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()))
            .env("XDG_RUNTIME_DIR", &run)
            .env("HOMEPOD_MOVIE_REQUEST", &reqf)
            .env("HOMEPOD_MOVIE_RESULT_DIR", t.join("res"))
            .env("HOMEPOD_MOVIE_SOCKET_WAIT", "1")
            .env("HOMEPOD_MOVIE_MIN_SECS", "1")
            .env("HOMEPOD_MPV", bin.join("mpv"))
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "script failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let result = std::fs::read_to_string(t.join("res/result")).unwrap_or_default();
        let logt = std::fs::read_to_string(&log).unwrap_or_default();
        assert!(!reqf.exists(), "the request is consumed");
        let _ = std::fs::remove_dir_all(&t);
        (result, logt)
    }

    const REQ: &str = "token=abc1\nissued=@NOW@\nfile=@FILE@\nstart=5.0\nmax_seconds=30\naudio_device=\nalang=de\nslang=\n";

    #[cfg(unix)]
    #[test]
    fn the_helper_always_brings_the_speaker_ui_back() {
        let back = |log: &str| {
            log.contains("systemctl start homepot") && log.contains("pkill -TERM -x mango")
        };
        // Normal end.
        let (r, log) = run_movie_script("sh-ok", "exit 0", Some(REQ), true, 0);
        assert!(
            r.contains("token=abc1") && r.contains("status=ok") && r.contains("exit=0"),
            "{r}"
        );
        assert!(back(&log), "{log}");
        // mpv crashes.
        let (r, log) = run_movie_script("sh-crash", "exit 139", Some(REQ), true, 0);
        assert!(
            r.contains("status=crashed") && r.contains("exit=139"),
            "{r}"
        );
        assert!(back(&log), "{log}");
        // mpv hangs: the script's `timeout` ends it (1 s limit here; the real minimum is 30 s).
        let t0 = std::time::Instant::now();
        let (r, log) = run_movie_script(
            "sh-hang",
            "exec sleep 600",
            Some(&REQ.replace("max_seconds=30", "max_seconds=1")),
            true,
            0,
        );
        assert!(r.contains("status=timeout"), "{r}");
        assert!(back(&log), "{log}");
        assert!(t0.elapsed() < Duration::from_secs(60));
        // No compositor socket appears.
        let (r, log) = run_movie_script("sh-nosock", "exit 0", Some(REQ), false, 0);
        assert!(r.contains("status=failed"), "{r}");
        assert!(back(&log), "{log}");
        // An invalid request (path outside video files, stale) still ends with the UI back and a failed result.
        let (r, log) = run_movie_script(
            "sh-badfile",
            "exit 0",
            Some(&REQ.replace("file=@FILE@", "file=/etc/passwd")),
            true,
            0,
        );
        assert!(r.contains("status=failed"), "{r}");
        assert!(back(&log), "{log}");
        let (r, log) = run_movie_script("sh-stale", "exit 0", Some(REQ), true, -3600);
        assert!(r.contains("status=failed"), "{r}");
        assert!(back(&log), "{log}");
        // No request at all: plain Desktop Mode, nothing is touched.
        let (r, log) = run_movie_script("sh-none", "exit 0", None, true, 0);
        assert!(r.is_empty() && log.is_empty(), "{r} {log}");
    }
}
