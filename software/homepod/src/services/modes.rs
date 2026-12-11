//! Live translator mode state and captions.

use std::path::PathBuf;
use std::sync::Mutex;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::bus::{Bus, Event};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ModeState {
    pub translator_on: bool,
    pub source_lang: String,
    pub target_lang: String,
    // Kept from the removed language tutor (delete/removed-r5/REMOVED.md) so an older modes.toml keeps them when
    // saved; never read.
    pub tutor_on: bool,
    pub tutor_lang: String,
    pub streak_days: u32,
    pub last_practice_date: Option<String>,
    pub last_completed_date: Option<String>,
    pub today_seconds: u64,
}

pub struct ModeService {
    bus: Bus,
    state_path: Option<PathBuf>,
    inner: Mutex<ModeState>,
}

impl ModeService {
    pub fn new_in(bus: Bus, data_dir: PathBuf) -> Self {
        Self::new_with_path(bus, Some(data_dir.join("state").join("modes.toml")))
    }

    fn new_with_path(bus: Bus, state_path: Option<PathBuf>) -> Self {
        let state: ModeState = match &state_path {
            Some(p) => std::fs::read_to_string(p)
                .ok()
                .and_then(|s| toml::from_str(&s).ok())
                .unwrap_or_default(),
            None => crate::config::load_state("modes"),
        };
        Self {
            bus,
            state_path,
            inner: Mutex::new(state),
        }
    }

    fn persist(&self, state: &ModeState) -> Result<()> {
        if let Some(p) = &self.state_path {
            if let Some(parent) = p.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let tmp = p.with_extension("toml.tmp");
            std::fs::write(&tmp, toml::to_string(state)?)?;
            std::fs::rename(tmp, p)?;
            Ok(())
        } else {
            crate::config::save_state("modes", state)
        }
    }

    pub fn set_translator(
        &self,
        on: bool,
        source_lang: Option<&str>,
        target_lang: Option<&str>,
    ) -> Result<ModeState> {
        let mut s = self.inner.lock().unwrap();
        s.translator_on = on;
        if let Some(src) = source_lang.map(str::trim).filter(|v| !v.is_empty()) {
            s.source_lang = src.to_string();
        } else if s.source_lang.is_empty() {
            s.source_lang = "auto".into();
        }
        if let Some(tgt) = target_lang.map(str::trim).filter(|v| !v.is_empty()) {
            s.target_lang = tgt.to_string();
        } else if s.target_lang.is_empty() {
            s.target_lang = "English".into();
        }
        self.persist(&s)?;
        let snap = s.clone();
        drop(s);

        let toast = if snap.translator_on {
            format!("Translator: {} -> {}", snap.source_lang, snap.target_lang)
        } else {
            "Translator off".into()
        };
        self.bus.emit(Event::Toast(toast));
        Ok(snap)
    }

    pub fn show_caption(&self, original: &str, translated: &str) {
        self.bus.emit(Event::Caption {
            original: original.to_string(),
            translated: translated.to_string(),
        });
    }

    pub fn system_instructions(&self) -> String {
        let s = self.inner.lock().unwrap();
        if s.translator_on {
            return format!(
                "ACTIVE MODE — LIVE TRANSLATOR ({} <-> {}): Translate whatever the user says between {} and {} accurately and concisely. Always call `show_caption` with `original` and `translated` so the screen displays both lines, then speak ONLY the translation.",
                s.source_lang, s.target_lang, s.source_lang, s.target_lang
            );
        }
        String::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translator_mode_and_an_old_tutor_state() {
        let dir = std::env::temp_dir().join(format!("homepod-modes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let bus = Bus::new();
        let svc = ModeService::new_in(bus, dir.clone());

        let st = svc
            .set_translator(true, Some("Czech"), Some("English"))
            .unwrap();
        assert!(st.translator_on);
        assert!(svc.system_instructions().contains("LIVE TRANSLATOR"));

        let st = svc.set_translator(false, None, None).unwrap();
        assert!(!st.translator_on);
        assert!(svc.system_instructions().is_empty());

        // A modes.toml written while the removed tutor was on loads; the tutor stays out of the prompt.
        let path = dir.join("state").join("modes.toml");
        std::fs::write(
            &path,
            "tutor_on = true\ntutor_lang = \"German\"\nstreak_days = 3\n",
        )
        .unwrap();
        let again = ModeService::new_in(Bus::new(), dir.clone());
        assert!(again.system_instructions().is_empty());
        // Saving again keeps the old fields.
        assert_eq!(
            again.set_translator(false, None, None).unwrap().streak_days,
            3
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
