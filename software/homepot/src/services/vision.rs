//! Camera vision, face recognition, ambient auto-dimming, QR codes, and custom gesture mapper.
//!
//! Spawns `software/vision/vision.py` (OpenCV + YuNet/SFace + MediaPipe Hands) as a JSON-lines
//! sidecar. Gracefully idles if no camera or OpenCV is present (e.g. on desktop dev).

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command as TokioCommand;

use crate::bus::{Bus, Command, Event};
use crate::services::ServiceState;

/// One enrolled Face ID user. A user only exists together with a face image on disk.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RegisteredFace {
    pub id: String,
    pub name: String,
    /// `"owner"` or `"member"`.
    pub role: String,
    /// File name inside `<data_dir>/vision/faces/`.
    pub image_file: String,
    /// RFC 3339 timestamp.
    pub enrolled_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct VisionSettings {
    pub enabled: bool,
    pub idle_fps: u32,
    pub active_fps: u32,
    /// When true, only wake the screen for registered users with the `owner` role.
    pub wake_owner_only: bool,
    pub ambient_dimming: bool,
    pub away_mode: bool,
    pub greet_on_face: bool,
    /// Custom Gesture Mapper (#12): gesture_id -> action_id.
    pub gesture_map: HashMap<String, String>,
    /// Enrolled Face ID users (each one has a face image).
    pub users: Vec<RegisteredFace>,
}

impl Default for VisionSettings {
    fn default() -> Self {
        let mut gesture_map = HashMap::new();
        // Exact user-specified gesture bindings:
        gesture_map.insert("palm_cycle".into(), "music_toggle_play".into()); // #1 closed->open->closed palm
        gesture_map.insert("swipe_left".into(), "music_next".into()); // #2 air swipe left
        gesture_map.insert("swipe_right".into(), "music_prev".into()); // #2 air swipe right
        gesture_map.insert("swipe_up".into(), "volume_up".into()); // #3 air swipe up
        gesture_map.insert("swipe_down".into(), "volume_down".into()); // #3 air swipe down
        gesture_map.insert("thumb_toggle".into(), "music_toggle_favorite".into()); // #5 thumb closing
        gesture_map.insert("peace_photo".into(), "photo_preview".into()); // #6 peace sign -> photo + buttons
        gesture_map.insert("wave_hello".into(), "greet_voice".into()); // #7 wave -> voice greeting only
        gesture_map.insert("finger_gun".into(), "silent_wake".into()); // #9 finger gun -> silent wake
        gesture_map.insert("meeting_toggle".into(), "toggle_meeting_recording".into()); // OK sign held 1.2 s

        Self {
            enabled: true,
            idle_fps: 10,
            active_fps: 30,
            wake_owner_only: false,
            ambient_dimming: true,
            away_mode: false,
            greet_on_face: true,
            gesture_map,
            users: Vec::new(),
        }
    }
}

impl VisionSettings {
    /// The registered user with this name (case-insensitive), if any.
    pub fn find_user(&self, name: &str) -> Option<&RegisteredFace> {
        let name = name.trim();
        self.users
            .iter()
            .find(|u| u.name.eq_ignore_ascii_case(name))
    }

    pub fn is_owner(&self, name: &str) -> bool {
        self.find_user(name).is_some_and(|u| u.role == "owner")
    }
}

/// Partial update from the web panel. Users are never changed through this.
#[derive(Debug, Default, Deserialize)]
pub struct VisionPatch {
    pub enabled: Option<bool>,
    pub idle_fps: Option<u32>,
    pub active_fps: Option<u32>,
    pub wake_owner_only: Option<bool>,
    pub ambient_dimming: Option<bool>,
    pub away_mode: Option<bool>,
    pub greet_on_face: Option<bool>,
    pub gesture_map: Option<HashMap<String, String>>,
}

const MIN_FACE_SIDE: u32 = 64;
const MAX_FACE_SIDE: u32 = 640;
const MAX_NAME_CHARS: usize = 40;
/// A camera frame older than this is not a live capture any more.
const MAX_CAMERA_FRAME_AGE: Duration = Duration::from_secs(15);

pub struct VisionService {
    bus: Bus,
    state_path: PathBuf,
    snapshot_path: PathBuf,
    faces_dir: PathBuf,
    inner: Mutex<VisionSettings>,
    last_face_name: Mutex<Option<(String, Instant)>>,
    last_greeting: Mutex<Option<Instant>>,
    last_announced: Mutex<Option<(String, Instant)>>,
    vision_dir: PathBuf,
}

impl VisionService {
    pub fn new_in(bus: Bus, data_dir: PathBuf) -> Self {
        let state_path = data_dir.join("state").join("vision.toml");
        let snapshot_path = data_dir.join("vision").join("latest.jpg");
        let faces_dir = data_dir.join("vision").join("faces");
        let mut settings: VisionSettings = std::fs::read_to_string(&state_path)
            .ok()
            .and_then(|s| toml::from_str(&s).ok())
            .unwrap_or_default();
        // Settings saved before the meeting recorder existed: give its gesture the default action.
        settings
            .gesture_map
            .entry("meeting_toggle".into())
            .or_insert_with(|| "toggle_meeting_recording".into());
        // A user without a face image on disk is not a user.
        settings.users.retain(|u| {
            is_safe_file_name(&u.image_file) && faces_dir.join(&u.image_file).is_file()
        });
        Self {
            bus,
            state_path,
            snapshot_path,
            faces_dir,
            inner: Mutex::new(settings),
            last_face_name: Mutex::new(None),
            last_greeting: Mutex::new(None),
            last_announced: Mutex::new(None),
            vision_dir: data_dir.join("vision"),
        }
    }

    pub fn snapshot(&self) -> VisionSettings {
        self.inner.lock().unwrap().clone()
    }

    fn persist(&self, s: &VisionSettings) -> anyhow::Result<()> {
        if let Some(p) = self.state_path.parent() {
            std::fs::create_dir_all(p)?;
        }
        let tmp = self.state_path.with_extension("toml.tmp");
        std::fs::write(&tmp, toml::to_string(s)?)?;
        std::fs::rename(tmp, &self.state_path)?;
        Ok(())
    }

    /// Tell the UI the current Face ID & camera settings.
    pub fn emit_settings(&self) {
        self.bus.emit(settings_event(&self.snapshot()));
    }

    /// Change settings under the lock, save them and notify the UI.
    fn change<R>(&self, f: impl FnOnce(&mut VisionSettings) -> R) -> anyhow::Result<R> {
        let (out, ev) = {
            let mut g = self.inner.lock().unwrap();
            let out = f(&mut g);
            self.persist(&g)?;
            (out, settings_event(&g))
        };
        self.bus.emit(ev);
        Ok(out)
    }

    pub fn apply_patch(&self, p: VisionPatch) -> anyhow::Result<()> {
        self.change(|s| {
            if let Some(v) = p.enabled {
                s.enabled = v;
            }
            if let Some(v) = p.idle_fps {
                s.idle_fps = v.clamp(1, 30);
            }
            if let Some(v) = p.active_fps {
                s.active_fps = v.clamp(5, 60);
            }
            if let Some(v) = p.wake_owner_only {
                s.wake_owner_only = v;
            }
            if let Some(v) = p.ambient_dimming {
                s.ambient_dimming = v;
            }
            if let Some(v) = p.away_mode {
                s.away_mode = v;
            }
            if let Some(v) = p.greet_on_face {
                s.greet_on_face = v;
            }
            if let Some(v) = p.gesture_map {
                s.gesture_map = v;
            }
        })
    }

    /// Flip one on/off setting by key (used by the touchscreen). Returns the new value.
    pub fn toggle(&self, key: &str) -> anyhow::Result<bool> {
        let label = match key {
            "enabled" => "Camera",
            "wake_owner_only" => "Face ID lock",
            "greet_on_face" => "Face greeting",
            "ambient_dimming" => "Auto-dim",
            "away_mode" => "Away mode",
            other => anyhow::bail!("unknown vision setting: {other}"),
        };
        let now_on = self.change(|s| {
            let flag = match key {
                "enabled" => &mut s.enabled,
                "wake_owner_only" => &mut s.wake_owner_only,
                "greet_on_face" => &mut s.greet_on_face,
                "ambient_dimming" => &mut s.ambient_dimming,
                _ => &mut s.away_mode,
            };
            *flag = !*flag;
            *flag
        })?;
        let state = match (key, now_on) {
            ("wake_owner_only", true) => "owner only",
            ("wake_owner_only", false) => "anyone",
            ("ambient_dimming", true) => "camera",
            ("ambient_dimming", false) => "manual",
            ("away_mode", true) => "armed",
            (_, true) => "on",
            (_, false) => "off",
        };
        self.bus.emit(Event::Toast(format!("{label}: {state}")));
        Ok(now_on)
    }

    pub fn face_photo_path(&self, id: &str) -> Option<PathBuf> {
        let g = self.inner.lock().unwrap();
        g.users
            .iter()
            .find(|u| u.id == id)
            .map(|u| self.faces_dir.join(&u.image_file))
    }

    /// The latest camera frame, only if the camera wrote it just now.
    pub fn fresh_camera_frame(&self) -> Option<Vec<u8>> {
        let age = std::fs::metadata(&self.snapshot_path)
            .ok()?
            .modified()
            .ok()?
            .elapsed()
            .ok()?;
        if age > MAX_CAMERA_FRAME_AGE {
            return None;
        }
        std::fs::read(&self.snapshot_path).ok()
    }

    /// Add a user. Fails unless `name` is set and `image_bytes` decode as a real picture:
    /// there is no way to create a user without a face image.
    pub fn enroll(
        &self,
        name: &str,
        role: &str,
        image_bytes: &[u8],
    ) -> anyhow::Result<RegisteredFace> {
        let name = name.trim();
        anyhow::ensure!(!name.is_empty(), "a name is required");
        anyhow::ensure!(name.chars().count() <= MAX_NAME_CHARS, "name is too long");
        anyhow::ensure!(
            !name.chars().any(char::is_control),
            "name has invalid characters"
        );
        let role = match role.trim().to_ascii_lowercase().as_str() {
            "owner" => "owner",
            "member" | "" => "member",
            other => anyhow::bail!("unknown role: {other}"),
        };
        anyhow::ensure!(!image_bytes.is_empty(), "a face image is required");
        let img = image::load_from_memory(image_bytes)
            .map_err(|_| anyhow::anyhow!("the face image is not a valid JPG or PNG"))?;
        anyhow::ensure!(
            img.width() >= MIN_FACE_SIDE && img.height() >= MIN_FACE_SIDE,
            "the face image is too small"
        );
        anyhow::ensure!(
            self.snapshot().find_user(name).is_none(),
            "{name} is already enrolled"
        );

        let img = if img.width().max(img.height()) > MAX_FACE_SIDE {
            img.resize(
                MAX_FACE_SIDE,
                MAX_FACE_SIDE,
                image::imageops::FilterType::Triangle,
            )
        } else {
            img
        };
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 88)
            .encode_image(&img.to_rgb8())?;

        let now = chrono::Local::now();
        let id = format!("{:x}{:04x}", now.timestamp_millis(), next_id_suffix());
        let image_file = format!("{id}.jpg");
        std::fs::create_dir_all(&self.faces_dir)?;
        std::fs::write(self.faces_dir.join(&image_file), jpeg)?;

        let user = RegisteredFace {
            id,
            name: name.to_owned(),
            role: role.to_owned(),
            image_file,
            enrolled_at: now.to_rfc3339_opts(chrono::SecondsFormat::Secs, false),
        };
        let added = user.clone();
        if let Err(e) = self.change(|s| s.users.push(added)) {
            let _ = std::fs::remove_file(self.faces_dir.join(&user.image_file));
            self.inner.lock().unwrap().users.retain(|u| u.id != user.id);
            return Err(e);
        }
        self.bus
            .emit(Event::Toast(format!("Face ID: {} added", user.name)));
        Ok(user)
    }

    /// Remove a user and their face image. Returns false if the id is unknown.
    pub fn remove_user(&self, id: &str) -> anyhow::Result<bool> {
        let removed = self.change(|s| {
            let pos = s.users.iter().position(|u| u.id == id)?;
            Some(s.users.remove(pos))
        })?;
        let Some(user) = removed else {
            return Ok(false);
        };
        if is_safe_file_name(&user.image_file) {
            let _ = std::fs::remove_file(self.faces_dir.join(&user.image_file));
        }
        self.bus
            .emit(Event::Toast(format!("Face ID: {} removed", user.name)));
        Ok(true)
    }

    pub fn recent_face_name(&self) -> Option<String> {
        let g = self.last_face_name.lock().unwrap();
        g.as_ref().and_then(|(name, t)| {
            if t.elapsed() < Duration::from_secs(15) {
                Some(name.clone())
            } else {
                None
            }
        })
    }

    /// True when this face should be announced now: a different face, or two minutes later.
    fn should_announce(&self, name: &str, known: bool) -> bool {
        let key = if known {
            name.to_owned()
        } else {
            String::new()
        };
        let mut g = self.last_announced.lock().unwrap();
        let repeat = g
            .as_ref()
            .is_some_and(|(last, t)| *last == key && t.elapsed() < Duration::from_secs(120));
        if !repeat {
            *g = Some((key, Instant::now()));
        }
        !repeat
    }

    /// Ask the camera sidecar for something by touching `<vision dir>/<name>.request`:
    /// `live` (10 fps `live.jpg`), `hires` (one full-resolution frame), `fingers`, `facefast`.
    pub fn request(&self, name: &str) {
        let _ = std::fs::create_dir_all(&self.vision_dir);
        let _ = std::fs::write(self.vision_dir.join(format!("{name}.request")), b"");
    }

    /// Camera power gate: while `camera.sleep` exists the sidecar skips all heavy computer vision and
    /// only wakes for a `verify` request (radar sees nobody, or only a pet).
    pub fn set_gate(&self, asleep: bool) {
        let flag = self.vision_dir.join("camera.sleep");
        if asleep {
            let _ = std::fs::create_dir_all(&self.vision_dir);
            let _ = std::fs::write(flag, b"");
        } else {
            let _ = std::fs::remove_file(flag);
        }
    }

    /// Where the sidecar writes the 10 fps frames while `live` is requested.
    pub fn live_frame_path(&self) -> PathBuf {
        self.vision_dir.join("live.jpg")
    }

    /// The newest live frame if it is really live (written within the last 3 s).
    pub fn live_frame(&self) -> Option<Vec<u8>> {
        let path = self.live_frame_path();
        let age = std::fs::metadata(&path)
            .ok()?
            .modified()
            .ok()?
            .elapsed()
            .ok()?;
        (age < Duration::from_secs(3))
            .then(|| std::fs::read(&path).ok())
            .flatten()
    }

    /// One full-resolution camera frame (document scan). Waits up to 3 s for the
    /// sidecar; falls back to the small preview frame if only that is there.
    pub async fn capture_hires(&self) -> Option<PathBuf> {
        let asked = std::time::SystemTime::now();
        self.request("hires");
        let hires = self.vision_dir.join("hires.jpg");
        for _ in 0..30 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            let fresh = std::fs::metadata(&hires)
                .ok()
                .and_then(|m| m.modified().ok())
                .is_some_and(|t| t >= asked);
            if fresh {
                return Some(hires);
            }
        }
        let age = std::fs::metadata(&self.snapshot_path)
            .ok()?
            .modified()
            .ok()?
            .elapsed()
            .ok()?;
        (age <= MAX_CAMERA_FRAME_AGE).then(|| self.snapshot_path.clone())
    }

    fn record_face(&self, name: &str) {
        *self.last_face_name.lock().unwrap() = Some((name.to_owned(), Instant::now()));
    }

    fn should_greet_now(&self) -> bool {
        let mut g = self.last_greeting.lock().unwrap();
        let ok = g.map_or(true, |t| t.elapsed() >= Duration::from_secs(120));
        if ok {
            *g = Some(Instant::now());
        }
        ok
    }
}

/// The bus event that carries these settings to the touchscreen.
pub fn settings_event(s: &VisionSettings) -> Event {
    Event::VisionSettings {
        enabled: s.enabled,
        wake_owner_only: s.wake_owner_only,
        greet_on_face: s.greet_on_face,
        ambient_dimming: s.ambient_dimming,
        away_mode: s.away_mode,
        users_count: s.users.len() as u32,
    }
}

fn next_id_suffix() -> u16 {
    static NEXT: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(0);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// A plain file name: no folders, no `..`, not hidden.
pub fn is_safe_file_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && !name.contains("..")
        && !name.contains(['/', '\\', '\0'])
}

/// Result of looking for a face in an image with the camera sidecar's detector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaceCheck {
    Found,
    NotFound,
    /// No detector on this machine (OpenCV missing): the image could not be checked.
    Unavailable,
}

/// Ask `vision.py --check-face` whether the image shows a face.
pub async fn check_face(image_bytes: &[u8], scratch_dir: &std::path::Path) -> FaceCheck {
    let Some(script) = resolve_vision_script() else {
        return FaceCheck::Unavailable;
    };
    let _ = tokio::fs::create_dir_all(scratch_dir).await;
    let tmp = scratch_dir.join(format!("enroll-check-{}.img", next_id_suffix()));
    if tokio::fs::write(&tmp, image_bytes).await.is_err() {
        return FaceCheck::Unavailable;
    }
    let run = TokioCommand::new("python3")
        .arg(&script)
        .arg("--check-face")
        .arg(&tmp)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .status();
    let result = match tokio::time::timeout(Duration::from_secs(12), run).await {
        Ok(Ok(status)) => match status.code() {
            Some(0) => FaceCheck::Found,
            Some(1) => FaceCheck::NotFound,
            _ => FaceCheck::Unavailable,
        },
        _ => FaceCheck::Unavailable,
    };
    let _ = tokio::fs::remove_file(&tmp).await;
    result
}

#[derive(Debug, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
enum VisionEvent {
    FaceDetected {
        #[serde(default)]
        name: String,
        known: bool,
        /// Enrolled face picture that matched (the sidecar knows files, not names).
        #[serde(default)]
        file: String,
        #[serde(default = "default_true")]
        eyes_open: bool,
    },
    Presence {
        detected: bool,
    },
    /// Every 30 s: is somebody at the desk? (health coach, #13)
    PresenceBeat {
        present: bool,
    },
    /// 1-5 fingers held steady right after a wake (#14).
    FingerCount {
        count: u32,
    },
    /// Every 5 s: frames per second of the camera loop (diagnostics, #25).
    Stats {
        fps: f32,
    },
    AmbientLux {
        level: f32,
    },
    Gesture {
        name: String,
        #[serde(default)]
        photo_path: String,
    },
    QrCode {
        payload: String,
    },
    MotionAway {
        photo_path: String,
    },
    /// Answer to `verify.request`: what the radar target is (`person`, `dog`, `cat`, `other`, `unknown_dark`).
    Verify {
        target: String,
        #[serde(default)]
        score: f32,
    },
}

fn default_true() -> bool {
    true
}

fn resolve_vision_script() -> Option<PathBuf> {
    let candidates = [
        PathBuf::from("vision/vision.py"),
        PathBuf::from("software/vision/vision.py"),
        PathBuf::from("../vision/vision.py"),
        PathBuf::from("/opt/homepot/vision/vision.py"),
    ];
    candidates.into_iter().find(|p| p.is_file())
}

pub fn spawn(bus: Bus, st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    rt.spawn(async move {
        let Some(script) = resolve_vision_script() else {
            tracing::info!("vision/vision.py not found; camera sidecar disabled");
            return;
        };
        let vision_dir = st.data_dir.join("vision");
        let _ = std::fs::create_dir_all(vision_dir.join("faces"));

        loop {
            let cfg = st.vision.snapshot();
            // A class recording and both carry modes: the camera process is not running at all.
            if !cfg.enabled || !crate::services::school::camera_allowed() {
                tokio::time::sleep(Duration::from_secs(3)).await;
                continue;
            }

            let mut child = match TokioCommand::new("python3")
                .arg(&script)
                .arg("--data-dir")
                .arg(&vision_dir)
                .arg("--models-dir")
                .arg(st.data_dir.join("models"))
                .arg("--idle-fps")
                .arg(cfg.idle_fps.to_string())
                .arg("--active-fps")
                .arg(cfg.active_fps.to_string())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .kill_on_drop(true)
                .spawn()
            {
                Ok(c) => c,
                Err(e) => {
                    tracing::warn!("failed to spawn vision.py: {e}");
                    tokio::time::sleep(Duration::from_secs(10)).await;
                    continue;
                }
            };

            let Some(stdout) = child.stdout.take() else {
                tokio::time::sleep(Duration::from_secs(5)).await;
                continue;
            };
            let mut lines = BufReader::new(stdout).lines();
            let mut camera_off = false;
            loop {
                let line = tokio::select! {
                    l = lines.next_line() => l,
                    _ = tokio::time::sleep(Duration::from_secs(1)) => {
                        if crate::services::school::camera_allowed() { continue; }
                        camera_off = true;
                        break;
                    }
                };
                let Ok(Some(line)) = line else { break };
                if let Ok(ev) = serde_json::from_str::<VisionEvent>(&line) {
                    handle_vision_event(ev, &bus, &st);
                }
            }

            if camera_off {
                tracing::info!("camera off: class recording or carry mode");
                let _ = child.kill().await;
                continue;
            }
            let _ = child.wait().await;
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    });
}

fn handle_vision_event(ev: VisionEvent, bus: &Bus, st: &Arc<ServiceState>) {
    let cfg = st.vision.snapshot();
    if !cfg.enabled {
        return;
    }

    match ev {
        VisionEvent::FaceDetected {
            name,
            known,
            file,
            eyes_open,
        } => {
            // The sidecar reports which enrolled picture matched: turn that into the user's name.
            let name = if name.is_empty() && known {
                cfg.users
                    .iter()
                    .find(|u| u.image_file == file)
                    .map(|u| u.name.clone())
                    .unwrap_or_default()
            } else {
                name
            };
            let known = known && !name.is_empty();
            if known {
                st.vision.record_face(&name);
            }
            // Anti-oversleep (#22): an awake, known face (any face when nobody is enrolled).
            crate::services::oversleep::on_face(st, eyes_open && (known || cfg.users.is_empty()));
            // The camera repeats itself every couple of seconds: announce a face once a while.
            if st.vision.should_announce(&name, known) {
                bus.emit(Event::FaceRecognized {
                    name: name.clone(),
                    known,
                });
            }
            // First-sight morning briefing (#15).
            if known && st.first_sight.claim(chrono::Local::now()) {
                let (st2, who) = (st.clone(), name.clone());
                st.rt.spawn(async move {
                    crate::services::briefing::run_first_sight(&st2, &who).await;
                });
            }

            // Only enrolled users count: owners may wake a locked screen, anyone enrolled is greeted.
            let user = if known { cfg.find_user(&name) } else { None };
            let is_owner = known && cfg.is_owner(&name);
            if !cfg.wake_owner_only || is_owner {
                bus.emit(Event::WakeScreen);
            }
            if let Some(user) = user {
                if cfg.greet_on_face && !bus.dnd() && st.vision.should_greet_now() {
                    bus.send(Command::Speak(format!("Hello, {}!", user.name)));
                }
            }
        }
        VisionEvent::Presence { detected } => {
            if detected && !cfg.wake_owner_only {
                bus.emit(Event::WakeScreen);
            }
        }
        VisionEvent::PresenceBeat { present } => {
            st.coach
                .on_presence(present, st.prefs.snapshot().health_coach, &st.rt);
        }
        VisionEvent::FingerCount { count } => start_finger_timer(st, count),
        VisionEvent::Stats { fps } => st.diag.note_camera_fps(fps),
        VisionEvent::AmbientLux { level } => {
            st.radar.on_lux(level);
            if cfg.ambient_dimming {
                let brightness = (0.12 + level.clamp(0.0, 1.0) * 0.88).clamp(0.10, 1.0);
                bus.send(Command::SetBrightness(brightness));
            }
        }
        VisionEvent::Gesture { name, photo_path } => {
            let action = cfg
                .gesture_map
                .get(&name)
                .map(String::as_str)
                // A gesture map saved before the meeting recorder existed has no entry for it.
                .unwrap_or(if name == "meeting_toggle" {
                    "toggle_meeting_recording"
                } else {
                    "none"
                });
            dispatch_gesture_action(action, &photo_path, bus, st);
        }
        VisionEvent::QrCode { payload } => {
            let trimmed = payload.trim();
            if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
                bus.emit(Event::Toast(format!("QR link detected")));
                tracing::info!("QR URL scanned: {trimmed}");
            } else if trimmed.starts_with("WIFI:") {
                bus.emit(Event::Toast("Wi-Fi QR detected".into()));
            }
        }
        VisionEvent::Verify { target, score } => {
            if let Some(kind) = crate::services::radar::parse_kind(&target) {
                st.radar.on_verify(kind, score);
            }
        }
        VisionEvent::MotionAway { photo_path } => {
            if cfg.away_mode {
                bus.emit(Event::SoundAlert {
                    kind: format!("Motion detected ({photo_path})"),
                    confidence: 1.0,
                });
            }
        }
    }
}

/// #14 Quick finger-count timer: n raised fingers = an n-minute countdown.
pub fn start_finger_timer(st: &Arc<ServiceState>, count: u32) {
    if !(1..=5).contains(&count) {
        return;
    }
    let label = format!("{count} min");
    match st.timers.add_timer(count as u64 * 60, &label) {
        Ok(_) => {
            st.bus.emit(Event::WakeScreen);
            st.bus
                .emit(Event::Toast(format!("{count}-minute timer started")));
            st.bus
                .send(Command::Speak(format!("{count} minute timer started.")));
        }
        Err(e) => tracing::warn!("finger timer failed: {e}"),
    }
}

pub fn dispatch_gesture_action(action: &str, photo_path: &str, bus: &Bus, st: &Arc<ServiceState>) {
    match action {
        "music_toggle_play" => {
            bus.send(Command::MusicTogglePlay);
            bus.emit(Event::Toast("Playback toggled".into()));
        }
        "music_next" => {
            bus.send(Command::MusicNext);
            bus.emit(Event::Toast("Next track".into()));
        }
        "music_prev" => {
            bus.send(Command::MusicPrev);
            bus.emit(Event::Toast("Previous track".into()));
        }
        "volume_up" => bus.send(Command::VolumeDelta(0.10)),
        "volume_down" => bus.send(Command::VolumeDelta(-0.10)),
        "music_toggle_favorite" => bus.send(Command::MusicToggleFavorite),
        "photo_preview" => {
            if !photo_path.is_empty() {
                bus.emit(Event::WakeScreen);
                bus.emit(Event::PhotoPreview {
                    path: photo_path.to_owned(),
                });
            }
        }
        "greet_voice" => {
            let reply = match st.vision.recent_face_name() {
                Some(name) => format!("Hello, {name}!"),
                None => "Hello, how can I help you?".into(),
            };
            bus.send(Command::Speak(reply));
        }
        "silent_wake" => bus.send(Command::StartListeningSilent),
        "toggle_meeting_recording" => bus.send(Command::ToggleMeetingRecording),
        "toggle_night_mode" => {
            let on = !st.settings.snapshot().night_mode;
            bus.send(Command::SetNightMode(on));
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("homepot-vision-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn png(side: u32) -> Vec<u8> {
        let img = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            side,
            side,
            image::Rgb([180, 140, 120]),
        ));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn enrolling_needs_a_name_and_a_real_image() {
        let dir = temp_dir("reject");
        let svc = VisionService::new_in(Bus::new(), dir.clone());
        let face = png(96);

        assert!(svc.enroll("", "owner", &face).is_err(), "no name");
        assert!(svc.enroll("   ", "owner", &face).is_err(), "blank name");
        assert!(svc.enroll("Ana", "owner", &[]).is_err(), "no image");
        assert!(
            svc.enroll("Ana", "owner", b"this is not an image at all")
                .is_err(),
            "garbage bytes"
        );
        assert!(svc.enroll("Ana", "owner", &png(16)).is_err(), "too small");
        assert!(svc.enroll("Ana", "admin", &face).is_err(), "unknown role");

        assert!(svc.snapshot().users.is_empty());
        assert!(
            !dir.join("vision").join("faces").exists(),
            "nothing may be written for a rejected user"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn users_are_saved_with_their_photo_and_can_be_removed() {
        let dir = temp_dir("users");
        let bus = Bus::new();
        let mut events = bus.subscribe();
        let svc = VisionService::new_in(bus.clone(), dir.clone());

        let ana = svc.enroll(" Ana ", "owner", &png(96)).unwrap();
        let ben = svc.enroll("Ben", "", &png(900)).unwrap();
        assert_eq!((ana.name.as_str(), ana.role.as_str()), ("Ana", "owner"));
        assert_eq!(ben.role, "member");
        assert!(
            svc.enroll("ana", "member", &png(96)).is_err(),
            "same name twice"
        );

        let photo = svc.face_photo_path(&ana.id).unwrap();
        assert_eq!(
            photo,
            dir.join("vision")
                .join("faces")
                .join(format!("{}.jpg", ana.id))
        );
        assert_eq!(
            image::guess_format(&std::fs::read(&photo).unwrap()).unwrap(),
            image::ImageFormat::Jpeg
        );
        let big = image::open(svc.face_photo_path(&ben.id).unwrap()).unwrap();
        assert!(big.width() <= MAX_FACE_SIDE && big.height() <= MAX_FACE_SIDE);

        // The UI was told about the first user.
        let first = std::iter::from_fn(|| events.try_recv().ok())
            .find(|e| matches!(e, Event::VisionSettings { .. }));
        assert!(matches!(
            first,
            Some(Event::VisionSettings { users_count: 1, .. })
        ));

        // Saved in state/vision.toml and read back by a fresh service.
        let reloaded = VisionService::new_in(bus.clone(), dir.clone()).snapshot();
        assert_eq!(reloaded.users, vec![ana.clone(), ben.clone()]);
        assert!(reloaded.is_owner("ANA") && !reloaded.is_owner("Ben") && !reloaded.is_owner("Zoe"));
        assert!(reloaded.find_user("ben").is_some());

        assert!(svc.remove_user(&ana.id).unwrap());
        assert!(!svc.remove_user(&ana.id).unwrap(), "already gone");
        assert!(!photo.exists());
        assert_eq!(
            VisionService::new_in(bus, dir.clone()).snapshot().users,
            vec![ben]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_user_whose_photo_is_missing_is_dropped_on_load() {
        let dir = temp_dir("orphan");
        std::fs::create_dir_all(dir.join("state")).unwrap();
        let mut s = VisionSettings::default();
        s.users.push(RegisteredFace {
            id: "x1".into(),
            name: "Ghost".into(),
            role: "owner".into(),
            image_file: "x1.jpg".into(),
            enrolled_at: "2026-01-01T00:00:00+00:00".into(),
        });
        std::fs::write(
            dir.join("state").join("vision.toml"),
            toml::to_string(&s).unwrap(),
        )
        .unwrap();
        // The old single `owner_name` field is ignored, not an error.
        let legacy = "owner_name = \"Daniel\"\nwake_owner_only = true\n";
        assert!(
            toml::from_str::<VisionSettings>(legacy)
                .unwrap()
                .wake_owner_only
        );

        assert!(VisionService::new_in(Bus::new(), dir.clone())
            .snapshot()
            .users
            .is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn toggling_saves_and_notifies_the_ui() {
        let dir = temp_dir("toggle");
        let bus = Bus::new();
        let mut events = bus.subscribe();
        let svc = VisionService::new_in(bus.clone(), dir.clone());

        assert!(svc.toggle("wake_owner_only").unwrap());
        assert!(!svc.toggle("enabled").unwrap());
        assert!(svc.toggle("nonsense").is_err());
        assert!(matches!(
            events.try_recv(),
            Ok(Event::VisionSettings {
                wake_owner_only: true,
                enabled: true,
                ..
            })
        ));

        svc.apply_patch(VisionPatch {
            away_mode: Some(true),
            idle_fps: Some(500),
            ..Default::default()
        })
        .unwrap();
        let saved = VisionService::new_in(bus, dir.clone()).snapshot();
        assert!(saved.wake_owner_only && !saved.enabled && saved.away_mode);
        assert_eq!(saved.idle_fps, 30);
        assert_eq!(saved.gesture_map, VisionSettings::default().gesture_map);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn file_names_are_checked() {
        assert!(is_safe_file_name("forest.jpg"));
        for bad in [
            "", "..", "../a.jpg", "a/b.jpg", "a\\b.jpg", ".env", "a..jpg",
        ] {
            assert!(!is_safe_file_name(bad), "{bad:?}");
        }
    }
}
