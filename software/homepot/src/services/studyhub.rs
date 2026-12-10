//! Study Hub: the 18 learning tools, Ask Dexa, Ask My Classes and the note viewer on one screen (`Event::StudyHub`).
//!
//! The state machine lives in `studyhub_engine.rs` (pure, tested without the model), the offline data in
//! `studyhub_ref.rs`, the pure helpers in `studyhub_tools.rs`. This file connects them to the bus: it handles
//! `Command::Hub*` / `AskDexa`, runs the model, camera, calendar, clipboard and file effects, and keeps the clocks
//! (drill, oral exam, mock exam, speed reader, radar-verified subject balance).
//!
//! Silent rule: nothing here ever sends `Command::Speak` or `PlayChime` while `school::audio_allowed()` is false, and a
//! typed Ask Dexa question is never spoken at all.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::Local;

use super::lectures::{self, BundleMaterial};
use super::schooltypes::{ask_llm, ask_llm_vision, ClassContext, HubScreen, HubTile, LlmAnswer};
use super::studyhub_engine::*;
use super::studyhub_tools::*;
use super::ServiceState;
use crate::bus::{Bus, Command, Event};
use crate::config::Config;

/// A replacement for the model call (tests): (system, user) → answer.
pub type LlmFuture = Pin<Box<dyn Future<Output = anyhow::Result<LlmAnswer>> + Send>>;
pub type LlmFn = Arc<dyn Fn(String, String) -> LlmFuture + Send + Sync>;

static KNOB_CAPTURED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The open tool uses the knob itself ("wpm" or "pick"): turning it sends `Command::HubKnob`, a short press
/// `Command::HubChip("ok")` (confirm the highlighted option, or pause / resume the speed reader).
pub fn knob_captured() -> bool {
    KNOB_CAPTURED.load(std::sync::atomic::Ordering::Relaxed)
}

fn captures_knob(s: &HubScreen) -> bool {
    s.open && !s.knob.is_empty()
}

struct Inner {
    store: Store,
    session: Option<Session>,
    /// Counts user actions: an answer for an older one is dropped.
    seq: u64,
    /// Counts speed-reader runs: an older ticker stops.
    rsvp_gen: u64,
    dirty: bool,
    ticks: u32,
}

pub struct StudyHub {
    bus: Bus,
    path: PathBuf,
    inner: Mutex<Inner>,
    llm: Mutex<Option<LlmFn>>,
}

const GROUNDED_SYSTEM: &str = "Answer the student's question ONLY from the note excerpts below. Name the note (subject and date) you used. \
If the excerpts do not contain the answer, say so in one line. Be short. Reply with ONE JSON object only: {\"answer\": \"<markdown>\"}.";

/// The Study Hub launcher tiles in spec order, with Ask Dexa and Ask My Classes first.
pub fn tile_list() -> Vec<HubTile> {
    let t = |id: &str, label: &str, hint: &str| HubTile {
        id: id.into(),
        label: label.into(),
        hint: hint.into(),
    };
    vec![
        t("ask", "Ask Dexa", "Type a question about your class"),
        t("search", "Ask My Classes", "Search every note of the year"),
        t(
            "feynman",
            "Teach It Back",
            "Explain a concept, find the gaps",
        ),
        t("mistakes", "Mistake Journal", "Photo of a missed problem"),
        t("mock", "Mock Exam", "Timed exam, easy to hard"),
        t("socratic", "Hints Only", "Homework help without spoilers"),
        t("oral", "Oral Exam", "Timed Q&A with follow-ups"),
        t("planner", "Study Planner", "20-minute daily review blocks"),
        t("recap", "Pre-Sleep Recap", "5 key facts of today"),
        t(
            "notebook",
            "Notebook to Markdown",
            "Handwriting to Markdown + LaTeX",
        ),
        t(
            "diagram",
            "Diagram Step-Through",
            "Circuit or chart, step by step",
        ),
        t("reader", "Reading Companion", "Quick question, no phone"),
        t("essay", "Essay Outliner", "Outline + devil's advocate"),
        t("cite", "Citation Formatter", "ISBN to APA, IEEE, BibTeX"),
        t("balance", "Subject Balance", "Radar-verified study minutes"),
        t("drill", "Formula Drill", "2 minutes of formulas and units"),
        t(
            "reference",
            "STEM Reference",
            "Periodic table, constants, tables",
        ),
        t("algo", "Algorithm Drill", "Approach, edge cases, Big-O"),
        t("vocab", "Words I Looked Up", "Your saved EN/DE/CS/ES words"),
        t("rsvp", "Speed Reader", "200 to 600 WPM on the knob"),
    ]
}

/// The prompt of a typed question: the lecture service's prompt, plus any class context it left out (live transcript,
/// recent notes, calendar exam topics, subject), so a typed question is always answered against the class.
pub fn assemble_ask_prompt(question: &str, ctx: &ClassContext) -> String {
    let base = lectures::ask_prompt(question, ctx);
    let mut extra = String::new();
    let add = |extra: &mut String, title: &str, items: &[String]| {
        if !items.is_empty() && !items.iter().all(|i| base.contains(i.as_str())) {
            extra.push_str(&format!("\n{title}:\n"));
            for i in items {
                extra.push_str(&format!("- {i}\n"));
            }
        }
    };
    if !ctx.subject.is_empty() && !base.contains(ctx.subject.as_str()) {
        extra.push_str(&format!("\nSubject: {}\n", ctx.subject));
    }
    add(
        &mut extra,
        if ctx.live {
            "What the teacher just said (live transcript, newest last)"
        } else {
            "Latest transcript"
        },
        &ctx.transcript,
    );
    add(&mut extra, "Recent notes of this subject", &ctx.notes);
    add(
        &mut extra,
        "Upcoming exams of this subject",
        &ctx.exam_topics,
    );
    if extra.is_empty() {
        base
    } else {
        format!("{base}\n\nClass context:{extra}")
    }
}

/// Text of an exam's linked material for the mock and oral exam (short enough for the small model too).
pub fn material_text(m: &BundleMaterial) -> String {
    let mut s = format!("Exam: {} ({})\n", m.bundle.title, m.bundle.date);
    if !m.exam_hints.is_empty() {
        s.push_str("Likely on the exam:\n");
        for h in m.exam_hints.iter().take(12) {
            s.push_str(&format!("- {h}\n"));
        }
    }
    if !m.formulas.is_empty() {
        s.push_str("Formulas:\n");
        for f in m.formulas.iter().take(12) {
            s.push_str(&format!("- {f}\n"));
        }
    }
    for (n, md) in m.notes.iter().take(6) {
        let flat: String = md_to_blocks(md)
            .iter()
            .filter(|b| matches!(b.kind.as_str(), "text" | "heading" | "callout" | "exam"))
            .map(|b| b.text.clone())
            .collect::<Vec<_>>()
            .join(" ");
        s.push_str(&format!(
            "\nNote {} ({}): {}\n",
            n.topic,
            n.date,
            flat.chars().take(700).collect::<String>()
        ));
    }
    s.chars().take(5000).collect()
}

/// The mistakes to re-quiz as source text for the mock exam.
pub fn mistakes_material(store: &Store, subject: &str) -> String {
    let list: Vec<String> = store
        .mistakes
        .iter()
        .filter(|m| subject.is_empty() || m.subject.eq_ignore_ascii_case(subject))
        .take(10)
        .map(|m| {
            format!(
                "{} (mistake: {}; problem: {})",
                m.subject, m.category, m.problem
            )
        })
        .collect();
    if list.is_empty() {
        String::new()
    } else {
        format!("Write NEW problems similar to these past mistakes of the student, to practise the same skill:\n{}", list.join("\n"))
    }
}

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

fn is_clock_tool(tool: &str) -> bool {
    matches!(tool, "drill" | "oral" | "mock")
}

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
    pub fn set_llm(&self, f: Option<LlmFn>) {
        *self.llm.lock().unwrap_or_else(|e| e.into_inner()) = f;
    }

    /// Send a screen and keep [`knob_captured`] in step with it.
    fn publish(&self, screen: HubScreen) {
        KNOB_CAPTURED.store(captures_knob(&screen), std::sync::atomic::Ordering::Relaxed);
        self.bus.emit(Event::StudyHub(screen));
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn save_if_dirty(&self) {
        let mut g = self.lock();
        if g.dirty {
            g.dirty = false;
            g.store.save(&self.path);
        }
    }

    fn env(&self, st: &ServiceState) -> Env {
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

    async fn call_llm(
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

    // ---- commands --------------------------------------------------------------------------------------------------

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
                if self
                    .lock()
                    .session
                    .as_ref()
                    .map_or(true, |s| s.tool != "ask")
                {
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

    fn act(self: &Arc<Self>, st: &Arc<ServiceState>, a: Action, new_request: bool) {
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
    fn deliver(self: &Arc<Self>, st: &Arc<ServiceState>, seq: u64, job: Job, res: Answer) {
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

    fn deliver_citation(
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

    fn run_effects(self: &Arc<Self>, st: &Arc<ServiceState>, fx: Vec<Effect>, seq: u64) {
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
                            match super::calendar::create_event(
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
                Effect::Clipboard(text) => match super::link::hub() {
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
                    match super::slides::save_cheatsheet(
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
                let synced = super::link::hub().is_some_and(|h| h.send_voice_note(md).is_ok());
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

    // ---- clocks ----------------------------------------------------------------------------------------------------

    /// Once a second: the tools' clocks and the subject balance.
    pub fn on_second(self: &Arc<Self>, st: &Arc<ServiceState>) {
        let save_now = {
            let mut g = self.lock();
            g.ticks = g.ticks.wrapping_add(1);
            if g.ticks % 5 == 0 {
                let week = iso_week_key(Local::now().date_naive());
                if g.store.balance.tick(5.0, &week) {
                    g.dirty = true;
                }
            }
            g.ticks % 60 == 0
        };
        if save_now {
            self.save_if_dirty();
        }
        let tool = self.lock().session.as_ref().map(|s| s.tool.clone());
        match tool.as_deref() {
            Some(t) if is_clock_tool(t) => {
                let env = self.env(st);
                let (before, after, fx, seq) = {
                    let mut g = self.lock();
                    let seq = g.seq;
                    let Inner { store, session, .. } = &mut *g;
                    let Some(s) = session.as_mut() else { return };
                    let before = render(s, store, &env);
                    let fx = step(s, store, &env, Action::Tick(1));
                    if fx.iter().any(Effect::is_async) {
                        s.busy = true;
                    }
                    (before, render(s, store, &env), fx, seq)
                };
                if before != after {
                    self.publish(after);
                }
                self.run_effects(st, fx, seq);
            }
            Some("balance") if self.lock().ticks % 15 == 0 => self.refresh(st),
            _ => {}
        }
    }

    fn refresh(&self, st: &Arc<ServiceState>) {
        let env = self.env(st);
        let g = self.lock();
        if let Some(s) = g.session.as_ref() {
            self.publish(render(s, &g.store, &env));
        }
    }

    /// The speed reader: one phrase at a time, the WPM is read again before every phrase so the knob works live.
    fn spawn_rsvp(self: &Arc<Self>, st: &Arc<ServiceState>) {
        let gen = {
            let mut g = self.lock();
            g.rsvp_gen += 1;
            g.rsvp_gen
        };
        let (hub, st) = (self.clone(), st.clone());
        st.rt.clone().spawn(async move {
            loop {
                let delay = {
                    let g = hub.lock();
                    if g.rsvp_gen != gen {
                        break;
                    }
                    match g.session.as_ref().map(|s| &s.kind) {
                        Some(Kind::Rsvp(r))
                            if r.phase == 1 && r.rsvp.as_ref().is_some_and(|x| x.playing) =>
                        {
                            r.rsvp.as_ref().map(Rsvp::delay_ms).unwrap_or(500)
                        }
                        _ => break,
                    }
                };
                tokio::time::sleep(Duration::from_millis(delay)).await;
                if hub.lock().rsvp_gen != gen {
                    break;
                }
                hub.act(&st, Action::Advance, false);
            }
        });
    }

    fn set_present(&self, present: bool) {
        let mut g = self.lock();
        g.store.balance.set_present(present);
    }
}

fn flat_excerpt(md: &str, max: usize) -> String {
    md_to_blocks(md)
        .iter()
        .filter(|b| {
            matches!(
                b.kind.as_str(),
                "text" | "heading" | "callout" | "exam" | "formula"
            )
        })
        .map(|b| b.text.clone())
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(max)
        .collect()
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

pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    let hub = st.hub.clone();
    let mut commands = st.bus.subscribe_commands();
    let mut events = st.bus.subscribe();
    rt.spawn(async move {
        use tokio::sync::broadcast::error::RecvError;
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                c = commands.recv() => match c {
                    Ok(cmd) => hub.handle(&st, cmd),
                    Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => break,
                },
                e = events.recv() => match e {
                    Ok(Event::RadarPresence { present, .. }) => hub.set_present(present),
                    Ok(_) | Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => break,
                },
                _ = tick.tick() => hub.on_second(&st),
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::schooltypes::{ExamBundle, NoteBrief};

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("homepot-hub-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn fixed(answer: &'static str) -> LlmFn {
        Arc::new(move |_s, _u| {
            Box::pin(async move {
                Ok::<_, anyhow::Error>(LlmAnswer {
                    text: answer.into(),
                    offline: false,
                })
            })
        })
    }

    async fn wait_for(
        events: &mut tokio::sync::broadcast::Receiver<Event>,
        pred: impl Fn(&HubScreen) -> bool,
    ) -> HubScreen {
        let fut = async {
            loop {
                if let Ok(Event::StudyHub(s)) = events.recv().await {
                    if pred(&s) {
                        return s;
                    }
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(5), fut)
            .await
            .expect("a matching StudyHub screen")
    }

    #[test]
    fn the_knob_is_captured_only_by_tools_with_a_knob_job() {
        let mut s = HubScreen {
            open: true,
            knob: "pick".into(),
            ..Default::default()
        };
        assert!(captures_knob(&s));
        s.knob = "wpm".into();
        assert!(captures_knob(&s));
        s.knob.clear();
        assert!(!captures_knob(&s));
        s.knob = "pick".into();
        s.open = false;
        assert!(!captures_knob(&s));
    }

    #[test]
    fn the_launcher_lists_the_tools_in_spec_order() {
        let t = tile_list();
        assert_eq!(t.len(), 20);
        let ids: Vec<&str> = t.iter().map(|x| x.id.as_str()).collect();
        assert_eq!(&ids[..4], ["ask", "search", "feynman", "mistakes"]);
        assert_eq!(&ids[16..], ["reference", "algo", "vocab", "rsvp"]);
        assert!(t.iter().all(|x| !x.label.is_empty() && !x.hint.is_empty()));
    }

    #[test]
    fn the_ask_prompt_always_carries_the_class_context() {
        let ctx = ClassContext {
            subject: "Physics".into(),
            live: true,
            transcript: vec![
                "So the current splits at the node".into(),
                "Remember the sign convention".into(),
            ],
            notes: vec!["Kirchhoff: sum of currents is zero".into()],
            exam_topics: vec!["Physics exam 2026-12-14: Kirchhoff, RC circuits".into()],
        };
        let p = assemble_ask_prompt("Why did the sign flip here?", &ctx);
        assert!(p.contains("Why did the sign flip here?"));
        assert!(
            p.contains("So the current splits at the node")
                && p.contains("Remember the sign convention")
        );
        assert!(p.contains("Kirchhoff: sum of currents is zero"));
        assert!(p.contains("RC circuits"));
        assert!(p.contains("Physics"));
        // No context: just the question.
        assert_eq!(
            assemble_ask_prompt("Hi", &ClassContext::default()),
            lectures::ask_prompt("Hi", &ClassContext::default())
        );
    }

    #[tokio::test]
    async fn the_model_gets_the_class_context_through_the_hub() {
        let dir = temp("ctx");
        let st = ServiceState::new_for_test(Bus::new(), Arc::new(Config::default()), dir.clone());
        let seen = Arc::new(Mutex::new(String::new()));
        let seen2 = seen.clone();
        st.hub.set_llm(Some(Arc::new(move |system, user| {
            *seen2.lock().unwrap() = format!("{system}\n---\n{user}");
            Box::pin(async {
                Ok::<_, anyhow::Error>(LlmAnswer {
                    text: "{\"answer\":\"ok\"}".into(),
                    offline: false,
                })
            })
        })));
        let ctx = ClassContext {
            subject: "Math".into(),
            live: true,
            transcript: vec!["the derivative of sin is cos".into()],
            notes: vec!["Chain rule note".into()],
            exam_topics: vec!["Math exam: integrals".into()],
        };
        let r = st
            .hub
            .ask_answer(&st, "Explain that formula again", &ctx)
            .await
            .unwrap();
        assert_eq!(r.0, "{\"answer\":\"ok\"}");
        let p = seen.lock().unwrap().clone();
        assert!(
            p.contains("Explain that formula again")
                && p.contains("the derivative of sin is cos")
                && p.contains("Chain rule note")
                && p.contains("Math exam: integrals")
        );
        assert!(p.contains("JSON"), "the system prompt asks for JSON");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_typed_question_is_answered_on_screen_and_never_spoken() {
        let dir = temp("silent");
        let bus = Bus::new();
        let mut events = bus.subscribe();
        let mut commands = bus.subscribe_commands();
        let st = ServiceState::new_for_test(bus.clone(), Arc::new(Config::default()), dir.clone());
        st.hub.set_llm(Some(fixed("{\"answer\":\"Because the loop direction flips the sign.\",\"follow_ups\":[\"Show an example\",\"Why is that?\"]}")));
        st.hub
            .handle(&st, Command::AskDexa("Why did the sign flip?".into()));
        let screen = wait_for(&mut events, |s| {
            s.tool == "ask" && !s.busy && s.blocks.iter().any(|b| b.text.contains("loop direction"))
        })
        .await;
        assert_eq!(screen.chips.len(), 2);
        assert_eq!(screen.chips[0].id, "ask:Show an example");
        // A follow-up chip asks again, still silent.
        st.hub
            .handle(&st, Command::HubChip("ask:Show an example".into()));
        wait_for(&mut events, |s| {
            s.tool == "ask" && !s.busy && s.blocks.iter().any(|b| b.text.contains("loop direction"))
        })
        .await;
        // A word lookup is saved without a sound.
        st.hub
            .handle(&st, Command::AskDexa("was heißt Fernweh".into()));
        wait_for(&mut events, |s| {
            s.tool == "ask" && !s.busy && !s.blocks.is_empty() && s.subtitle.len() > 0
        })
        .await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        while let Ok(c) = commands.try_recv() {
            assert!(
                !matches!(c, Command::Speak(_) | Command::PlayChime),
                "a typed Ask Dexa turn made a sound: {c:?}"
            );
        }
        assert_eq!(st.hub.vocab().len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn commands_open_close_and_re_emit_the_screen() {
        let dir = temp("cmds");
        let bus = Bus::new();
        let mut events = bus.subscribe();
        let st = ServiceState::new_for_test(bus.clone(), Arc::new(Config::default()), dir.clone());
        st.hub.handle(
            &st,
            Command::HubOpen {
                tool: "reference".into(),
                arg: String::new(),
            },
        );
        let s = wait_for(&mut events, |s| s.tool == "reference").await;
        assert!(s.open && !s.blocks.is_empty());
        st.hub.handle(&st, Command::HubChip("sec:trig".into()));
        let s = wait_for(&mut events, |s| {
            s.tool == "reference" && s.blocks.iter().any(|b| b.kind == "formula")
        })
        .await;
        assert!(s.open);
        st.hub.handle(&st, Command::UiReady);
        wait_for(&mut events, |s| s.tool == "reference").await;
        // The drill is driven by the knob and the clock from outside.
        st.hub.handle(
            &st,
            Command::HubOpen {
                tool: "drill".into(),
                arg: String::new(),
            },
        );
        let s = wait_for(&mut events, |s| s.tool == "drill").await;
        assert_eq!((s.knob.as_str(), s.timer_s), ("pick", 120));
        st.hub.handle(&st, Command::HubKnob(1));
        let s = wait_for(&mut events, |s| {
            s.tool == "drill" && s.blocks.iter().any(|b| b.text.starts_with("▶ 2)"))
        })
        .await;
        assert_eq!(s.blocks.len(), 4);
        st.hub.on_second(&st);
        wait_for(&mut events, |s| s.tool == "drill" && s.timer_s == 119).await;
        st.hub.handle(&st, Command::HubClose);
        let s = wait_for(&mut events, |s| !s.open).await;
        assert!(!s.open);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn the_speed_reader_ticks_by_itself() {
        let dir = temp("rsvp");
        let bus = Bus::new();
        let mut events = bus.subscribe();
        let st = ServiceState::new_for_test(bus.clone(), Arc::new(Config::default()), dir.clone());
        st.hub.set_llm(Some(fixed("{\"questions\":[{\"q\":\"What is it?\",\"a\":\"text\"},{\"q\":\"Why?\",\"a\":\"because\"}]}")));
        st.hub.handle(
            &st,
            Command::HubOpen {
                tool: "rsvp".into(),
                arg: String::new(),
            },
        );
        st.hub.handle(
            &st,
            Command::HubInput(
                "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu".into(),
            ),
        );
        let first = wait_for(&mut events, |s| {
            s.tool == "rsvp" && s.big_text == "alpha beta gamma"
        })
        .await;
        assert_eq!(
            (first.knob.as_str(), first.score.as_str()),
            ("wpm", "300 WPM")
        );
        st.hub.handle(&st, Command::HubKnob(10));
        wait_for(&mut events, |s| s.tool == "rsvp" && s.score == "500 WPM").await;
        // Four phrases at 500 WPM take about 1.5 s: then the questions come, from the model.
        let q = wait_for(&mut events, |s| {
            s.tool == "rsvp"
                && s.subtitle.starts_with("Question")
                && s.blocks.iter().any(|b| b.text == "What is it?")
        })
        .await;
        assert!(q.input);
        st.hub.handle(&st, Command::HubClose);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn the_note_chain_flashcards_and_the_exam_material() {
        let dir = temp("chain");
        let st = ServiceState::new_for_test(Bus::new(), Arc::new(Config::default()), dir.clone());
        // Material text of an exam bundle, built by hand.
        let m = BundleMaterial {
            bundle: ExamBundle {
                uid: "u1".into(),
                title: "Physics exam".into(),
                date: "2026-12-14".into(),
                ..Default::default()
            },
            notes: vec![(
                NoteBrief {
                    topic: "Kirchhoff".into(),
                    date: "2026-12-01".into(),
                    ..Default::default()
                },
                "# K\nLoops sum to zero.".into(),
            )],
            exam_hints: vec!["loop rule".into()],
            formulas: vec!["U = R I".into()],
        };
        let t = material_text(&m);
        assert!(
            t.contains("loop rule") && t.contains("U = R I") && t.contains("Loops sum to zero")
        );
        let mut store = Store::default();
        assert!(mistakes_material(&store, "").is_empty());
        store.mistakes.push(Mistake {
            subject: "Math".into(),
            category: "sign error".into(),
            problem: "x-3=5".into(),
            ..Default::default()
        });
        assert!(mistakes_material(&store, "Math").contains("sign error"));
        assert!(mistakes_material(&store, "Physics").is_empty());
        let _ = st;
        let _ = std::fs::remove_dir_all(&dir);
        // Mistakes and the balance are reachable for the front page.
        let dir = temp("front");
        let hub = StudyHub::new_in(Bus::new(), &Config::default(), &dir);
        assert!(hub.mistakes_for("").is_empty());
        assert_eq!(hub.balance_minutes().len(), 4);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn persisted_data_survives_a_restart() {
        let dir = temp("persist");
        {
            let bus = Bus::new();
            let mut events = bus.subscribe();
            let st =
                ServiceState::new_for_test(bus.clone(), Arc::new(Config::default()), dir.clone());
            st.hub.handle(
                &st,
                Command::HubOpen {
                    tool: "vocab".into(),
                    arg: String::new(),
                },
            );
            st.hub.handle(&st, Command::HubInput("Haus = house".into()));
            wait_for(&mut events, |s| {
                s.tool == "vocab" && s.blocks.iter().any(|b| b.text.contains("Saved"))
            })
            .await;
        }
        let hub = StudyHub::new_in(Bus::new(), &Config::default(), &dir);
        assert_eq!(hub.vocab().len(), 1);
        assert_eq!(hub.vocab()[0].word, "Haus");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
