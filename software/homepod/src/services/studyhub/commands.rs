//! Bus commands: opening and closing tools, running engine actions and delivering answers.

use std::sync::Arc;

use super::{Inner, StudyHub};

use super::ask::{material_text, mistakes_material};
use crate::bus::Command;
use crate::services::schooltypes::HubScreen;
use crate::services::studyhub_engine::*;
use crate::services::studyhub_tools::*;
use crate::services::ServiceState;

impl StudyHub {
    /// One bus command. Never blocks: model and camera work runs in tasks.
    pub fn handle(self: &Arc<Self>, st: &Arc<ServiceState>, cmd: Command) {
        match cmd {
            Command::HubOpen { tool, arg } => self.open(st, &tool, &arg),
            Command::HubInput(t) => self.act(st, Action::Input(t), true),
            // A tapped option row on the screen ("opt:<0-based index>") is the same as typing its number.
            Command::HubChip(c)
                if c.strip_prefix("opt:")
                    .is_some_and(|n| n.parse::<usize>().is_ok()) =>
            {
                let n: usize = c[4..].parse().unwrap_or(0);
                self.act(st, Action::Input((n + 1).to_string()), true);
            }
            Command::HubChip(c) => self.act(st, Action::Chip(c), true),
            Command::HubPhoto => self.act(st, Action::Photo, true),
            Command::HubKnob(d) => self.act(st, Action::Knob(d), false),
            Command::HubClose => self.close(),
            Command::AskDexa(q) => {
                if self.lock().session.as_ref().is_none_or(|s| s.tool != "ask") {
                    self.open(st, "ask", "");
                }
                self.act(st, Action::Input(q), true);
            }
            Command::UiReady => self.emit(),
            _ => {}
        }
    }

    fn close(&self) {
        {
            let mut g = self.lock();
            g.session = None;
            g.seq += 1;
            g.rsvp_gen += 1;
        }
        self.save_if_dirty();
        self.publish(HubScreen {
            open: false,
            progress: -1.0,
            ..Default::default()
        });
    }

    /// Open a tool. `arg`: a note path, an exam uid, a subject, a question … (see `HubOpen`).
    pub fn open(self: &Arc<Self>, st: &Arc<ServiceState>, tool: &str, arg: &str) {
        let env = self.env(st);
        let arg = arg.trim();
        let mut loaded = Loaded::default();
        let mut arg_for_session = arg.to_owned();
        match tool {
            "note" => {
                loaded.text = st.lectures.note_markdown(arg).unwrap_or_default();
                loaded.title = st
                    .lectures
                    .notes()
                    .into_iter()
                    .find(|n| n.path == arg)
                    .map(|n| n.topic)
                    .filter(|t| !t.is_empty())
                    .unwrap_or_else(|| {
                        arg.rsplit('/')
                            .next()
                            .unwrap_or(arg)
                            .trim_end_matches(".md")
                            .to_owned()
                    });
            }
            "prep" => {
                loaded.title = env
                    .exams
                    .iter()
                    .find(|e| e.uid == arg)
                    .map(|e| e.title.clone())
                    .unwrap_or_default();
            }
            "oral" | "mock" | "rsvp" => {
                if let Some(path) = arg.strip_prefix("note:") {
                    loaded.text = st.lectures.note_markdown(path).unwrap_or_default();
                    loaded.title = path
                        .rsplit('/')
                        .next()
                        .unwrap_or(path)
                        .trim_end_matches(".md")
                        .to_owned();
                    arg_for_session.clear();
                } else if let Some(uid) = arg.strip_prefix("exam:") {
                    if let Some(m) = st.lectures.bundle_material(uid) {
                        loaded.text = material_text(&m);
                        loaded.title = m.bundle.title.clone();
                    }
                    arg_for_session.clear();
                } else if let Some(sub) = arg.strip_prefix("mistakes:") {
                    loaded.text = mistakes_material(&self.lock().store, sub);
                    loaded.title = "Mistake re-quiz".into();
                    arg_for_session.clear();
                }
            }
            "recap" => self.gather_today_facts(st, &env),
            _ => {}
        }
        let (screen, fx, seq) = {
            let mut g = self.lock();
            g.seq += 1;
            g.rsvp_gen += 1;
            let seq = g.seq;
            let (mut s, fx) = open_session(tool, &arg_for_session, &env, &mut g.store, &loaded);
            s.busy = fx.iter().any(Effect::is_async);
            let screen = render(&s, &g.store, &env);
            g.session = Some(s);
            g.dirty = true;
            (screen, fx, seq)
        };
        self.publish(screen);
        self.run_effects(st, fx, seq);
    }

    /// Today's notes become recap facts.
    fn gather_today_facts(&self, st: &Arc<ServiceState>, env: &Env) {
        let today = env.today_str();
        let mut facts = Vec::new();
        for n in st
            .lectures
            .notes()
            .into_iter()
            .filter(|n| n.date == today)
            .take(8)
        {
            if let Some(md) = st.lectures.note_markdown(&n.path) {
                facts.extend(facts_from_note(&n.subject, &today, &md));
            }
        }
        let mut g = self.lock();
        g.store.add_facts(facts);
        g.dirty = true;
    }

    pub(super) fn act(self: &Arc<Self>, st: &Arc<ServiceState>, a: Action, new_request: bool) {
        let env = self.env(st);
        let (screen, fx, seq) = {
            let mut g = self.lock();
            if new_request {
                g.seq += 1;
            }
            let seq = g.seq;
            let Inner {
                store,
                session,
                dirty,
                ..
            } = &mut *g;
            let Some(s) = session.as_mut() else { return };
            let fx = step(s, store, &env, a);
            if fx.iter().any(Effect::is_async) {
                s.busy = true;
            }
            *dirty = true;
            (render(s, store, &env), fx, seq)
        };
        self.publish(screen);
        self.run_effects(st, fx, seq);
    }

    /// An asynchronous result for `job`; dropped when the user has done something else since.
    pub(super) fn deliver(
        self: &Arc<Self>,
        st: &Arc<ServiceState>,
        seq: u64,
        job: Job,
        res: Answer,
    ) {
        let env = self.env(st);
        let (screen, fx) = {
            let mut g = self.lock();
            if g.seq != seq {
                return;
            }
            let Inner {
                store,
                session,
                dirty,
                ..
            } = &mut *g;
            let Some(s) = session.as_mut() else { return };
            let fx = on_result(s, store, &env, job, res);
            *dirty = true;
            (render(s, store, &env), fx)
        };
        self.publish(screen);
        self.run_effects(st, fx, seq);
    }

    pub(super) fn deliver_citation(
        self: &Arc<Self>,
        st: &Arc<ServiceState>,
        seq: u64,
        res: Result<Citation, String>,
        barcode: bool,
    ) {
        let env = self.env(st);
        let (screen, fx) = {
            let mut g = self.lock();
            if g.seq != seq {
                return;
            }
            let Inner { store, session, .. } = &mut *g;
            let Some(s) = session.as_mut() else { return };
            let fx = on_citation(s, res, barcode);
            (render(s, store, &env), fx)
        };
        self.publish(screen);
        self.run_effects(st, fx, seq);
    }
}
