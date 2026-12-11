//! Side effects the engine asks for: model, camera, calendar, clipboard, files, ISBN lookup and search.

use std::sync::Arc;
use std::time::Duration;

use super::{Inner, StudyHub};
use chrono::Local;

use super::ask::{flat_excerpt, GROUNDED_SYSTEM};
use crate::bus::{Command, Event};
use crate::services::schooltypes::ask_llm_vision;
use crate::services::studyhub_engine::*;
use crate::services::studyhub_tools::*;
use crate::services::{lectures, ServiceState};

async fn fetch_isbn(isbn: &str) -> Result<Citation, String> {
    if crate::voice::is_offline() || crate::services::carry::offline_first() {
        return Err("Offline: the book database cannot be reached".into());
    }
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| e.to_string())?;
    let get = |url: String| {
        let http = http.clone();
        async move { http.get(url).send().await?.error_for_status()?.text().await }
    };
    let body = get(format!("https://openlibrary.org/isbn/{isbn}.json"))
        .await
        .map_err(|_| format!("ISBN {isbn} was not found"))?;
    let (mut c, keys) =
        parse_openlibrary(&body, isbn).ok_or_else(|| format!("ISBN {isbn} has no title"))?;
    for k in keys.iter().take(4) {
        let safe = k
            .strip_prefix("/authors/")
            .is_some_and(|r| !r.is_empty() && r.chars().all(|ch| ch.is_ascii_alphanumeric()));
        if !safe {
            continue;
        }
        if let Ok(t) = get(format!("https://openlibrary.org{k}.json")).await {
            if let Some(name) = parse_object(&t)
                .and_then(|v| v.get("name").and_then(|n| n.as_str()).map(str::to_owned))
            {
                c.authors.push(name);
            }
        }
    }
    Ok(c)
}

impl StudyHub {
    pub(super) fn run_effects(self: &Arc<Self>, st: &Arc<ServiceState>, fx: Vec<Effect>, seq: u64) {
        for e in fx {
            match e {
                Effect::Ask { question } => {
                    let (hub, st) = (self.clone(), st.clone());
                    let subject = self
                        .lock()
                        .session
                        .as_ref()
                        .map(|s| s.subject.clone())
                        .unwrap_or_default();
                    st.rt.clone().spawn(async move {
                        let ctx = st.lectures.class_context(&subject);
                        let res = hub.ask_answer(&st, &question, &ctx).await;
                        hub.deliver(&st, seq, Job::Ask, res);
                    });
                }
                Effect::Llm {
                    system,
                    user,
                    max,
                    job,
                } => {
                    let (hub, st) = (self.clone(), st.clone());
                    st.rt.clone().spawn(async move {
                        let res = hub.call_llm(&st, &system, &user, max).await;
                        hub.deliver(&st, seq, job, res);
                    });
                }
                Effect::Vision {
                    system,
                    prompt,
                    max,
                    job,
                } => {
                    let (hub, st) = (self.clone(), st.clone());
                    st.rt.clone().spawn(async move {
                        let res = hub.camera_answer(&st, &system, &prompt, max).await;
                        let barcode = job == Job::IsbnPhoto;
                        if barcode {
                            let cit = match res {
                                Ok((t, _)) => match extract_isbn(&t) {
                                    Some(isbn) => fetch_isbn(&isbn).await,
                                    None => Err("No ISBN could be read from the picture".into()),
                                },
                                Err(e) => Err(e),
                            };
                            hub.deliver_citation(&st, seq, cit, true);
                        } else {
                            hub.deliver(&st, seq, job, res);
                        }
                    });
                }
                Effect::Search { query } => self.run_search(st, query, seq),
                Effect::Prep(uid) => {
                    let (hub, st) = (self.clone(), st.clone());
                    st.rt.clone().spawn(async move {
                        let res = lectures::prep_pack(&st, &uid)
                            .await
                            .map(|t| (t, false))
                            .map_err(|e| format!("{e:#}"));
                        hub.deliver(&st, seq, Job::Prep, res);
                    });
                }
                Effect::Cheat(uid) => {
                    let (hub, st) = (self.clone(), st.clone());
                    st.rt.clone().spawn(async move {
                        let res = lectures::master_cheat_sheet(&st, &uid)
                            .await
                            .map(|t| (t, false))
                            .map_err(|e| format!("{e:#}"));
                        hub.deliver(&st, seq, Job::Cheat, res);
                    });
                }
                Effect::Isbn(isbn) => {
                    let (hub, st) = (self.clone(), st.clone());
                    st.rt.clone().spawn(async move {
                        let res = fetch_isbn(&isbn).await;
                        hub.deliver_citation(&st, seq, res, false);
                    });
                }
                Effect::Speak(text) => {
                    // The mute is checked again here: this is the only place the hub talks.
                    if crate::services::school::audio_allowed() {
                        self.bus.send(Command::Speak(text));
                    }
                }
                Effect::Toast(t) => self.bus.emit(Event::Toast(t)),
                Effect::Calendar(blocks) => {
                    let st = st.clone();
                    let bus = self.bus.clone();
                    st.rt.clone().spawn(async move {
                        let mut done = 0;
                        for (start, end, title) in &blocks {
                            match crate::services::calendar::create_event(
                                &st.config,
                                title,
                                start,
                                Some(end),
                                "",
                                "Study plan made by Dexa",
                            )
                            .await
                            {
                                Ok(_) => done += 1,
                                Err(e) => {
                                    bus.emit(Event::Toast(format!("Calendar failed: {e:#}")));
                                    break;
                                }
                            }
                        }
                        if done > 0 {
                            bus.emit(Event::Toast(format!(
                                "Added {done} review blocks to the calendar"
                            )));
                        }
                    });
                }
                Effect::Clipboard(text) => match crate::services::link::hub() {
                    Some(h) => {
                        if let Err(e) = h.send_set_clipboard(&text) {
                            self.bus.emit(Event::Toast(format!("PC clipboard: {e}")));
                        }
                    }
                    None => self
                        .bus
                        .emit(Event::Toast("PC link is off: nothing copied".into())),
                },
                Effect::Pin { name, md } => {
                    match crate::services::slides::save_cheatsheet(
                        &st.slides.cheat_dir(),
                        &name,
                        md.as_bytes(),
                    ) {
                        Ok(n) => {
                            st.slides.emit_cheatsheets();
                            self.bus
                                .emit(Event::Toast(format!("Pinned to the cheat sheets: {n}")));
                        }
                        Err(e) => self.bus.emit(Event::Toast(format!("Could not pin: {e}"))),
                    }
                }
                Effect::Deck {
                    title,
                    language,
                    cards,
                } => match st.study.create(&title, &language, &cards) {
                    Ok(d) => self.bus.emit(Event::Toast(format!(
                        "Flashcards ready: {} ({})",
                        d.title,
                        d.cards.len()
                    ))),
                    Err(e) => self
                        .bus
                        .emit(Event::Toast(format!("Flashcards failed: {e}"))),
                },
                Effect::Notebook { subject, md } => self.save_notebook(st, &subject, &md),
                Effect::Open { tool, arg } => self.open(st, &tool, &arg),
                Effect::RsvpRun => self.spawn_rsvp(st),
                Effect::Save => self.lock().dirty = true,
            }
        }
        self.save_if_dirty();
    }

    fn save_notebook(&self, st: &Arc<ServiceState>, subject: &str, md: &str) {
        let dir = st.lectures.study_dir().join(subject);
        let name = format!("{}_notebook.md", Local::now().format("%Y-%m-%d_%H%M"));
        let result =
            std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(dir.join(&name), md));
        match result {
            Ok(()) => {
                let synced =
                    crate::services::link::hub().is_some_and(|h| h.send_voice_note(md).is_ok());
                self.bus.emit(Event::Toast(format!(
                    "Saved Study/{subject}/{name}{}",
                    if synced { " and sent to the PC" } else { "" }
                )));
            }
            Err(e) => self
                .bus
                .emit(Event::Toast(format!("Could not save the page: {e}"))),
        }
    }

    fn run_search(self: &Arc<Self>, st: &Arc<ServiceState>, query: String, seq: u64) {
        let found = st.lectures.search(&query, 6);
        let hits: Vec<Hit> = found
            .iter()
            .map(|h| Hit {
                path: h.note.path.clone(),
                label: format!("{} · {} · {}", h.note.subject, h.note.date, h.note.topic),
                snippet: h.snippet.clone(),
            })
            .collect();
        let excerpts: String = found
            .iter()
            .take(4)
            .map(|h| {
                let body = st
                    .lectures
                    .note_markdown(&h.note.path)
                    .map(|m| flat_excerpt(&m, 900))
                    .unwrap_or_else(|| h.snippet.clone());
                format!(
                    "[{} {} {}]\n{}\n",
                    h.note.subject, h.note.date, h.note.topic, body
                )
            })
            .collect();
        let env = self.env(st);
        let screen = {
            let mut g = self.lock();
            if g.seq != seq {
                return;
            }
            let Inner { store, session, .. } = &mut *g;
            let Some(s) = session.as_mut() else { return };
            if let Kind::Search {
                hits: h, answer, ..
            } = &mut s.kind
            {
                *h = hits;
                answer.clear();
            }
            s.busy = !found.is_empty();
            render(s, store, &env)
        };
        self.publish(screen);
        if !found.is_empty() {
            let (hub, st) = (self.clone(), st.clone());
            let user = format!("Question: {query}\n\nNote excerpts:\n{excerpts}");
            st.rt.clone().spawn(async move {
                let res = hub.call_llm(&st, GROUNDED_SYSTEM, &user, 800).await;
                hub.deliver(&st, seq, Job::Search, res);
            });
        }
    }

    async fn camera_answer(
        &self,
        st: &Arc<ServiceState>,
        system: &str,
        prompt: &str,
        max: u32,
    ) -> Result<(String, bool), String> {
        if lectures::recording() {
            return Err("The camera is off during a class recording".into());
        }
        let path = st
            .vision
            .capture_hires()
            .await
            .ok_or_else(|| "No camera picture. Is the camera free?".to_owned())?;
        let bytes = std::fs::read(&path).map_err(|e| format!("Could not read the picture: {e}"))?;
        ask_llm_vision(st, &bytes, system, prompt, max)
            .await
            .map(|t| (t, false))
            .map_err(|e| format!("{e:#}"))
    }
}
