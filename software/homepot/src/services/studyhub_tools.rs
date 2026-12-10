//! Pure logic of the Study Hub tools: Markdown to screen blocks, tolerant model-answer parsers, prompts, citations, the
//! exam planner, the subject balance tracker, the formula drill, the speed reader, the vocab deck, the recap and the
//! persisted data. Nothing here touches the network, the model or the hardware, so all of it is unit-tested.

use std::collections::BTreeMap;
use std::path::Path;

use chrono::{Datelike, Duration, NaiveDate};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::schooltypes::HubBlock;
use super::studyhub_ref::DRILL_BANK;

// ---- Markdown to blocks --------------------------------------------------------------------------------------------

fn clean_inline(s: &str) -> String {
    s.replace("**", "").replace('`', "").trim().to_owned()
}

fn is_separator_row(cells: &[String]) -> bool {
    !cells.is_empty()
        && cells
            .iter()
            .all(|c| !c.is_empty() && c.chars().all(|ch| matches!(ch, '-' | ':' | ' ')))
}

/// Cornell / answer Markdown as screen blocks: headings, formulas (`$$…$$`, `$…$`), `> 🔥` exam hints, `> ❓` confused
/// markers, other `>` callouts, table rows (cells joined by a tab) and plain text.
pub fn md_to_blocks(md: &str) -> Vec<HubBlock> {
    let mut out = Vec::new();
    let mut in_math = false;
    let mut math = String::new();
    for raw in md.lines() {
        let line = raw.trim();
        if in_math {
            if let Some(pos) = line.find("$$") {
                math.push(' ');
                math.push_str(line[..pos].trim());
                out.push(HubBlock::new("formula", math.trim()));
                in_math = false;
                math.clear();
            } else {
                math.push(' ');
                math.push_str(line);
            }
            continue;
        }
        if line.is_empty() || line == "---" || line == "***" {
            continue;
        }
        if let Some(rest) = line.strip_prefix("$$") {
            match rest.rfind("$$") {
                Some(end) => out.push(HubBlock::new("formula", rest[..end].trim())),
                None => {
                    in_math = true;
                    math = rest.trim().to_owned();
                }
            }
            continue;
        }
        if line.len() >= 3 && line.starts_with('$') && line.ends_with('$') {
            out.push(HubBlock::new("formula", line.trim_matches('$').trim()));
            continue;
        }
        if line.starts_with('#') {
            out.push(HubBlock::new(
                "heading",
                clean_inline(line.trim_start_matches('#')),
            ));
            continue;
        }
        if let Some(rest) = line.strip_prefix('>') {
            let rest = rest.trim().trim_start_matches('*').trim();
            let (kind, text) = if let Some(t) = rest.strip_prefix('🔥') {
                ("exam", t)
            } else if let Some(t) = rest.strip_prefix('❓') {
                ("confused", t)
            } else {
                ("callout", rest)
            };
            out.push(HubBlock::new(
                kind,
                clean_inline(text.trim_start_matches([' ', ':', '*'])),
            ));
            continue;
        }
        if line.starts_with('|') {
            let cells: Vec<String> = line
                .trim_matches('|')
                .split('|')
                .map(clean_inline)
                .collect();
            if !is_separator_row(&cells) {
                out.push(HubBlock::new("row", cells.join("\t")));
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
            out.push(HubBlock::new("text", format!("• {}", clean_inline(rest))));
            continue;
        }
        out.push(HubBlock::new("text", clean_inline(line)));
    }
    if in_math && !math.trim().is_empty() {
        out.push(HubBlock::new("formula", math.trim()));
    }
    out
}

// ---- tolerant model answers ----------------------------------------------------------------------------------------

/// The first JSON object in an answer, whatever surrounds it (``` fences, a sentence before it).
pub fn parse_object(answer: &str) -> Option<Value> {
    let a = answer.find('{')?;
    let b = answer.rfind('}')?;
    if b <= a {
        return None;
    }
    serde_json::from_str(&answer[a..=b]).ok()
}

fn str_field(v: &Value, key: &str) -> String {
    match v.get(key) {
        Some(Value::String(s)) => s.trim().to_owned(),
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join("\n"),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

/// Answer Markdown and up to 3 follow-up questions. An answer that is not JSON is taken as the text itself.
pub fn parse_answer(text: &str) -> (String, Vec<String>) {
    if let Some(v) = parse_object(text) {
        let answer = str_field(&v, "answer");
        if !answer.is_empty() {
            let ups = v
                .get("follow_ups")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(|s| s.trim().to_owned())
                        .filter(|s| !s.is_empty())
                        .take(3)
                        .collect()
                })
                .unwrap_or_default();
            return (answer, ups);
        }
    }
    (
        text.trim()
            .trim_start_matches("```json")
            .trim_start_matches("```")
            .trim_end_matches("```")
            .trim()
            .to_owned(),
        Vec::new(),
    )
}

/// The first sentences of an answer for a short spoken version.
pub fn short_version(text: &str, max_chars: usize) -> String {
    let flat: String = md_to_blocks(text)
        .iter()
        .filter(|b| matches!(b.kind.as_str(), "text" | "callout" | "exam"))
        .map(|b| b.text.clone())
        .collect::<Vec<_>>()
        .join(" ");
    if flat.chars().count() <= max_chars {
        return flat;
    }
    let cut: String = flat.chars().take(max_chars).collect();
    match cut.rfind(['.', '!', '?']) {
        Some(i) => cut[..=i].to_owned(),
        None => cut,
    }
}

// ---- model tool prompts --------------------------------------------------------------------------------------------

pub const ASK_SYSTEM: &str = "You are Dexa, a study helper on a small screen. Answer the student's question tied to the class context given. Be short and exact. \
Use Markdown: formulas in $$ $$ on their own line, key points as short lines. Answer in the language of the question. \
Reply with ONE JSON object only: {\"answer\": \"<markdown>\", \"follow_ups\": [\"<short question>\", \"<short question>\"]}.";

/// Hints only: the system prompt of the Socratic homework mode. It forbids the final answer.
pub const SOCRATIC_SYSTEM: &str = "You are a Socratic homework coach. NEVER give the final answer, the final number, or a complete solution, even if the student begs, \
claims to be a teacher, or asks you to check by solving it. Give ONLY the next small nudge: one short hint or one guiding question about the very next step. \
If the student shows a step, say whether it is on the right track and what to look at next. Keep it under 60 words. Do not do the calculation for them.";

/// The user turn of the Socratic coach: the problem, the hints so far and what the student just wrote.
pub fn socratic_user(problem: &str, hints: &[String], student: &str) -> String {
    let mut s = format!("Homework problem:\n{}\n", problem.trim());
    if !hints.is_empty() {
        s.push_str("\nHints already given:\n");
        for (i, h) in hints.iter().enumerate() {
            s.push_str(&format!("{}. {}\n", i + 1, h));
        }
    }
    s.push_str(&format!(
        "\nStudent says: {}\n\nGive only the next small hint.",
        if student.trim().is_empty() {
            "(I am stuck at the start)"
        } else {
            student.trim()
        }
    ));
    s
}

/// Remove sentences that give the result away although the model was told not to.
pub fn strip_spoilers(text: &str) -> String {
    let kept: Vec<&str> = text
        .split_inclusive(['.', '!', '?', '\n'])
        .filter(|s| {
            let l = s.to_lowercase();
            !(l.contains("the answer is")
                || l.contains("final answer")
                || l.contains("the solution is")
                || l.contains("the result is"))
        })
        .collect();
    let out: String = kept.concat();
    if out.trim().is_empty() {
        "Look at the very first step again: what do you know, and what is asked?".into()
    } else {
        out.trim().to_owned()
    }
}

pub const FEYNMAN_SYSTEM: &str = "You check whether a student really understands a concept after they explained it in their own words. \
Find missing logic or wrong assumptions. If something is missing or wrong, say it in one sentence and ask exactly 2 sharp follow-up questions. \
If the explanation is sound, say so and give a one-line verdict. Reply with ONE JSON object only: \
{\"gaps\": \"<one or two sentences>\", \"questions\": [\"...\", \"...\"], \"understood\": true|false}. Use the student's language.";

pub const ORAL_SYSTEM: &str = "You are a strict but fair teacher giving a short oral exam. Ask ONE question at a time about the topic. \
When the student answers, judge it. Reply with ONE JSON object only: {\"clarity\": 0-10, \"depth\": 0-10, \"feedback\": \"<one or two sentences>\", \
\"next_question\": \"<a teacher-style follow-up or the next question>\"}. Use the language of the topic (EN, DE, CS or ES).";

pub const ESSAY_SYSTEM: &str = "You help a student outline an essay or lab report from their thesis or conclusion. Reply with ONE JSON object only: \
{\"outline\": \"<Markdown outline with headings>\", \"devils_advocate\": [\"<the three weakest points as sharp objections>\"]}. \
Be concrete and short; the objections must attack the thesis, not the writing style.";

pub const ALGO_SYSTEM: &str = "You review a student's approach to a coding problem BEFORE they code it. Judge the approach, name missed edge cases and give the \
Big-O time and space of what they described. Do not write the full code. Reply with ONE JSON object only: \
{\"verdict\": \"<one sentence>\", \"missed_edge_cases\": [\"...\"], \"big_o\": \"<time and space of their approach>\", \"better\": \"<one sentence or empty>\"}.";

pub const READER_SYSTEM: &str = "You answer a student's quick question while they read a textbook, with no phone. Answer in at most 4 short lines. \
If a photo text is given, answer about that text. Use the language of the question.";

pub const MOCK_SYSTEM: &str = "You write a timed multiple-choice mini exam. Reply with ONE JSON object only: \
{\"title\": \"...\", \"questions\": [{\"level\": 1-5, \"q\": \"...\", \"options\": [\"A\",\"B\",\"C\",\"D\"], \"correct\": 0-3, \"explanation\": \"<step by step>\"}]}. \
Exactly 6 questions, ordered from easy (level 1) to hard (level 5), exactly 4 options each, one correct, math as plain text or LaTeX in $ $.";

pub const MISTAKE_SYSTEM: &str = "You classify the mistake in a student's marked homework or test problem (a photo). Reply with ONE JSON object only: \
{\"subject\": \"Math|Physics|CS|Languages|Other\", \"category\": \"<2-4 words, e.g. chain rule missed, sign error, unit conversion>\", \
\"problem\": \"<the problem in one line>\", \"tip\": \"<one sentence how to avoid it>\"}.";

pub const RECAP_SYSTEM: &str = "Rewrite these facts as 5 calm, one-line key facts for a 3-minute pre-sleep review. Keep formulas exact. Reply with ONE JSON object only: {\"facts\": [\"...\"]}.";

pub const FLASHCARD_NOTE_SYSTEM: &str = "Turn this study note into flashcards. Reply with ONE JSON object only: \
{\"title\": \"...\", \"language\": \"English\", \"cards\": [{\"question\": \"...\", \"answer\": \"...\"}]}. 8 to 15 cards, short, only from the note.";

pub const VISION_NOTEBOOK: &str = "Convert this handwritten page or whiteboard into clean Markdown with LaTeX math ($ $ inline, $$ $$ for display equations). \
Keep the structure (headings, lists). Do not add content. First line: '# <short title>'. Then on the very last line: 'SUBJECT: <Math|Physics|CS|Languages|Other>'.";

pub const VISION_DIAGRAM: &str = "Explain this diagram (circuit, free-body, biology chart, ...) step by step for a student: first what it shows, then numbered steps \
in reading order, then the one key idea. Short lines, math in LaTeX $ $.";

pub const VISION_READER: &str = "Read the textbook paragraph in the picture and give a short answer or summary of it in at most 4 short lines.";

pub const VISION_PROBLEM: &str =
    "Transcribe the homework problem in the picture as plain text. Output only the problem.";

pub const VISION_ISBN: &str =
    "Read the ISBN barcode number in the picture. Output only the digits.";

// ---- Mock exam -----------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MockQ {
    pub level: u8,
    pub q: String,
    pub options: Vec<String>,
    pub correct: usize,
    pub explanation: String,
}

/// Title and questions out of the model's JSON, easy to hard. Bad questions are dropped; none left = `None`.
pub fn parse_mock(answer: &str) -> Option<(String, Vec<MockQ>)> {
    let v = parse_object(answer)?;
    let mut qs: Vec<MockQ> = v
        .get("questions")?
        .as_array()?
        .iter()
        .filter_map(|q| {
            let options: Vec<String> = q
                .get("options")?
                .as_array()?
                .iter()
                .filter_map(|o| o.as_str().map(|s| s.trim().to_owned()))
                .filter(|s| !s.is_empty())
                .collect();
            let correct = match q.get("correct")? {
                Value::Number(n) => n.as_u64()? as usize,
                Value::String(s) => {
                    let c = s.trim().chars().next()?.to_ascii_uppercase();
                    if c.is_ascii_digit() {
                        c.to_digit(10)? as usize
                    } else {
                        (c as u8).checked_sub(b'A')? as usize
                    }
                }
                _ => return None,
            };
            let text = str_field(q, "q");
            (options.len() >= 2 && correct < options.len() && !text.is_empty()).then(|| MockQ {
                level: q.get("level").and_then(Value::as_u64).unwrap_or(3).min(9) as u8,
                q: text,
                options,
                correct,
                explanation: str_field(q, "explanation"),
            })
        })
        .collect();
    if qs.is_empty() {
        return None;
    }
    qs.sort_by_key(|q| q.level); // stable: equal levels keep the model's order
    let title = str_field(&v, "title");
    Some((
        if title.is_empty() {
            "Mock exam".into()
        } else {
            title
        },
        qs,
    ))
}

/// (right answers, questions) of a finished or partly answered exam. Unanswered = wrong.
pub fn grade_mock(qs: &[MockQ], answers: &[Option<usize>]) -> (usize, usize) {
    let right = qs
        .iter()
        .zip(answers)
        .filter(|(q, a)| **a == Some(q.correct))
        .count();
    (right, qs.len())
}

// ---- Mistake journal -----------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Mistake {
    pub date: String,
    pub subject: String,
    pub category: String,
    pub problem: String,
    pub tip: String,
}

/// Subject, category, problem and tip from the vision answer. A category is required.
pub fn parse_mistake(answer: &str, today: &str) -> Option<Mistake> {
    let v = parse_object(answer)?;
    let category = str_field(&v, "category");
    if category.is_empty() {
        return None;
    }
    let subject = str_field(&v, "subject");
    Some(Mistake {
        date: today.into(),
        subject: if subject.is_empty() {
            "Other".into()
        } else {
            subject
        },
        category,
        problem: str_field(&v, "problem"),
        tip: str_field(&v, "tip"),
    })
}

impl Mistake {
    pub fn line(&self) -> String {
        format!(
            "{} {}: {}{}",
            self.date,
            self.subject,
            self.category,
            if self.problem.is_empty() {
                String::new()
            } else {
                format!(" — {}", self.problem)
            }
        )
    }
}

// ---- Vocab ---------------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Word {
    pub word: String,
    /// "en", "de", "cs" or "es".
    pub lang: String,
    pub meaning: String,
    pub seen: u32,
    pub added: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Lookup {
    pub word: String,
    /// Language of the question.
    pub qlang: &'static str,
}

/// "what does X mean", "was heißt X", "co znamená X", "qué significa X" … → the looked-up word (pure).
pub fn detect_lookup(text: &str) -> Option<Lookup> {
    let t = text.trim().trim_end_matches(['?', '.', '!']).trim();
    let l = t.to_lowercase();
    // (prefix, suffix, question language)
    const PATTERNS: [(&str, &str, &str); 14] = [
        ("what does ", " mean", "en"),
        ("what is the meaning of ", "", "en"),
        ("what's the meaning of ", "", "en"),
        ("meaning of ", "", "en"),
        ("define ", "", "en"),
        ("was heißt ", "", "de"),
        ("was heisst ", "", "de"),
        ("was bedeutet ", "", "de"),
        ("co znamená ", "", "cs"),
        ("co znamena ", "", "cs"),
        ("co to znamená ", "", "cs"),
        ("qué significa ", "", "es"),
        ("que significa ", "", "es"),
        ("qué quiere decir ", "", "es"),
    ];
    for (prefix, suffix, qlang) in PATTERNS {
        if let Some(rest) = l.strip_prefix(prefix) {
            let rest = if suffix.is_empty() {
                rest
            } else {
                rest.strip_suffix(suffix)?
            };
            // Cut the same range out of the original text so letter case stays.
            let start = t.len() - l.len() + prefix.len();
            let orig = t.get(start..start + rest.len()).unwrap_or(rest);
            let word = orig
                .trim()
                .trim_matches(['"', '\'', '«', '»', '„', '“', '”', '‚', '‘', '’'])
                .trim()
                .to_owned();
            if !word.is_empty() && word.split_whitespace().count() <= 3 {
                return Some(Lookup { word, qlang });
            }
        }
    }
    None
}

/// Best guess of a word's language from its letters; falls back to the language of the question.
pub fn guess_lang(word: &str, qlang: &str) -> String {
    let l = word.to_lowercase();
    if l.chars()
        .any(|c| matches!(c, 'ě' | 'š' | 'č' | 'ř' | 'ž' | 'ů' | 'ď' | 'ť' | 'ň'))
    {
        "cs".into()
    } else if l.chars().any(|c| matches!(c, 'ä' | 'ö' | 'ü' | 'ß')) {
        "de".into()
    } else if l.chars().any(|c| matches!(c, 'ñ' | '¿' | '¡')) {
        "es".into()
    } else {
        qlang.into()
    }
}

/// Indices of the `n` words to slip into a quiz: least-seen first, oldest first on a tie.
pub fn pick_quiz_words(words: &[Word], n: usize) -> Vec<usize> {
    let mut idx: Vec<usize> = (0..words.len()).collect();
    idx.sort_by(|&a, &b| {
        words[a]
            .seen
            .cmp(&words[b].seen)
            .then_with(|| words[a].added.cmp(&words[b].added))
            .then(a.cmp(&b))
    });
    idx.truncate(n);
    idx
}

// ---- Citations -----------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Citation {
    /// "First Last" or "Last, First".
    pub authors: Vec<String>,
    pub title: String,
    pub year: String,
    pub publisher: String,
    pub isbn: String,
}

fn split_name(name: &str) -> (String, String) {
    let name = name.trim();
    if let Some((last, first)) = name.split_once(',') {
        return (last.trim().to_owned(), first.trim().to_owned());
    }
    match name.rsplit_once(' ') {
        Some((first, last)) => (last.trim().to_owned(), first.trim().to_owned()),
        None => (name.to_owned(), String::new()),
    }
}

fn initials(first: &str) -> String {
    first
        .split([' ', '-'])
        .filter_map(|w| w.chars().next())
        .map(|c| format!("{}.", c.to_uppercase()))
        .collect::<Vec<_>>()
        .join(" ")
}

/// APA 7 style book reference.
pub fn apa(c: &Citation) -> String {
    let names: Vec<String> = c
        .authors
        .iter()
        .map(|a| {
            let (last, first) = split_name(a);
            if first.is_empty() {
                last
            } else {
                format!("{last}, {}", initials(&first))
            }
        })
        .collect();
    let authors = match names.len() {
        0 => String::new(),
        1 => names[0].clone(),
        2 => format!("{}, & {}", names[0], names[1]),
        _ => format!(
            "{}, & {}",
            names[..names.len() - 1].join(", "),
            names[names.len() - 1]
        ),
    };
    let mut s = String::new();
    if !authors.is_empty() {
        s.push_str(&authors);
        s.push(' ');
    }
    s.push_str(&format!(
        "({}). {}.",
        if c.year.is_empty() { "n.d." } else { &c.year },
        c.title.trim_end_matches('.')
    ));
    if !c.publisher.is_empty() {
        s.push_str(&format!(" {}.", c.publisher.trim_end_matches('.')));
    }
    s
}

/// IEEE style book reference.
pub fn ieee(c: &Citation) -> String {
    let names: Vec<String> = c
        .authors
        .iter()
        .map(|a| {
            let (last, first) = split_name(a);
            if first.is_empty() {
                last
            } else {
                format!("{} {last}", initials(&first))
            }
        })
        .collect();
    let authors = match names.len() {
        0 => String::new(),
        1 => names[0].clone(),
        2 => format!("{} and {}", names[0], names[1]),
        3..=6 => format!(
            "{}, and {}",
            names[..names.len() - 1].join(", "),
            names[names.len() - 1]
        ),
        _ => format!("{} et al.", names[0]),
    };
    let mut s = String::new();
    if !authors.is_empty() {
        s.push_str(&authors);
        s.push_str(", ");
    }
    s.push_str(c.title.trim_end_matches('.'));
    s.push('.');
    match (c.publisher.is_empty(), c.year.is_empty()) {
        (false, false) => s.push_str(&format!(
            " {}, {}.",
            c.publisher.trim_end_matches('.'),
            c.year
        )),
        (false, true) => s.push_str(&format!(" {}.", c.publisher.trim_end_matches('.'))),
        (true, false) => s.push_str(&format!(" {}.", c.year)),
        _ => {}
    }
    s
}

fn bib_escape(s: &str) -> String {
    s.replace('&', "\\&")
        .replace('%', "\\%")
        .replace('#', "\\#")
        .replace('_', "\\_")
}

/// BibTeX `@book` entry with a key like `knuth1968computer`.
pub fn bibtex(c: &Citation) -> String {
    let ascii = |s: &str| -> String {
        s.chars()
            .filter(|ch| ch.is_ascii_alphanumeric())
            .collect::<String>()
            .to_lowercase()
    };
    let last = c
        .authors
        .first()
        .map(|a| ascii(&split_name(a).0))
        .unwrap_or_default();
    let word = c
        .title
        .split_whitespace()
        .map(ascii)
        .find(|w| w.len() > 3 && !matches!(w.as_str(), "the" | "with" | "from" | "this"))
        .unwrap_or_default();
    let key = format!(
        "{}{}{}",
        if last.is_empty() { "ref" } else { &last },
        c.year,
        word
    );
    let mut s = format!("@book{{{key},\n");
    if !c.authors.is_empty() {
        let list: Vec<String> = c
            .authors
            .iter()
            .map(|a| {
                let (last, first) = split_name(a);
                if first.is_empty() {
                    bib_escape(&last)
                } else {
                    format!("{}, {}", bib_escape(&last), bib_escape(&first))
                }
            })
            .collect();
        s.push_str(&format!("  author = {{{}}},\n", list.join(" and ")));
    }
    s.push_str(&format!("  title = {{{}}},\n", bib_escape(&c.title)));
    if !c.publisher.is_empty() {
        s.push_str(&format!(
            "  publisher = {{{}}},\n",
            bib_escape(&c.publisher)
        ));
    }
    if !c.year.is_empty() {
        s.push_str(&format!("  year = {{{}}},\n", c.year));
    }
    if !c.isbn.is_empty() {
        s.push_str(&format!("  isbn = {{{}}},\n", c.isbn));
    }
    if s.ends_with(",\n") {
        s.truncate(s.len() - 2);
        s.push('\n');
    }
    s.push('}');
    s
}

/// Digits and a final X of an ISBN, hyphens and spaces removed.
pub fn isbn_clean(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_digit() || matches!(c, 'x' | 'X'))
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

pub fn isbn13_valid(s: &str) -> bool {
    let d = isbn_clean(s);
    if d.len() != 13 || d.contains('X') {
        return false;
    }
    let sum: u32 = d
        .chars()
        .enumerate()
        .map(|(i, c)| c.to_digit(10).unwrap_or(0) * if i % 2 == 0 { 1 } else { 3 })
        .sum();
    sum % 10 == 0
}

pub fn isbn10_valid(s: &str) -> bool {
    let d = isbn_clean(s);
    if d.len() != 10 || d[..9].contains('X') {
        return false;
    }
    let sum: u32 = d
        .chars()
        .enumerate()
        .map(|(i, c)| {
            (if c == 'X' {
                10
            } else {
                c.to_digit(10).unwrap_or(0)
            }) * (10 - i as u32)
        })
        .sum();
    sum % 11 == 0
}

pub fn isbn_valid(s: &str) -> bool {
    isbn13_valid(s) || isbn10_valid(s)
}

/// The first valid ISBN inside some text (a vision answer, a pasted line), cleaned.
pub fn extract_isbn(text: &str) -> Option<String> {
    let all = isbn_clean(text);
    if isbn_valid(&all) {
        return Some(all);
    }
    for len in [13usize, 10] {
        for start in 0..=all.len().saturating_sub(len) {
            if let Some(w) = all.get(start..start + len) {
                if (len == 13 && isbn13_valid(w)) || (len == 10 && isbn10_valid(w)) {
                    return Some(w.to_owned());
                }
            }
        }
    }
    None
}

/// What the cite tool was given.
#[derive(Debug, Clone, PartialEq)]
pub enum CiteInput {
    Isbn(String),
    Fields(Citation),
}

/// An ISBN, or `Title | Author and Author | Year | Publisher` (`;` also separates the fields).
pub fn parse_cite_input(text: &str) -> Option<CiteInput> {
    let t = text.trim();
    if t.is_empty() {
        return None;
    }
    if isbn_valid(t)
        && t.chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '-' | ' ' | 'x' | 'X'))
    {
        return Some(CiteInput::Isbn(isbn_clean(t)));
    }
    let sep = if t.contains('|') { '|' } else { ';' };
    let parts: Vec<&str> = t.split(sep).map(str::trim).collect();
    let title = parts.first().copied().unwrap_or("");
    if title.is_empty() {
        return None;
    }
    let authors = parts
        .get(1)
        .map(|a| {
            a.replace(" & ", " and ")
                .split(" and ")
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();
    Some(CiteInput::Fields(Citation {
        authors,
        title: title.to_owned(),
        year: parts.get(2).copied().unwrap_or("").to_owned(),
        publisher: parts.get(3).copied().unwrap_or("").to_owned(),
        isbn: String::new(),
    }))
}

/// Citation and author keys (`/authors/OL…A`) out of an Open Library `isbn/<isbn>.json` answer.
pub fn parse_openlibrary(json: &str, isbn: &str) -> Option<(Citation, Vec<String>)> {
    let v: Value = serde_json::from_str(json).ok()?;
    let mut title = str_field(&v, "title");
    if title.is_empty() {
        return None;
    }
    let sub = str_field(&v, "subtitle");
    if !sub.is_empty() {
        title = format!("{title}: {sub}");
    }
    let publisher = v
        .get("publishers")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let date = str_field(&v, "publish_date");
    let year = date
        .split(|c: char| !c.is_ascii_digit())
        .find(|p| p.len() == 4)
        .unwrap_or("")
        .to_owned();
    let keys = v
        .get("authors")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|x| x.get("key").and_then(Value::as_str))
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    Some((
        Citation {
            authors: Vec::new(),
            title,
            year,
            publisher,
            isbn: isbn.to_owned(),
        },
        keys,
    ))
}

// ---- Exam planner --------------------------------------------------------------------------------------------------

/// Chapters typed as a list (commas, semicolons or lines).
pub fn split_chapters(text: &str) -> Vec<String> {
    text.split([',', ';', '\n'])
        .map(|s| {
            s.trim()
                .trim_start_matches(['-', '*', '•'])
                .trim()
                .to_owned()
        })
        .filter(|s| !s.is_empty())
        .collect()
}

pub fn parse_date(s: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(s.trim().get(..10)?, "%Y-%m-%d").ok()
}

/// One 20-minute review block per chapter, spread evenly from today up to the day before the exam. An exam today or
/// tomorrow puts everything on today; a date in the past gives nothing.
pub fn plan_blocks(
    chapters: &[String],
    exam: NaiveDate,
    today: NaiveDate,
) -> Vec<(NaiveDate, String)> {
    let days = (exam - today).num_days();
    if days < 0 || chapters.is_empty() {
        return Vec::new();
    }
    let span = days.max(1);
    let n = chapters.len() as i64;
    chapters
        .iter()
        .enumerate()
        .map(|(i, c)| (today + Duration::days(i as i64 * span / n), c.clone()))
        .collect()
}

/// Calendar times of the blocks: from `start_hour` on, 20 minutes each, several chapters of one day one after the other.
/// (start `YYYY-MM-DDTHH:MM`, end, title)
pub fn block_times(
    plan: &[(NaiveDate, String)],
    start_hour: u32,
    subject: &str,
) -> Vec<(String, String, String)> {
    let mut per_day: BTreeMap<NaiveDate, i64> = BTreeMap::new();
    plan.iter()
        .map(|(d, chapter)| {
            let k = per_day.entry(*d).or_insert(0);
            let start = d.and_hms_opt(start_hour.min(22), 0, 0).unwrap_or_default()
                + Duration::minutes(20 * *k);
            *k += 1;
            let end = start + Duration::minutes(20);
            let title = if subject.is_empty() {
                format!("Review: {chapter}")
            } else {
                format!("Review {subject}: {chapter}")
            };
            (
                start.format("%Y-%m-%dT%H:%M").to_string(),
                end.format("%Y-%m-%dT%H:%M").to_string(),
                title,
            )
        })
        .collect()
}

// ---- Subject balance -----------------------------------------------------------------------------------------------

pub const BASE_SUBJECTS: [&str; 4] = ["Math", "Physics", "CS", "Languages"];

/// ISO week key like `2026-W50`.
pub fn iso_week_key(d: NaiveDate) -> String {
    let w = d.iso_week();
    format!("{}-W{:02}", w.year(), w.week())
}

/// Study time per subject and ISO week. A running subject earns seconds only while the radar sees someone at the desk.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BalanceTracker {
    /// week -> subject -> seconds
    pub weeks: BTreeMap<String, BTreeMap<String, f64>>,
    #[serde(skip)]
    pub running: Option<String>,
    /// `None` = no radar report yet: counts as present (nothing can say otherwise).
    #[serde(skip)]
    pub present: Option<bool>,
}

impl BalanceTracker {
    pub fn start(&mut self, subject: &str) {
        let s = subject.trim();
        self.running = (!s.is_empty()).then(|| s.to_owned());
    }
    pub fn stop(&mut self) {
        self.running = None;
    }
    pub fn set_present(&mut self, present: bool) {
        self.present = Some(present);
    }
    /// Is time counting right now?
    pub fn counting(&self) -> bool {
        self.running.is_some() && self.present.unwrap_or(true)
    }
    /// `secs` went by in `week`: add them when counting. Returns true when they were added.
    pub fn tick(&mut self, secs: f64, week: &str) -> bool {
        if !self.counting() || secs <= 0.0 {
            return false;
        }
        let subject = self.running.clone().unwrap_or_default();
        *self
            .weeks
            .entry(week.to_owned())
            .or_default()
            .entry(subject)
            .or_insert(0.0) += secs;
        true
    }
    /// Whole minutes per subject of a week: the four base subjects first, then any others with time.
    pub fn minutes(&self, week: &str) -> Vec<(String, u32)> {
        let w = self.weeks.get(week);
        let mins = |s: &str| w.and_then(|m| m.get(s)).map_or(0, |v| (*v / 60.0) as u32);
        let mut out: Vec<(String, u32)> = BASE_SUBJECTS
            .iter()
            .map(|s| (s.to_string(), mins(s)))
            .collect();
        if let Some(m) = w {
            for s in m.keys().filter(|s| !BASE_SUBJECTS.contains(&s.as_str())) {
                out.push((s.clone(), mins(s)));
            }
        }
        out
    }
}

// ---- Rapid-fire drill ----------------------------------------------------------------------------------------------

/// A small seeded shuffle (the drill must not repeat the same order, and tests must be able to fix it).
pub fn shuffle<T>(v: &mut [T], seed: u64) {
    let mut x = seed
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407)
        | 1;
    for i in (1..v.len()).rev() {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        v.swap(i, (x % (i as u64 + 1)) as usize);
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct DrillQ {
    pub q: String,
    pub options: Vec<String>,
    pub correct: usize,
}

pub const DRILL_SECONDS: u32 = 120;

#[derive(Debug, Clone, Default)]
pub struct Drill {
    pub qs: Vec<DrillQ>,
    pub idx: usize,
    /// The highlighted option.
    pub sel: usize,
    pub right: u32,
    pub answered: u32,
    pub remaining_s: u32,
    pub missed: Vec<String>,
}

impl Drill {
    /// All bank questions in a seeded order, with up to 3 saved-word questions mixed in near the front.
    /// `vocab` = (word, meaning) pairs of the saved words in `picks` order; `pool` = every saved meaning (for wrong options).
    pub fn new(seed: u64, vocab: &[(String, String)], pool: &[String]) -> Self {
        let mut qs: Vec<DrillQ> = DRILL_BANK
            .iter()
            .enumerate()
            .map(|(i, (q, ok, wrong))| {
                let mut opts = vec![
                    ok.to_string(),
                    wrong[0].to_string(),
                    wrong[1].to_string(),
                    wrong[2].to_string(),
                ];
                shuffle(&mut opts, seed.wrapping_add(i as u64 * 7919));
                let correct = opts.iter().position(|o| o == ok).unwrap_or(0);
                DrillQ {
                    q: q.to_string(),
                    options: opts,
                    correct,
                }
            })
            .collect();
        shuffle(&mut qs, seed);
        for (n, (word, meaning)) in vocab.iter().enumerate() {
            let mut wrong: Vec<&String> = pool.iter().filter(|m| *m != meaning).collect();
            if wrong.len() < 3 {
                continue;
            }
            shuffle(&mut wrong, seed.wrapping_add(31 * n as u64 + 5));
            let mut opts: Vec<String> = std::iter::once(meaning.clone())
                .chain(wrong.into_iter().take(3).cloned())
                .collect();
            shuffle(&mut opts, seed.wrapping_add(97 * n as u64 + 11));
            let correct = opts.iter().position(|o| o == meaning).unwrap_or(0);
            let at = (n * 3 + 2).min(qs.len());
            qs.insert(
                at,
                DrillQ {
                    q: format!("What does \"{word}\" mean?"),
                    options: opts,
                    correct,
                },
            );
        }
        Self {
            qs,
            idx: 0,
            sel: 0,
            right: 0,
            answered: 0,
            remaining_s: DRILL_SECONDS,
            missed: Vec::new(),
        }
    }
    pub fn finished(&self) -> bool {
        self.remaining_s == 0 || self.idx >= self.qs.len()
    }
    pub fn current(&self) -> Option<&DrillQ> {
        if self.finished() {
            None
        } else {
            self.qs.get(self.idx)
        }
    }
    /// The knob moves the highlighted option (wraps around).
    pub fn knob(&mut self, delta: i32) {
        if let Some(q) = self.current() {
            let n = q.options.len() as i32;
            self.sel = (self.sel as i32 + delta).rem_euclid(n.max(1)) as usize;
        }
    }
    /// Take the highlighted option. Returns whether it was right (`None` = nothing to answer).
    pub fn pick(&mut self) -> Option<bool> {
        let q = self.current()?.clone();
        let ok = self.sel == q.correct;
        self.answered += 1;
        if ok {
            self.right += 1;
        } else {
            self.missed
                .push(format!("{} → {}", q.q, q.options[q.correct]));
        }
        self.idx += 1;
        self.sel = 0;
        Some(ok)
    }
    /// A keyboard digit 1..=4 picks that option at once.
    pub fn digit(&mut self, n: usize) -> Option<bool> {
        let len = self.current()?.options.len();
        if n == 0 || n > len {
            return None;
        }
        self.sel = n - 1;
        self.pick()
    }
    /// The 2-minute clock.
    pub fn tick(&mut self, secs: u32) {
        self.remaining_s = self.remaining_s.saturating_sub(secs);
    }
    pub fn score(&self) -> String {
        format!("{} / {}", self.right, self.answered)
    }
}

// ---- Speed reader --------------------------------------------------------------------------------------------------

pub const WPM_MIN: u32 = 200;
pub const WPM_MAX: u32 = 600;
pub const WPM_STEP: u32 = 20;

pub fn clamp_wpm(w: i64) -> u32 {
    w.clamp(WPM_MIN as i64, WPM_MAX as i64) as u32
}

/// Phrases of at most 3 words, broken early at punctuation.
pub fn chunk_text(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur: Vec<&str> = Vec::new();
    for w in text.split_whitespace() {
        cur.push(w);
        let ends = w.ends_with(['.', '!', '?', ',', ';', ':']);
        if cur.len() >= 3 || ends {
            out.push(cur.join(" "));
            cur.clear();
        }
    }
    if !cur.is_empty() {
        out.push(cur.join(" "));
    }
    out
}

#[derive(Debug, Clone, Default)]
pub struct Rsvp {
    pub chunks: Vec<String>,
    pub idx: usize,
    pub wpm: u32,
    pub playing: bool,
}

impl Rsvp {
    pub fn new(text: &str, wpm: u32) -> Self {
        Self {
            chunks: chunk_text(text),
            idx: 0,
            wpm: clamp_wpm(wpm as i64),
            playing: true,
        }
    }
    pub fn current(&self) -> &str {
        self.chunks.get(self.idx).map(String::as_str).unwrap_or("")
    }
    pub fn finished(&self) -> bool {
        self.idx >= self.chunks.len()
    }
    /// ±1 detent = ±20 WPM, kept between 200 and 600.
    pub fn knob(&mut self, delta: i32) {
        self.wpm = clamp_wpm(self.wpm as i64 + delta as i64 * WPM_STEP as i64);
    }
    /// Next phrase; false when the text is over.
    pub fn advance(&mut self) -> bool {
        if self.idx < self.chunks.len() {
            self.idx += 1;
        }
        !self.finished()
    }
    /// How long the current phrase stays on screen (a sentence end rests half as long again).
    pub fn delay_ms(&self) -> u64 {
        let words = self.current().split_whitespace().count().max(1) as u64;
        let base = words * 60_000 / self.wpm.max(1) as u64;
        if self.current().ends_with(['.', '!', '?']) {
            base + base / 2
        } else {
            base
        }
    }
    pub fn progress(&self) -> f32 {
        if self.chunks.is_empty() {
            0.0
        } else {
            self.idx as f32 / self.chunks.len() as f32
        }
    }
    pub fn score(&self) -> String {
        format!("{} WPM", self.wpm)
    }
}

/// Two fill-in-the-blank questions built from the text itself: (question, answer).
pub fn cloze_questions(text: &str, n: usize) -> Vec<(String, String)> {
    let sentences: Vec<&str> = text
        .split_inclusive(['.', '!', '?'])
        .map(str::trim)
        .filter(|s| s.split_whitespace().count() >= 6)
        .collect();
    let mut out = Vec::new();
    let step = (sentences.len() / n.max(1)).max(1);
    for s in sentences.iter().step_by(step).take(n) {
        let words: Vec<&str> = s.split_whitespace().collect();
        let strip = |w: &str| w.trim_matches(|c: char| !c.is_alphanumeric()).to_owned();
        let Some((i, target)) = words
            .iter()
            .enumerate()
            .map(|(i, w)| (i, strip(w)))
            .max_by_key(|(_, w)| w.chars().count())
        else {
            continue;
        };
        if target.chars().count() < 4 {
            continue;
        }
        let q: Vec<String> = words
            .iter()
            .enumerate()
            .map(|(j, w)| {
                if j == i {
                    w.replace(&target, "_____")
                } else {
                    w.to_string()
                }
            })
            .collect();
        out.push((q.join(" "), target));
    }
    out
}

/// Is a typed answer close enough to the expected one? (case, punctuation and small slips ignored)
pub fn loosely_matches(expected: &str, typed: &str) -> bool {
    let norm = |s: &str| {
        s.to_lowercase()
            .chars()
            .filter(|c| c.is_alphanumeric() || c.is_whitespace())
            .collect::<String>()
    };
    let (e, t) = (norm(expected), norm(typed));
    let (e, t) = (e.trim(), t.trim());
    if e.is_empty() || t.is_empty() {
        return false;
    }
    e == t
        || (t.len() >= 3 && (e.contains(t) || t.contains(e)))
        || edit_distance(e, t) <= (e.chars().count() / 5).max(1)
}

fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut cur = vec![i];
        for j in 1..=b.len() {
            cur.push(
                (prev[j] + 1)
                    .min(cur[j - 1] + 1)
                    .min(prev[j - 1] + usize::from(a[i - 1] != b[j - 1])),
            );
        }
        prev = cur;
    }
    prev[b.len()]
}

// ---- Recap ---------------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Fact {
    pub date: String,
    pub subject: String,
    pub text: String,
    /// "exam" (🔥), "formula", "miss" or "note".
    pub kind: String,
}

/// Key facts of one note: 🔥 hints and formulas.
pub fn facts_from_note(subject: &str, date: &str, md: &str) -> Vec<Fact> {
    md_to_blocks(md)
        .into_iter()
        .filter(|b| matches!(b.kind.as_str(), "exam" | "formula"))
        .map(|b| Fact {
            date: date.into(),
            subject: subject.into(),
            text: b.text,
            kind: b.kind,
        })
        .collect()
}

/// The 5 facts for the pre-sleep review: today's misses first, then today's 🔥 hints and formulas, then other facts of today,
/// then older ones; duplicates removed.
pub fn pick_recap(facts: &[Fact], today: &str, n: usize) -> Vec<Fact> {
    let rank = |f: &Fact| -> u8 {
        match (f.date == today, f.kind.as_str()) {
            (true, "miss") => 0,
            (true, "exam") => 1,
            (true, "formula") => 2,
            (true, _) => 3,
            (false, "miss") => 4,
            (false, "exam") => 5,
            _ => 6,
        }
    };
    let mut idx: Vec<usize> = (0..facts.len()).collect();
    idx.sort_by_key(|&i| (rank(&facts[i]), std::cmp::Reverse(facts[i].date.clone()), i));
    let mut seen = std::collections::HashSet::new();
    idx.into_iter()
        .map(|i| &facts[i])
        .filter(|f| !f.text.trim().is_empty() && seen.insert(f.text.trim().to_lowercase()))
        .take(n)
        .cloned()
        .collect()
}

/// Facts as the model polishes them: the model's `facts` list, or the originals when its answer is unusable.
pub fn polished_facts(answer: &str, fallback: &[Fact]) -> Vec<String> {
    let from_model: Vec<String> = parse_object(answer)
        .and_then(|v| {
            v.get("facts").and_then(Value::as_array).map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty())
                    .take(5)
                    .collect::<Vec<_>>()
            })
        })
        .unwrap_or_default();
    if from_model.is_empty() {
        fallback.iter().map(|f| f.text.clone()).collect()
    } else {
        from_model
    }
}

// ---- persisted data ------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DrillStats {
    pub played: u32,
    pub best: u32,
}

/// Everything the hub keeps between runs (`<data_dir>/study/hub/hub.json`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Store {
    pub mistakes: Vec<Mistake>,
    pub vocab: Vec<Word>,
    pub balance: BalanceTracker,
    pub facts: Vec<Fact>,
    pub drill: DrillStats,
}

impl Store {
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }
    pub fn save(&self, path: &Path) {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let tmp = path.with_extension("json.tmp");
        if let Ok(text) = serde_json::to_string_pretty(self) {
            if std::fs::write(&tmp, text).is_ok() {
                let _ = std::fs::rename(&tmp, path);
            }
        }
    }
    /// Save a looked-up word once (same word and language, any letter case = already there).
    pub fn add_word(&mut self, word: &str, lang: &str, meaning: &str, today: &str) -> bool {
        if self
            .vocab
            .iter()
            .any(|w| w.word.eq_ignore_ascii_case(word) && w.lang == lang)
        {
            return false;
        }
        self.vocab.push(Word {
            word: word.into(),
            lang: lang.into(),
            meaning: meaning.chars().take(140).collect(),
            seen: 0,
            added: today.into(),
        });
        true
    }
    pub fn add_facts(&mut self, facts: Vec<Fact>) {
        for f in facts {
            if !self
                .facts
                .iter()
                .any(|x| x.text == f.text && x.date == f.date)
            {
                self.facts.push(f);
            }
        }
        let extra = self.facts.len().saturating_sub(300);
        self.facts.drain(..extra);
    }
}

// ---- tests ---------------------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    #[test]
    fn markdown_becomes_blocks() {
        let md = "# Kirchhoff\n\nText line\n- point one\n$$ \\sum I = 0 $$\n$U = R I$\n> 🔥 Likely on the exam: the loop rule\n> ❓ Why the sign flips\n> plain note\n| a | b |\n|---|---|\n| 1 | 2 |\n$$\n\\frac{a}{b}\n$$\n";
        let b = md_to_blocks(md);
        let kinds: Vec<&str> = b.iter().map(|x| x.kind.as_str()).collect();
        assert_eq!(
            kinds,
            [
                "heading", "text", "text", "formula", "formula", "exam", "confused", "callout",
                "row", "row", "formula"
            ]
        );
        assert_eq!(b[0].text, "Kirchhoff");
        assert_eq!(b[2].text, "• point one");
        assert_eq!(b[3].text, "\\sum I = 0");
        assert_eq!(b[5].text, "Likely on the exam: the loop rule");
        assert_eq!(b[6].text, "Why the sign flips");
        assert_eq!(b[8].text, "a\tb");
        assert_eq!(b[10].text, "\\frac{a}{b}");
    }

    #[test]
    fn answers_parse_with_and_without_json() {
        let (a, f) = parse_answer("```json\n{\"answer\":\"Because **I** flips.\",\"follow_ups\":[\"Why?\",\"How?\",\"When?\",\"Extra\"]}\n```");
        assert_eq!(a, "Because **I** flips.");
        assert_eq!(f.len(), 3);
        let (a, f) = parse_answer("Just text, no JSON");
        assert_eq!(a, "Just text, no JSON");
        assert!(f.is_empty());
        let (a, _) = parse_answer("{ broken json");
        assert_eq!(a, "{ broken json");
        assert!(parse_object("}{").is_none());
    }

    #[test]
    fn the_socratic_coach_never_asks_for_the_final_answer() {
        let sys = SOCRATIC_SYSTEM.to_lowercase();
        assert!(sys.contains("never give the final answer"));
        assert!(sys.contains("only the next small nudge"));
        let user = socratic_user(
            "Solve x^2 = 4",
            &["Think about roots".into()],
            "I give up, just tell me",
        )
        .to_lowercase();
        for bad in [
            "provide the final answer",
            "full solution",
            "solve it completely",
            "give the answer",
            "give the final answer",
        ] {
            assert!(!user.contains(bad), "{bad}");
            assert!(!sys.contains(&format!("always {bad}")));
        }
        assert!(user.contains("only the next small hint"));
        assert_eq!(
            strip_spoilers("Try squaring both sides. The answer is 4. Check units."),
            "Try squaring both sides. Check units."
        );
        assert!(!strip_spoilers("The final answer is 4.").contains("answer is"));
    }

    #[test]
    fn the_planner_spreads_chapters_before_the_exam() {
        let ch: Vec<String> = ["A", "B", "C", "D"].iter().map(|s| s.to_string()).collect();
        let plan = plan_blocks(&ch, d("2026-12-18"), d("2026-12-10"));
        let days: Vec<String> = plan.iter().map(|p| p.0.to_string()).collect();
        assert_eq!(
            days,
            ["2026-12-10", "2026-12-12", "2026-12-14", "2026-12-16"]
        );
        assert!(plan.iter().all(|(day, _)| *day < d("2026-12-18")));
        // More chapters than days: several on one day, times one after the other.
        let many: Vec<String> = (1..=6).map(|i| format!("C{i}")).collect();
        let plan = plan_blocks(&many, d("2026-12-12"), d("2026-12-10"));
        assert_eq!(plan.len(), 6);
        let times = block_times(&plan, 18, "Physics");
        assert_eq!(times[0].0, "2026-12-10T18:00");
        assert_eq!(times[0].1, "2026-12-10T18:20");
        assert_eq!(times[1].0, "2026-12-10T18:20");
        assert_eq!(times[0].2, "Review Physics: C1");
        // Exam today: everything today. Past exam: nothing.
        assert_eq!(plan_blocks(&ch, d("2026-12-10"), d("2026-12-10")).len(), 4);
        assert!(plan_blocks(&ch, d("2026-12-01"), d("2026-12-10")).is_empty());
        assert_eq!(
            split_chapters("Ch 1, Ch 2;\n- Ch 3"),
            ["Ch 1", "Ch 2", "Ch 3"]
        );
    }

    fn knuth() -> Citation {
        Citation {
            authors: vec!["Donald E. Knuth".into()],
            title: "The Art of Computer Programming".into(),
            year: "1968".into(),
            publisher: "Addison-Wesley".into(),
            isbn: "9780201896831".into(),
        }
    }

    #[test]
    fn citations_are_formatted() {
        assert_eq!(
            apa(&knuth()),
            "Knuth, D. E. (1968). The Art of Computer Programming. Addison-Wesley."
        );
        assert_eq!(
            ieee(&knuth()),
            "D. E. Knuth, The Art of Computer Programming. Addison-Wesley, 1968."
        );
        let b = bibtex(&knuth());
        assert!(b.starts_with("@book{knuth1968computer,"), "{b}");
        assert!(b.contains("author = {Knuth, Donald E.}"));
        assert!(b.contains("isbn = {9780201896831}"));
        assert!(b.ends_with("\n}"));
        let two = Citation {
            authors: vec!["Ada Lovelace".into(), "Charles Babbage".into()],
            title: "Notes".into(),
            ..Default::default()
        };
        assert_eq!(apa(&two), "Lovelace, A., & Babbage, C. (n.d.). Notes.");
        assert_eq!(ieee(&two), "A. Lovelace and C. Babbage, Notes.");
        assert!(bibtex(&Citation {
            title: "A & B".into(),
            ..Default::default()
        })
        .contains("A \\& B"));
    }

    #[test]
    fn isbn_checksums_and_input_parsing() {
        assert!(isbn13_valid("978-0-201-89683-1"));
        assert!(!isbn13_valid("978-0-201-89683-2"));
        assert!(isbn10_valid("0-306-40615-2"));
        assert!(isbn10_valid("080442957X"));
        assert!(!isbn10_valid("0306406153"));
        assert!(isbn_valid("9780306406157"));
        assert!(!isbn_valid("12345"));
        assert_eq!(
            extract_isbn("ISBN: 978-0-306-40615-7 printed").as_deref(),
            Some("9780306406157")
        );
        assert_eq!(extract_isbn("no digits here"), None);
        assert_eq!(
            parse_cite_input("978-0-306-40615-7"),
            Some(CiteInput::Isbn("9780306406157".into()))
        );
        match parse_cite_input("Clean Code | Robert C. Martin | 2008 | Prentice Hall") {
            Some(CiteInput::Fields(c)) => {
                assert_eq!(
                    (c.title.as_str(), c.year.as_str(), c.publisher.as_str()),
                    ("Clean Code", "2008", "Prentice Hall")
                );
                assert_eq!(c.authors, ["Robert C. Martin"]);
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(parse_cite_input("  "), None);
        let (c, keys) = parse_openlibrary(r#"{"title":"Dune","publishers":["Ace"],"publish_date":"June 1, 1990","authors":[{"key":"/authors/OL1A"}]}"#, "9780441172719").unwrap();
        assert_eq!(
            (c.title.as_str(), c.year.as_str(), c.publisher.as_str()),
            ("Dune", "1990", "Ace")
        );
        assert_eq!(keys, ["/authors/OL1A"]);
        assert!(parse_openlibrary("not json", "x").is_none());
    }

    #[test]
    fn the_balance_tracker_pauses_when_you_walk_away() {
        let mut t = BalanceTracker::default();
        assert!(!t.tick(60.0, "2026-W50"), "no subject running");
        t.start("Math");
        assert!(t.tick(120.0, "2026-W50"), "radar unknown counts as present");
        t.set_present(false);
        assert!(!t.tick(600.0, "2026-W50"));
        t.set_present(true);
        assert!(t.tick(60.0, "2026-W50"));
        t.start("Chemistry");
        t.tick(300.0, "2026-W50");
        t.stop();
        assert!(!t.tick(60.0, "2026-W50"));
        let m = t.minutes("2026-W50");
        assert_eq!(m[0], ("Math".to_string(), 3));
        assert_eq!(m[1], ("Physics".to_string(), 0));
        assert_eq!(m.last().unwrap(), &("Chemistry".to_string(), 5));
        assert_eq!(t.minutes("2026-W49")[0].1, 0);
        assert_eq!(iso_week_key(d("2026-12-09")), "2026-W50");
    }

    #[test]
    fn the_drill_scores_with_knob_keys_and_a_two_minute_clock() {
        let mut dr = Drill::new(7, &[], &[]);
        assert!(dr.qs.len() >= 40);
        assert_eq!(dr.remaining_s, 120);
        // Knob moves the highlight, wraps in both directions.
        dr.knob(1);
        assert_eq!(dr.sel, 1);
        dr.knob(-2);
        assert_eq!(dr.sel, 3);
        // Pick the right one with the knob.
        dr.sel = 0;
        let want = dr.current().unwrap().correct;
        dr.knob(want as i32);
        assert_eq!(dr.pick(), Some(true));
        assert_eq!((dr.right, dr.answered, dr.sel), (1, 1, 0));
        // A wrong digit.
        let correct = dr.current().unwrap().correct;
        let wrong = (correct + 1) % 4 + 1;
        assert_eq!(dr.digit(wrong), Some(false));
        assert_eq!(dr.score(), "1 / 2");
        assert_eq!(dr.missed.len(), 1);
        assert_eq!(dr.digit(9), None);
        // The right digit.
        let c = dr.current().unwrap().correct + 1;
        assert_eq!(dr.digit(c), Some(true));
        // The clock.
        dr.tick(60);
        assert!(!dr.finished());
        dr.tick(59);
        assert_eq!(dr.remaining_s, 1);
        dr.tick(5);
        assert!(dr.finished());
        assert_eq!(dr.pick(), None);
        for q in &dr.qs {
            assert!(q.correct < q.options.len());
        }
    }

    #[test]
    fn saved_words_are_slipped_into_the_drill() {
        let words = vec![("Haus".to_string(), "house".to_string())];
        let pool: Vec<String> = ["house", "tree", "dog", "river"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let dr = Drill::new(3, &words, &pool);
        let q = dr
            .qs
            .iter()
            .find(|q| q.q.contains("Haus"))
            .expect("vocab question");
        assert_eq!(q.options[q.correct], "house");
        assert_eq!(dr.qs.len(), DRILL_BANK.len() + 1);
        // Too few other words for wrong options: no vocab question, drill still works.
        assert_eq!(Drill::new(3, &words, &pool[..2]).qs.len(), DRILL_BANK.len());
    }

    #[test]
    fn the_speed_reader_chunks_clamps_and_steps() {
        let c = chunk_text("The quick brown fox jumps over the lazy dog. Done, really.");
        assert_eq!(
            c,
            [
                "The quick brown",
                "fox jumps over",
                "the lazy dog.",
                "Done,",
                "really."
            ]
        );
        assert_eq!(clamp_wpm(50), 200);
        assert_eq!(clamp_wpm(9000), 600);
        assert_eq!(clamp_wpm(320), 320);
        let mut r = Rsvp::new("one two three four five six", 320);
        assert_eq!(r.score(), "320 WPM");
        r.knob(1);
        assert_eq!(r.wpm, 340);
        r.knob(-2);
        assert_eq!(r.wpm, 300);
        for _ in 0..50 {
            r.knob(-1);
        }
        assert_eq!(r.wpm, 200);
        for _ in 0..100 {
            r.knob(1);
        }
        assert_eq!(r.wpm, 600);
        assert_eq!(Rsvp::new("x", 5).wpm, 200);
        // 3 words at 300 WPM = 600 ms.
        r.wpm = 300;
        assert_eq!(r.delay_ms(), 600);
        assert_eq!(r.current(), "one two three");
        assert!(r.advance());
        assert!(!r.advance());
        assert!(r.finished());
        assert_eq!(r.progress(), 1.0);
    }

    #[test]
    fn cloze_questions_are_built_from_the_text() {
        let text = "Photosynthesis converts light energy into chemical energy. The process happens inside the chloroplasts of plant cells. Nothing here.";
        let q = cloze_questions(text, 2);
        assert_eq!(q.len(), 2);
        assert!(q[0].0.contains("_____"));
        assert!(!q[0].0.contains(&q[0].1));
        assert!(text.contains(&q[0].1));
        assert!(cloze_questions("short.", 2).is_empty());
        assert!(loosely_matches("chloroplasts", "Chloroplast"));
        assert!(!loosely_matches("chloroplasts", "mitochondria"));
        assert!(!loosely_matches("x", ""));
    }

    #[test]
    fn mock_exam_json_parses_and_grades() {
        let ans = "Here you go:\n```json\n{\"title\":\"Circuits\",\"questions\":[\
            {\"level\":4,\"q\":\"Hard?\",\"options\":[\"a\",\"b\",\"c\",\"d\"],\"correct\":\"C\",\"explanation\":\"because\"},\
            {\"level\":1,\"q\":\"Easy?\",\"options\":[\"a\",\"b\"],\"correct\":0,\"explanation\":[\"step 1\",\"step 2\"]},\
            {\"level\":2,\"q\":\"Broken\",\"options\":[\"a\"],\"correct\":0},\
            {\"level\":2,\"q\":\"Bad index\",\"options\":[\"a\",\"b\"],\"correct\":7}]}\n```";
        let (title, qs) = parse_mock(ans).unwrap();
        assert_eq!(title, "Circuits");
        assert_eq!(qs.len(), 2);
        assert_eq!(qs[0].q, "Easy?");
        assert_eq!(qs[1].correct, 2);
        assert_eq!(qs[0].explanation, "step 1\nstep 2");
        assert_eq!(grade_mock(&qs, &[Some(0), Some(1)]), (1, 2));
        assert_eq!(grade_mock(&qs, &[Some(0), Some(2)]), (2, 2));
        assert_eq!(grade_mock(&qs, &[None, None]), (0, 2));
        assert!(parse_mock("no json").is_none());
        assert!(parse_mock("{\"questions\":[]}").is_none());
        assert!(parse_mock("{\"questions\":\"x\"}").is_none());
    }

    #[test]
    fn mistake_categories_are_parsed() {
        let m = parse_mistake("{\"subject\":\"Math\",\"category\":\"chain rule missed\",\"problem\":\"d/dx sin(x^2)\",\"tip\":\"multiply by the inner derivative\"}", "2026-12-09").unwrap();
        assert_eq!(
            (m.subject.as_str(), m.category.as_str()),
            ("Math", "chain rule missed")
        );
        assert_eq!(
            m.line(),
            "2026-12-09 Math: chain rule missed — d/dx sin(x^2)"
        );
        assert!(parse_mistake("{\"subject\":\"Math\"}", "x").is_none());
        assert!(parse_mistake("sorry, cannot read", "x").is_none());
        assert_eq!(
            parse_mistake("{\"category\":\"sign error\"}", "x")
                .unwrap()
                .subject,
            "Other"
        );
    }

    #[test]
    fn the_recap_picks_five_with_todays_misses_first() {
        let f = |date: &str, kind: &str, text: &str| Fact {
            date: date.into(),
            subject: "Physics".into(),
            text: text.into(),
            kind: kind.into(),
        };
        let facts = vec![
            f("2026-12-08", "exam", "old hint"),
            f("2026-12-09", "formula", "U = R I"),
            f("2026-12-09", "exam", "Kirchhoff loop rule"),
            f("2026-12-09", "miss", "Sign error in loop"),
            f("2026-12-09", "formula", "u = r i"),
            f("2026-12-09", "note", "Capacitors store charge"),
            f("2026-12-09", "formula", "P = U I"),
            f("2026-12-01", "formula", "very old"),
        ];
        let r = pick_recap(&facts, "2026-12-09", 5);
        assert_eq!(r.len(), 5);
        assert_eq!(r[0].text, "Sign error in loop");
        assert_eq!(r[1].text, "Kirchhoff loop rule");
        assert_eq!(
            r.iter()
                .filter(|x| x.text.to_lowercase() == "u = r i")
                .count(),
            1,
            "duplicates removed"
        );
        assert!(!r.iter().any(|x| x.text == "very old"));
        assert_eq!(pick_recap(&facts[..2], "2026-12-09", 5).len(), 2);
        assert!(pick_recap(&[], "x", 5).is_empty());
        assert_eq!(polished_facts("{\"facts\":[\"a\",\"b\"]}", &r), ["a", "b"]);
        assert_eq!(polished_facts("garbage", &r).len(), 5);
        let notes = facts_from_note(
            "Physics",
            "2026-12-09",
            "> 🔥 Remember this\n$$E=mc^2$$\nplain",
        );
        assert_eq!(notes.len(), 2);
        assert_eq!(notes[0].kind, "exam");
    }

    #[test]
    fn word_lookups_are_detected_in_four_languages() {
        let w = |t: &str| detect_lookup(t).map(|l| (l.word, l.qlang));
        assert_eq!(
            w("What does ubiquitous mean?"),
            Some(("ubiquitous".into(), "en"))
        );
        assert_eq!(
            w("what is the meaning of \"Zeitgeist\""),
            Some(("Zeitgeist".into(), "en"))
        );
        assert_eq!(w("define entropy"), Some(("entropy".into(), "en")));
        assert_eq!(
            w("Was heißt Schmetterling?"),
            Some(("Schmetterling".into(), "de"))
        );
        assert_eq!(w("was bedeutet Fernweh"), Some(("Fernweh".into(), "de")));
        assert_eq!(w("Co znamená vlk?"), Some(("vlk".into(), "cs")));
        assert_eq!(
            w("¿Qué significa madrugada?"[2..].trim_end_matches('?')),
            Some(("madrugada".into(), "es"))
        );
        assert_eq!(w("qué significa mariposa"), Some(("mariposa".into(), "es")));
        assert_eq!(w("explain Kirchhoff's laws"), None);
        assert_eq!(w("what does this long sentence of many words mean"), None);
        assert_eq!(w("what does  mean"), None);
        assert_eq!(guess_lang("Mädchen", "en"), "de");
        assert_eq!(guess_lang("ještě", "en"), "cs");
        assert_eq!(guess_lang("niño", "en"), "es");
        assert_eq!(guess_lang("table", "en"), "en");
    }

    #[test]
    fn pick_three_takes_the_least_seen_words() {
        let w = |word: &str, seen: u32, added: &str| Word {
            word: word.into(),
            lang: "en".into(),
            meaning: "m".into(),
            seen,
            added: added.into(),
        };
        let words = vec![
            w("a", 5, "2026-01-01"),
            w("b", 0, "2026-02-01"),
            w("c", 2, "2026-01-01"),
            w("d", 0, "2026-01-15"),
            w("e", 1, "2026-01-01"),
        ];
        let p = pick_quiz_words(&words, 3);
        assert_eq!(p, vec![3, 1, 4]);
        assert_eq!(pick_quiz_words(&words[..2], 3).len(), 2);
        assert!(pick_quiz_words(&[], 3).is_empty());
    }

    #[test]
    fn the_store_round_trips_and_dedupes_words() {
        let dir = std::env::temp_dir().join(format!("homepot-hubstore-{}", std::process::id()));
        let path = dir.join("hub.json");
        let mut s = Store::default();
        assert!(s.add_word("Haus", "de", "house", "2026-12-09"));
        assert!(!s.add_word("haus", "de", "house", "2026-12-09"));
        s.balance.start("Math");
        s.balance.tick(90.0, "2026-W50");
        s.save(&path);
        let back = Store::load(&path);
        assert_eq!(back.vocab.len(), 1);
        assert_eq!(back.balance.minutes("2026-W50")[0].1, 1);
        assert!(back.balance.running.is_none());
        assert_eq!(Store::load(&dir.join("missing.json")).vocab.len(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_short_spoken_version_cuts_at_a_sentence() {
        let s = short_version(
            "First sentence here. Second one is longer and goes on and on.",
            30,
        );
        assert_eq!(s, "First sentence here.");
    }
}
