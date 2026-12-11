//! School mode configuration and the remembered state (`state/school.toml`).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct SchoolConfig {
    /// School mode at start-up (the switch on the screen and in the web panel is remembered and wins).
    pub school_mode: bool,
    /// Strict default: no sound at school.
    pub allow_sound_at_school: bool,
    /// Weekday schedule, `"08:00"`; both empty = no schedule.
    pub mon_fri_start: String,
    pub mon_fri_end: String,
    /// How long the screen stays awake after a knob click while a class records.
    pub recording_screen_secs: u64,
    /// Brightness of that wake-up in percent.
    pub recording_brightness_pct: u8,
}

impl Default for SchoolConfig {
    fn default() -> Self {
        Self {
            school_mode: false,
            allow_sound_at_school: false,
            mon_fri_start: String::new(),
            mon_fri_end: String::new(),
            recording_screen_secs: 15,
            recording_brightness_pct: 30,
        }
    }
}

/// What is remembered across restarts (`state/school.toml`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Saved {
    pub(super) manual: Option<bool>,
    pub(super) allow_sound: Option<bool>,
}
