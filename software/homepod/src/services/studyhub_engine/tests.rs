//! Tests of the Study Hub engine: opening tools, steps, results and rendering.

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
        all.extend(on_result(
            &mut s,
            &mut store,
            &e,
            Job::Ask,
            ok("{\"answer\":\"Because of the loop direction.\",\"follow_ups\":[\"And then?\"]}"),
        ));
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
