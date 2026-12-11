//! On-device preferences shown in the Slint `Pack` global: clock faces, sleep sounds and the preference values.

use crate::bus::UiPrefs;
use crate::ui::{MainWindow, Pack};
use slint::ComponentHandle;

pub const CLOCK_FACES: [&str; 2] = crate::services::prefs::CLOCK_FACES;
pub const SLEEP_SOUNDS: [&str; 5] = ["rain", "brown_noise", "white_noise", "ocean", "forest"];

/// `prefs` with one field changed the way `Command::SetUiPref { key, value }` asks (None = unknown
/// key or a value that does not fit).
pub fn pref_with(prefs: &UiPrefs, key: &str, value: &str) -> Option<UiPrefs> {
    let mut p = prefs.clone();
    let flag = || match value {
        "true" | "on" | "1" => Some(true),
        "false" | "off" | "0" => Some(false),
        _ => None,
    };
    match key {
        "clock_face" if CLOCK_FACES.contains(&value) => p.clock_face = value.into(),
        "slideshow" => p.slideshow = flag()?,
        "slideshow_interval_s" => p.slideshow_interval_s = value.parse().ok()?,
        "auto_location" => p.auto_location = flag()?,
        "dnd" => p.dnd = flag()?,
        "bedtime" => p.bedtime = flag()?,
        "sleep_minutes" => {
            p.sleep_minutes = value
                .parse()
                .ok()
                .filter(|m| crate::services::prefs::SLEEP_TIMER_MINUTES.contains(m))?
        }
        "sleep_sound" if SLEEP_SOUNDS.contains(&value) => p.sleep_sound = value.into(),
        "carry_profile" if crate::services::prefs::CARRY_PROFILES.contains(&value) => {
            p.carry_profile = value.into()
        }
        "action_button"
            if crate::buttons::ACTION_CHOICES
                .iter()
                .any(|(k, _)| *k == value) =>
        {
            p.action_button = value.into()
        }
        _ => return None,
    }
    Some(p)
}

pub fn apply_prefs(w: &MainWindow, prefs: &UiPrefs) {
    let pack = w.global::<Pack>();
    let face = if CLOCK_FACES.contains(&prefs.clock_face.as_str()) {
        prefs.clock_face.as_str()
    } else {
        "modern"
    };
    pack.set_clock_face(face.into());
    pack.set_slideshow(prefs.slideshow);
    pack.set_auto_location(prefs.auto_location);
    pack.set_dnd(prefs.dnd);
    // Turning Do Not Disturb on also puts away a break nudge that is already up.
    if prefs.dnd {
        pack.set_nudge_text("".into());
    }
    pack.set_bedtime(prefs.bedtime);
    pack.set_sleep_minutes(prefs.sleep_minutes.min(i32::MAX as u32) as i32);
    let profile = if crate::services::prefs::CARRY_PROFILES.contains(&prefs.carry_profile.as_str())
    {
        prefs.carry_profile.as_str()
    } else {
        "school"
    };
    pack.set_carry_profile(profile.into());
    pack.set_action_button(crate::buttons::action_choice(&prefs.action_button).into());
}
