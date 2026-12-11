//! `StudyHub` construction, read access to its state, publishing the screen and the model call.

use std::path::Path;
use std::sync::{Arc, Mutex};

#[cfg(test)]
use super::LlmFn;
use super::{captures_knob, Inner, StudyHub, KNOB_CAPTURED};
use chrono::Local;

use super::ask::assemble_ask_prompt;
use super::tiles::tile_list;
use crate::bus::{Bus, Event};
use crate::config::Config;
use crate::services::schooltypes::{ask_llm, ClassContext, HubScreen, HubTile};
use crate::services::studyhub_engine::*;
use crate::services::studyhub_tools::*;
use crate::services::ServiceState;

impl StudyHub {
    pub fn new_in(bus: Bus, _config: &Config, data_dir: &Path) -> Self {
        let path = data_dir.join("study").join("hub").join("hub.json");
        Self {
            bus,
            inner: Mutex::new(Inner {
                store: Store::load(&path),
                session: None,
                seq: 0,
                rsvp_gen: 0,
                dirty: false,
                ticks: 0,
            }),
            path,
            llm: Mutex::new(None),
        }
    }

    /// The launcher tiles, in order.
    #[allow(dead_code)]
    pub fn tiles(&self) -> Vec<HubTile> {
        tile_list()
    }

    /// Study minutes per subject this week (radar verified), for the Study Hub front page.
    pub fn balance_minutes(&self) -> Vec<(String, u32)> {
        let week = iso_week_key(Local::now().date_naive());
        self.lock().store.balance.minutes(&week)
    }

    /// Mistake journal entries of a subject ("" = all), newest first, as short lines.
    pub fn mistakes_for(&self, subject: &str) -> Vec<String> {
        self.lock()
            .store
            .mistakes
            .iter()
            .filter(|m| subject.is_empty() || m.subject.eq_ignore_ascii_case(subject))
            .map(Mistake::line)
            .collect()
    }

    /// Words saved so far (for the web panel).
    #[cfg(test)]
    pub fn vocab(&self) -> Vec<Word> {
        self.lock().store.vocab.clone()
    }

    /// Send the open screen again (the UI just started).
    pub fn emit(&self) {
        let screen = {
            let g = self.lock();
            let Some(s) = g.session.as_ref() else { return };
            render(s, &g.store, &fallback_env())
        };
        self.publish(screen);
    }

    /// Replace the model call (tests).
    #[cfg(test)]
    pub fn set_llm(&self, f: Option<LlmFn>) {
        *self.llm.lock().unwrap_or_else(|e| e.into_inner()) = f;
    }

    /// Send a screen and keep [`knob_captured`] in step with it.
    pub(super) fn publish(&self, screen: HubScreen) {
        KNOB_CAPTURED.store(captures_knob(&screen), std::sync::atomic::Ordering::Relaxed);
        self.bus.emit(Event::StudyHub(screen));
    }

    pub(super) fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn save_if_dirty(&self) {
        let mut g = self.lock();
        if g.dirty {
            g.dirty = false;
            g.store.save(&self.path);
        }
    }

    pub(super) fn env(&self, st: &ServiceState) -> Env {
        let now = Local::now();
        let exams = st
            .lectures
            .bundles()
            .into_iter()
            .map(|b| ExamLite {
                uid: b.uid,
                title: b.title,
                subject: b.subject,
                date: b.date,
            })
            .collect();
        Env {
            today: now.date_naive(),
            week: iso_week_key(now.date_naive()),
            audio: crate::services::school::audio_allowed(),
            seed: now.timestamp_nanos_opt().unwrap_or(1) as u64,
            subjects: st.lectures.subjects(),
            exams,
        }
    }

    pub(super) async fn call_llm(
        &self,
        st: &Arc<ServiceState>,
        system: &str,
        user: &str,
        max: u32,
    ) -> Result<(String, bool), String> {
        let f = self.llm.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let r = match f {
            Some(f) => f(system.to_owned(), user.to_owned()).await,
            None => ask_llm(st, system, user, max).await,
        };
        r.map(|a| (a.text, a.offline)).map_err(|e| format!("{e:#}"))
    }

    /// The answer of a typed (or voice) question against the class context. The prompt is built by
    /// [`assemble_ask_prompt`]; the answer is Markdown plus follow-ups, parsed by the engine.
    pub async fn ask_answer(
        &self,
        st: &Arc<ServiceState>,
        question: &str,
        ctx: &ClassContext,
    ) -> Result<(String, bool), String> {
        self.call_llm(st, ASK_SYSTEM, &assemble_ask_prompt(question, ctx), 1400)
            .await
    }
}

/// `emit()` has no `ServiceState`: a plain environment is enough to draw the screen again.
fn fallback_env() -> Env {
    let now = Local::now();
    Env {
        today: now.date_naive(),
        week: iso_week_key(now.date_naive()),
        audio: crate::services::school::audio_allowed(),
        seed: 1,
        subjects: Vec::new(),
        exams: Vec::new(),
    }
}
