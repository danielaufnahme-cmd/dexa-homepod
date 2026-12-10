//! Live translator & Language tutor mode state, streak tracking, and captions.

use std::path::PathBuf;
use std::sync::Mutex;

use anyhow::Result;
use chrono::Local;
use serde::{Deserialize, Serialize};

use crate::bus::{Bus, Event};

const DAILY_GOAL_SECS: u64 = 300; // 5 minutes per day

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ModeState {
    pub translator_on: bool,
    pub source_lang: String,
    pub target_lang: String,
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

    pub fn snapshot(&self) -> ModeState {
        self.inner.lock().unwrap().clone()
    }

    pub fn set_translator(
        &self,
        on: bool,
        source_lang: Option<&str>,
        target_lang: Option<&str>,
    ) -> Result<ModeState> {
        let mut s = self.inner.lock().unwrap();
        s.translator_on = on;
        if on {
            s.tutor_on = false;
        }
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

    pub fn set_tutor(&self, on: bool, target_lang: Option<&str>) -> Result<ModeState> {
        let mut s = self.inner.lock().unwrap();
        s.tutor_on = on;
        if on {
            s.translator_on = false;
        }
        if let Some(lang) = target_lang.map(str::trim).filter(|v| !v.is_empty()) {
            s.tutor_lang = lang.to_string();
        } else if s.tutor_lang.is_empty() {
            s.tutor_lang = "Czech".into();
        }
        let today = Local::now().date_naive().to_string();
        if s.last_practice_date.as_deref() != Some(&today) {
            s.today_seconds = 0;
            s.last_practice_date = Some(today);
        }
        self.persist(&s)?;
        let snap = s.clone();
        drop(s);

        let toast = if snap.tutor_on {
            format!(
                "Language tutor ({}, streak {}d)",
                snap.tutor_lang, snap.streak_days
            )
        } else {
            "Language tutor off".into()
        };
        self.bus.emit(Event::Toast(toast));
        self.bus.emit(Event::Tutor {
            on: snap.tutor_on,
            lang: snap.tutor_lang.clone(),
        });
        Ok(snap)
    }

    pub fn record_practice_seconds(&self, secs: u64) -> Result<ModeState> {
        let mut s = self.inner.lock().unwrap();
        let today_naive = Local::now().date_naive();
        let today = today_naive.to_string();
        if s.last_practice_date.as_deref() != Some(&today) {
            s.today_seconds = 0;
            s.last_practice_date = Some(today.clone());
        }
        s.today_seconds = s.today_seconds.saturating_add(secs);
        if s.today_seconds >= DAILY_GOAL_SECS && s.last_completed_date.as_deref() != Some(&today) {
            let yesterday = (today_naive - chrono::Duration::days(1)).to_string();
            s.streak_days = if s.last_completed_date.as_deref() == Some(&yesterday) {
                s.streak_days + 1
            } else {
                1
            };
            s.last_completed_date = Some(today);
        }
        self.persist(&s)?;
        Ok(s.clone())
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
        if s.tutor_on {
            let mins = s.today_seconds / 60;
            return format!(
                "ACTIVE MODE — LANGUAGE TUTOR ({}, streak: {} days, today: {}/5 min): Run a friendly 5-minute interactive practice session in {}. Gently correct grammar and pronunciation, give a short example, ask one follow-up prompt, and call `show_caption` with the learner's phrase and corrected target-language phrasing. Call `translator_tutor_mode` with `log_practice_seconds` (~30-60s per turn) to track the daily goal.",
                s.tutor_lang, s.streak_days, mins.min(5), s.tutor_lang
            );
        }
        String::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_and_streak() {
        let dir = std::env::temp_dir().join(format!("homepot-modes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let bus = Bus::new();
        let svc = ModeService::new_in(bus, dir.clone());

        let st = svc
            .set_translator(true, Some("Czech"), Some("English"))
            .unwrap();
        assert!(st.translator_on);
        assert!(svc.system_instructions().contains("LIVE TRANSLATOR"));

        let st = svc.set_tutor(true, Some("Spanish")).unwrap();
        assert!(!st.translator_on);
        assert!(st.tutor_on);
        assert!(svc.system_instructions().contains("LANGUAGE TUTOR"));

        let st = svc.record_practice_seconds(300).unwrap();
        assert_eq!(st.streak_days, 1);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
