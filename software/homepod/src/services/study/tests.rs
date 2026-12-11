//! Tests of `study`.

use super::*;
use chrono::TimeZone;

fn temp(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("homepod-study-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn card(id: u64, correct: u32, miss: u32, due: Option<DateTime<Local>>) -> Card {
    Card {
        id,
        question: format!("q{id}"),
        answer: format!("a{id}"),
        correct_count: correct,
        miss_count: miss,
        ease: 2.5,
        interval_days: 0.0,
        next_due: due,
    }
}

#[test]
fn missed_and_due_cards_come_first() {
    let now = Local
        .with_ymd_and_hms(2026, 12, 8, 10, 0, 0)
        .earliest()
        .unwrap();
    let ago = |h| Some(now - chrono::Duration::hours(h));
    let ahead = |h| Some(now + chrono::Duration::hours(h));
    let deck = Deck {
        slug: "t".into(),
        title: "T".into(),
        language: "English".into(),
        created: String::new(),
        cards: vec![
            card(1, 5, 0, ahead(48)), // learned, not due
            card(2, 0, 0, None),      // new
            card(3, 2, 0, ago(1)),    // due, never missed
            card(4, 0, 3, ago(2)),    // due, missed a lot
            card(5, 2, 3, ago(30)),   // due, missed but also known
            card(6, 4, 0, ago(20)),   // due for longer than #3
            card(7, 1, 2, ahead(1)),  // missed, but answered right since: not due
        ],
    };
    assert_eq!(quiz_order(&deck, now), vec![4, 5, 6, 3, 2, 7, 1]);
}

#[test]
fn scoring_moves_ease_interval_and_due_date() {
    let now = Local
        .with_ymd_and_hms(2026, 12, 8, 10, 0, 0)
        .earliest()
        .unwrap();
    let mut c = card(1, 0, 0, None);

    apply_grade(&mut c, Grade::Correct, now);
    assert_eq!((c.correct_count, c.miss_count), (1, 0));
    assert_eq!(c.interval_days, 1.0);
    assert!((c.ease - 2.6).abs() < 1e-5);
    assert_eq!(c.next_due, Some(now + chrono::Duration::days(1)));

    apply_grade(&mut c, Grade::Correct, now);
    assert!(
        (c.interval_days - 2.6).abs() < 1e-5,
        "the second interval is the first times the ease"
    );
    assert!(c.next_due.unwrap() > now + chrono::Duration::days(2));

    apply_grade(&mut c, Grade::Wrong, now);
    assert_eq!((c.correct_count, c.miss_count), (2, 1));
    assert_eq!(c.interval_days, 0.0);
    assert!((c.ease - 2.5).abs() < 1e-5);
    assert_eq!(
        c.next_due,
        Some(now + chrono::Duration::minutes(1)),
        "a missed card is due right away"
    );

    apply_grade(&mut c, Grade::Partial, now);
    assert_eq!(
        (c.correct_count, c.miss_count),
        (2, 1),
        "half right is neither"
    );
    assert_eq!(c.next_due, Some(now + chrono::Duration::minutes(10)));

    for _ in 0..20 {
        apply_grade(&mut c, Grade::Wrong, now);
    }
    assert!((c.ease - 1.3).abs() < 1e-5, "ease has a floor");
    for _ in 0..40 {
        apply_grade(&mut c, Grade::Correct, now);
    }
    assert!(
        (c.ease - 3.0).abs() < 1e-5 && c.interval_days <= 365.0,
        "and a ceiling"
    );

    assert_eq!(
        grade_locally("Paris", "I think it is Paris"),
        Grade::Correct
    );
    assert_eq!(
        grade_locally("Paris, France", "paris I guess"),
        Grade::Partial
    );
    assert_eq!(grade_locally("Paris", "London"), Grade::Wrong);
    assert_eq!(grade_locally("1848", "in 1848"), Grade::Correct);
    assert_eq!(
        parse_grade_answer("```json\n{\"grade\":\"partial\",\"feedback\":\"Fast richtig.\"}\n```"),
        Some((Grade::Partial, "Fast richtig.".into()))
    );
    assert_eq!(parse_grade_answer("great job"), None);
}

#[test]
fn decks_are_parsed_saved_edited_and_removed() {
    let dir = temp("decks");
    let svc = StudyService::new_in(Bus::new(), &dir);
    let answer = "```json\n{\"title\":\"Španělská slovíčka\",\"language\":\"Czech\",\"cards\":[\
        {\"question\":\"pes\",\"answer\":\"el perro\"},{\"question\":\"\",\"answer\":\"x\"},{\"question\":\"kočka\",\"answer\":\"el gato\"}]}\n```";
    let (title, language, cards) = parse_deck_answer(answer).unwrap();
    assert_eq!(
        (title.as_str(), language.as_str(), cards.len()),
        ("Španělská slovíčka", "Czech", 2)
    );
    assert!(parse_deck_answer("{\"title\":\"\",\"cards\":[]}").is_err());
    assert!(parse_deck_answer("I see a cat.").is_err());

    let deck = svc.create(&title, &language, &cards).unwrap();
    assert_eq!(deck.slug, "spanelska-slovicka");
    assert!(dir.join("study/decks/spanelska-slovicka.json").is_file());
    assert_eq!(
        svc.create(&title, &language, &cards).unwrap().slug,
        "spanelska-slovicka-2"
    );
    assert_eq!(
        svc.find("španělská slovíčka").unwrap().slug,
        "spanelska-slovicka"
    );
    assert_eq!(svc.find("slovicka").map(|d| d.title), Some(title.clone()));
    assert!(svc.find("biology").is_none());
    assert!(svc.deck("../../etc/passwd").is_none());
    assert!(!is_safe_slug("../x") && !is_safe_slug("") && is_safe_slug("spanish-1"));

    // Editing keeps the numbers of cards that stay, adds new ones and drops the rest.
    svc.start("spanelska-slovicka", Local::now()).unwrap();
    svc.record(Grade::Wrong, "", Local::now()).unwrap();
    let edited = svc
        .update(
            "spanelska-slovicka",
            Some("Spanish"),
            None,
            Some(&[
                (Some(1), "pes".into(), "perro".into()),
                (None, "dům".into(), "la casa".into()),
            ]),
        )
        .unwrap()
        .unwrap();
    assert_eq!(edited.title, "Spanish");
    assert_eq!(
        edited
            .cards
            .iter()
            .map(|c| (c.id, c.answer.as_str(), c.miss_count))
            .collect::<Vec<_>>(),
        vec![(1, "perro", 1), (3, "la casa", 0)]
    );
    assert!(svc.delete_card("spanelska-slovicka", 3).unwrap());
    assert!(!svc.delete_card("spanelska-slovicka", 3).unwrap());

    assert!(svc.delete("spanelska-slovicka").unwrap());
    assert!(!svc.is_active(), "deleting the deck ends its quiz");
    assert!(!svc.delete("spanelska-slovicka").unwrap());
    assert_eq!(svc.list().len(), 1);
    assert_eq!(
        std::fs::read_dir(dir.join("study/removed"))
            .unwrap()
            .count(),
        1,
        "a removed deck is kept aside"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_quiz_round_flips_cards_repeats_misses_and_ends() {
    let dir = temp("quiz");
    let bus = Bus::new();
    let mut events = bus.subscribe();
    let svc = StudyService::new_in(bus, &dir);
    let now = Local::now();
    svc.create(
        "Capitals",
        "English",
        &[
            ("France?".into(), "Paris".into()),
            ("Spain?".into(), "Madrid".into()),
        ],
    )
    .unwrap();
    assert!(svc.start("nothing", now).is_err());
    assert!(svc.record(Grade::Correct, "", now).is_err(), "no quiz yet");

    let (title, first) = svc.start("capitals", now).unwrap();
    assert_eq!((title.as_str(), first.as_str()), ("Capitals", "France?"));
    assert_eq!(svc.current(), Some(("France?".into(), "Paris".into())));

    // Wrong: flipped, and the card is queued once more.
    let r = svc.record(Grade::Wrong, "Not quite.", now).unwrap();
    assert_eq!(
        (
            r.expected.as_str(),
            r.next_question.as_deref(),
            r.correct,
            r.asked
        ),
        ("Paris", Some("Spain?"), 0, 1)
    );
    assert!(
        svc.current().is_none(),
        "a flipped card takes no second answer"
    );
    assert!(svc.record(Grade::Correct, "", now).is_err());

    assert_eq!(svc.next().as_deref(), Some("Spain?"));
    assert_eq!(
        svc.record(Grade::Correct, "", now)
            .unwrap()
            .next_question
            .as_deref(),
        Some("France?")
    );
    assert_eq!(svc.next().as_deref(), Some("France?"));
    let r = svc.record(Grade::Wrong, "", now).unwrap();
    assert_eq!(
        (r.next_question, r.correct, r.asked),
        (None, 1, 3),
        "a card repeats only once per round"
    );
    assert_eq!(svc.next(), None);
    assert!(!svc.is_active());

    let deck = svc.deck("capitals").unwrap();
    assert_eq!(
        (deck.cards[0].miss_count, deck.cards[1].correct_count),
        (2, 1)
    );
    // The missed card leads the next round.
    assert_eq!(quiz_order(&deck, now + chrono::Duration::minutes(5))[0], 1);

    let mut views = Vec::new();
    let mut closed = false;
    while let Ok(ev) = events.try_recv() {
        match ev {
            Event::StudyCard(Some(v)) => views.push(v),
            Event::StudyCard(None) => closed = true,
            _ => {}
        }
    }
    assert!(closed);
    assert_eq!(
        (
            views[0].question.as_str(),
            views[0].revealed,
            views[0].position,
            views[0].total
        ),
        ("France?", false, 1, 2)
    );
    assert_eq!(
        (
            views[1].revealed,
            views[1].grade.as_str(),
            views[1].feedback.as_str(),
            views[1].total
        ),
        (true, "wrong", "Not quite.", 3)
    );
    let _ = std::fs::remove_dir_all(&dir);
}
