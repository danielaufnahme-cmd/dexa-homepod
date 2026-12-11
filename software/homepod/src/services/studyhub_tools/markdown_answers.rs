//! Markdown to Hub blocks, tolerant parsing of model answers and the model prompts of the study tools.

use super::*;

pub(super) fn clean_inline(s: &str) -> String {
    s.replace("**", "").replace('`', "").trim().to_owned()
}

pub(super) fn is_separator_row(cells: &[String]) -> bool {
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

pub(super) fn str_field(v: &Value, key: &str) -> String {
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
