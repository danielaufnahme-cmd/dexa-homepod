//! Music playback, YouTube Music search/radio/lyrics, procedural sleep sounds, and play history.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result};
use chrono::{DateTime, Local};
use geonix_player::{MediaMeta, PlaybackState, Player, PlayerEvent, PlayerOptions, Source};
use geonix_yt::{Yt, YtConfig};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::bus::{Bus, Event, LyricLine, Track};
use crate::config::Config;
use crate::services::dexa_link::DexaLinkClient;
use crate::services::music_cache::MusicCache;

const MAX_HISTORY: usize = 200;
const SLEEP_SAMPLE_RATE: u32 = 22_050;
const SLEEP_LOOP_SECS: usize = 8;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub cover_url: String,
    pub duration_s: f64,
    pub played_at: DateTime<Local>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SleepSoundKind {
    Rain,
    BrownNoise,
    WhiteNoise,
    Ocean,
    Forest,
}

impl SleepSoundKind {
    pub fn parse(raw: &str) -> Result<Self> {
        let s = raw.trim().to_lowercase().replace(['-', ' '], "_");
        match s.as_str() {
            "rain" | "rain_sounds" | "rainstorm" => Ok(Self::Rain),
            "brown" | "brown_noise" | "brownnoise" => Ok(Self::BrownNoise),
            "white" | "white_noise" | "whitenoise" => Ok(Self::WhiteNoise),
            "ocean" | "ocean_waves" | "waves" | "sea" => Ok(Self::Ocean),
            "forest" | "rainforest" | "woods" | "nature" => Ok(Self::Forest),
            _ => anyhow::bail!(
                "Unknown sleep sound '{raw}'. Supported: rain, brown_noise, white_noise, ocean, forest."
            ),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Rain => "rain",
            Self::BrownNoise => "brown_noise",
            Self::WhiteNoise => "white_noise",
            Self::Ocean => "ocean",
            Self::Forest => "forest",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Rain => "Rain",
            Self::BrownNoise => "Brown Noise",
            Self::WhiteNoise => "White Noise",
            Self::Ocean => "Ocean Waves",
            Self::Forest => "Forest",
        }
    }
}

struct SleepLoop {
    path: PathBuf,
    fade_task: Option<tokio::task::AbortHandle>,
}

struct MusicInner {
    queue: Vec<Track>,
    queue_pos: usize,
    current: Option<Track>,
    lyrics: Vec<LyricLine>,
    history: Vec<HistoryEntry>,
    session_history: Vec<Track>,
    playing: bool,
    last_position_s: f64,
    user_volume: f32,
    ducked: bool,
    night_mode: bool,
    sleep_loop: Option<SleepLoop>,
    music_sleep_timer: Option<tokio::task::AbortHandle>,
}

pub struct MusicService {
    player: Player,
    yt: Arc<Yt>,
    bus: Bus,
    config: Arc<Config>,
    history_path: PathBuf,
    sleep_dir: PathBuf,
    /// Offline travel music cache (#2).
    pub cache: Arc<MusicCache>,
    rt: tokio::runtime::Handle,
    inner: Arc<Mutex<MusicInner>>,
}

impl MusicService {
    pub fn new(
        bus: Bus,
        config: Arc<Config>,
        data_dir: PathBuf,
        opts: PlayerOptions,
        rt: tokio::runtime::Handle,
    ) -> Arc<Self> {
        let history_path = data_dir.join("history.json");
        let sleep_dir = data_dir.join("sleep");
        let history: Vec<HistoryEntry> = std::fs::read_to_string(&history_path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();

        let (player, rx) = Player::with_options(opts);
        let yt_dir = data_dir.join("music");
        let yt = Arc::new(Yt::new(YtConfig::from_env(Some(yt_dir))));

        let initial_vol = 0.7_f32;
        player.set_volume(initial_vol);

        let svc = Arc::new(Self {
            player,
            yt,
            bus: bus.clone(),
            config,
            history_path,
            sleep_dir,
            cache: Arc::new(MusicCache::new_in(&data_dir)),
            rt: rt.clone(),
            inner: Arc::new(Mutex::new(MusicInner {
                queue: Vec::new(),
                queue_pos: 0,
                current: None,
                lyrics: Vec::new(),
                history,
                session_history: Vec::new(),
                playing: false,
                last_position_s: 0.0,
                user_volume: initial_vol,
                ducked: false,
                night_mode: false,
                sleep_loop: None,
                music_sleep_timer: None,
            })),
        });

        let (etx, mut erx) = tokio::sync::mpsc::unbounded_channel::<PlayerEvent>();
        std::thread::Builder::new()
            .name("homepot-player-ev".into())
            .spawn(move || {
                while let Ok(ev) = rx.recv() {
                    if etx.send(ev).is_err() {
                        break;
                    }
                }
            })
            .ok();

        let svc_ev = svc.clone();
        rt.spawn(async move {
            while let Some(ev) = erx.recv().await {
                svc_ev.handle_player_event(ev).await;
            }
        });

        svc
    }

    async fn handle_player_event(&self, ev: PlayerEvent) {
        match ev {
            PlayerEvent::State(st) => {
                let playing = st == PlaybackState::Playing;
                {
                    let mut g = self.inner.lock().unwrap();
                    g.playing = playing;
                }
                self.bus.emit(Event::Playing(playing));
                if playing {
                    self.bus.emit(Event::WakeScreen);
                }
            }
            PlayerEvent::Position { position, duration } => {
                {
                    let mut g = self.inner.lock().unwrap();
                    g.last_position_s = position;
                }
                self.bus.emit(Event::Position {
                    pos_s: position,
                    dur_s: duration.unwrap_or(0.0),
                });
            }
            PlayerEvent::Ended => {
                let loop_path = {
                    let guard = self.inner.lock().unwrap();
                    guard.sleep_loop.as_ref().map(|s| s.path.clone())
                };
                if let Some(path) = loop_path {
                    self.player.load(Source::file(path), true);
                    return;
                }
                let _ = self.advance_queue(1).await;
            }
            PlayerEvent::Error(e) => {
                tracing::warn!("music player error: {e}");
                self.bus.emit(Event::Toast(format!("Audio error: {e}")));
            }
            PlayerEvent::Loaded { .. }
            | PlayerEvent::AdvancedToPreload { .. }
            | PlayerEvent::MediaKey(_) => {}
        }
    }

    fn effective_volume(inner: &MusicInner) -> f32 {
        let base = if inner.night_mode {
            inner.user_volume.min(0.35)
        } else {
            inner.user_volume
        };
        let mult = if inner.ducked { 0.25 } else { 1.0 };
        (base * mult).clamp(0.0, 1.0)
    }

    fn apply_volume_locked(&self, inner: &MusicInner) {
        let v = Self::effective_volume(inner);
        self.player.set_volume(v);
        self.bus.emit(Event::Volume(v));
    }

    pub fn current_volume(&self) -> f32 {
        let g = self.inner.lock().unwrap();
        Self::effective_volume(&g)
    }

    /// The volume the user set (before night mode and ducking are applied). The gentle alarm ramp returns to this.
    pub fn user_volume(&self) -> f32 {
        self.inner.lock().unwrap().user_volume
    }

    pub fn set_volume(&self, volume: f32) -> f32 {
        let mut g = self.inner.lock().unwrap();
        g.user_volume = volume.clamp(0.0, 1.0);
        self.apply_volume_locked(&g);
        g.user_volume
    }

    pub fn adjust_volume(&self, delta: f32) -> f32 {
        let mut g = self.inner.lock().unwrap();
        g.user_volume = (g.user_volume + delta).clamp(0.0, 1.0);
        self.apply_volume_locked(&g);
        g.user_volume
    }

    pub fn duck(&self, ducked: bool) {
        let mut g = self.inner.lock().unwrap();
        g.ducked = ducked;
        self.apply_volume_locked(&g);
    }

    pub fn set_night_mode(&self, night_mode: bool) {
        let mut g = self.inner.lock().unwrap();
        g.night_mode = night_mode;
        self.apply_volume_locked(&g);
    }

    pub fn pause(&self) {
        {
            let mut g = self.inner.lock().unwrap();
            g.playing = false;
        }
        self.player.pause();
    }

    /// The school mute came on: stop the sound and say so (the play button must not lie).
    pub fn pause_for_mute(&self) {
        let was = self.inner.lock().unwrap().playing;
        self.pause();
        if was {
            self.bus.emit(Event::Playing(false));
        }
    }

    pub fn resume(&self) {
        {
            let mut g = self.inner.lock().unwrap();
            if g.current.is_some() {
                g.playing = true;
            }
        }
        self.player.play();
    }

    pub fn toggle_play(self: &Arc<Self>) -> bool {
        let (is_playing, has_current, has_queue) = {
            let g = self.inner.lock().unwrap();
            (g.playing, g.current.is_some(), !g.queue.is_empty())
        };
        if is_playing {
            self.pause();
            self.bus.emit(Event::Playing(false));
            false
        } else if has_current {
            self.resume();
            self.bus.emit(Event::Playing(true));
            true
        } else if has_queue {
            let svc = self.clone();
            self.rt.spawn(async move {
                let _ = svc.advance_queue(0).await;
            });
            true
        } else {
            false
        }
    }

    /// Toggle favorite / unfavorite for the currently playing track (persisted to `favorites.json`).
    pub fn toggle_favorite(&self) -> Option<(String, bool)> {
        let track = self.inner.lock().unwrap().current.clone()?;
        let fav_path = self.history_path.with_file_name("favorites.json");
        let mut favs: Vec<Track> = std::fs::read_to_string(&fav_path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();

        let added = if let Some(pos) = favs
            .iter()
            .position(|t| t.id == track.id && t.title == track.title)
        {
            favs.remove(pos);
            false
        } else {
            favs.push(track.clone());
            true
        };

        if let Some(parent) = fav_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(&favs) {
            let _ = std::fs::write(&fav_path, json);
        }
        let msg = if added {
            format!("Favorited: {}", track.title)
        } else {
            format!("Unfavorited: {}", track.title)
        };
        self.bus.emit(Event::Toast(msg));
        Some((track.title, added))
    }

    pub async fn next_track(&self) -> Result<Option<Track>> {
        self.advance_queue(1).await
    }

    pub async fn prev_track(&self) -> Result<Option<Track>> {
        enum PrevAction {
            Restart(Track),
            QueueBack,
            FromHistory(Track),
            None,
        }

        let action = {
            let mut g = self.inner.lock().unwrap();
            if g.last_position_s > 5.0 {
                if let Some(cur) = g.current.clone() {
                    g.last_position_s = 0.0;
                    PrevAction::Restart(cur)
                } else {
                    PrevAction::None
                }
            } else if !g.queue.is_empty() && g.queue_pos > 0 {
                PrevAction::QueueBack
            } else {
                let cur_id = g.current.as_ref().map(|c| c.id.clone());
                let mut found = None;
                while let Some(prev) = g.session_history.pop() {
                    if cur_id.as_deref() != Some(prev.id.as_str()) {
                        found = Some(prev);
                        break;
                    }
                }
                if let Some(prev) = found {
                    PrevAction::FromHistory(prev)
                } else if let Some(cur) = g.current.clone() {
                    g.last_position_s = 0.0;
                    PrevAction::Restart(cur)
                } else {
                    PrevAction::None
                }
            }
        };

        match action {
            PrevAction::Restart(cur) => {
                self.seek(0.0);
                Ok(Some(cur))
            }
            PrevAction::QueueBack => self.advance_queue(-1).await,
            PrevAction::FromHistory(prev) => {
                self.start_track(prev.clone()).await?;
                Ok(Some(prev))
            }
            PrevAction::None => Ok(None),
        }
    }

    pub fn set_music_sleep_timer(self: &Arc<Self>, minutes: u64) -> Result<String> {
        if minutes == 0 {
            let mut g = self.inner.lock().unwrap();
            if let Some(h) = g.music_sleep_timer.take() {
                h.abort();
                self.apply_volume_locked(&g);
                drop(g);
                self.bus
                    .emit(Event::Toast("Music sleep timer cancelled".into()));
                return Ok("Cancelled the music sleep timer.".into());
            }
            return Ok("No music sleep timer was active.".into());
        }
        self.set_music_sleep_timer_duration(Duration::from_secs(minutes * 60), Some(minutes))
    }

    pub fn set_music_sleep_timer_duration(
        self: &Arc<Self>,
        total: Duration,
        minutes_label: Option<u64>,
    ) -> Result<String> {
        let saved_vol = {
            let mut g = self.inner.lock().unwrap();
            anyhow::ensure!(g.current.is_some(), "No music is currently playing.");
            if let Some(h) = g.music_sleep_timer.take() {
                h.abort();
            }
            g.user_volume
        };

        let svc = self.clone();
        let fade_dur = Duration::from_secs(60).min(total);
        let wait_dur = total.saturating_sub(fade_dur);
        let handle = self.rt.spawn(async move {
            if !wait_dur.is_zero() {
                tokio::time::sleep(wait_dur).await;
            }
            let steps = 30u32;
            let step_dur = fade_dur / steps.max(1);
            for i in (0..steps).rev() {
                let frac = i as f32 / steps as f32;
                {
                    let g = svc.inner.lock().unwrap();
                    let v = (MusicService::effective_volume(&g) * frac).clamp(0.0, 1.0);
                    svc.player.set_volume(v);
                    svc.bus.emit(Event::Volume(v));
                }
                if !step_dur.is_zero() {
                    tokio::time::sleep(step_dur).await;
                }
            }
            svc.stop();
            let mut g = svc.inner.lock().unwrap();
            g.user_volume = saved_vol;
            svc.apply_volume_locked(&g);
        });

        {
            let mut g = self.inner.lock().unwrap();
            g.music_sleep_timer = Some(handle.abort_handle());
        }

        let msg = match minutes_label {
            Some(m) => format!(
                "Music sleep timer set for {m} minute{}.",
                if m == 1 { "" } else { "s" }
            ),
            None => format!("Music sleep timer set for {}s.", total.as_secs()),
        };
        self.bus.emit(Event::Toast(msg.clone()));
        Ok(msg)
    }

    pub fn seek(&self, pos_s: f64) {
        {
            let mut g = self.inner.lock().unwrap();
            g.last_position_s = pos_s.max(0.0);
        }
        self.player.seek(pos_s.max(0.0));
    }

    pub fn stop(&self) {
        {
            let mut g = self.inner.lock().unwrap();
            if let Some(mut sl) = g.sleep_loop.take() {
                if let Some(h) = sl.fade_task.take() {
                    h.abort();
                }
            }
            if let Some(h) = g.music_sleep_timer.take() {
                h.abort();
            }
            g.current = None;
            g.playing = false;
            g.last_position_s = 0.0;
            g.lyrics.clear();
        }
        self.player.stop();
        self.bus.emit(Event::Playing(false));
        self.bus.emit(Event::NowPlaying(None));
        self.bus.emit(Event::Lyrics(Vec::new()));
    }

    pub fn current_track_and_lyrics(&self) -> (Option<Track>, Vec<LyricLine>) {
        let g = self.inner.lock().unwrap();
        (g.current.clone(), g.lyrics.clone())
    }

    fn record_history(&self, track: &Track) {
        if track.id.starts_with("sleep:") {
            return;
        }
        let mut g = self.inner.lock().unwrap();
        let entry = HistoryEntry {
            id: track.id.clone(),
            title: track.title.clone(),
            artist: track.artist.clone(),
            album: track.album.clone(),
            cover_url: track.cover_url.clone(),
            duration_s: track.duration_s,
            played_at: Local::now(),
        };
        g.history.push(entry);
        if g.history.len() > MAX_HISTORY {
            let excess = g.history.len() - MAX_HISTORY;
            g.history.drain(..excess);
        }
        if let Some(parent) = self.history_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string(&g.history) {
            let tmp = self.history_path.with_extension("json.tmp");
            if std::fs::write(&tmp, json).is_ok() {
                let _ = std::fs::rename(tmp, &self.history_path);
            }
        }
    }

    fn clear_sleep_loop_locked(g: &mut MusicInner) {
        if let Some(mut sl) = g.sleep_loop.take() {
            if let Some(h) = sl.fade_task.take() {
                h.abort();
            }
        }
    }

    pub async fn play_query(&self, query: &str, everywhere: bool) -> Result<String> {
        let q = query.trim();
        anyhow::ensure!(!q.is_empty(), "Music query cannot be empty");

        let res = match self
            .yt
            .handle(
                "search",
                serde_json::json!({ "query": q, "limit": 10 }),
                |_| {},
            )
            .await
        {
            Ok(res) => res,
            // No internet: play what is on the card instead (#2).
            Err(e) => {
                return self
                    .play_cached(Some(q))
                    .await
                    .map_err(|_| anyhow::anyhow!("Music search failed: {e}"));
            }
        };
        let tracks = parse_yt_tracks(&res);
        if tracks.is_empty() {
            anyhow::bail!("No songs found for '{q}'.");
        }

        {
            let mut g = self.inner.lock().unwrap();
            Self::clear_sleep_loop_locked(&mut g);
            g.queue = tracks.clone();
            g.queue_pos = 0;
        }

        let first = tracks[0].clone();
        self.start_track(first.clone()).await?;

        let mut msg = format!(
            "Playing {} by {} (queued {} tracks).",
            first.title,
            first.artist,
            tracks.len()
        );
        if everywhere {
            let link = DexaLinkClient::from_config(&self.config);
            match link.play_on_pc(q, Some(&first)).await {
                Ok(pc_msg) => msg.push_str(&format!(" PC: {pc_msg}")),
                Err(e) => msg.push_str(&format!(" (PC playback unavailable: {e})")),
            }
        }
        Ok(msg)
    }

    pub async fn smart_radio(&self, seed_query: Option<&str>) -> Result<String> {
        let mut seeds: Vec<String> = Vec::new();
        if let Some(q) = seed_query.map(str::trim).filter(|s| !s.is_empty()) {
            let res = self
                .yt
                .handle(
                    "search",
                    serde_json::json!({ "query": q, "limit": 3 }),
                    |_| {},
                )
                .await
                .map_err(|e| anyhow::anyhow!("Seed search failed: {e}"))?;
            for t in parse_yt_tracks(&res) {
                seeds.push(t.id);
            }
        }
        if seeds.is_empty() {
            let g = self.inner.lock().unwrap();
            for h in g.history.iter().rev() {
                if !seeds.contains(&h.id) && !h.id.starts_with("sleep:") {
                    seeds.push(h.id.clone());
                    if seeds.len() >= 5 {
                        break;
                    }
                }
            }
        }
        if seeds.is_empty() {
            // Fallback to a search if history is empty and no seed query given
            return self
                .play_query(seed_query.unwrap_or("ambient focus music"), false)
                .await;
        }

        let res = self
            .yt
            .handle(
                "recommend",
                serde_json::json!({ "seed_video_ids": seeds, "exclude_video_ids": [], "limit": 20 }),
                |_| {},
            )
            .await
            .map_err(|e| anyhow::anyhow!("Smart radio failed: {e}"))?;
        let tracks = parse_yt_tracks(&res);
        if tracks.is_empty() {
            anyhow::bail!("No smart radio recommendations returned.");
        }

        {
            let mut g = self.inner.lock().unwrap();
            Self::clear_sleep_loop_locked(&mut g);
            g.queue = tracks.clone();
            g.queue_pos = 0;
        }
        let first = tracks[0].clone();
        self.start_track(first.clone()).await?;
        Ok(format!(
            "Started smart radio with {} by {} ({} tracks queued).",
            first.title,
            first.artist,
            tracks.len()
        ))
    }

    pub async fn advance_queue(&self, delta: isize) -> Result<Option<Track>> {
        let next_track = {
            let mut g = self.inner.lock().unwrap();
            if g.queue.is_empty() {
                return Ok(None);
            }
            let next_idx = if delta < 0 {
                g.queue_pos.saturating_sub((-delta) as usize)
            } else {
                g.queue_pos + (delta as usize)
            };
            if next_idx >= g.queue.len() {
                g.current = None;
                return Ok(None);
            }
            g.queue_pos = next_idx;
            g.queue[next_idx].clone()
        };
        self.start_track(next_track.clone()).await?;
        Ok(Some(next_track))
    }

    async fn start_track(&self, track: Track) -> Result<()> {
        // A track that is in the offline cache plays from the card, with or without internet.
        // The NVMe library comes first, then the older card cache, then the network.
        let local = crate::services::musicsync::find_local(&track.id)
            .or_else(|| self.cache.find(&track.id));
        let source = match local {
            Some(path) => Source::file(&path),
            None => {
                let stream = self
                    .yt
                    .handle(
                        "stream_url",
                        serde_json::json!({ "video_id": track.id }),
                        |_| {},
                    )
                    .await
                    .map_err(|e| {
                        anyhow::anyhow!("Could not get stream URL for '{}': {e}", track.title)
                    })?;
                let url = stream
                    .get("url")
                    .and_then(|v| v.as_str())
                    .filter(|u| !u.is_empty())
                    .ok_or_else(|| anyhow::anyhow!("Missing audio stream URL"))?;
                Source::url(url)
            }
        };

        self.player.set_metadata(MediaMeta {
            title: track.title.clone(),
            artist: track.artist.clone(),
            album: track.album.clone(),
            cover_url: (!track.cover_url.is_empty()).then(|| track.cover_url.clone()),
            duration: (track.duration_s > 0.0).then_some(track.duration_s),
        });
        self.player.load(source, true);

        {
            let mut g = self.inner.lock().unwrap();
            if let Some(prev) = g.current.take() {
                if !prev.id.starts_with("sleep:") && prev.id != track.id {
                    g.session_history.push(prev);
                    if g.session_history.len() > 50 {
                        g.session_history.remove(0);
                    }
                }
            }
            g.current = Some(track.clone());
            g.playing = true;
            g.last_position_s = 0.0;
            g.lyrics.clear();
        }
        self.record_history(&track);
        crate::services::musicsync::note_played(&track);
        self.bus.emit(Event::NowPlaying(Some(track.clone())));
        self.bus.emit(Event::Playing(true));
        self.bus.emit(Event::WakeScreen);
        self.bus.emit(Event::Lyrics(Vec::new()));

        // Fetch lyrics asynchronously without blocking playback start.
        let yt = self.yt.clone();
        let bus = self.bus.clone();
        let inner = self.inner.clone();
        let t = track;
        self.rt.spawn(async move {
            let lyr = yt
                .handle(
                    "lyrics",
                    serde_json::json!({
                        "video_id": t.id,
                        "title": t.title,
                        "artist": t.artist,
                        "duration_sec": t.duration_s.round() as i64
                    }),
                    |_| {},
                )
                .await;
            if let Ok(v) = lyr {
                let parsed = parse_yt_lyrics(&v);
                {
                    let mut g = inner.lock().unwrap();
                    if g.current.as_ref().map(|c| c.id.as_str()) == Some(t.id.as_str()) {
                        g.lyrics = parsed.clone();
                    }
                }
                bus.emit(Event::Lyrics(parsed));
            }
        });
        Ok(())
    }

    // ------------------------------------------------------- queue & remote DJ (#23)

    /// Search without playing anything.
    pub async fn search(&self, query: &str, limit: usize) -> Result<Vec<Track>> {
        let q = query.trim();
        anyhow::ensure!(!q.is_empty(), "Music query cannot be empty");
        match self
            .yt
            .handle(
                "search",
                serde_json::json!({ "query": q, "limit": limit }),
                |_| {},
            )
            .await
        {
            Ok(res) => Ok(parse_yt_tracks(&res)),
            Err(e) => {
                let cached = self.cache.search(q);
                if cached.is_empty() {
                    anyhow::bail!("Music search failed: {e}");
                }
                Ok(cached)
            }
        }
    }

    /// (queue, position in it, current track, playing, position seconds)
    pub fn queue_state(&self) -> (Vec<Track>, usize, Option<Track>, bool, f64) {
        let g = self.inner.lock().unwrap();
        (
            g.queue.clone(),
            g.queue_pos,
            g.current.clone(),
            g.playing,
            g.last_position_s,
        )
    }

    /// Replace the queue and start playing at `start`.
    pub async fn play_tracks(&self, tracks: Vec<Track>, start: usize) -> Result<Track> {
        anyhow::ensure!(!tracks.is_empty(), "Nothing to play");
        let start = start.min(tracks.len() - 1);
        let first = tracks[start].clone();
        {
            let mut g = self.inner.lock().unwrap();
            Self::clear_sleep_loop_locked(&mut g);
            g.queue = tracks;
            g.queue_pos = start;
        }
        self.start_track(first.clone()).await?;
        Ok(first)
    }

    /// Add to the queue: right after the current track (`next`) or at the end.
    /// With nothing playing the track starts at once.
    pub async fn enqueue(&self, track: Track, next: bool) -> Result<usize> {
        let start_now = {
            let mut g = self.inner.lock().unwrap();
            let idle = g.current.is_none() || g.queue.is_empty();
            if idle {
                Self::clear_sleep_loop_locked(&mut g);
                g.queue = vec![track.clone()];
                g.queue_pos = 0;
            } else if next {
                let at = (g.queue_pos + 1).min(g.queue.len());
                g.queue.insert(at, track.clone());
            } else {
                g.queue.push(track.clone());
            }
            idle
        };
        if start_now {
            self.start_track(track).await?;
        }
        Ok(self.inner.lock().unwrap().queue.len())
    }

    /// Jump to a queue entry.
    pub async fn play_index(&self, index: usize) -> Result<Track> {
        let track = {
            let mut g = self.inner.lock().unwrap();
            anyhow::ensure!(index < g.queue.len(), "No such queue entry");
            g.queue_pos = index;
            g.queue[index].clone()
        };
        self.start_track(track.clone()).await?;
        Ok(track)
    }

    /// Move a queue entry; the playing track keeps playing.
    pub fn reorder_queue(&self, from: usize, to: usize) -> Result<()> {
        let mut g = self.inner.lock().unwrap();
        let len = g.queue.len();
        anyhow::ensure!(from < len && to < len, "Queue position out of range");
        let item = g.queue.remove(from);
        g.queue.insert(to, item);
        let pos = g.queue_pos;
        g.queue_pos = if pos == from {
            to
        } else if from < pos && to >= pos {
            pos - 1
        } else if from > pos && to <= pos {
            pos + 1
        } else {
            pos
        };
        Ok(())
    }

    /// Drop a queue entry (not the one that is playing).
    pub fn remove_from_queue(&self, index: usize) -> Result<()> {
        let mut g = self.inner.lock().unwrap();
        anyhow::ensure!(index < g.queue.len(), "No such queue entry");
        anyhow::ensure!(
            index != g.queue_pos || g.current.is_none(),
            "That track is playing"
        );
        g.queue.remove(index);
        if index < g.queue_pos {
            g.queue_pos -= 1;
        }
        Ok(())
    }

    // ------------------------------------------------------- offline cache (#2)

    pub fn favorites(&self) -> Vec<Track> {
        std::fs::read_to_string(self.history_path.with_file_name("favorites.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    /// Tracks of a playlist link (YouTube Music, Spotify, Apple Music, ...).
    pub async fn playlist_tracks(&self, url: &str) -> Result<Vec<Track>> {
        let res = self
            .yt
            .handle(
                "playlist_info",
                serde_json::json!({ "url": url.trim() }),
                |_| {},
            )
            .await
            .map_err(|e| anyhow::anyhow!("Could not read the playlist: {e}"))?;
        Ok(parse_yt_tracks(&res))
    }

    /// Download `tracks` into the offline cache in the background. Returns how many are new.
    pub fn cache_tracks(self: &Arc<Self>, tracks: Vec<Track>) -> Result<usize> {
        let mut todo: Vec<Track> = Vec::new();
        for t in tracks {
            if !t.id.is_empty()
                && !t.id.starts_with("sleep:")
                && !self.cache.contains(&t.id)
                && !todo.iter().any(|x| x.id == t.id)
            {
                todo.push(t);
            }
        }
        if todo.is_empty() {
            return Ok(0);
        }
        anyhow::ensure!(
            self.cache.begin_job(todo.len()),
            "A download is already running"
        );
        let count = todo.len();
        let svc = self.clone();
        self.rt.spawn(async move {
            let dest = svc.cache.dir().to_string_lossy().into_owned();
            for t in todo {
                svc.cache.update_job(|j| j.current = t.title.clone());
                let params = serde_json::json!({
                    "video_id": t.id,
                    "dest_dir": dest,
                    "audio_kbps": 128,
                    "meta": { "title": t.title, "artist": t.artist, "album": t.album },
                });
                let result = match svc.yt.handle("download", params, |_| {}).await {
                    Ok(v) => match v.get("file_path").and_then(|p| p.as_str()) {
                        Some(p) => svc
                            .cache
                            .add(t.clone(), std::path::Path::new(p))
                            .map_err(|e| e.to_string()),
                        None => Err("no file was written".to_owned()),
                    },
                    Err(e) => Err(e),
                };
                svc.cache.update_job(|j| {
                    j.done += 1;
                    if let Err(e) = result {
                        j.errors.push(format!("{}: {e}", t.title));
                    }
                });
            }
            let job = svc.cache.job();
            svc.cache.update_job(|j| {
                j.running = false;
                j.current.clear();
            });
            let ok = job.done - job.errors.len();
            svc.bus.emit(Event::Toast(format!(
                "Offline music: {ok} of {} saved",
                job.total
            )));
        });
        Ok(count)
    }

    /// Download one track into `dest_dir` (the NVMe library). Returns the audio file written.
    pub async fn download_track_to(
        &self,
        t: &Track,
        dest_dir: &std::path::Path,
    ) -> Result<PathBuf, String> {
        let params = serde_json::json!({
            "video_id": t.id,
            "dest_dir": dest_dir.to_string_lossy(),
            "audio_kbps": 128,
            "meta": { "title": t.title, "artist": t.artist, "album": t.album },
        });
        let v = self.yt.handle("download", params, |_| {}).await?;
        v.get("file_path")
            .and_then(|p| p.as_str())
            .map(PathBuf::from)
            .ok_or_else(|| "no file was written".to_owned())
    }

    /// Play from the offline cache: everything, or what matches `query`.
    pub async fn play_cached(&self, query: Option<&str>) -> Result<String> {
        let mut tracks = self.cache.search(query.unwrap_or(""));
        if tracks.is_empty() && query.is_some() {
            tracks = self.cache.search("");
        }
        anyhow::ensure!(!tracks.is_empty(), "No offline music is saved yet.");
        let count = tracks.len();
        let first = self.play_tracks(tracks, 0).await?;
        Ok(format!(
            "Playing {} by {} from offline music ({count} tracks).",
            first.title, first.artist
        ))
    }

    /// Generate and play a loopable low-RAM sleep sound with optional fade-out timer.
    pub fn play_sleep_sound(
        self: &Arc<Self>,
        kind: SleepSoundKind,
        duration_minutes: Option<u64>,
    ) -> Result<String> {
        let wav_path = ensure_sleep_wav(&self.sleep_dir, kind)?;
        let track = Track {
            id: format!("sleep:{}", kind.as_str()),
            title: format!("{} (Sleep Sound)", kind.display_name()),
            artist: "Dexa Ambient".into(),
            album: "Sleep Sounds".into(),
            cover_url: String::new(),
            duration_s: duration_minutes.map(|m| (m * 60) as f64).unwrap_or(0.0),
        };

        let saved_vol = {
            let mut g = self.inner.lock().unwrap();
            Self::clear_sleep_loop_locked(&mut g);
            g.queue.clear();
            g.queue_pos = 0;
            g.current = Some(track.clone());
            g.playing = true;
            g.last_position_s = 0.0;
            g.lyrics.clear();
            g.user_volume
        };

        self.player.load(Source::file(&wav_path), true);
        self.bus.emit(Event::NowPlaying(Some(track)));
        self.bus.emit(Event::Playing(true));
        self.bus.emit(Event::Lyrics(Vec::new()));

        let fade_task = if let Some(mins) = duration_minutes.filter(|&m| m > 0) {
            let svc = self.clone();
            let total = Duration::from_secs(mins * 60);
            let fade_dur = Duration::from_secs(10).min(total / 2);
            let wait_dur = total.saturating_sub(fade_dur);
            let handle = self.rt.spawn(async move {
                tokio::time::sleep(wait_dur).await;
                let steps = 20u32;
                let step_dur = fade_dur / steps.max(1);
                for i in (0..steps).rev() {
                    let frac = i as f32 / steps as f32;
                    {
                        let g = svc.inner.lock().unwrap();
                        let v = (MusicService::effective_volume(&g) * frac).clamp(0.0, 1.0);
                        svc.player.set_volume(v);
                        svc.bus.emit(Event::Volume(v));
                    }
                    tokio::time::sleep(step_dur).await;
                }
                svc.stop();
                // Restore user's volume after sleep fade completes.
                let mut g = svc.inner.lock().unwrap();
                g.user_volume = saved_vol;
                svc.apply_volume_locked(&g);
            });
            Some(handle.abort_handle())
        } else {
            None
        };

        {
            let mut g = self.inner.lock().unwrap();
            g.sleep_loop = Some(SleepLoop {
                path: wav_path,
                fade_task,
            });
        }

        let suffix = duration_minutes
            .filter(|&m| m > 0)
            .map(|m| format!(" for {m} minutes with fade-out"))
            .unwrap_or_else(|| " (continuous)".into());
        Ok(format!(
            "Playing {} sleep sound{suffix}.",
            kind.display_name()
        ))
    }
}

fn parse_yt_tracks(val: &Value) -> Vec<Track> {
    val.get("tracks")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|t| {
                    let id = t.get("video_id").and_then(|v| v.as_str())?.to_string();
                    let title = t
                        .get("title")
                        .and_then(|v| v.as_str())
                        .unwrap_or("Unknown")
                        .to_string();
                    let artist = t
                        .get("artist")
                        .and_then(|v| v.as_str())
                        .unwrap_or("Unknown artist")
                        .to_string();
                    let album = t
                        .get("album")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let cover_url = t
                        .get("thumbnail_url")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let duration_s = t
                        .get("duration_sec")
                        .and_then(|v| v.as_f64())
                        .unwrap_or(0.0);
                    Some(Track {
                        id,
                        title,
                        artist,
                        album,
                        cover_url,
                        duration_s,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn parse_yt_lyrics(val: &Value) -> Vec<LyricLine> {
    val.get("lines")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|l| {
                    let text = l.get("text").and_then(|v| v.as_str())?.to_string();
                    let t_s = l
                        .get("time_ms")
                        .and_then(|v| v.as_f64())
                        .map(|ms| ms / 1000.0)
                        .unwrap_or(0.0);
                    Some(LyricLine { t_s, text })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Generate a loopable 8-second 16-bit mono WAV file into `dir/sleep_<kind>.wav`.
pub fn ensure_sleep_wav(dir: &PathBuf, kind: SleepSoundKind) -> Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join(format!("sleep_{}.wav", kind.as_str()));
    if path.exists()
        && std::fs::metadata(&path)
            .map(|m| m.len() > 44)
            .unwrap_or(false)
    {
        return Ok(path);
    }
    let pcm = synthesize_sleep_pcm(kind, SLEEP_SAMPLE_RATE, SLEEP_LOOP_SECS);
    let wav = encode_wav_mono_i16(SLEEP_SAMPLE_RATE, &pcm);
    let tmp = path.with_extension("wav.tmp");
    std::fs::write(&tmp, wav).context("write sleep wav")?;
    std::fs::rename(tmp, &path)?;
    Ok(path)
}

pub fn synthesize_sleep_pcm(kind: SleepSoundKind, sample_rate: u32, seconds: usize) -> Vec<i16> {
    let total = sample_rate as usize * seconds;
    let mut buf = vec![0.0_f32; total];
    let mut rng: u64 = 0x9E37_79B9_7F4A_7C15 ^ (kind as u64 + 1);

    let mut next_f32 = || -> f32 {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        let bits = ((rng >> 40) as f32) / ((1u32 << 24) as f32);
        bits * 2.0 - 1.0
    };

    match kind {
        SleepSoundKind::WhiteNoise => {
            let mut lp = 0.0_f32;
            for s in &mut buf {
                let w = next_f32() * 0.22;
                lp = lp * 0.35 + w * 0.65;
                *s = lp;
            }
        }
        SleepSoundKind::BrownNoise => {
            let mut y = 0.0_f32;
            for s in &mut buf {
                y = (y + 0.03 * next_f32()) * 0.985;
                *s = (y * 1.8).clamp(-0.6, 0.6);
            }
        }
        SleepSoundKind::Rain => {
            let mut bed = 0.0_f32;
            let mut drop = 0.0_f32;
            for s in &mut buf {
                let w = next_f32();
                bed = bed * 0.88 + w * 0.12;
                if w > 0.992 {
                    drop += 0.28 * next_f32();
                }
                drop *= 0.975;
                *s = (bed * 0.45 + drop).clamp(-0.7, 0.7);
            }
        }
        SleepSoundKind::Ocean => {
            let mut bed = 0.0_f32;
            let freq = 1.0 / seconds as f32; // exact integer cycles per loop
            for (i, s) in buf.iter_mut().enumerate() {
                let t = i as f32 / sample_rate as f32;
                let swell =
                    0.25 + 0.75 * (0.5 + 0.5 * (2.0 * std::f32::consts::PI * freq * t).sin());
                bed = bed * 0.94 + next_f32() * 0.06;
                *s = (bed * swell * 1.4).clamp(-0.7, 0.7);
            }
        }
        SleepSoundKind::Forest => {
            let mut wind = 0.0_f32;
            let mut chirp_phase = 0.0_f32;
            let mut chirp_env = 0.0_f32;
            for (i, s) in buf.iter_mut().enumerate() {
                let t = i as f32 / sample_rate as f32;
                let breeze = 0.4
                    + 0.6 * (0.5 + 0.5 * (2.0 * std::f32::consts::PI * (t / seconds as f32)).sin());
                let w = next_f32();
                wind = wind * 0.92 + w * 0.08;
                if w > 0.9985 && chirp_env < 0.01 {
                    chirp_env = 0.14;
                }
                chirp_phase += 2.0 * std::f32::consts::PI * 2600.0 / sample_rate as f32;
                let chirp = chirp_phase.sin() * chirp_env;
                chirp_env *= 0.9992;
                *s = (wind * breeze * 0.65 + chirp).clamp(-0.65, 0.65);
            }
        }
    }

    // Crossfade last 0.2s with first 0.2s for seamless looping.
    let fade = (sample_rate as usize / 5).min(total / 4);
    for i in 0..fade {
        let a = i as f32 / fade as f32;
        let tail_idx = total - fade + i;
        let mixed = buf[tail_idx] * (1.0 - a) + buf[i] * a;
        buf[i] = mixed;
    }

    buf.into_iter()
        .map(|s| (s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16)
        .collect()
}

pub fn encode_wav_mono_i16(sample_rate: u32, samples: &[i16]) -> Vec<u8> {
    let data_bytes = (samples.len() * 2) as u32;
    let riff_size = 36 + data_bytes;
    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes()); // PCM chunk size
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM format
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes()); // block align
    out.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for &s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use geonix_player::NullBackend;

    #[tokio::test]
    async fn null_backend_sleep_sound_and_ducking() {
        let dir = std::env::temp_dir().join(format!("homepot-music-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let bus = Bus::new();
        let cfg = Arc::new(Config::default());
        let opts = PlayerOptions::null(NullBackend::with_speed(20.0));
        let svc = MusicService::new(
            bus,
            cfg,
            dir.clone(),
            opts,
            tokio::runtime::Handle::current(),
        );

        svc.set_volume(0.8);
        assert!((svc.current_volume() - 0.8).abs() < 1e-5);
        svc.duck(true);
        assert!((svc.current_volume() - 0.2).abs() < 1e-5); // 25% of 0.8
        svc.duck(false);
        assert!((svc.current_volume() - 0.8).abs() < 1e-5);
        svc.set_night_mode(true);
        assert!((svc.current_volume() - 0.35).abs() < 1e-5); // capped at 0.35

        let msg = svc
            .play_sleep_sound(SleepSoundKind::Rain, Some(10))
            .unwrap();
        assert!(msg.contains("Rain"));
        assert!(dir.join("sleep").join("sleep_rain.wav").exists());

        // Test toggle_play & music sleep timer fade-out
        assert!(svc.inner.lock().unwrap().playing || svc.current_track_and_lyrics().0.is_some());
        svc.pause();
        assert!(!svc.inner.lock().unwrap().playing);
        assert!(svc.toggle_play());
        assert!(svc.inner.lock().unwrap().playing);
        assert!(!svc.toggle_play());
        assert!(!svc.inner.lock().unwrap().playing);

        let st_msg = svc
            .set_music_sleep_timer_duration(Duration::from_millis(80), None)
            .unwrap();
        assert!(st_msg.contains("sleep timer"));
        tokio::time::sleep(Duration::from_millis(220)).await;
        assert!(svc.current_track_and_lyrics().0.is_none());
        assert!((svc.current_volume() - 0.35).abs() < 1e-5); // user_volume restored (capped by night mode)

        svc.stop();

        let _ = std::fs::remove_dir_all(&dir);
    }
}
