//! Results of asynchronous work (assistant answers, citations) fed back into a session.

use super::*;

pub(super) fn fail_block(why: &str) -> HubBlock {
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
            Ok((text, _)) => match crate::services::study::parse_deck_answer(&text) {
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
        (Job::Comprehension, Kind::Rsvp(r))
            if r.phase == 2 && r.qi == 0 && !r.answered => {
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
