//! Inputs, outputs and per-tool state of the study engine (actions, jobs, effects, sessions).

use super::*;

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

pub(super) fn flat_text(md: &str) -> String {
    md_to_blocks(md)
        .iter()
        .filter(|b| matches!(b.kind.as_str(), "text" | "heading" | "callout" | "exam"))
        .map(|b| b.text.clone())
        .collect::<Vec<_>>()
        .join(" ")
}

pub(super) fn say(env: &Env, text: &str) -> Option<Effect> {
    (env.audio && !text.trim().is_empty()).then(|| Effect::Speak(short_version(text, 320)))
}

/// Subject of a typed value ("physics" -> "Physics" when the class exists).
pub(super) fn known_subject(env: &Env, s: &str) -> Option<String> {
    env.subjects
        .iter()
        .find(|k| k.eq_ignore_ascii_case(s.trim()))
        .cloned()
}
