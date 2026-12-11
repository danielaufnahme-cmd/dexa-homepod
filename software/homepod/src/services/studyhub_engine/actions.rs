//! User actions: one `step` of a session per tap, answer or key.

use super::*;

pub(super) fn toast(t: &str) -> Effect {
    Effect::Toast(t.to_owned())
}

pub(super) fn chat_user(c: &ChatS, extra: &str) -> String {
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
                    Some(m) => fx.push(Effect::Pin { name: format!("{}.md", crate::services::study::slugify(&format!("formulas {title}"))), md: m }),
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

pub(super) fn mock_pick(
    m: &mut MockS,
    choice: usize,
    store: &mut Store,
    env: &Env,
    fx: &mut Vec<Effect>,
) {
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
