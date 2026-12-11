//! Renders a session as a Hub screen.

use super::tool_screens::{chat_screen, mock_screen, rsvp_screen};
use super::*;

pub(super) fn base(tool: &str, title: &str) -> HubScreen {
    HubScreen {
        open: true,
        tool: tool.into(),
        title: title.into(),
        progress: -1.0,
        ..Default::default()
    }
}

pub(super) fn options_blocks(opts: &[String], sel: usize) -> Vec<HubBlock> {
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

pub(super) fn subject_chips(env: &Env, prefix: &str) -> Vec<HubChip> {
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
