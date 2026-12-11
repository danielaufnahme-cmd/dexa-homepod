//! Ask Dexa and exam-material text: the grounded system prompt, the class-context prompt, material and mistakes text.

use crate::services::lectures;
use crate::services::lectures::BundleMaterial;
use crate::services::schooltypes::ClassContext;
use crate::services::studyhub_tools::*;

pub(super) const GROUNDED_SYSTEM: &str = "Answer the student's question ONLY from the note excerpts below. Name the note (subject and date) you used. \
If the excerpts do not contain the answer, say so in one line. Be short. Reply with ONE JSON object only: {\"answer\": \"<markdown>\"}.";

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

pub(super) fn flat_excerpt(md: &str, max: usize) -> String {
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
