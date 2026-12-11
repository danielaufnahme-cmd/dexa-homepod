//! Radar settings and the per-feature toggles.

use super::*;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct RadarConfig {
    pub enabled: bool,
    pub out_gpio: u32,
    pub uart_device: String,
    pub uart_baud: u32,
    pub max_distance_cm: u32,
    /// Range gates (distance / 75 cm) to ignore, e.g. a fan or a curtain.
    pub ignored_gates: Vec<u32>,
    pub hold_away_secs: u64,
    pub verify_with_camera: bool,
    pub camera_gate: bool,
    pub dark_wake: bool,
    /// Sleep the screen (not the saved display mode) when the desk has been empty for two minutes.
    pub desk_sleep: bool,
    pub distance_ui: bool,
    pub follow_me_music: bool,
    pub meeting_auto_stop: bool,
    pub hold_notifications: bool,
    pub sleep_sound_auto_off: bool,
    pub break_nudger: bool,
    pub adaptive_volume: bool,
    pub pet_log: bool,
}

impl Default for RadarConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            out_gpio: 16,
            uart_device: "/dev/ttyAMA0".into(),
            uart_baud: 256_000,
            max_distance_cm: 300,
            ignored_gates: Vec::new(),
            hold_away_secs: 45,
            verify_with_camera: true,
            camera_gate: true,
            dark_wake: true,
            desk_sleep: true,
            distance_ui: true,
            follow_me_music: true,
            meeting_auto_stop: true,
            hold_notifications: true,
            sleep_sound_auto_off: true,
            break_nudger: true,
            adaptive_volume: false,
            pet_log: true,
        }
    }
}

/// The automation switches. Defaults come from `[radar]`; changes from the web panel are saved in
/// `<data_dir>/state/radar_toggles.json` and win. A saved or configured `bed_check` (the removed
/// anti-oversleep bed check, see delete/removed-r5/REMOVED.md) is ignored.
pub const TOGGLE_KEYS: [&str; 11] = [
    "camera_gate",
    "dark_wake",
    "desk_sleep",
    "distance_ui",
    "follow_me_music",
    "meeting_auto_stop",
    "hold_notifications",
    "sleep_sound_auto_off",
    "break_nudger",
    "adaptive_volume",
    "pet_log",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toggles(pub BTreeMap<String, bool>);

impl Toggles {
    pub fn from_config(c: &RadarConfig) -> Self {
        let v = [
            c.camera_gate,
            c.dark_wake,
            c.desk_sleep,
            c.distance_ui,
            c.follow_me_music,
            c.meeting_auto_stop,
            c.hold_notifications,
            c.sleep_sound_auto_off,
            c.break_nudger,
            c.adaptive_volume,
            c.pet_log,
        ];
        Self(TOGGLE_KEYS.iter().map(|k| k.to_string()).zip(v).collect())
    }

    pub fn get(&self, key: &str) -> bool {
        self.0.get(key).copied().unwrap_or(false)
    }

    /// Only known keys can be set.
    pub fn set(&mut self, key: &str, on: bool) -> bool {
        match self.0.get_mut(key) {
            Some(v) => {
                *v = on;
                true
            }
            None => false,
        }
    }
}
