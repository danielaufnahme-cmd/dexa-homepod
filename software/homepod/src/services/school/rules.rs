//! The pure school-mode rules: carry kinds, what each `LockInputs` allows, knob presses and the weekday schedule.

use std::time::Duration;

use chrono::{Datelike, NaiveTime, Timelike, Weekday};
use serde::{Deserialize, Serialize};

use crate::knob::KnobPress;

/// Which carry mode is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum CarryKind {
    #[default]
    Off,
    /// School Carry Mode: silent "do nothing" bag standby.
    School,
    /// General Carry Mode: travel, speaker and media ready.
    General,
}

impl CarryKind {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "off" | "" => Some(Self::Off),
            "school" => Some(Self::School),
            "carry" | "general" => Some(Self::General),
            _ => None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::School => "school",
            Self::General => "carry",
        }
    }
    pub(super) fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::School,
            2 => Self::General,
            _ => Self::Off,
        }
    }
}

/// Everything the lock rules look at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LockInputs {
    pub school_mode: bool,
    pub allow_sound: bool,
    /// A class lecture recording is running.
    pub recording: bool,
    pub carry: CarryKind,
    pub screen_off: bool,
    /// Carry Mode "screen-off audio": the knob keeps its music job with the screen off.
    pub screen_off_audio: bool,
    /// Standby after one POWER click.
    pub standby: bool,
}

/// May any sound leave the speaker? School mode and class recordings are silent unless sound was explicitly allowed;
/// School Carry Mode is silent whatever the setting says.
pub fn audio_allowed_for(i: &LockInputs) -> bool {
    if i.carry == CarryKind::School {
        return false;
    }
    !(i.school_mode || i.recording) || i.allow_sound
}

/// The wake word and spoken triggers: off while a class records and in School Carry Mode.
pub fn wake_word_allowed_for(i: &LockInputs) -> bool {
    !i.recording && i.carry != CarryKind::School
}

/// The camera: 100 % off while a class records and in both carry modes.
pub fn camera_allowed_for(i: &LockInputs) -> bool {
    !i.recording && i.carry == CarryKind::Off
}

/// Something holds the screen (bag guard): with the screen off only the knob or POWER wakes it.
pub fn guard_active_for(i: &LockInputs) -> bool {
    i.recording || i.carry != CarryKind::Off || i.standby
}

/// Touch is ignored: the screen is off and something guards it.
pub fn touch_locked_for(i: &LockInputs) -> bool {
    i.screen_off && guard_active_for(i)
}

/// Side buttons need a 1.5 s hold: the screen is off in a carry mode.
pub fn buttons_need_hold_for(i: &LockInputs) -> bool {
    i.screen_off && i.carry != CarryKind::Off
}

/// What a press of the knob switch does instead of its normal job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KnobOverride {
    /// Nothing special: the knob does its normal job.
    Normal,
    /// Wake the screen (touch works while it is awake).
    Wake,
    /// Drop a "❓ Confused Here" marker. Does not wake the screen.
    Confused,
    /// Do nothing (a bump in the bag).
    Ignore,
}

/// The knob switch under the lock rules. "❓ Confused Here" exists ONLY while a class records.
pub fn knob_override(press: KnobPress, i: &LockInputs) -> KnobOverride {
    if i.recording {
        return match press {
            KnobPress::Double => KnobOverride::Confused,
            KnobPress::Short => KnobOverride::Wake,
            KnobPress::Long => KnobOverride::Ignore,
        };
    }
    if i.standby {
        return if press == KnobPress::Short {
            KnobOverride::Wake
        } else {
            KnobOverride::Ignore
        };
    }
    match i.carry {
        CarryKind::School => match press {
            KnobPress::Short => KnobOverride::Wake,
            // Never a marker outside a recording, and no music to skip in the silent mode.
            KnobPress::Double | KnobPress::Long => KnobOverride::Ignore,
        },
        CarryKind::General if i.screen_off && !i.screen_off_audio => match press {
            KnobPress::Short => KnobOverride::Wake,
            KnobPress::Double | KnobPress::Long => KnobOverride::Ignore,
        },
        _ => KnobOverride::Normal,
    }
}

/// Turning the knob is ignored with the screen off under a guard, except for Carry Mode screen-off audio.
pub fn knob_turn_allowed_for(i: &LockInputs) -> bool {
    !(touch_locked_for(i) && !(i.carry == CarryKind::General && i.screen_off_audio && !i.recording))
}

/// What the screen must do while it is guarded (`None` = the normal display mode rules).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScreenGuard {
    /// Forced brightness 0.05..=1.0 (`None` = the user's brightness).
    pub brightness: Option<f32>,
    /// Sleeps again after this long without a touch or a knob click.
    pub idle: Duration,
}

fn parse_hm(s: &str) -> Option<NaiveTime> {
    NaiveTime::parse_from_str(s.trim(), "%H:%M").ok()
}

/// Is the weekday schedule on at `now`? Monday to Friday, start inclusive, end exclusive. Bad or empty times = no schedule.
pub fn schedule_active(start: &str, end: &str, now: chrono::NaiveDateTime) -> bool {
    let (Some(a), Some(b)) = (parse_hm(start), parse_hm(end)) else {
        return false;
    };
    if matches!(now.weekday(), Weekday::Sat | Weekday::Sun) || a >= b {
        return false;
    }
    let t = NaiveTime::from_hms_opt(now.hour(), now.minute(), 0).unwrap_or(a);
    t >= a && t < b
}

/// School mode from the switch and the schedule: the switch wins until the schedule next changes.
pub fn school_mode_on(manual: Option<bool>, scheduled: bool) -> bool {
    manual.unwrap_or(scheduled)
}
