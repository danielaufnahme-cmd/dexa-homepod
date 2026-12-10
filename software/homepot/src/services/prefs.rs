//! Small on-device preferences (`UiPrefs`): clock face, photo-frame slideshow,
//! health coach, anti-oversleep and auto location. Saved in `<data_dir>/state/prefs.toml`.
//! A prefs file from an older version may still hold keys and values that were removed (the
//! visualizer style, the Flip / Weather / Neon clock faces): they are ignored, and an unknown face reads as Modern.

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
                "health_coach" => p.health_coach = parse_bool(v)?,
                "anti_oversleep" => p.anti_oversleep = parse_bool(v)?,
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
mod tests {
    use super::*;

    #[test]
    fn prefs_are_validated_saved_and_announced() {
        let dir = std::env::temp_dir().join(format!("homepot-prefs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let bus = Bus::new();
        let mut rx = bus.subscribe();
        let svc = PrefsService::new_in(bus.clone(), dir.clone());
        assert_eq!(svc.snapshot().clock_face, "modern");

        assert!(svc.set("clock_face", "sundial").is_err());
        assert!(svc.set("nonsense", "1").is_err());
        assert!(svc.set("slideshow", "maybe").is_err());
        assert!(rx.try_recv().is_err(), "a refused change announces nothing");

        assert!(svc.set("clock_face", "neon").is_err(), "removed face");
        svc.set("clock_face", "analog").unwrap();
        svc.set("slideshow", "true").unwrap();
        assert_eq!(
            svc.set("slideshow_interval_s", "1")
                .unwrap()
                .slideshow_interval_s,
            4
        );
        assert!(matches!(rx.try_recv(), Ok(Event::UiPrefs(p)) if p.clock_face == "analog"));

        let again = PrefsService::new_in(bus, dir.clone()).snapshot();
        assert_eq!(again.clock_face, "analog");
        assert!(again.slideshow);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_old_prefs_file_with_removed_keys_and_faces_still_loads() {
        let dir = std::env::temp_dir().join(format!("homepot-prefs-old-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("state")).unwrap();
        let old = "clock_face = \"neon\"\nvisualizer = \"vu\"\nslideshow = true\nhealth_coach = true\nanti_oversleep = true\ndnd = true\nsleep_minutes = 30\n";
        std::fs::write(dir.join("state").join("prefs.toml"), old).unwrap();
        let bus = Bus::new();
        let svc = PrefsService::new_in(bus.clone(), dir.clone());
        let p = svc.snapshot();
        assert_eq!(
            p.clock_face, "modern",
            "a removed face falls back to Modern"
        );
        assert!(
            p.slideshow && p.dnd && bus.dnd(),
            "the kept settings are read, not reset"
        );
        assert_eq!(p.sleep_minutes, 30);
        assert_eq!(
            std::fs::read_to_string(dir.join("state").join("prefs.toml")).unwrap(),
            old,
            "loading leaves the file alone"
        );
        for face in ["flip", "weather", "neon"] {
            assert!(svc.set("clock_face", face).is_err(), "{face} is gone");
        }
        for key in ["visualizer"] {
            assert!(svc.set(key, "true").is_err(), "{key} is gone");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_default_carry_profile_is_school_validated_and_saved() {
        let dir = std::env::temp_dir().join(format!("homepot-prefs-carry-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let bus = Bus::new();
        let svc = PrefsService::new_in(bus.clone(), dir.clone());
        assert_eq!(svc.snapshot().carry_profile, "school");
        assert!(svc.set("carry_profile", "travel").is_err());
        assert!(svc.set("carry_profile", "off").is_err());
        assert_eq!(
            svc.set("carry_profile", "carry").unwrap().carry_profile,
            "carry"
        );
        assert_eq!(
            PrefsService::new_in(bus.clone(), dir.clone())
                .snapshot()
                .carry_profile,
            "carry",
            "kept over a restart"
        );
        svc.set("carry_profile", "school").unwrap();
        // A prefs file from before the setting existed reads as School.
        std::fs::write(
            dir.join("state").join("prefs.toml"),
            "clock_face = \"flip\"\n",
        )
        .unwrap();
        assert_eq!(
            PrefsService::new_in(bus, dir.clone())
                .snapshot()
                .carry_profile,
            "school"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn do_not_disturb_and_the_sleep_timer_are_saved_and_drive_the_bus_gate() {
        let dir = std::env::temp_dir().join(format!("homepot-prefs-dnd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let bus = Bus::new();
        let svc = PrefsService::new_in(bus.clone(), dir.clone());
        assert!(!bus.dnd());
        svc.set("dnd", "on").unwrap();
        assert!(bus.dnd());
        assert!(
            svc.set("sleep_minutes", "20").is_err(),
            "only 15 / 30 / 45 / 60 or 0"
        );
        assert_eq!(svc.set("sleep_minutes", "45").unwrap().sleep_minutes, 45);
        assert!(svc.set("sleep_sound", "jungle").is_err());
        svc.set("sleep_sound", "ocean").unwrap();

        // A restart keeps Do Not Disturb on, and the new bus follows it.
        let bus2 = Bus::new();
        let again = PrefsService::new_in(bus2.clone(), dir.clone()).snapshot();
        assert!(again.dnd && bus2.dnd());
        assert_eq!(
            (again.sleep_minutes, again.sleep_sound.as_str()),
            (45, "ocean")
        );
        svc.set("dnd", "false").unwrap();
        assert!(!bus.dnd());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
