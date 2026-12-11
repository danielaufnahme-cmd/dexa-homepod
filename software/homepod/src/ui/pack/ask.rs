//! The "Ask" tab of the meeting summary (ui/meeting_ui.slint): the typed question, the chat rows per meeting
//! (kept for the session, not saved) and the steps of `Event::MeetingQa`.

use slint::{ComponentHandle, ModelRc};

use super::state::PackState;
use crate::ui::MeetingQaUi;
use crate::ui::{MainWindow, Pack};

/// Longest typed question.
pub const MAX_QUESTION: usize = 300;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct QaEntry {
    pub q: String,
    pub a: String,
    pub pending: bool,
    pub error: bool,
    pub spoken: bool,
}

impl PackState {
    fn qa_rows(&self, id: &str) -> Vec<MeetingQaUi> {
        self.meeting_qa
            .get(id)
            .map(|v| {
                v.iter()
                    .map(|e| MeetingQaUi {
                        q: e.q.as_str().into(),
                        a: e.a.as_str().into(),
                        pending: e.pending,
                        error: e.error,
                        spoken: e.spoken,
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Show the chat of meeting `id` (a newly opened summary): its rows, an empty field, no keyboard.
    pub(super) fn show_meeting_qa(&mut self, w: &MainWindow, id: &str) {
        let pack = w.global::<Pack>();
        self.meeting_qa_model.set_vec(self.qa_rows(id));
        pack.set_meeting_qa(ModelRc::from(self.meeting_qa_model.clone()));
        pack.set_meeting_ask_text("".into());
        pack.set_meeting_ask_kb(false);
        let waiting = self
            .meeting_qa
            .get(id)
            .is_some_and(|v| v.last().is_some_and(|e| e.pending));
        pack.set_meeting_ask_state(if waiting { "thinking" } else { "" }.into());
    }

    fn refresh_qa(&mut self, w: &MainWindow, id: &str) {
        if self.meeting_id == id {
            self.meeting_qa_model.set_vec(self.qa_rows(id));
            w.global::<Pack>()
                .set_meeting_qa(ModelRc::from(self.meeting_qa_model.clone()));
        }
    }

    /// One key of the Ask keyboard. Returns the question to send on "enter".
    pub fn meeting_ask_key(&mut self, w: &MainWindow, key: &str) -> Option<(String, String)> {
        let pack = w.global::<Pack>();
        let mut text = pack.get_meeting_ask_text().to_string();
        match key {
            "enter" => return self.meeting_ask_send(w),
            "back" => {
                text.pop();
            }
            k if k.chars().count() == 1 && text.chars().count() < MAX_QUESTION => text.push_str(k),
            _ => return None,
        }
        pack.set_meeting_ask_text(text.into());
        None
    }

    /// Send the typed question: it shows at once with a "thinking" answer. Returns (meeting id, question).
    pub fn meeting_ask_send(&mut self, w: &MainWindow) -> Option<(String, String)> {
        let pack = w.global::<Pack>();
        let q = pack.get_meeting_ask_text().trim().to_owned();
        if q.is_empty() || self.meeting_id.is_empty() || !pack.get_meeting_ask_state().is_empty() {
            return None;
        }
        pack.set_meeting_ask_text("".into());
        pack.set_meeting_ask_kb(false);
        pack.set_meeting_ask_state("thinking".into());
        let id = self.meeting_id.clone();
        self.meeting_qa
            .entry(id.clone())
            .or_default()
            .push(QaEntry {
                q: q.clone(),
                pending: true,
                ..QaEntry::default()
            });
        self.refresh_qa(w, &id);
        Some((id, q))
    }

    /// The mic button: listening starts (shown at once). Returns the meeting id to ask about.
    pub fn meeting_ask_mic(&mut self, w: &MainWindow) -> Option<String> {
        let pack = w.global::<Pack>();
        if self.meeting_id.is_empty() || !pack.get_meeting_ask_state().is_empty() {
            return None;
        }
        pack.set_meeting_ask_kb(false);
        pack.set_meeting_ask_state("listening".into());
        Some(self.meeting_id.clone())
    }

    /// A step of `Event::MeetingQa` (see `bus.rs`).
    pub fn apply_meeting_qa(
        &mut self,
        w: &MainWindow,
        id: &str,
        question: &str,
        answer: &str,
        state: &str,
        spoken: bool,
    ) {
        let list = self.meeting_qa.entry(id.to_owned()).or_default();
        let pending = list.iter().rposition(|e| e.pending);
        match state {
            "thinking" if !question.is_empty() => {
                // The typed question is there already; a spoken one appears now.
                if !pending.is_some_and(|i| list[i].q == question) {
                    list.push(QaEntry {
                        q: question.to_owned(),
                        pending: true,
                        spoken,
                        ..QaEntry::default()
                    });
                }
            }
            "answered" | "error" => {
                let error = state == "error";
                match pending {
                    Some(i) => {
                        let e = &mut list[i];
                        e.a = answer.to_owned();
                        e.pending = false;
                        e.error = error;
                        e.spoken = e.spoken || spoken;
                    }
                    None => list.push(QaEntry {
                        q: question.to_owned(),
                        a: answer.to_owned(),
                        error,
                        spoken,
                        ..QaEntry::default()
                    }),
                }
            }
            _ => {}
        }
        // Keep the session history small.
        let extra = list.len().saturating_sub(40);
        list.drain(..extra);
        self.refresh_qa(w, id);
        if self.meeting_id == id {
            let shown = match state {
                "listening" => "listening",
                "thinking" => "thinking",
                _ => "",
            };
            w.global::<Pack>().set_meeting_ask_state(shown.into());
        }
    }
}
