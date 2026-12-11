//! The vision service: persisted settings, the camera/face switches and the state shared with the sidecar loop.

use std::path::PathBuf;
use std::sync::Mutex;

use crate::bus::{Bus, Event};

use super::*;

impl VisionService {
    /// Load (or create) the settings and users in `data_dir`.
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

    /// A copy of the current settings.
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
    pub(super) fn change<R>(&self, f: impl FnOnce(&mut VisionSettings) -> R) -> anyhow::Result<R> {
        let (out, ev) = {
            let mut g = self.inner.lock().unwrap();
            let out = f(&mut g);
            self.persist(&g)?;
            (out, settings_event(&g))
        };
        self.bus.emit(ev);
        Ok(out)
    }

    /// Apply the fields that are set, save, and tell the screen.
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
}
