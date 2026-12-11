//! Tests of the study tools: answers, exams, citations, drills and the store.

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
            "heading", "text", "text", "formula", "formula", "exam", "confused", "callout", "row",
            "row", "formula"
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
    let dir = std::env::temp_dir().join(format!("homepod-hubstore-{}", std::process::id()));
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
