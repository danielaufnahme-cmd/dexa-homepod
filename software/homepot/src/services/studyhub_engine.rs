//! The Study Hub state machine. One [`Session`] (a tool and its state) at a time. Every transition is a plain function
//! (`open_session`, `step`, `on_result`, `render`) that returns [`Effect`]s for the caller to carry out (model calls,
//! speech, calendar, files), so all of it is tested without the model, the network or the hardware.

use chrono::NaiveDate;

use super::schooltypes::{HubBlock, HubChip, HubScreen};
use super::studyhub_ref::{reference_blocks, ALGO_BANK, REF_SECTIONS};
use super::studyhub_tools::*;

// ---- inputs and outputs of the engine ------------------------------------------------------------------------------

/// An exam bundle as the engine needs it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ExamLite {
    pub uid: String,
    pub title: String,
    pub subject: String,
    pub date: String,
}

/// What the engine may know about the world.
#[derive(Debug, Clone)]
pub struct Env {
    pub today: NaiveDate,
    pub week: String,
    /// Sound may leave the speaker (never true at school or in class unless allowed).
    pub audio: bool,
    pub seed: u64,
    pub subjects: Vec<String>,
    pub exams: Vec<ExamLite>,
}

impl Env {
    pub fn today_str(&self) -> String {
        self.today.format("%Y-%m-%d").to_string()
    }
}

/// What the user did.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Input(String),
    Chip(String),
    Photo,
    Knob(i32),
    /// Seconds of the tool's clock.
    Tick(u32),
    /// The speed reader moves on one phrase.
    Advance,
}

/// What an asynchronous result is for.
#[derive(Debug, Clone, PartialEq)]
pub enum Job {
    Ask,
    Search,
    Feynman,
    Socratic,
    SocraticPhoto,
    Oral,
    Essay,
    Algo,
    Reader,
    ReaderPhoto,
    MockGen,
    MockSource,
    Recap,
    Flashcards(String),
    MistakeVision,
    MistakeText,
    Notebook,
    Diagram,
    Prep,
    Cheat,
    IsbnPhoto,
    Comprehension,
}

/// What the caller must do after a transition.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// Ask Dexa: the caller adds the class context to the question.
    Ask {
        question: String,
    },
    Llm {
        system: String,
        user: String,
        max: u32,
        job: Job,
    },
    /// Take a camera picture first, then ask about it.
    Vision {
        system: String,
        prompt: String,
        max: u32,
        job: Job,
    },
    Search {
        query: String,
    },
    Prep(String),
    Cheat(String),
    Isbn(String),
    Speak(String),
    Toast(String),
    /// (start, end, title)
    Calendar(Vec<(String, String, String)>),
    Clipboard(String),
    Pin {
        name: String,
        md: String,
    },
    Deck {
        title: String,
        language: String,
        cards: Vec<(String, String)>,
    },
    Notebook {
        subject: String,
        md: String,
    },
    Open {
        tool: String,
        arg: String,
    },
    RsvpRun,
    Save,
}

impl Effect {
    /// Does the answer arrive later (the screen shows "busy")?
    pub fn is_async(&self) -> bool {
        matches!(
            self,
            Effect::Ask { .. }
                | Effect::Llm { .. }
                | Effect::Vision { .. }
                | Effect::Search { .. }
                | Effect::Prep(_)
                | Effect::Cheat(_)
                | Effect::Isbn(_)
        )
    }
}

/// A model answer (`offline`: the local model wrote it) or the reason it failed.
pub type Answer = Result<(String, bool), String>;

// ---- state ---------------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Hit {
    pub path: String,
    pub label: String,
    pub snippet: String,
}

#[derive(Debug, Clone, Default)]
pub struct MockS {
    pub title: String,
    pub qs: Vec<MockQ>,
    pub answers: Vec<Option<usize>>,
    pub idx: usize,
    pub sel: usize,
    pub remaining_s: u32,
    /// 0 = setup, 1 = question, 2 = feedback, 3 = done
    pub phase: u8,
}

#[derive(Debug, Clone, Default)]
pub struct OralS {
    pub topic: String,
    pub material: String,
    pub question: String,
    pub n: u32,
    pub scores: Vec<(u32, u32)>,
    pub blocks: Vec<HubBlock>,
    pub remaining_s: u32,
    pub done: bool,
}

pub const ORAL_QUESTIONS: u32 = 5;
pub const ORAL_SECONDS: u32 = 90;

#[derive(Debug, Clone, Default)]
pub struct ChatS {
    /// The concept, problem, thesis or algorithm statement.
    pub problem: String,
    pub turns: Vec<String>,
    pub replies: Vec<String>,
    pub blocks: Vec<HubBlock>,
    pub idx: usize,
    pub done: bool,
}

#[derive(Debug, Clone, Default)]
pub struct PlanS {
    pub exam: Option<ExamLite>,
    pub date: Option<NaiveDate>,
    pub plan: Vec<(NaiveDate, String)>,
    pub notice: String,
}

#[derive(Debug, Clone, Default)]
pub struct RsvpS {
    pub text: String,
    pub rsvp: Option<Rsvp>,
    /// 0 = setup, 1 = reading, 2 = questions, 3 = done
    pub phase: u8,
    pub qs: Vec<(String, String)>,
    pub qi: usize,
    pub right: u32,
    pub blocks: Vec<HubBlock>,
    pub answered: bool,
}

#[derive(Debug, Clone)]
pub enum Kind {
    Ask {
        q: String,
        blocks: Vec<HubBlock>,
        ups: Vec<String>,
    },
    Search {
        q: String,
        hits: Vec<Hit>,
        answer: Vec<HubBlock>,
    },
    /// note, prep, cheatsheet, notebook, diagram: a document. `key` = note path or exam uid, `md` = its Markdown.
    Doc {
        title: String,
        subtitle: String,
        key: String,
        md: String,
        blocks: Vec<HubBlock>,
    },
    Chat(ChatS),
    Oral(OralS),
    Mistakes {
        blocks: Vec<HubBlock>,
    },
    Mock(MockS),
    Planner(PlanS),
    Recap {
        facts: Vec<String>,
    },
    Cite {
        cit: Option<Citation>,
        notice: String,
    },
    Balance,
    Drill {
        d: Drill,
        recorded: bool,
    },
    Reference(String),
    Vocab {
        notice: String,
    },
    Rsvp(RsvpS),
}

#[derive(Debug, Clone)]
pub struct Session {
    pub tool: String,
    pub subject: String,
    pub busy: bool,
    pub kind: Kind,
}

/// Material the caller loaded for `open_session`.
#[derive(Debug, Clone, Default)]
pub struct Loaded {
    /// A note's Markdown, or the text of an exam's linked notes, or the mistakes to re-quiz.
    pub text: String,
    pub title: String,
}

fn flat_text(md: &str) -> String {
    md_to_blocks(md)
        .iter()
        .filter(|b| matches!(b.kind.as_str(), "text" | "heading" | "callout" | "exam"))
        .map(|b| b.text.clone())
        .collect::<Vec<_>>()
        .join(" ")
}

fn say(env: &Env, text: &str) -> Option<Effect> {
    (env.audio && !text.trim().is_empty()).then(|| Effect::Speak(short_version(text, 320)))
}

/// Subject of a typed value ("physics" -> "Physics" when the class exists).
fn known_subject(env: &Env, s: &str) -> Option<String> {
    env.subjects
        .iter()
        .find(|k| k.eq_ignore_ascii_case(s.trim()))
        .cloned()
}

// ---- opening a tool ------------------------------------------------------------------------------------------------

/// A fresh session for a tool id. `arg` is a note path, an exam uid, a subject, a question … (see `HubOpen`).
pub fn open_session(
    tool: &str,
    arg: &str,
    env: &Env,
    store: &mut Store,
    loaded: &Loaded,
) -> (Session, Vec<Effect>) {
    let arg = arg.trim();
    let mut s = Session {
        tool: tool.to_owned(),
        subject: String::new(),
        busy: false,
        kind: Kind::Balance,
    };
    let mut fx = Vec::new();
    match tool {
        "ask" => {
            s.kind = Kind::Ask {
                q: String::new(),
                blocks: Vec::new(),
                ups: Vec::new(),
            };
            if let Some(sub) = known_subject(env, arg) {
                s.subject = sub;
            } else if !arg.is_empty() {
                fx = step(&mut s, store, env, Action::Input(arg.to_owned()));
            }
        }
        "search" => {
            s.kind = Kind::Search {
                q: String::new(),
                hits: Vec::new(),
                answer: Vec::new(),
            };
            if !arg.is_empty() {
                fx = step(&mut s, store, env, Action::Input(arg.to_owned()));
            }
        }
        "note" | "prep" | "cheatsheet" | "notebook" | "diagram" => {
            let (title, subtitle) = match tool {
                "note" => (
                    if loaded.title.is_empty() {
                        "Note".into()
                    } else {
                        loaded.title.clone()
                    },
                    arg.to_owned(),
                ),
                "prep" => (
                    if loaded.title.is_empty() {
                        "Prep pack".into()
                    } else {
                        loaded.title.clone()
                    },
                    "Prep pack".into(),
                ),
                "cheatsheet" => ("Master cheat sheet".into(), loaded.title.clone()),
                "notebook" => (
                    "Notebook to Markdown".into(),
                    "Hold the page up to the camera".into(),
                ),
                _ => (
                    "Diagram step-through".into(),
                    "Hold the diagram up to the camera".into(),
                ),
            };
            let blocks = if tool == "note" {
                if loaded.text.is_empty() {
                    vec![HubBlock::new("callout", "This note could not be found.")]
                } else {
                    md_to_blocks(&loaded.text)
                }
            } else {
                Vec::new()
            };
            s.kind = Kind::Doc {
                title,
                subtitle,
                key: arg.to_owned(),
                md: loaded.text.clone(),
                blocks,
            };
            if tool == "prep" {
                fx.push(Effect::Prep(arg.to_owned()));
            }
        }
        "feynman" | "socratic" | "essay" | "reader" => {
            s.kind = Kind::Chat(ChatS::default());
            if !arg.is_empty() {
                fx = step(&mut s, store, env, Action::Input(arg.to_owned()));
            }
        }
        "algo" => {
            let pos = ALGO_BANK
                .iter()
                .position(|p| p.id == arg)
                .unwrap_or((env.seed as usize) % ALGO_BANK.len());
            s.kind = Kind::Chat(ChatS {
                idx: pos,
                problem: ALGO_BANK[pos].statement.into(),
                ..Default::default()
            });
        }
        "oral" => {
            let mut o = OralS::default();
            if !loaded.text.is_empty() {
                o.material = loaded.text.chars().take(3500).collect();
                o.topic = if loaded.title.is_empty() {
                    "your notes".into()
                } else {
                    loaded.title.clone()
                };
            } else if !arg.is_empty() && !arg.starts_with("note:") && !arg.starts_with("exam:") {
                o.topic = arg.to_owned();
            }
            s.kind = Kind::Oral(o);
            if let Kind::Oral(o) = &s.kind {
                if !o.topic.is_empty() {
                    let topic = o.topic.clone();
                    fx = step(&mut s, store, env, Action::Chip(format!("topic:{topic}")));
                }
            }
        }
        "mistakes" => s.kind = Kind::Mistakes { blocks: Vec::new() },
        "mock" => {
            s.kind = Kind::Mock(MockS::default());
            if !loaded.text.is_empty() {
                fx.push(Effect::Llm {
                    system: MOCK_SYSTEM.into(),
                    user: format!(
                        "Make the exam from this material:\n{}",
                        loaded.text.chars().take(5000).collect::<String>()
                    ),
                    max: 3500,
                    job: Job::MockGen,
                });
            } else if !arg.is_empty() && !arg.contains(':') {
                fx = step(&mut s, store, env, Action::Input(arg.to_owned()));
            }
        }
        "planner" => {
            let exam = env.exams.iter().find(|e| e.uid == arg).cloned();
            let date = exam.as_ref().and_then(|e| parse_date(&e.date));
            s.kind = Kind::Planner(PlanS {
                exam,
                date,
                ..Default::default()
            });
        }
        "recap" => {
            let facts = pick_recap(&store.facts, &env.today_str(), 5);
            let texts: Vec<String> = facts.iter().map(|f| f.text.clone()).collect();
            if !texts.is_empty() {
                let joined = texts
                    .iter()
                    .map(|t| format!("- {t}"))
                    .collect::<Vec<_>>()
                    .join("\n");
                fx.push(Effect::Llm {
                    system: RECAP_SYSTEM.into(),
                    user: joined,
                    max: 600,
                    job: Job::Recap,
                });
                if let Some(sp) = say(
                    env,
                    &format!("Your key facts for tonight. {}", texts.join(". ")),
                ) {
                    fx.push(sp);
                }
            }
            s.kind = Kind::Recap { facts: texts };
        }
        "cite" => {
            s.kind = Kind::Cite {
                cit: None,
                notice: String::new(),
            }
        }
        "balance" => s.kind = Kind::Balance,
        "drill" => {
            let picks = pick_quiz_words(&store.vocab, 3);
            let vocab: Vec<(String, String)> = picks
                .iter()
                .map(|&i| (store.vocab[i].word.clone(), store.vocab[i].meaning.clone()))
                .collect();
            let pool: Vec<String> = store.vocab.iter().map(|w| w.meaning.clone()).collect();
            for &i in &picks {
                store.vocab[i].seen += 1;
            }
            s.kind = Kind::Drill {
                d: Drill::new(env.seed, &vocab, &pool),
                recorded: false,
            };
            fx.push(Effect::Save);
        }
        "reference" => {
            s.kind = Kind::Reference(if arg.is_empty() {
                "constants".into()
            } else {
                arg.to_owned()
            })
        }
        "vocab" => {
            s.kind = Kind::Vocab {
                notice: String::new(),
            }
        }
        "rsvp" => {
            let mut r = RsvpS::default();
            if !loaded.text.is_empty() {
                r.text = flat_text(&loaded.text);
            }
            s.kind = Kind::Rsvp(r);
            if let Kind::Rsvp(r) = &s.kind {
                if !r.text.is_empty() {
                    let t = r.text.clone();
                    fx = step(&mut s, store, env, Action::Input(t));
                }
            } else if !arg.is_empty() && !arg.starts_with("note:") {
                fx = step(&mut s, store, env, Action::Input(arg.to_owned()));
            }
        }
        _ => {
            s.tool = "reference".into();
            s.kind = Kind::Reference("constants".into());
        }
    }
    (s, fx)
}

// ---- user actions --------------------------------------------------------------------------------------------------

fn toast(t: &str) -> Effect {
    Effect::Toast(t.to_owned())
}

fn chat_user(c: &ChatS, extra: &str) -> String {
    let mut s = format!("Topic or problem:\n{}\n", c.problem);
    for (i, t) in c.turns.iter().enumerate() {
        s.push_str(&format!("\nStudent turn {}:\n{}\n", i + 1, t));
        if let Some(r) = c.replies.get(i) {
            s.push_str(&format!("Your reply {}:\n{}\n", i + 1, r));
        }
    }
    if !extra.is_empty() {
        s.push_str(&format!("\n{extra}\n"));
    }
    s
}

/// One user action on the open tool. Returns what the caller must do next.
pub fn step(s: &mut Session, store: &mut Store, env: &Env, act: Action) -> Vec<Effect> {
    let mut fx = Vec::new();
    let tool = s.tool.clone();
    match (&mut s.kind, act) {
        // ---- ask
        (Kind::Ask { .. }, Action::Chip(c)) if c.starts_with("subj:") => s.subject = c[5..].to_owned(),
        (Kind::Ask { q, .. }, Action::Chip(c)) if c.starts_with("ask:") => {
            *q = c[4..].to_owned();
            fx.push(Effect::Ask { question: c[4..].to_owned() });
        }
        (Kind::Ask { q, .. }, Action::Input(t)) if !t.trim().is_empty() => {
            *q = t.trim().to_owned();
            fx.push(Effect::Ask { question: t.trim().to_owned() });
        }
        // ---- search
        (Kind::Search { q, .. }, Action::Input(t)) if !t.trim().is_empty() => {
            *q = t.trim().to_owned();
            fx.push(Effect::Search { query: t.trim().to_owned() });
        }
        (Kind::Search { .. }, Action::Chip(c)) if c.starts_with("note:") => fx.push(Effect::Open { tool: "note".into(), arg: c[5..].to_owned() }),
        // ---- documents
        (Kind::Doc { key, md, title, .. }, Action::Chip(c)) => match (tool.as_str(), c.as_str()) {
            ("note", "flashcards") => fx.push(Effect::Llm { system: FLASHCARD_NOTE_SYSTEM.into(), user: md.chars().take(6000).collect(), max: 2500, job: Job::Flashcards(title.clone()) }),
            ("note", "quiz") => fx.push(Effect::Open { tool: "oral".into(), arg: format!("note:{key}") }),
            ("note", "pin") => {
                let sheet = formulas_sheet(title, md);
                match sheet {
                    Some(m) => fx.push(Effect::Pin { name: format!("{}.md", super::study::slugify(&format!("formulas {title}"))), md: m }),
                    None => fx.push(toast("This note has no formulas to pin")),
                }
            }
            ("prep", "mock") => fx.push(Effect::Open { tool: "mock".into(), arg: format!("exam:{key}") }),
            ("prep", "oral") => fx.push(Effect::Open { tool: "oral".into(), arg: format!("exam:{key}") }),
            ("prep", "recap") => fx.push(Effect::Open { tool: "recap".into(), arg: String::new() }),
            ("prep", "cheatsheet") => fx.push(Effect::Cheat(key.clone())),
            _ => {}
        },
        (Kind::Doc { .. }, Action::Photo) if tool == "notebook" => fx.push(Effect::Vision { system: "You are a careful transcriber.".into(), prompt: VISION_NOTEBOOK.into(), max: 3000, job: Job::Notebook }),
        (Kind::Doc { .. }, Action::Photo) if tool == "diagram" => fx.push(Effect::Vision { system: "You explain diagrams to students.".into(), prompt: VISION_DIAGRAM.into(), max: 1500, job: Job::Diagram }),
        // ---- chat tools
        (Kind::Chat(c), Action::Input(t)) if !t.trim().is_empty() => {
            let t = t.trim().to_owned();
            match tool.as_str() {
                "feynman" => {
                    if c.problem.is_empty() {
                        c.problem = t.chars().take(80).collect();
                    }
                    c.turns.push(t);
                    fx.push(Effect::Llm { system: FEYNMAN_SYSTEM.into(), user: chat_user(c, "Check the student's understanding now."), max: 700, job: Job::Feynman });
                }
                "socratic" => {
                    if c.problem.is_empty() {
                        c.problem = t;
                        fx.push(Effect::Llm { system: SOCRATIC_SYSTEM.into(), user: socratic_user(&c.problem, &c.replies, ""), max: 300, job: Job::Socratic });
                    } else {
                        c.turns.push(t.clone());
                        fx.push(Effect::Llm { system: SOCRATIC_SYSTEM.into(), user: socratic_user(&c.problem, &c.replies, &t), max: 300, job: Job::Socratic });
                    }
                }
                "essay" => {
                    if c.problem.is_empty() {
                        c.problem = t;
                    } else {
                        c.turns.push(t);
                    }
                    fx.push(Effect::Llm { system: ESSAY_SYSTEM.into(), user: chat_user(c, "Outline it and play devil's advocate."), max: 1500, job: Job::Essay });
                }
                "reader" => {
                    c.problem = t.clone();
                    fx.push(Effect::Llm { system: READER_SYSTEM.into(), user: t, max: 500, job: Job::Reader });
                }
                "algo" => {
                    let p = &ALGO_BANK[c.idx % ALGO_BANK.len()];
                    c.turns.push(t.clone());
                    let user = format!("Problem: {}\nReference solution (hidden from the student): {} Edge cases: {} Complexity: {}\n\nStudent's approach:\n{}", p.statement, p.ideal, p.edges, p.big_o, t);
                    fx.push(Effect::Llm { system: ALGO_SYSTEM.into(), user, max: 700, job: Job::Algo });
                }
                _ => {}
            }
        }
        (Kind::Chat(c), Action::Chip(ch)) if tool == "socratic" && ch == "hint" && !c.problem.is_empty() => {
            fx.push(Effect::Llm { system: SOCRATIC_SYSTEM.into(), user: socratic_user(&c.problem, &c.replies, ""), max: 300, job: Job::Socratic });
        }
        (Kind::Chat(c), Action::Chip(ch)) if tool == "algo" => match ch.as_str() {
            "next" => {
                c.idx = (c.idx + 1) % ALGO_BANK.len();
                *c = ChatS { idx: c.idx, problem: ALGO_BANK[c.idx].statement.into(), ..Default::default() };
            }
            "reveal" => {
                let p = &ALGO_BANK[c.idx % ALGO_BANK.len()];
                c.blocks.push(HubBlock::new("heading", "Reference"));
                c.blocks.push(HubBlock::new("good", p.ideal));
                c.blocks.push(HubBlock::new("callout", format!("Edge cases: {}", p.edges)));
                c.blocks.push(HubBlock::new("formula", p.big_o));
            }
            _ => {}
        },
        (Kind::Chat(_), Action::Photo) => match tool.as_str() {
            "socratic" => fx.push(Effect::Vision { system: "You transcribe homework.".into(), prompt: VISION_PROBLEM.into(), max: 600, job: Job::SocraticPhoto }),
            "reader" => fx.push(Effect::Vision { system: "You help a student read a textbook.".into(), prompt: VISION_READER.into(), max: 500, job: Job::ReaderPhoto }),
            _ => {}
        },
        // ---- oral exam
        (Kind::Oral(o), Action::Chip(c)) if c.starts_with("topic:") => {
            o.topic = c[6..].to_owned();
            *o = OralS { topic: o.topic.clone(), material: o.material.clone(), ..Default::default() };
            let user = format!("Topic: {}\n{}\nAsk the FIRST question now. Put it in next_question; clarity and depth 0.", o.topic, if o.material.is_empty() { String::new() } else { format!("Material the student studied:\n{}\n", o.material) });
            fx.push(Effect::Llm { system: ORAL_SYSTEM.into(), user, max: 400, job: Job::Oral });
        }
        (Kind::Oral(o), Action::Chip(c)) if c == "end" => o.done = true,
        (Kind::Oral(o), Action::Input(t)) if !o.question.is_empty() && !o.done => {
            o.remaining_s = 0;
            let user = format!("Topic: {}\nQuestion asked ({} of {ORAL_QUESTIONS}): {}\nStudent answer: {}\nJudge it. {}", o.topic, o.n, o.question, t.trim(), if o.n >= ORAL_QUESTIONS { "This was the last question: next_question may be empty." } else { "Then ask a teacher-style follow-up or the next question." });
            o.blocks.push(HubBlock::new("text", format!("You: {}", t.trim())));
            fx.push(Effect::Llm { system: ORAL_SYSTEM.into(), user, max: 500, job: Job::Oral });
        }
        (Kind::Oral(o), Action::Tick(secs)) if o.remaining_s > 0 && !o.done => {
            o.remaining_s = o.remaining_s.saturating_sub(secs);
            if o.remaining_s == 0 {
                let user = format!("Topic: {}\nQuestion asked ({} of {ORAL_QUESTIONS}): {}\nStudent answer: (no answer, time ran out)\nJudge it with clarity 0.", o.topic, o.n, o.question);
                fx.push(Effect::Llm { system: ORAL_SYSTEM.into(), user, max: 400, job: Job::Oral });
            }
        }
        // ---- mistake journal
        (Kind::Mistakes { .. }, Action::Photo) => fx.push(Effect::Vision { system: MISTAKE_SYSTEM.into(), prompt: "Classify the mistake in this picture.".into(), max: 400, job: Job::MistakeVision }),
        (Kind::Mistakes { .. }, Action::Input(t)) if !t.trim().is_empty() => fx.push(Effect::Llm { system: MISTAKE_SYSTEM.into(), user: format!("The student describes the mistake:\n{}", t.trim()), max: 400, job: Job::MistakeText }),
        (Kind::Mistakes { .. }, Action::Chip(c)) if c == "requiz" => fx.push(Effect::Open { tool: "mock".into(), arg: "mistakes:".into() }),
        // ---- mock exam
        (Kind::Mock(m), Action::Chip(c)) if m.phase == 0 && c.starts_with("exam:") => fx.push(Effect::Open { tool: "mock".into(), arg: c.clone() }),
        (Kind::Mock(m), Action::Input(t)) if m.phase == 0 && !t.trim().is_empty() => fx.push(Effect::Llm { system: MOCK_SYSTEM.into(), user: format!("Make the exam about this topic or chapter:\n{}", t.trim()), max: 3500, job: Job::MockGen }),
        (Kind::Mock(m), Action::Photo) if m.phase == 0 => fx.push(Effect::Vision { system: "You summarise textbook pages.".into(), prompt: "Write the topics and key content of the textbook chapter or syllabus in the picture as a compact outline.".into(), max: 1500, job: Job::MockSource }),
        (Kind::Mock(m), Action::Knob(d)) if m.phase == 1 => {
            let n = m.qs[m.idx].options.len() as i32;
            m.sel = (m.sel as i32 + d).rem_euclid(n.max(1)) as usize;
        }
        (Kind::Mock(m), Action::Chip(c)) if m.phase == 1 && c == "ok" => {
            let sel = m.sel;
            mock_pick(m, sel, store, env, &mut fx);
        }
        (Kind::Mock(m), Action::Input(t)) if m.phase == 1 => {
            if let Some(n) = option_number(&t, m.qs[m.idx].options.len()) {
                mock_pick(m, n, store, env, &mut fx);
            }
        }
        (Kind::Mock(m), Action::Chip(c)) if m.phase == 2 && c == "next" => {
            m.idx += 1;
            m.sel = 0;
            m.phase = if m.idx >= m.qs.len() { 3 } else { 1 };
        }
        (Kind::Mock(m), Action::Input(t)) if m.phase == 2 && t.trim().is_empty() => {
            m.idx += 1;
            m.sel = 0;
            m.phase = if m.idx >= m.qs.len() { 3 } else { 1 };
        }
        (Kind::Mock(m), Action::Chip(c)) if m.phase == 3 && c == "restart" => *m = MockS::default(),
        (Kind::Mock(m), Action::Tick(secs)) if m.phase == 1 || m.phase == 2 => {
            m.remaining_s = m.remaining_s.saturating_sub(secs);
            if m.remaining_s == 0 {
                m.phase = 3;
            }
        }
        // ---- planner
        (Kind::Planner(p), Action::Input(t)) if !t.trim().is_empty() => {
            let mut text = t.trim().to_owned();
            if p.date.is_none() {
                // "2026-12-18: Ch 1, Ch 2" when no exam was chosen
                if let Some(d) = parse_date(&text) {
                    p.date = Some(d);
                    text = text[10..].trim_start_matches([':', ' ', '-', '|']).to_owned();
                }
            }
            let chapters = split_chapters(&text);
            match (p.date, chapters.is_empty()) {
                (Some(d), false) => {
                    p.plan = plan_blocks(&chapters, d, env.today);
                    p.notice = if p.plan.is_empty() { "That exam date is already past.".into() } else { String::new() };
                }
                (None, _) => p.notice = "Pick an exam above, or type the date first: 2026-12-18: Chapter 1, Chapter 2".into(),
                _ => p.notice = "Type the chapters separated by commas.".into(),
            }
        }
        (Kind::Planner(_), Action::Chip(c)) if c.starts_with("exam:") => fx.push(Effect::Open { tool: "planner".into(), arg: c[5..].to_owned() }),
        (Kind::Planner(p), Action::Chip(c)) if c == "calendar" && !p.plan.is_empty() => {
            let subject = p.exam.as_ref().map(|e| e.subject.clone()).unwrap_or_default();
            fx.push(Effect::Calendar(block_times(&p.plan, 18, &subject)));
        }
        // ---- recap
        (Kind::Recap { facts }, Action::Chip(c)) if c == "again" => {
            let t = facts.join(". ");
            if let Some(sp) = say(env, &t) {
                fx.push(sp);
            }
        }
        // ---- cite
        (Kind::Cite { .. }, Action::Input(t)) => match parse_cite_input(&t) {
            Some(CiteInput::Isbn(i)) => fx.push(Effect::Isbn(i)),
            Some(CiteInput::Fields(c)) => {
                fx.push(Effect::Clipboard(apa(&c)));
                s.kind = Kind::Cite { cit: Some(c), notice: "APA copied to the PC clipboard".into() };
            }
            None => s.kind = Kind::Cite { cit: None, notice: "Type an ISBN, or: Title | Author | Year | Publisher".into() },
        },
        (Kind::Cite { .. }, Action::Photo) => fx.push(Effect::Vision { system: "You read barcodes.".into(), prompt: VISION_ISBN.into(), max: 60, job: Job::IsbnPhoto }),
        (Kind::Cite { cit: Some(c), .. }, Action::Chip(ch)) if ch.starts_with("copy:") => {
            let text = match &ch[5..] {
                "ieee" => ieee(c),
                "bibtex" => bibtex(c),
                _ => apa(c),
            };
            fx.push(Effect::Clipboard(text));
            fx.push(toast("Copied to the PC clipboard"));
        }
        // ---- balance
        (Kind::Balance, Action::Chip(c)) if c.starts_with("start:") => {
            store.balance.start(&c[6..]);
            fx.push(Effect::Save);
        }
        (Kind::Balance, Action::Input(t)) if !t.trim().is_empty() => {
            store.balance.start(&t.trim().chars().take(30).collect::<String>());
            fx.push(Effect::Save);
        }
        (Kind::Balance, Action::Chip(c)) if c == "stop" => {
            store.balance.stop();
            fx.push(Effect::Save);
        }
        // ---- drill
        (Kind::Drill { d, .. }, Action::Knob(n)) => d.knob(n),
        (Kind::Drill { d, .. }, Action::Chip(c)) if c == "ok" => {
            d.pick();
        }
        (Kind::Drill { d, .. }, Action::Input(t)) => {
            if let Some(n) = option_number(&t, 4) {
                d.sel = n;
                d.pick();
            }
        }
        (Kind::Drill { d, .. }, Action::Tick(secs)) => d.tick(secs),
        (Kind::Drill { .. }, Action::Chip(c)) if c == "again" => fx.push(Effect::Open { tool: "drill".into(), arg: String::new() }),
        // ---- reference
        (Kind::Reference(sec), Action::Chip(c)) if c.starts_with("sec:") => *sec = c[4..].to_owned(),
        // ---- vocab
        (Kind::Vocab { notice }, Action::Input(t)) => {
            if let Some((w, m)) = t.split_once(['=', ':']).filter(|(w, m)| !w.trim().is_empty() && !m.trim().is_empty()) {
                let lang = guess_lang(w.trim(), "en");
                *notice = if store.add_word(w.trim(), &lang, m.trim(), &env.today_str()) { format!("Saved {}", w.trim()) } else { "Already saved".into() };
                fx.push(Effect::Save);
            } else {
                *notice = "Type a word and its meaning: Haus = house".into();
            }
        }
        (Kind::Vocab { .. }, Action::Chip(c)) if c == "quiz" => fx.push(Effect::Open { tool: "drill".into(), arg: String::new() }),
        // ---- speed reader
        (Kind::Rsvp(r), Action::Input(t)) if r.phase == 0 && t.split_whitespace().count() >= 3 => {
            r.text = t.trim().to_owned();
            r.rsvp = Some(Rsvp::new(&r.text, 300));
            r.phase = 1;
            fx.push(Effect::RsvpRun);
        }
        (Kind::Rsvp(r), Action::Knob(d)) if r.phase == 1 => {
            if let Some(rs) = &mut r.rsvp {
                rs.knob(d);
            }
        }
        (Kind::Rsvp(r), Action::Chip(c)) if r.phase == 1 && c == "ok" => {
            if let Some(rs) = &mut r.rsvp {
                rs.playing = !rs.playing;
                if rs.playing {
                    fx.push(Effect::RsvpRun);
                }
            }
        }
        (Kind::Rsvp(r), Action::Chip(c)) if r.phase == 1 && (c == "pause" || c == "play") => {
            if let Some(rs) = &mut r.rsvp {
                rs.playing = c == "play";
            }
            if c == "play" {
                fx.push(Effect::RsvpRun);
            }
        }
        (Kind::Rsvp(r), Action::Chip(c)) if r.phase == 1 && c == "restart" => {
            if let Some(rs) = &mut r.rsvp {
                rs.idx = 0;
                rs.playing = true;
            }
            fx.push(Effect::RsvpRun);
        }
        (Kind::Rsvp(r), Action::Advance) if r.phase == 1 => {
            let finished = match &mut r.rsvp {
                Some(rs) if rs.playing => !rs.advance(),
                _ => false,
            };
            if finished {
                r.phase = 2;
                r.qs = cloze_questions(&r.text, 2);
                r.qi = 0;
                r.right = 0;
                r.blocks.clear();
                r.answered = false;
                fx.push(Effect::Llm {
                    system: "You write reading-comprehension questions. Reply with ONE JSON object only: {\"questions\": [{\"q\": \"...\", \"a\": \"<short answer>\"}]}. Exactly 2 questions.".into(),
                    user: r.text.chars().take(4000).collect(),
                    max: 400,
                    job: Job::Comprehension,
                });
            }
        }
        (Kind::Rsvp(r), Action::Input(t)) if r.phase == 2 => {
            if r.answered {
                r.qi += 1;
                r.answered = false;
                r.blocks.clear();
                if r.qi >= r.qs.len() {
                    r.phase = 3;
                }
            } else if let Some((_, a)) = r.qs.get(r.qi).cloned() {
                if loosely_matches(&a, &t) {
                    r.right += 1;
                    r.blocks = vec![HubBlock::new("good", format!("Right: {a}"))];
                } else {
                    r.blocks = vec![HubBlock::new("bad", format!("Expected: {a}"))];
                }
                r.answered = true;
            }
        }
        (Kind::Rsvp(r), Action::Chip(c)) if r.phase == 2 && c == "next" => {
            r.qi += 1;
            r.answered = false;
            r.blocks.clear();
            if r.qi >= r.qs.len() {
                r.phase = 3;
            }
        }
        (Kind::Rsvp(r), Action::Chip(c)) if r.phase == 3 && c == "again" => {
            let text = r.text.clone();
            *r = RsvpS { text: text.clone(), rsvp: Some(Rsvp::new(&text, 300)), phase: 1, ..Default::default() };
            fx.push(Effect::RsvpRun);
        }
        _ => {}
    }
    if let Kind::Drill { d, recorded } = &mut s.kind {
        if d.finished() && !*recorded {
            *recorded = true;
            store.drill.played += 1;
            store.drill.best = store.drill.best.max(d.right);
            let misses: Vec<Fact> = d
                .missed
                .iter()
                .take(3)
                .map(|m| Fact {
                    date: env.today_str(),
                    subject: String::new(),
                    text: m.clone(),
                    kind: "miss".into(),
                })
                .collect();
            store.add_facts(misses);
            fx.push(Effect::Save);
        }
    }
    fx
}

/// A typed "2", "b" or "C" as an option index (0-based).
pub fn option_number(t: &str, len: usize) -> Option<usize> {
    let c = t.trim().chars().next()?.to_ascii_lowercase();
    let n = if c.is_ascii_digit() {
        c.to_digit(10)? as usize - usize::from(c != '0')
    } else if ('a'..='d').contains(&c) {
        (c as u8 - b'a') as usize
    } else {
        return None;
    };
    (c != '0' && n < len).then_some(n)
}

fn mock_pick(m: &mut MockS, choice: usize, store: &mut Store, env: &Env, fx: &mut Vec<Effect>) {
    if m.answers.len() < m.qs.len() {
        m.answers.resize(m.qs.len(), None);
    }
    m.answers[m.idx] = Some(choice);
    m.phase = 2;
    let q = &m.qs[m.idx];
    if choice != q.correct {
        store.add_facts(vec![Fact {
            date: env.today_str(),
            subject: String::new(),
            text: format!("{} → {}", q.q, q.options[q.correct]),
            kind: "miss".into(),
        }]);
        fx.push(Effect::Save);
    }
}

/// A one-page formula sheet of a note (formulas and 🔥 hints); `None` when it has neither.
pub fn formulas_sheet(title: &str, md: &str) -> Option<String> {
    let blocks = md_to_blocks(md);
    let formulas: Vec<&HubBlock> = blocks.iter().filter(|b| b.kind == "formula").collect();
    let hints: Vec<&HubBlock> = blocks.iter().filter(|b| b.kind == "exam").collect();
    if formulas.is_empty() && hints.is_empty() {
        return None;
    }
    let mut out = format!("# {title}\n\n");
    for f in formulas {
        out.push_str(&format!("$$ {} $$\n\n", f.text));
    }
    for h in hints {
        out.push_str(&format!("> 🔥 {}\n\n", h.text));
    }
    Some(out)
}

// ---- results of asynchronous work ----------------------------------------------------------------------------------

fn fail_block(why: &str) -> HubBlock {
    HubBlock::new(
        "callout",
        format!("No answer: {why}. Check the internet connection or the local model."),
    )
}

/// An answer (or a failure) came back for `job`.
pub fn on_result(
    s: &mut Session,
    store: &mut Store,
    env: &Env,
    job: Job,
    res: Answer,
) -> Vec<Effect> {
    s.busy = false;
    let mut fx = Vec::new();
    let today = env.today_str();
    match (job, &mut s.kind) {
        (Job::Ask, Kind::Ask { q, blocks, ups }) => match res {
            Ok((text, offline)) => {
                let (md, follow) = parse_answer(&text);
                *blocks = md_to_blocks(&md);
                if offline {
                    blocks.push(HubBlock::new("callout", "Offline: answered by the small local model."));
                }
                *ups = follow;
                if let Some(l) = detect_lookup(q) {
                    let meaning = blocks.iter().find(|b| b.kind == "text").map(|b| b.text.clone()).unwrap_or_default();
                    let lang = guess_lang(&l.word, l.qlang);
                    if store.add_word(&l.word, &lang, &meaning, &today) {
                        fx.push(Effect::Save);
                        fx.push(toast(&format!("Saved \"{}\" to your vocab deck", l.word)));
                    }
                }
                // Typed questions stay silent: nothing is spoken here, ever.
            }
            Err(e) => *blocks = vec![fail_block(&e)],
        },
        (Job::Search, Kind::Search { answer, .. }) => {
            *answer = match res {
                Ok((text, _)) => md_to_blocks(&parse_answer(&text).0),
                Err(e) => vec![fail_block(&e)],
            }
        }
        (Job::Flashcards(title), _) => match res {
            Ok((text, _)) => match super::study::parse_deck_answer(&text) {
                Ok((t, lang, cards)) => fx.push(Effect::Deck { title: if t == "Flashcards" { title } else { t }, language: lang, cards }),
                Err(e) => fx.push(Effect::Toast(format!("Flashcards failed: {e}"))),
            },
            Err(e) => fx.push(Effect::Toast(format!("Flashcards failed: {e}"))),
        },
        (Job::Prep, Kind::Doc { md, blocks, .. }) => match res {
            Ok((text, _)) => {
                *md = text.clone();
                *blocks = md_to_blocks(&text);
            }
            Err(e) => *blocks = vec![fail_block(&e)],
        },
        (Job::Cheat, Kind::Doc { md, blocks, title, subtitle, .. }) => match res {
            Ok((text, _)) => {
                *md = text.clone();
                *blocks = md_to_blocks(&text);
                *title = "Master cheat sheet".into();
                *subtitle = "Pinned to the cheat-sheet slide".into();
                s.tool = "cheatsheet".into();
            }
            Err(e) => *blocks = vec![fail_block(&e)],
        },
        (Job::Notebook, Kind::Doc { md, blocks, subtitle, .. }) => match res {
            Ok((text, _)) => {
                let (subject, clean) = split_subject(&text);
                *blocks = md_to_blocks(&clean);
                *md = clean.clone();
                *subtitle = format!("Saved under Study/{subject}");
                fx.push(Effect::Notebook { subject, md: clean });
            }
            Err(e) => *blocks = vec![fail_block(&e)],
        },
        (Job::Diagram, Kind::Doc { blocks, .. }) => match res {
            Ok((text, _)) => *blocks = md_to_blocks(&text),
            Err(e) => *blocks = vec![fail_block(&e)],
        },
        (Job::Feynman, Kind::Chat(c)) => match res {
            Ok((text, _)) => {
                let v = parse_object(&text);
                let gaps = v.as_ref().and_then(|v| v.get("gaps")).and_then(|g| g.as_str()).unwrap_or("").to_owned();
                let qs: Vec<String> = v.as_ref().and_then(|v| v.get("questions")).and_then(|q| q.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_owned)).take(2).collect()).unwrap_or_default();
                let understood = v.as_ref().and_then(|v| v.get("understood")).and_then(|u| u.as_bool()).unwrap_or(false);
                if v.is_none() {
                    c.blocks = md_to_blocks(&text);
                } else {
                    c.blocks.clear();
                    if !gaps.is_empty() {
                        c.blocks.push(HubBlock::new(if understood { "good" } else { "callout" }, gaps.clone()));
                    }
                    if understood || c.turns.len() >= 4 {
                        c.blocks.push(HubBlock::new("good", if understood { "Understood. Well explained." } else { "Good effort. Review the gaps above." }));
                        c.done = true;
                    } else {
                        c.blocks.extend(qs.iter().map(|q| HubBlock::new("question", q.clone())));
                    }
                }
                c.replies.push(format!("{gaps} {}", qs.join(" ")));
                let spoken = format!("{gaps} {}", qs.join(" "));
                if let Some(sp) = say(env, &spoken) {
                    fx.push(sp);
                }
            }
            Err(e) => c.blocks = vec![fail_block(&e)],
        },
        (Job::Socratic, Kind::Chat(c)) | (Job::SocraticPhoto, Kind::Chat(c)) => match res {
            Ok((text, _)) => {
                let hint = strip_spoilers(&text);
                c.replies.push(hint.clone());
                c.blocks.push(HubBlock::new("callout", format!("Hint {}: {hint}", c.replies.len())));
            }
            Err(e) => c.blocks = vec![fail_block(&e)],
        },
        (Job::Essay, Kind::Chat(c)) => match res {
            Ok((text, _)) => {
                c.blocks.clear();
                match parse_object(&text) {
                    Some(v) => {
                        let outline = v.get("outline").map(|o| o.as_str().map(str::to_owned).unwrap_or_else(|| o.to_string())).unwrap_or_default();
                        c.blocks.extend(md_to_blocks(&outline));
                        c.blocks.push(HubBlock::new("heading", "Devil's advocate"));
                        if let Some(a) = v.get("devils_advocate").and_then(|a| a.as_array()) {
                            c.blocks.extend(a.iter().filter_map(|x| x.as_str()).map(|x| HubBlock::new("bad", x)));
                        }
                        c.replies.push(outline);
                    }
                    None => c.blocks = md_to_blocks(&text),
                }
            }
            Err(e) => c.blocks = vec![fail_block(&e)],
        },
        (Job::Reader, Kind::Chat(c)) | (Job::ReaderPhoto, Kind::Chat(c)) => c.blocks = match res {
            Ok((text, _)) => md_to_blocks(&text),
            Err(e) => vec![fail_block(&e)],
        },
        (Job::Algo, Kind::Chat(c)) => {
            c.blocks.clear();
            match res.ok().and_then(|(t, _)| parse_object(&t)) {
                Some(v) => {
                    let get = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_owned();
                    c.blocks.push(HubBlock::new("callout", get("verdict")));
                    if let Some(a) = v.get("missed_edge_cases").and_then(|a| a.as_array()) {
                        c.blocks.extend(a.iter().filter_map(|x| x.as_str()).map(|x| HubBlock::new("bad", format!("Edge case: {x}"))));
                    }
                    c.blocks.push(HubBlock::new("formula", get("big_o")));
                    let better = get("better");
                    if !better.is_empty() {
                        c.blocks.push(HubBlock::new("text", better));
                    }
                }
                None => {
                    let p = &ALGO_BANK[c.idx % ALGO_BANK.len()];
                    c.blocks.push(HubBlock::new("callout", "The model is not available. Compare your idea with the reference:"));
                    c.blocks.push(HubBlock::new("good", p.ideal));
                    c.blocks.push(HubBlock::new("callout", format!("Edge cases: {}", p.edges)));
                    c.blocks.push(HubBlock::new("formula", p.big_o));
                }
            }
        }
        (Job::Oral, Kind::Oral(o)) => match res {
            Ok((text, _)) => {
                let v = parse_object(&text);
                let num = |k: &str| v.as_ref().and_then(|v| v.get(k)).and_then(|x| x.as_u64()).unwrap_or(0).min(10) as u32;
                let feedback = v.as_ref().and_then(|v| v.get("feedback")).and_then(|x| x.as_str()).unwrap_or("").to_owned();
                let next = v.as_ref().and_then(|v| v.get("next_question")).and_then(|x| x.as_str()).unwrap_or("").to_owned();
                let next = if v.is_none() { text.trim().to_owned() } else { next };
                if !o.question.is_empty() {
                    let (c, d) = (num("clarity"), num("depth"));
                    o.scores.push((c, d));
                    o.blocks.push(HubBlock::new(if c + d >= 10 { "good" } else { "bad" }, format!("Clarity {c}/10 · Depth {d}/10. {feedback}")));
                }
                if o.question.is_empty() || o.n < ORAL_QUESTIONS && !next.is_empty() {
                    o.n += 1;
                    o.question = next.clone();
                    o.remaining_s = ORAL_SECONDS;
                    o.blocks.push(HubBlock::new("question", next.clone()));
                    let say_text = format!("{feedback} {next}");
                    if let Some(sp) = say(env, &say_text) {
                        fx.push(sp);
                    }
                } else {
                    o.done = true;
                    o.remaining_s = 0;
                }
            }
            Err(e) => {
                o.blocks.push(fail_block(&e));
                o.remaining_s = if o.question.is_empty() { 0 } else { ORAL_SECONDS };
            }
        },
        (Job::MistakeVision, Kind::Mistakes { blocks }) | (Job::MistakeText, Kind::Mistakes { blocks }) => match res.ok().and_then(|(t, _)| parse_mistake(&t, &today)) {
            Some(m) => {
                store.add_facts(vec![Fact { date: today.clone(), subject: m.subject.clone(), text: format!("{}: {}", m.category, if m.tip.is_empty() { &m.problem } else { &m.tip }), kind: "miss".into() }]);
                *blocks = vec![HubBlock::new("good", format!("Saved: {} ({})", m.category, m.subject)), HubBlock::new("text", m.problem.clone()), HubBlock::new("callout", m.tip.clone())];
                store.mistakes.insert(0, m);
                fx.push(Effect::Save);
            }
            None => *blocks = vec![HubBlock::new("callout", "I could not read that mistake. Try again with a clearer picture, or type what went wrong.")],
        },
        (Job::MockSource, Kind::Mock(_)) => match res {
            Ok((text, _)) => fx.push(Effect::Llm { system: MOCK_SYSTEM.into(), user: format!("Make the exam from this material:\n{text}"), max: 3500, job: Job::MockGen }),
            Err(e) => fx.push(Effect::Toast(format!("Could not read the picture: {e}"))),
        },
        (Job::MockGen, Kind::Mock(m)) => match res.ok().and_then(|(t, _)| parse_mock(&t)) {
            Some((title, qs)) => {
                let n = qs.len() as u32;
                *m = MockS { title, answers: vec![None; qs.len()], qs, idx: 0, sel: 0, remaining_s: (90 * n).min(900), phase: 1 };
            }
            None => fx.push(toast("The exam could not be built. Try again or give more detail.")),
        },
        (Job::Recap, Kind::Recap { facts }) => {
            if let Ok((text, _)) = res {
                let fallback: Vec<Fact> = facts.iter().map(|t| Fact { text: t.clone(), ..Default::default() }).collect();
                *facts = polished_facts(&text, &fallback);
            }
        }
        (Job::Comprehension, Kind::Rsvp(r)) => {
            if r.phase == 2 && r.qi == 0 && !r.answered {
                if let Some(v) = res.ok().and_then(|(t, _)| parse_object(&t)) {
                    let qs: Vec<(String, String)> = v
                        .get("questions")
                        .and_then(|q| q.as_array())
                        .map(|a| a.iter().filter_map(|x| Some((x.get("q")?.as_str()?.trim().to_owned(), x.get("a")?.as_str()?.trim().to_owned()))).filter(|(q, a)| !q.is_empty() && !a.is_empty()).take(2).collect())
                        .unwrap_or_default();
                    if !qs.is_empty() {
                        r.qs = qs;
                    }
                }
            }
        }
        _ => {}
    }
    fx
}

/// A citation arrived (ISBN lookup) or failed.
pub fn on_citation(
    s: &mut Session,
    res: Result<Citation, String>,
    from_barcode: bool,
) -> Vec<Effect> {
    s.busy = false;
    let mut fx = Vec::new();
    if let Kind::Cite { cit, notice } = &mut s.kind {
        match res {
            Ok(c) => {
                fx.push(Effect::Clipboard(apa(&c)));
                *cit = Some(c);
                *notice = "APA copied to the PC clipboard".into();
            }
            Err(e) => {
                *cit = None;
                *notice = format!("{e}. Type it instead: Title | Author | Year | Publisher");
                if from_barcode {
                    notice.push_str(" (barcode not read)");
                }
            }
        }
    }
    fx
}

/// "…\nSUBJECT: Math" at the end of a notebook page → (subject, text without that line). Unsafe or empty names become "Other".
pub fn split_subject(md: &str) -> (String, String) {
    let mut lines: Vec<&str> = md.trim().lines().collect();
    let mut subject = String::from("Other");
    if let Some(last) = lines.last().copied() {
        if let Some(rest) = last.trim().strip_prefix("SUBJECT:") {
            let clean: String = rest
                .chars()
                .filter(|c| c.is_alphanumeric() || *c == ' ')
                .collect();
            if !clean.trim().is_empty() {
                subject = clean.trim().to_owned();
            }
            lines.pop();
        }
    }
    (subject, lines.join("\n").trim().to_owned())
}

// ---- screens -------------------------------------------------------------------------------------------------------

fn base(tool: &str, title: &str) -> HubScreen {
    HubScreen {
        open: true,
        tool: tool.into(),
        title: title.into(),
        progress: -1.0,
        ..Default::default()
    }
}

fn options_blocks(opts: &[String], sel: usize) -> Vec<HubBlock> {
    opts.iter()
        .enumerate()
        .map(|(i, o)| {
            HubBlock::new(
                "option",
                format!("{}{}) {}", if i == sel { "▶ " } else { "   " }, i + 1, o),
            )
        })
        .collect()
}

fn subject_chips(env: &Env, prefix: &str) -> Vec<HubChip> {
    env.subjects
        .iter()
        .take(8)
        .map(|s| HubChip::new(&format!("{prefix}{s}"), s))
        .collect()
}

/// The screen of the open session.
pub fn render(s: &Session, store: &Store, env: &Env) -> HubScreen {
    let mut sc = match &s.kind {
        Kind::Ask { blocks, ups, .. } => {
            let mut sc = base("ask", "Ask Dexa");
            sc.subtitle = if s.subject.is_empty() {
                "Your classes".into()
            } else {
                s.subject.clone()
            };
            sc.blocks = if blocks.is_empty() && !s.busy {
                vec![HubBlock::new("callout", "Type a question about your class. The answer stays on screen, nothing is spoken.")]
            } else {
                blocks.clone()
            };
            sc.chips = ups
                .iter()
                .map(|u| HubChip::new(&format!("ask:{u}"), &u.chars().take(48).collect::<String>()))
                .collect();
            if blocks.is_empty() {
                sc.chips.extend(subject_chips(env, "subj:"));
            }
            sc.input = true;
            sc.input_hint = "Ask about your class…".into();
            sc
        }
        Kind::Search { hits, answer, q } => {
            let mut sc = base("search", "Ask My Classes");
            sc.subtitle = if q.is_empty() {
                "Search every note of the year".into()
            } else {
                format!("\"{q}\"")
            };
            sc.blocks = answer.clone();
            if !q.is_empty() && !s.busy && hits.is_empty() {
                sc.blocks
                    .push(HubBlock::new("callout", "No notes match. Try other words."));
            }
            for h in hits {
                sc.blocks.push(HubBlock::new("heading", h.label.clone()));
                if !h.snippet.is_empty() {
                    sc.blocks.push(HubBlock::new("text", h.snippet.clone()));
                }
                sc.chips.push(HubChip::new(
                    &format!("note:{}", h.path),
                    &h.label.chars().take(40).collect::<String>(),
                ));
            }
            sc.input = true;
            sc.input_hint = "What did my teacher say about…".into();
            sc
        }
        Kind::Doc {
            title,
            subtitle,
            blocks,
            ..
        } => {
            let mut sc = base(&s.tool, title);
            sc.subtitle = subtitle.clone();
            sc.blocks = blocks.clone();
            match s.tool.as_str() {
                "note" => {
                    sc.chips = vec![
                        HubChip::new("flashcards", "Make Flashcards"),
                        HubChip::new("quiz", "Quiz Me"),
                        HubChip::new("pin", "Pin Formulas"),
                    ]
                }
                "prep" => {
                    sc.chips = vec![
                        HubChip::new("mock", "Mock Exam"),
                        HubChip::new("oral", "Oral Exam"),
                        HubChip::new("recap", "Pre-Sleep Recap"),
                        HubChip::new("cheatsheet", "Master Cheat Sheet"),
                    ]
                }
                "notebook" | "diagram" => {
                    sc.camera = true;
                    if blocks.is_empty() && !s.busy {
                        sc.blocks = vec![HubBlock::new(
                            "callout",
                            "Press the camera button to take a picture.",
                        )];
                    }
                }
                _ => {}
            }
            sc
        }
        Kind::Chat(c) => chat_screen(&s.tool, c),
        Kind::Oral(o) => {
            let mut sc = base("oral", "Oral Exam");
            sc.subtitle = o.topic.clone();
            if o.topic.is_empty() {
                sc.blocks = vec![HubBlock::new(
                    "callout",
                    "Pick a topic or type one. Answer like you would in front of the teacher.",
                )];
                sc.chips = [
                    "English",
                    "Deutsch",
                    "Čeština",
                    "Español",
                    "History",
                    "Biology",
                    "Physics",
                    "CS",
                ]
                .iter()
                .map(|t| HubChip::new(&format!("topic:{t}"), t))
                .collect();
            } else {
                sc.blocks = o.blocks.clone();
                if o.done {
                    let (c, d): (u32, u32) =
                        o.scores.iter().fold((0, 0), |a, s| (a.0 + s.0, a.1 + s.1));
                    let n = o.scores.len().max(1) as u32;
                    sc.blocks.push(HubBlock::new(
                        "heading",
                        format!(
                            "Clarity {:.1}/10 · Depth {:.1}/10",
                            c as f32 / n as f32,
                            d as f32 / n as f32
                        ),
                    ));
                    sc.score = format!("{:.1} / 10", (c + d) as f32 / (2 * n) as f32);
                } else {
                    sc.chips = vec![HubChip::new("end", "Finish")];
                    sc.score = format!("{} / {ORAL_QUESTIONS}", o.n);
                }
                sc.timer_s = o.remaining_s;
                sc.progress = (o.n as f32 / ORAL_QUESTIONS as f32).min(1.0);
            }
            sc.input = !o.done;
            sc.input_hint = "Your answer…".into();
            sc
        }
        Kind::Mistakes { blocks } => {
            let mut sc = base("mistakes", "Mistake Journal");
            sc.subtitle = format!("{} saved", store.mistakes.len());
            sc.blocks = blocks.clone();
            if !blocks.is_empty() {
                sc.blocks.push(HubBlock::new("heading", "Journal"));
            }
            if store.mistakes.is_empty() && blocks.is_empty() {
                sc.blocks.push(HubBlock::new(
                    "callout",
                    "Snap a photo of a missed problem, or type what went wrong.",
                ));
            }
            let mut cats: std::collections::BTreeMap<&str, u32> = Default::default();
            for m in &store.mistakes {
                *cats.entry(m.category.as_str()).or_insert(0) += 1;
            }
            let mut cats: Vec<_> = cats.into_iter().collect();
            cats.sort_by_key(|c| std::cmp::Reverse(c.1));
            sc.blocks.extend(
                cats.iter()
                    .take(5)
                    .map(|(c, n)| HubBlock::new("row", format!("{c}\t{n}"))),
            );
            sc.blocks.extend(
                store
                    .mistakes
                    .iter()
                    .take(12)
                    .map(|m| HubBlock::new("text", m.line())),
            );
            if !store.mistakes.is_empty() {
                sc.chips = vec![HubChip::new("requiz", "Re-quiz similar")];
            }
            sc.camera = true;
            sc.input = true;
            sc.input_hint = "Describe the mistake…".into();
            sc
        }
        Kind::Mock(m) => mock_screen(m, env),
        Kind::Planner(p) => {
            let mut sc = base("planner", "Exam Study Planner");
            sc.subtitle = p
                .exam
                .as_ref()
                .map(|e| format!("{} · {}", e.title, e.date))
                .or_else(|| p.date.map(|d| d.to_string()))
                .unwrap_or_default();
            if p.exam.is_none() && p.date.is_none() {
                sc.chips = env
                    .exams
                    .iter()
                    .take(6)
                    .map(|e| {
                        HubChip::new(
                            &format!("exam:{}", e.uid),
                            &format!("{} {}", e.title, e.date),
                        )
                    })
                    .collect();
                sc.blocks.push(HubBlock::new(
                    "callout",
                    "Pick an exam, then type your chapters separated by commas.",
                ));
            }
            if !p.notice.is_empty() {
                sc.blocks.push(HubBlock::new("callout", p.notice.clone()));
            }
            if !p.plan.is_empty() {
                sc.blocks.push(HubBlock::new(
                    "heading",
                    format!("{} blocks of 20 minutes", p.plan.len()),
                ));
                sc.blocks.extend(
                    p.plan
                        .iter()
                        .map(|(d, c)| HubBlock::new("row", format!("{d}\t{c}"))),
                );
                sc.chips = vec![HubChip::new("calendar", "Add to calendar")];
            }
            sc.input = true;
            sc.input_hint = "Chapter 1, Chapter 2, Chapter 3…".into();
            sc
        }
        Kind::Recap { facts } => {
            let mut sc = base("recap", "Pre-Sleep Recap");
            sc.subtitle = "5 key facts of today".into();
            if facts.is_empty() {
                sc.blocks.push(HubBlock::new(
                    "callout",
                    "Nothing saved today yet. Record a class or log a mistake first.",
                ));
            }
            sc.blocks.extend(facts.iter().enumerate().map(|(i, f)| {
                HubBlock::new(
                    if f.contains('=') && f.len() < 60 {
                        "formula"
                    } else {
                        "text"
                    },
                    if f.contains('=') && f.len() < 60 {
                        f.clone()
                    } else {
                        format!("{}. {f}", i + 1)
                    },
                )
            }));
            if env.audio && !facts.is_empty() {
                sc.chips = vec![HubChip::new("again", "Read again")];
            }
            sc
        }
        Kind::Cite { cit, notice } => {
            let mut sc = base("cite", "Citation Formatter");
            if let Some(c) = cit {
                sc.subtitle = c.title.clone();
                sc.blocks = vec![
                    HubBlock::new("heading", "APA"),
                    HubBlock::new("text", apa(c)),
                    HubBlock::new("heading", "IEEE"),
                    HubBlock::new("text", ieee(c)),
                    HubBlock::new("heading", "BibTeX"),
                    HubBlock::new("text", bibtex(c)),
                ];
                sc.chips = vec![
                    HubChip::new("copy:apa", "Copy APA"),
                    HubChip::new("copy:ieee", "Copy IEEE"),
                    HubChip::new("copy:bibtex", "Copy BibTeX"),
                ];
            } else {
                sc.blocks = vec![HubBlock::new("callout", "Scan the ISBN barcode, type the ISBN, or type: Title | Author | Year | Publisher")];
            }
            if !notice.is_empty() {
                sc.blocks.push(HubBlock::new("callout", notice.clone()));
            }
            sc.camera = true;
            sc.input = true;
            sc.input_hint = "ISBN or Title | Author | Year | Publisher".into();
            sc
        }
        Kind::Balance => {
            let mut sc = base("balance", "Subject Balance");
            let b = &store.balance;
            sc.subtitle = match (&b.running, b.present) {
                (Some(r), Some(false)) => format!("{r}: paused, nobody at the desk"),
                (Some(r), _) => format!("{r}: counting"),
                (None, _) => "Start a subject to count study time".into(),
            };
            let mins = b.minutes(&env.week);
            sc.blocks = vec![HubBlock::new(
                "heading",
                format!("Minutes this week ({})", env.week),
            )];
            sc.blocks.extend(
                mins.iter()
                    .map(|(s, m)| HubBlock::new("row", format!("{s}\t{m} min"))),
            );
            let mut names: Vec<String> = BASE_SUBJECTS.iter().map(|s| s.to_string()).collect();
            names.extend(
                env.subjects
                    .iter()
                    .filter(|s| !BASE_SUBJECTS.contains(&s.as_str()))
                    .take(4)
                    .cloned(),
            );
            sc.chips = names
                .iter()
                .map(|n| HubChip::new(&format!("start:{n}"), &format!("Start {n}")))
                .collect();
            if b.running.is_some() {
                sc.chips.push(HubChip::new("stop", "Stop"));
            }
            sc.input = true;
            sc.input_hint = "Another subject…".into();
            sc
        }
        Kind::Drill { d, .. } => {
            let mut sc = base("drill", "Formula & Unit Drill");
            sc.score = d.score();
            sc.timer_s = d.remaining_s;
            sc.progress = 1.0 - d.remaining_s as f32 / DRILL_SECONDS as f32;
            sc.knob = "pick".into();
            match d.current() {
                Some(q) => {
                    sc.big_text = q.q.clone();
                    sc.blocks = options_blocks(&q.options, d.sel);
                    sc.chips = vec![HubChip::new("ok", "Pick")];
                    sc.input = true;
                    sc.input_hint = "1–4".into();
                }
                None => {
                    sc.big_text = format!("{} right of {}", d.right, d.answered);
                    sc.blocks = vec![HubBlock::new(
                        "heading",
                        format!("Best so far: {}", store.drill.best.max(d.right)),
                    )];
                    sc.blocks.extend(
                        d.missed
                            .iter()
                            .take(8)
                            .map(|m| HubBlock::new("bad", m.clone())),
                    );
                    sc.chips = vec![HubChip::new("again", "Again")];
                    sc.knob = String::new();
                }
            }
            sc
        }
        Kind::Reference(sec) => {
            let mut sc = base("reference", "STEM Reference");
            sc.subtitle = REF_SECTIONS
                .iter()
                .find(|(id, _)| sec.starts_with(id))
                .map(|(_, l)| l.to_string())
                .unwrap_or_default();
            sc.blocks = reference_blocks(sec);
            sc.chips = REF_SECTIONS
                .iter()
                .map(|(id, l)| HubChip::new(&format!("sec:{id}"), l))
                .collect();
            if sec.starts_with("periodic") {
                sc.chips.extend(
                    (1..=7).map(|p| {
                        HubChip::new(&format!("sec:periodic:{p}"), &format!("Period {p}"))
                    }),
                );
            }
            sc
        }
        Kind::Vocab { notice } => {
            let mut sc = base("vocab", "Words I Looked Up");
            sc.subtitle = format!("{} words", store.vocab.len());
            if store.vocab.is_empty() {
                sc.blocks.push(HubBlock::new(
                    "callout",
                    "Ask Dexa \"what does … mean\" and the word is saved here by itself.",
                ));
            }
            sc.blocks.extend(store.vocab.iter().rev().take(40).map(|w| {
                HubBlock::new(
                    "row",
                    format!("{}\t{}\t{}\t{}×", w.word, w.lang, w.meaning, w.seen),
                )
            }));
            if !notice.is_empty() {
                sc.blocks.push(HubBlock::new("callout", notice.clone()));
            }
            if store.vocab.len() >= 4 {
                sc.chips = vec![HubChip::new("quiz", "Quick quiz")];
            }
            sc.input = true;
            sc.input_hint = "Haus = house".into();
            sc
        }
        Kind::Rsvp(r) => rsvp_screen(r),
    };
    sc.busy = s.busy;
    sc
}

fn chat_screen(tool: &str, c: &ChatS) -> HubScreen {
    let (title, hint, intro) = match tool {
        "feynman" => ("Teach It Back", "Explain the concept in your own words…", "Explain a concept as if to a friend. I will find the gaps."),
        "socratic" => ("Hints Only", "Type the problem, then your steps…", "Type the problem or hold it up to the camera. You get one small hint at a time, never the answer."),
        "essay" => ("Essay Outliner", "Your thesis or conclusion…", "Type your thesis or lab conclusion. I outline it and argue against it."),
        "reader" => ("Reading Companion", "Ask a quick question…", "Ask a question about what you are reading, or photograph a paragraph."),
        _ => ("Algorithm Drill", "My approach, edge cases and Big-O…", ""),
    };
    let mut sc = base(tool, title);
    sc.input = !c.done;
    sc.input_hint = hint.into();
    sc.camera = matches!(tool, "socratic" | "reader");
    if tool == "algo" {
        let p = &ALGO_BANK[c.idx % ALGO_BANK.len()];
        sc.subtitle = p.title.into();
        sc.blocks = vec![HubBlock::new("question", p.statement)];
        sc.blocks.extend(c.blocks.clone());
        sc.chips = vec![
            HubChip::new("reveal", "Reference"),
            HubChip::new("next", "Next problem"),
        ];
        return sc;
    }
    if c.problem.is_empty() && c.blocks.is_empty() {
        sc.blocks = vec![HubBlock::new("callout", intro)];
        return sc;
    }
    if tool == "socratic" {
        sc.blocks = vec![
            HubBlock::new("heading", "Problem"),
            HubBlock::new("text", c.problem.clone()),
        ];
        sc.chips = vec![HubChip::new("hint", "Another hint")];
    } else {
        sc.subtitle = c.problem.chars().take(60).collect();
    }
    sc.blocks.extend(c.blocks.clone());
    sc
}

fn mock_screen(m: &MockS, env: &Env) -> HubScreen {
    let mut sc = base("mock", "Mock Exam");
    sc.camera = m.phase == 0;
    sc.timer_s = m.remaining_s;
    let right =
        m.qs.iter()
            .zip(&m.answers)
            .filter(|(q, a)| **a == Some(q.correct))
            .count();
    match m.phase {
        0 => {
            sc.blocks = vec![HubBlock::new("callout", "Pick an exam, type a topic, or photograph a chapter. You get a timed exam from easy to hard.")];
            sc.chips = env
                .exams
                .iter()
                .take(6)
                .map(|e| {
                    HubChip::new(
                        &format!("exam:{}", e.uid),
                        &format!("{} {}", e.title, e.date),
                    )
                })
                .collect();
            sc.input = true;
            sc.input_hint = "Topic or chapter…".into();
        }
        1 | 2 => {
            let q = &m.qs[m.idx.min(m.qs.len() - 1)];
            sc.subtitle = format!(
                "{} · question {}/{} · level {}",
                m.title,
                m.idx + 1,
                m.qs.len(),
                q.level
            );
            sc.progress = m.idx as f32 / m.qs.len() as f32;
            sc.score = format!(
                "{right} / {}",
                m.answers.iter().filter(|a| a.is_some()).count()
            );
            sc.blocks = vec![HubBlock::new("question", q.q.clone())];
            if m.phase == 1 {
                sc.blocks.extend(options_blocks(&q.options, m.sel));
                sc.knob = "pick".into();
                sc.chips = vec![HubChip::new("ok", "Pick")];
                sc.input = true;
                sc.input_hint = "A–D or 1–4".into();
            } else {
                let given = m.answers.get(m.idx).copied().flatten();
                if given == Some(q.correct) {
                    sc.blocks.push(HubBlock::new(
                        "good",
                        format!("Correct: {}", q.options[q.correct]),
                    ));
                } else {
                    sc.blocks.push(HubBlock::new(
                        "bad",
                        format!("Wrong. Right answer: {}", q.options[q.correct]),
                    ));
                }
                sc.blocks.extend(md_to_blocks(&q.explanation));
                sc.chips = vec![HubChip::new(
                    "next",
                    if m.idx + 1 >= m.qs.len() {
                        "Result"
                    } else {
                        "Next"
                    },
                )];
                sc.input = true;
                sc.input_hint = "Enter = next".into();
            }
        }
        _ => {
            let (r, n) = grade_mock(&m.qs, &m.answers);
            sc.subtitle = m.title.clone();
            sc.score = format!("{r} / {n}");
            sc.blocks = vec![HubBlock::new("heading", format!("{r} of {n} right"))];
            for (i, q) in m.qs.iter().enumerate() {
                let a = m.answers.get(i).copied().flatten();
                if a != Some(q.correct) {
                    sc.blocks.push(HubBlock::new(
                        "bad",
                        format!("{} → {}", q.q, q.options[q.correct]),
                    ));
                    sc.blocks.extend(md_to_blocks(&q.explanation));
                }
            }
            sc.chips = vec![HubChip::new("restart", "New exam")];
        }
    }
    sc
}

fn rsvp_screen(r: &RsvpS) -> HubScreen {
    let mut sc = base("rsvp", "Speed Reader");
    match r.phase {
        0 => {
            sc.blocks = vec![HubBlock::new(
                "callout",
                "Paste or type the text. Turn the knob while it runs: 200 to 600 words per minute.",
            )];
            sc.input = true;
            sc.input_hint = "Paste the text to read…".into();
        }
        1 => {
            if let Some(rs) = &r.rsvp {
                sc.big_text = rs.current().to_owned();
                sc.score = rs.score();
                sc.progress = rs.progress();
                sc.knob = "wpm".into();
                sc.chips = vec![
                    if rs.playing {
                        HubChip::new("pause", "Pause")
                    } else {
                        HubChip::new("play", "Play")
                    },
                    HubChip::new("restart", "Restart"),
                ];
            }
        }
        2 => {
            sc.subtitle = format!(
                "Question {}/{}",
                (r.qi + 1).min(r.qs.len().max(1)),
                r.qs.len().max(1)
            );
            match r.qs.get(r.qi) {
                Some((q, _)) => {
                    sc.blocks = vec![HubBlock::new("question", q.clone())];
                    sc.blocks.extend(r.blocks.clone());
                    sc.input = true;
                    sc.input_hint = if r.answered {
                        "Enter = next".into()
                    } else {
                        "Your answer…".into()
                    };
                    if r.answered {
                        sc.chips = vec![HubChip::new("next", "Next")];
                    }
                }
                None => {
                    sc.blocks = vec![HubBlock::new(
                        "callout",
                        "No questions could be made from this text.",
                    )]
                }
            }
        }
        _ => {
            sc.score = r.rsvp.as_ref().map(Rsvp::score).unwrap_or_default();
            sc.blocks = vec![HubBlock::new(
                "heading",
                format!("{} of {} right", r.right, r.qs.len()),
            )];
            sc.chips = vec![HubChip::new("again", "Read again")];
        }
    }
    sc
}

// ---- tests ---------------------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn env(audio: bool) -> Env {
        Env {
            today: NaiveDate::from_ymd_opt(2026, 12, 9).unwrap(),
            week: "2026-W50".into(),
            audio,
            seed: 5,
            subjects: vec!["Physics".into(), "Math".into()],
            exams: vec![ExamLite {
                uid: "u1".into(),
                title: "Physics exam".into(),
                subject: "Physics".into(),
                date: "2026-12-18".into(),
            }],
        }
    }

    fn open(tool: &str, arg: &str, e: &Env, store: &mut Store) -> (Session, Vec<Effect>) {
        open_session(tool, arg, e, store, &Loaded::default())
    }

    fn ok(s: &str) -> Answer {
        Ok((s.to_owned(), false))
    }

    #[test]
    fn typed_ask_is_silent_even_when_sound_is_allowed_or_not() {
        for audio in [false, true] {
            let e = env(audio);
            let mut store = Store::default();
            let (mut s, _) = open("ask", "", &e, &mut store);
            let mut all = step(
                &mut s,
                &mut store,
                &e,
                Action::Input("Why does the sign flip?".into()),
            );
            assert_eq!(
                all,
                vec![Effect::Ask {
                    question: "Why does the sign flip?".into()
                }]
            );
            all.extend(on_result(&mut s, &mut store, &e, Job::Ask, ok("{\"answer\":\"Because of the loop direction.\",\"follow_ups\":[\"And then?\"]}")));
            assert!(
                !all.iter().any(|f| matches!(f, Effect::Speak(_))),
                "audio={audio}: {all:?}"
            );
            let sc = render(&s, &store, &e);
            assert_eq!(sc.chips[0].id, "ask:And then?");
            assert!(sc.input);
        }
    }

    #[test]
    fn spoken_tools_stay_silent_when_audio_is_not_allowed() {
        let mut store = Store::default();
        store.add_facts(vec![Fact {
            date: "2026-12-09".into(),
            subject: "Physics".into(),
            text: "U = R I".into(),
            kind: "formula".into(),
        }]);
        let quiet = env(false);
        let (_, fx) = open("recap", "", &quiet, &mut store);
        assert!(!fx.iter().any(|f| matches!(f, Effect::Speak(_))));
        let loud = env(true);
        let (_, fx) = open("recap", "", &loud, &mut store);
        assert!(fx.iter().any(|f| matches!(f, Effect::Speak(_))));
        // Feynman and oral too.
        for e in [&quiet, &loud] {
            let (mut s, _) = open("feynman", "", e, &mut store);
            step(
                &mut s,
                &mut store,
                e,
                Action::Input("A capacitor stores charge".into()),
            );
            let fx = on_result(&mut s, &mut store, e, Job::Feynman, ok("{\"gaps\":\"You skipped the dielectric.\",\"questions\":[\"Why?\",\"What if?\"],\"understood\":false}"));
            assert_eq!(fx.iter().any(|f| matches!(f, Effect::Speak(_))), e.audio);
        }
    }

    #[test]
    fn a_word_lookup_is_saved_for_the_vocab_deck() {
        let e = env(false);
        let mut store = Store::default();
        let (mut s, _) = open("ask", "", &e, &mut store);
        step(
            &mut s,
            &mut store,
            &e,
            Action::Input("Was heißt Schmetterling?".into()),
        );
        let fx = on_result(
            &mut s,
            &mut store,
            &e,
            Job::Ask,
            ok("{\"answer\":\"Schmetterling means butterfly.\"}"),
        );
        assert_eq!(store.vocab.len(), 1);
        assert_eq!(store.vocab[0].word, "Schmetterling");
        assert!(fx.contains(&Effect::Save));
        // Not a lookup: nothing saved.
        step(
            &mut s,
            &mut store,
            &e,
            Action::Input("Explain Kirchhoff".into()),
        );
        on_result(&mut s, &mut store, &e, Job::Ask, ok("text"));
        assert_eq!(store.vocab.len(), 1);
    }

    #[test]
    fn a_failed_model_shows_a_callout_and_never_panics() {
        let e = env(false);
        let mut store = Store::default();
        for tool in [
            "ask", "search", "feynman", "socratic", "essay", "reader", "algo", "mistakes", "mock",
            "oral", "rsvp",
        ] {
            let (mut s, _) = open(tool, "", &e, &mut store);
            let fx = step(
                &mut s,
                &mut store,
                &e,
                Action::Input("some input that has several words in it".into()),
            );
            for f in fx {
                if let Effect::Llm { job, .. } | Effect::Vision { job, .. } = f {
                    on_result(&mut s, &mut store, &e, job, Err("offline".into()));
                    on_result(&mut s, &mut store, &e, Job::Ask, ok("}{ not json ```"));
                }
            }
            let _ = render(&s, &store, &e);
        }
    }

    #[test]
    fn the_note_viewer_offers_the_study_chain() {
        let e = env(false);
        let mut store = Store::default();
        let loaded = Loaded {
            text: "# Kirchhoff\n$$ \\sum I = 0 $$\n> 🔥 Loop rule".into(),
            title: "Kirchhoff".into(),
        };
        let (mut s, _) = open_session("note", "Physics/2026-12-09_k.md", &e, &mut store, &loaded);
        let sc = render(&s, &store, &e);
        assert_eq!(sc.knob, "");
        assert_eq!(
            sc.chips.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(),
            ["flashcards", "quiz", "pin"]
        );
        assert_eq!(sc.blocks[1].kind, "formula");
        let fx = step(&mut s, &mut store, &e, Action::Chip("quiz".into()));
        assert_eq!(
            fx,
            vec![Effect::Open {
                tool: "oral".into(),
                arg: "note:Physics/2026-12-09_k.md".into()
            }]
        );
        let fx = step(&mut s, &mut store, &e, Action::Chip("pin".into()));
        match &fx[0] {
            Effect::Pin { name, md } => {
                assert!(name.ends_with(".md"));
                assert!(md.contains("$$ \\sum I = 0 $$") && md.contains("🔥 Loop rule"));
            }
            other => panic!("{other:?}"),
        }
        let fx = step(&mut s, &mut store, &e, Action::Chip("flashcards".into()));
        assert!(matches!(
            fx[0],
            Effect::Llm {
                job: Job::Flashcards(_),
                ..
            }
        ));
        let fx = on_result(&mut s, &mut store, &e, Job::Flashcards("K".into()), ok("{\"title\":\"Kirchhoff\",\"language\":\"English\",\"cards\":[{\"question\":\"Loop rule?\",\"answer\":\"Sum of voltages is 0\"}]}"));
        assert!(matches!(&fx[0], Effect::Deck { cards, .. } if cards.len() == 1));
        // A note without formulas.
        let (mut s, _) = open_session(
            "note",
            "x.md",
            &e,
            &mut store,
            &Loaded {
                text: "plain".into(),
                title: "x".into(),
            },
        );
        assert!(matches!(
            step(&mut s, &mut store, &e, Action::Chip("pin".into()))[0],
            Effect::Toast(_)
        ));
    }

    #[test]
    fn the_prep_pack_chain_has_four_chips() {
        let e = env(false);
        let mut store = Store::default();
        let (mut s, fx) = open("prep", "u1", &e, &mut store);
        assert_eq!(fx, vec![Effect::Prep("u1".into())]);
        on_result(&mut s, &mut store, &e, Job::Prep, ok("# Prep\n> 🔥 hint"));
        let sc = render(&s, &store, &e);
        assert_eq!(sc.chips.len(), 4);
        assert_eq!(
            step(&mut s, &mut store, &e, Action::Chip("cheatsheet".into())),
            vec![Effect::Cheat("u1".into())]
        );
        assert_eq!(
            step(&mut s, &mut store, &e, Action::Chip("mock".into())),
            vec![Effect::Open {
                tool: "mock".into(),
                arg: "exam:u1".into()
            }]
        );
    }

    #[test]
    fn the_drill_runs_on_the_knob_the_clock_and_digits() {
        let e = env(false);
        let mut store = Store::default();
        let (mut s, _) = open("drill", "", &e, &mut store);
        let sc = render(&s, &store, &e);
        assert_eq!((sc.knob.as_str(), sc.timer_s), ("pick", 120));
        assert_eq!(sc.blocks.len(), 4);
        assert!(sc.blocks[0].text.starts_with('▶'));
        let right = if let Kind::Drill { d, .. } = &s.kind {
            d.current().unwrap().correct
        } else {
            0
        };
        for _ in 0..right {
            step(&mut s, &mut store, &e, Action::Knob(1));
        }
        step(&mut s, &mut store, &e, Action::Chip("ok".into()));
        assert_eq!(render(&s, &store, &e).score, "1 / 1");
        let c = if let Kind::Drill { d, .. } = &s.kind {
            d.current().unwrap().correct
        } else {
            0
        };
        step(&mut s, &mut store, &e, Action::Input(format!("{}", c + 1)));
        assert_eq!(render(&s, &store, &e).score, "2 / 2");
        for _ in 0..120 {
            step(&mut s, &mut store, &e, Action::Tick(1));
        }
        let sc = render(&s, &store, &e);
        assert_eq!(sc.timer_s, 0);
        assert_eq!(sc.chips[0].id, "again");
        assert_eq!(sc.knob, "");
    }

    #[test]
    fn the_speed_reader_reads_then_asks_two_questions() {
        let e = env(false);
        let mut store = Store::default();
        let text = "Photosynthesis converts light energy into chemical energy inside plants. The process happens in the chloroplasts of every green plant cell.";
        let (mut s, _) = open("rsvp", "", &e, &mut store);
        assert_eq!(render(&s, &store, &e).knob, "");
        let fx = step(&mut s, &mut store, &e, Action::Input(text.into()));
        assert_eq!(fx, vec![Effect::RsvpRun]);
        let sc = render(&s, &store, &e);
        assert_eq!((sc.knob.as_str(), sc.score.as_str()), ("wpm", "300 WPM"));
        assert_eq!(sc.big_text, "Photosynthesis converts light");
        step(&mut s, &mut store, &e, Action::Knob(2));
        assert_eq!(render(&s, &store, &e).score, "340 WPM");
        step(&mut s, &mut store, &e, Action::Knob(-100));
        assert_eq!(render(&s, &store, &e).score, "200 WPM");
        // The knob press ("ok") pauses and resumes.
        step(&mut s, &mut store, &e, Action::Chip("ok".into()));
        assert_eq!(render(&s, &store, &e).chips[0].id, "play");
        assert_eq!(
            step(&mut s, &mut store, &e, Action::Chip("ok".into())),
            vec![Effect::RsvpRun]
        );
        let mut asked = false;
        for _ in 0..100 {
            let fx = step(&mut s, &mut store, &e, Action::Advance);
            if fx.iter().any(|f| {
                matches!(
                    f,
                    Effect::Llm {
                        job: Job::Comprehension,
                        ..
                    }
                )
            }) {
                asked = true;
                break;
            }
        }
        assert!(asked);
        let sc = render(&s, &store, &e);
        assert_eq!(sc.subtitle, "Question 1/2");
        // Answer the cloze question correctly.
        let answer = if let Kind::Rsvp(r) = &s.kind {
            r.qs[0].1.clone()
        } else {
            String::new()
        };
        step(&mut s, &mut store, &e, Action::Input(answer));
        assert_eq!(render(&s, &store, &e).blocks[1].kind, "good");
        step(&mut s, &mut store, &e, Action::Chip("next".into()));
        step(&mut s, &mut store, &e, Action::Input("no idea".into()));
        step(&mut s, &mut store, &e, Action::Input(String::new()));
        let sc = render(&s, &store, &e);
        assert_eq!(sc.chips[0].id, "again");
        assert!(sc.blocks[0].text.starts_with("1 of 2"));
    }

    #[test]
    fn the_mock_exam_runs_and_grades_instantly() {
        let e = env(false);
        let mut store = Store::default();
        let (mut s, fx) = open("mock", "Circuits", &e, &mut store);
        assert!(matches!(
            fx[0],
            Effect::Llm {
                job: Job::MockGen,
                ..
            }
        ));
        on_result(&mut s, &mut store, &e, Job::MockGen, ok("{\"title\":\"T\",\"questions\":[{\"level\":1,\"q\":\"1+1?\",\"options\":[\"1\",\"2\"],\"correct\":1,\"explanation\":\"add\"},{\"level\":2,\"q\":\"2+2?\",\"options\":[\"3\",\"4\"],\"correct\":1,\"explanation\":\"add\"}]}"));
        let sc = render(&s, &store, &e);
        assert_eq!(sc.timer_s, 180);
        assert_eq!(sc.knob, "pick");
        step(&mut s, &mut store, &e, Action::Input("b".into()));
        let sc = render(&s, &store, &e);
        assert_eq!(sc.blocks[1].kind, "good");
        step(&mut s, &mut store, &e, Action::Chip("next".into()));
        step(&mut s, &mut store, &e, Action::Input("1".into()));
        assert_eq!(render(&s, &store, &e).blocks[1].kind, "bad");
        assert_eq!(store.facts.len(), 1, "a miss goes to the recap facts");
        step(&mut s, &mut store, &e, Action::Chip("next".into()));
        let sc = render(&s, &store, &e);
        assert_eq!(sc.score, "1 / 2");
        assert_eq!(sc.chips[0].id, "restart");
        // Bad JSON leaves the setup screen with a toast.
        let (mut s, _) = open("mock", "", &e, &mut store);
        let fx = on_result(&mut s, &mut store, &e, Job::MockGen, ok("sorry"));
        assert!(matches!(fx[0], Effect::Toast(_)));
        assert_eq!(render(&s, &store, &e).chips[0].id, "exam:u1");
    }

    #[test]
    fn the_planner_adds_review_blocks_to_the_calendar() {
        let e = env(false);
        let mut store = Store::default();
        let (mut s, _) = open("planner", "u1", &e, &mut store);
        assert!(step(&mut s, &mut store, &e, Action::Chip("calendar".into())).is_empty());
        step(
            &mut s,
            &mut store,
            &e,
            Action::Input("Ohm's law, Kirchhoff, Capacitors".into()),
        );
        let sc = render(&s, &store, &e);
        assert_eq!(sc.chips[0].id, "calendar");
        assert_eq!(sc.blocks.iter().filter(|b| b.kind == "row").count(), 3);
        match &step(&mut s, &mut store, &e, Action::Chip("calendar".into()))[0] {
            Effect::Calendar(v) => {
                assert_eq!(v.len(), 3);
                assert_eq!(v[0].0, "2026-12-09T18:00");
                assert!(v[0].2.starts_with("Review Physics"));
            }
            other => panic!("{other:?}"),
        }
        // Without an exam: the date first.
        let (mut s, _) = open("planner", "", &e, &mut store);
        step(&mut s, &mut store, &e, Action::Input("A, B".into()));
        assert!(render(&s, &store, &e)
            .blocks
            .iter()
            .any(|b| b.text.contains("type the date first")));
        step(
            &mut s,
            &mut store,
            &e,
            Action::Input("2026-12-20: A, B".into()),
        );
        assert_eq!(render(&s, &store, &e).chips[0].id, "calendar");
    }

    #[test]
    fn the_citation_tool_copies_to_the_pc_clipboard() {
        let e = env(false);
        let mut store = Store::default();
        let (mut s, _) = open("cite", "", &e, &mut store);
        let fx = step(
            &mut s,
            &mut store,
            &e,
            Action::Input("Clean Code | Robert C. Martin | 2008 | Prentice Hall".into()),
        );
        assert!(matches!(&fx[0], Effect::Clipboard(t) if t.starts_with("Martin, R. C. (2008)")));
        let sc = render(&s, &store, &e);
        assert_eq!(sc.chips.len(), 3);
        let fx = step(&mut s, &mut store, &e, Action::Chip("copy:bibtex".into()));
        assert!(matches!(&fx[0], Effect::Clipboard(t) if t.starts_with("@book{martin2008clean")));
        assert_eq!(
            step(
                &mut s,
                &mut store,
                &e,
                Action::Input("978-0-306-40615-7".into())
            ),
            vec![Effect::Isbn("9780306406157".into())]
        );
        on_citation(&mut s, Err("Offline".into()), false);
        assert!(render(&s, &store, &e)
            .blocks
            .iter()
            .any(|b| b.text.contains("Type it instead")));
    }

    #[test]
    fn the_balance_screen_follows_the_radar() {
        let e = env(false);
        let mut store = Store::default();
        let (mut s, _) = open("balance", "", &e, &mut store);
        step(&mut s, &mut store, &e, Action::Chip("start:Math".into()));
        assert!(render(&s, &store, &e).subtitle.contains("counting"));
        store.balance.set_present(false);
        assert!(render(&s, &store, &e).subtitle.contains("paused"));
        step(&mut s, &mut store, &e, Action::Chip("stop".into()));
        assert!(store.balance.running.is_none());
    }

    #[test]
    fn reference_and_vocab_and_algo_work_offline() {
        let e = env(false);
        let mut store = Store::default();
        let (mut s, _) = open("reference", "", &e, &mut store);
        step(&mut s, &mut store, &e, Action::Chip("sec:periodic".into()));
        let sc = render(&s, &store, &e);
        assert_eq!(sc.blocks.iter().filter(|b| b.kind == "row").count(), 118);
        assert!(sc.chips.len() > 5);
        let (mut s, _) = open("vocab", "", &e, &mut store);
        step(&mut s, &mut store, &e, Action::Input("Haus = house".into()));
        assert_eq!(store.vocab.len(), 1);
        let (mut s, _) = open("algo", "two-sum", &e, &mut store);
        step(&mut s, &mut store, &e, Action::Input("hash map".into()));
        on_result(&mut s, &mut store, &e, Job::Algo, Err("offline".into()));
        let sc = render(&s, &store, &e);
        assert!(sc
            .blocks
            .iter()
            .any(|b| b.text.contains("Big-O") || b.text.contains("O(n)")));
        step(&mut s, &mut store, &e, Action::Chip("next".into()));
        assert_ne!(render(&s, &store, &e).subtitle, "Two Sum");
        let (s, _) = open("nonsense", "", &e, &mut store);
        assert_eq!(s.tool, "reference");
    }

    #[test]
    fn the_oral_exam_scores_clarity_and_depth() {
        let e = env(false);
        let mut store = Store::default();
        let (mut s, fx) = open("oral", "Physics", &e, &mut store);
        assert!(matches!(fx[0], Effect::Llm { job: Job::Oral, .. }));
        on_result(&mut s, &mut store, &e, Job::Oral, ok("{\"clarity\":0,\"depth\":0,\"feedback\":\"\",\"next_question\":\"What is Ohm's law?\"}"));
        let sc = render(&s, &store, &e);
        assert_eq!(sc.timer_s, ORAL_SECONDS);
        assert_eq!(sc.blocks.last().unwrap().kind, "question");
        step(&mut s, &mut store, &e, Action::Input("U = R I".into()));
        on_result(
            &mut s,
            &mut store,
            &e,
            Job::Oral,
            ok("{\"clarity\":8,\"depth\":6,\"feedback\":\"Good.\",\"next_question\":\"Why?\"}"),
        );
        // The clock runs out: an empty answer is judged.
        let fx = step(&mut s, &mut store, &e, Action::Tick(ORAL_SECONDS));
        assert!(matches!(fx[0], Effect::Llm { job: Job::Oral, .. }));
        step(&mut s, &mut store, &e, Action::Chip("end".into()));
        let sc = render(&s, &store, &e);
        assert!(sc.blocks.last().unwrap().text.contains("Clarity"));
        assert!(!sc.input);
    }

    #[test]
    fn the_mistake_journal_saves_from_a_photo() {
        let e = env(false);
        let mut store = Store::default();
        let (mut s, _) = open("mistakes", "", &e, &mut store);
        assert!(matches!(
            step(&mut s, &mut store, &e, Action::Photo)[0],
            Effect::Vision {
                job: Job::MistakeVision,
                ..
            }
        ));
        let fx = on_result(&mut s, &mut store, &e, Job::MistakeVision, ok("{\"subject\":\"Math\",\"category\":\"sign error\",\"problem\":\"x-3=5\",\"tip\":\"watch signs\"}"));
        assert!(fx.contains(&Effect::Save));
        assert_eq!(store.mistakes.len(), 1);
        let sc = render(&s, &store, &e);
        assert!(sc.blocks[0].text.contains("sign error"));
        assert_eq!(sc.chips[0].id, "requiz");
        on_result(&mut s, &mut store, &e, Job::MistakeVision, ok("garbage"));
        assert_eq!(store.mistakes.len(), 1);
    }

    #[test]
    fn socratic_replies_never_keep_a_spoiler() {
        let e = env(false);
        let mut store = Store::default();
        let (mut s, _) = open("socratic", "Solve 2x + 3 = 11", &e, &mut store);
        on_result(
            &mut s,
            &mut store,
            &e,
            Job::Socratic,
            ok("Isolate x first. The answer is 4."),
        );
        let sc = render(&s, &store, &e);
        assert!(sc.blocks.iter().all(|b| !b.text.contains("answer is")));
        assert!(sc.blocks.iter().any(|b| b.text.contains("Isolate x first")));
        let fx = step(&mut s, &mut store, &e, Action::Chip("hint".into()));
        match &fx[0] {
            Effect::Llm { system, .. } => assert!(system.contains("NEVER give the final answer")),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn notebook_pages_are_filed_under_their_subject() {
        assert_eq!(
            split_subject("# Waves\ntext\nSUBJECT: Physics"),
            ("Physics".into(), "# Waves\ntext".into())
        );
        assert_eq!(split_subject("# x\nSUBJECT: ../../etc").0, "etc");
        assert_eq!(split_subject("# no subject").0, "Other");
        let e = env(false);
        let mut store = Store::default();
        let (mut s, _) = open("notebook", "", &e, &mut store);
        assert!(render(&s, &store, &e).camera);
        let fx = on_result(
            &mut s,
            &mut store,
            &e,
            Job::Notebook,
            ok("# Waves\n$$v = f\\lambda$$\nSUBJECT: Physics"),
        );
        assert!(matches!(&fx[0], Effect::Notebook { subject, .. } if subject == "Physics"));
    }
}
