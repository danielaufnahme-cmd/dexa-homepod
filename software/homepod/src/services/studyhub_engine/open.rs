//! Opening a study tool: builds its starting session from the store.

use super::*;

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
