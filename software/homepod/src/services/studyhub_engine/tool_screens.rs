//! Screens of the chat-style tools (Feynman, Socratic, essay, reader, algorithm drill), the mock exam and the speed reader.

use super::screens::{base, options_blocks};
use super::*;

pub(super) fn chat_screen(tool: &str, c: &ChatS) -> HubScreen {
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

pub(super) fn mock_screen(m: &MockS, env: &Env) -> HubScreen {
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

pub(super) fn rsvp_screen(r: &RsvpS) -> HubScreen {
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
