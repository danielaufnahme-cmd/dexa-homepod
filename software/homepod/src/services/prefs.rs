//! Small on-device preferences (`UiPrefs`): clock face, photo-frame slideshow,
//! auto location, Do Not Disturb, the sleep timer and what the ACTION button does. Saved in `<data_dir>/state/prefs.toml`.
//! A prefs file from an older version may still hold keys and values that were removed (the
//! visualizer style, the Flip / Weather / Neon clock faces, the health coach, anti-oversleep): they are ignored, and an unknown face reads as Modern.

use std::path::PathBuf;
use std::sync::Mutex;

use anyhow::Result;

use crate::bus::{Bus, Event, UiPrefs};

pub const CLOCK_FACES: [&str; 2] = ["modern", "analog"];
/// Sleep timer choices of the sleep sounds (0 = until stopped).
pub const SLEEP_TIMER_MINUTES: [u32; 5] = [0, 15, 30, 45, 60];
/// Profiles the Carry switch can start (the `CarryKind` words of `Command::SetCarryMode`).
pub const CARRY_PROFILES: [&str; 2] = ["school", "carry"];

pub struct PrefsService {
    bus: Bus,
    path: PathBuf,
    inner: Mutex<UiPrefs>,
}

fn parse_bool(v: &str) -> Result<bool> {
    match v.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "on" | "yes" => Ok(true),
        "false" | "0" | "off" | "no" => Ok(false),
        other => anyhow::bail!("'{other}' is not true or false"),
    }
}

impl PrefsService {
    pub fn new_in(bus: Bus, data_dir: PathBuf) -> Self {
        let path = data_dir.join("state").join("prefs.toml");
        let mut prefs: UiPrefs = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| toml::from_str(&s).ok())
            .unwrap_or_default();
        // A face that was removed (Flip, Weather, Neon) falls back to Modern; the file itself is left as it is.
        if !CLOCK_FACES.contains(&prefs.clock_face.as_str()) {
            prefs.clock_face = "modern".into();
        }
        // Do Not Disturb survives a restart: the bus gate follows the saved switch.
        bus.set_dnd(prefs.dnd);
        Self {
            bus,
            path,
            inner: Mutex::new(prefs),
        }
    }

    pub fn snapshot(&self) -> UiPrefs {
        self.inner.lock().unwrap().clone()
    }

    pub fn emit(&self) {
        self.bus.emit(Event::UiPrefs(self.snapshot()));
    }

    /// Change one field by name. Unknown keys and values are refused, nothing is guessed.
    pub fn set(&self, key: &str, value: &str) -> Result<UiPrefs> {
        let snap = {
            let mut p = self.inner.lock().unwrap();
            let v = value.trim();
            match key {
                "clock_face" => {
                    anyhow::ensure!(CLOCK_FACES.contains(&v), "unknown clock face '{v}'");
                    p.clock_face = v.to_owned();
                }
                "slideshow" => p.slideshow = parse_bool(v)?,
                "slideshow_interval_s" => p.slideshow_interval_s = v.parse::<u32>()?.clamp(4, 600),
                "auto_location" => p.auto_location = parse_bool(v)?,
                "dnd" => p.dnd = parse_bool(v)?,
                "sleep_minutes" => {
                    let m = v.parse::<u32>()?;
                    anyhow::ensure!(
                        SLEEP_TIMER_MINUTES.contains(&m),
                        "sleep timer must be one of {SLEEP_TIMER_MINUTES:?} minutes"
                    );
                    p.sleep_minutes = m;
                }
                "sleep_sound" => {
                    anyhow::ensure!(
                        crate::services::music::SleepSoundKind::parse(v).is_ok(),
                        "unknown sleep sound '{v}'"
                    );
                    p.sleep_sound = v.to_owned();
                }
                "bedtime" => p.bedtime = parse_bool(v)?,
                "carry_profile" => {
                    anyhow::ensure!(
                        CARRY_PROFILES.contains(&v),
                        "Carry profile must be one of {CARRY_PROFILES:?}"
                    );
                    p.carry_profile = v.to_owned();
                }
                "action_button" => {
                    anyhow::ensure!(
                        crate::buttons::ACTION_CHOICES.iter().any(|(k, _)| *k == v),
                        "unknown Action button choice '{v}'"
                    );
                    p.action_button = v.to_owned();
                }
                other => anyhow::bail!("unknown preference '{other}'"),
            }
            if let Some(dir) = self.path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let tmp = self.path.with_extension("toml.tmp");
            std::fs::write(&tmp, toml::to_string(&*p)?)?;
            std::fs::rename(tmp, &self.path)?;
            p.clone()
        };
        self.bus.set_dnd(snap.dnd);
        self.bus.emit(Event::UiPrefs(snap.clone()));
        Ok(snap)
    }
}

#[cfg(test)]
mod tests;
