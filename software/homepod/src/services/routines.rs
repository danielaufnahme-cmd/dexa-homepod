//! Custom voice routines (#19).
//!
//! `<data_dir>/routines.toml` maps trigger phrases ("good night", "movie time") to an ordered
//! list of actions. The phrase is caught locally before anything is sent to Claude. Routines are
//! edited in the Routine Builder of the Web Control Panel.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::bus::Command;
use crate::services::ServiceState;

const MAX_ROUTINES: usize = 40;
const MAX_ACTIONS: usize = 12;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Action {
    NightMode {
        on: bool,
    },
    /// Screen brightness, 5-100 %.
    Brightness {
        percent: u8,
    },
    /// Volume, 0-100 %.
    Volume {
        percent: u8,
    },
    /// kind "" = stop. minutes 0 = until stopped.
    SleepSound {
        kind: String,
        #[serde(default)]
        minutes: u32,
    },
    /// A playlist, artist or song to search and play.
    Playlist {
        query: String,
    },
    /// Alarm at "HH:MM" (next time that clock time comes).
    Alarm {
        time: String,
    },
    Say {
        text: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Routine {
    pub name: String,
    /// What to say to start it. Compared without capitals and punctuation.
    pub phrases: Vec<String>,
    #[serde(default)]
    pub actions: Vec<Action>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct RoutineFile {
    #[serde(default)]
    routine: Vec<Routine>,
}

pub struct RoutineService {
    path: PathBuf,
    inner: Mutex<Vec<Routine>>,
}

pub fn normalize(text: &str) -> String {
    let lower: String = text
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c.is_whitespace() {
                c
            } else {
                ' '
            }
        })
        .collect();
    lower.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Does the (normalized) transcript say this phrase? Exact, or with a polite word or two around it.
fn says(transcript: &str, phrase: &str) -> bool {
    if phrase.is_empty() {
        return false;
    }
    if transcript == phrase {
        return true;
    }
    let extra = transcript
        .split_whitespace()
        .count()
        .saturating_sub(phrase.split_whitespace().count());
    extra <= 2 && format!(" {transcript} ").contains(&format!(" {phrase} "))
}

fn validate(r: &Routine) -> Result<Routine> {
    let name = r.name.trim().to_owned();
    anyhow::ensure!(
        !name.is_empty() && name.chars().count() <= 40,
        "The routine needs a name (up to 40 letters)"
    );
    let phrases: Vec<String> = r
        .phrases
        .iter()
        .map(|p| normalize(p))
        .filter(|p| !p.is_empty())
        .collect();
    anyhow::ensure!(!phrases.is_empty(), "Add at least one trigger phrase");
    anyhow::ensure!(
        phrases.iter().all(|p| p.chars().count() >= 4),
        "Trigger phrases need at least 4 letters"
    );
    anyhow::ensure!(
        !r.actions.is_empty() && r.actions.len() <= MAX_ACTIONS,
        "Add 1 to {MAX_ACTIONS} actions"
    );
    for a in &r.actions {
        match a {
            Action::Brightness { percent } => {
                anyhow::ensure!((5..=100).contains(percent), "Brightness must be 5 to 100")
            }
            Action::Volume { percent } => {
                anyhow::ensure!(*percent <= 100, "Volume must be 0 to 100")
            }
            Action::SleepSound { kind, .. } => anyhow::ensure!(
                kind.is_empty() || crate::services::music::SleepSoundKind::parse(kind).is_ok(),
                "Unknown sleep sound '{kind}'"
            ),
            Action::Playlist { query } => {
                anyhow::ensure!(!query.trim().is_empty(), "The playlist needs a name")
            }
            Action::Alarm { time } => anyhow::ensure!(
                crate::services::briefing::parse_hm(time).is_some(),
                "Alarm time must look like 07:00"
            ),
            Action::Say { text } => anyhow::ensure!(
                !text.trim().is_empty() && text.len() <= 400,
                "The spoken reply must be 1 to 400 letters"
            ),
            Action::NightMode { .. } => {}
        }
    }
    Ok(Routine {
        name,
        phrases,
        actions: r.actions.clone(),
    })
}

impl RoutineService {
    pub fn new_in(data_dir: &Path) -> Self {
        let path = data_dir.join("routines.toml");
        let routines = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| {
                toml::from_str::<RoutineFile>(&s)
                    .map_err(|e| tracing::warn!("routines.toml: {e}"))
                    .ok()
            })
            .map(|f| f.routine)
            .unwrap_or_default();
        Self {
            path,
            inner: Mutex::new(routines),
        }
    }

    pub fn list(&self) -> Vec<Routine> {
        self.inner.lock().unwrap().clone()
    }

    fn persist(&self, routines: &[Routine]) -> Result<()> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let text = toml::to_string_pretty(&RoutineFile {
            routine: routines.to_vec(),
        })?;
        let tmp = self.path.with_extension("toml.tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(tmp, &self.path).context("save routines.toml")
    }

    /// Add a routine, or replace the one with the same name.
    pub fn upsert(&self, routine: &Routine) -> Result<Routine> {
        let routine = validate(routine)?;
        let mut all = self.inner.lock().unwrap();
        for other in all
            .iter()
            .filter(|o| !o.name.eq_ignore_ascii_case(&routine.name))
        {
            if let Some(p) = routine.phrases.iter().find(|p| other.phrases.contains(p)) {
                anyhow::bail!("\"{p}\" already starts the routine \"{}\"", other.name);
            }
        }
        match all
            .iter_mut()
            .find(|o| o.name.eq_ignore_ascii_case(&routine.name))
        {
            Some(slot) => *slot = routine.clone(),
            None => {
                anyhow::ensure!(
                    all.len() < MAX_ROUTINES,
                    "There are already {MAX_ROUTINES} routines"
                );
                all.push(routine.clone());
            }
        }
        self.persist(&all)?;
        Ok(routine)
    }

    pub fn remove(&self, name: &str) -> Result<bool> {
        let mut all = self.inner.lock().unwrap();
        let before = all.len();
        all.retain(|r| !r.name.eq_ignore_ascii_case(name.trim()));
        if all.len() == before {
            return Ok(false);
        }
        self.persist(&all)?;
        Ok(true)
    }

    /// The routine this transcript starts, if any.
    pub fn find(&self, transcript: &str) -> Option<Routine> {
        let t = normalize(transcript);
        self.inner
            .lock()
            .unwrap()
            .iter()
            .find(|r| r.phrases.iter().any(|p| says(&t, p)))
            .cloned()
    }
}

/// The next time the clock shows `hm` ("HH:MM") as (hour, minute).
fn alarm_time(hm: &str) -> Option<(u8, u8)> {
    let minutes = crate::services::briefing::parse_hm(hm)?;
    Some(((minutes / 60) as u8, (minutes % 60) as u8))
}

/// Run a routine's actions in order. Spoken replies go last-in-order through the voice queue.
pub fn run(st: &Arc<ServiceState>, routine: &Routine) {
    let (st, routine) = (st.clone(), routine.clone());
    st.rt.clone().spawn(async move {
        st.bus.emit(crate::bus::Event::Toast(format!(
            "Routine: {}",
            routine.name
        )));
        for action in &routine.actions {
            match action {
                Action::NightMode { on } => st.bus.send(Command::SetNightMode(*on)),
                Action::Brightness { percent } => {
                    st.bus.send(Command::SetBrightness(*percent as f32 / 100.0))
                }
                Action::Volume { percent } => {
                    st.bus.send(Command::SetVolume(*percent as f32 / 100.0))
                }
                Action::SleepSound { kind, minutes } => st.bus.send(Command::SleepSound {
                    kind: kind.clone(),
                    minutes: *minutes,
                }),
                Action::Playlist { query } => {
                    if let Err(e) = st.music.play_query(query, false).await {
                        tracing::warn!("routine '{}': play '{query}' failed: {e:#}", routine.name);
                    }
                }
                Action::Alarm { time } => {
                    if let Some((h, m)) = alarm_time(time) {
                        if let Err(e) = st.timers.add_alarm(h, m, &routine.name, false, false) {
                            tracing::warn!("routine '{}': alarm failed: {e:#}", routine.name);
                        }
                    }
                }
                Action::Say { text } => st.bus.send(Command::Speak(text.clone())),
            }
            // Let each step land before the next (volume before music, and so on).
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
    });
}

#[cfg(test)]
mod tests;
