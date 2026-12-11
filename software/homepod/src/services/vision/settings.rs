//! Vision settings: the enrolled Face ID users, the saved switches, the partial update and the bus event for the screen.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::bus::Event;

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

/// Saved vision switches, the Face ID users and the gesture map.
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

    /// Is `name` an enrolled user with the owner role?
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
