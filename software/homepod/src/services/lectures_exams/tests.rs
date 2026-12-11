//! Tests of `lectures_exams`.

use super::*;

fn d(s: &str) -> NaiveDate {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
}

#[test]
fn exam_events_in_four_languages() {
    for s in [
        "Physics Exam",
        "Math test",
        "Quiz: vocab",
        "Klausur Mathe",
        "Prüfung Chemie",
        "Examen de historia",
        "Zkouška z fyziky",
        "Písemka z matiky",
        "midterm",
    ] {
        assert!(is_exam_event(s), "{s}");
    }
    for s in [
        "Contest night",
        "Latest news",
        "Dentist",
        "Football training",
        "Attestation",
    ] {
        assert!(!is_exam_event(s), "{s}");
    }
}

#[test]
fn exams_match_a_subject() {
    let known = vec![
        "Physics".to_string(),
        "Math".to_string(),
        "German".to_string(),
    ];
    assert_eq!(
        match_subject("Physics Exam", "", &known),
        Some("Physics".into())
    );
    assert_eq!(
        match_subject("Písemka z fyziky", "", &known),
        Some("Physics".into()),
        "alias in Czech"
    );
    assert_eq!(
        match_subject("Klausur Mathe", "", &known),
        Some("Math".into())
    );
    assert_eq!(
        match_subject("Test", "Kapitel 3: Deutsch", &known),
        Some("German".into()),
        "from the notes of the event"
    );
    assert_eq!(
        match_subject("Biologie Test", "", &known),
        Some("Biology".into()),
        "known subject missing: canonical name"
    );
    assert_eq!(match_subject("Dentist", "", &known), None);
    assert_eq!(
        match_subject("Math test", "also physics", &known),
        Some("Math".into()),
        "the title wins"
    );
}

#[test]
fn prep_stages_fire_once_each() {
    let mut done = Vec::new();
    assert_eq!(prep_stage(10, &done), 0);
    assert_eq!(prep_stage(7, &done), 7);
    mark_done(&mut done, 7);
    assert_eq!(prep_stage(7, &done), 0);
    assert_eq!(prep_stage(5, &done), 0);
    assert_eq!(prep_stage(3, &done), 3);
    mark_done(&mut done, 3);
    assert_eq!(prep_stage(2, &done), 0);
    assert_eq!(prep_stage(1, &done), 1);
    mark_done(&mut done, 1);
    for day in [1, 0] {
        assert_eq!(prep_stage(day, &done), 0);
    }
    assert_eq!(prep_stage(-1, &[]), 0);
    // Seen late: the nearest stage only, the distant ones are finished with it.
    let mut late = Vec::new();
    assert_eq!(prep_stage(2, &late), 3);
    mark_done(&mut late, 3);
    assert_eq!(prep_stage(2, &late), 0);
}

#[test]
fn advancing_over_the_days_fires_7_3_1_once() {
    let exams = vec![ExamRec {
        uid: "u1".into(),
        title: "Physics Exam".into(),
        subject: "Physics".into(),
        date: "2026-12-14".into(),
    }];
    let (mut done, mut due) = (BTreeMap::new(), BTreeMap::new());
    let mut fired = Vec::new();
    for day in 6..=14 {
        let today = d(&format!("2026-12-{day:02}"));
        fired.extend(advance_stages(&exams, &mut done, &mut due, today));
        fired.extend(advance_stages(&exams, &mut done, &mut due, today)); // a second poll the same day
    }
    assert_eq!(
        fired,
        [
            ("u1".to_string(), 7),
            ("u1".to_string(), 3),
            ("u1".to_string(), 1)
        ]
    );
    assert_eq!(due.get("u1"), Some(&1));
    // Gone from the calendar: forgotten.
    advance_stages(&[], &mut done, &mut due, d("2026-12-14"));
    assert!(done.is_empty() && due.is_empty());
}

#[test]
fn bundles_link_notes_and_have_the_label() {
    let note = |p: &str, subj: &str, date: &str| NoteBrief {
        path: p.into(),
        subject: subj.into(),
        date: date.into(),
        topic: "t".into(),
        exam_hints: 0,
    };
    let notes = vec![
        note("Physics/a.md", "Physics", "2026-12-01"),
        note("Physics/b.md", "Physics", "2026-12-03"),
        note("Physics/c.md", "Physics", "2026-12-05"),
        note("Physics/d.md", "Physics", "2026-12-08"),
        note("Math/e.md", "Math", "2026-12-02"),
        note("Physics/late.md", "Physics", "2026-12-20"),
    ];
    let exams = vec![
        ExamRec {
            uid: "u1".into(),
            title: "Physics Exam".into(),
            subject: "Physics".into(),
            date: "2026-12-14".into(),
        },
        ExamRec {
            uid: "old".into(),
            title: "Old".into(),
            subject: "Math".into(),
            date: "2026-12-01".into(),
        },
    ];
    let b = build_bundles(
        &exams,
        &notes,
        &BTreeMap::from([("u1".to_string(), 3u8)]),
        d("2026-12-09"),
    );
    assert_eq!(b.len(), 1);
    assert_eq!(b[0].label, "Physics Exam in 5 days — 4 classes linked");
    assert_eq!((b[0].days_left, b[0].lectures, b[0].prep_stage), (5, 4, 3));
    assert_eq!(
        bundle_label("Math", 1, 1),
        "Math Exam in 1 day — 1 class linked"
    );
    assert_eq!(
        bundle_label("Math", 0, 0),
        "Math Exam today — 0 classes linked"
    );
}

#[test]
fn exams_are_merged_with_the_remembered_ones() {
    let e = |uid: &str, date: &str| ExamRec {
        uid: uid.into(),
        date: date.into(),
        ..Default::default()
    };
    let m = merge_exams(
        &[
            e("far", "2026-12-30"),
            e("same", "2026-12-12"),
            e("past", "2026-12-01"),
        ],
        vec![e("same", "2026-12-13"), e("new", "2026-12-10")],
        d("2026-12-09"),
    );
    assert_eq!(
        m.iter()
            .map(|x| (x.uid.as_str(), x.date.as_str()))
            .collect::<Vec<_>>(),
        [
            ("new", "2026-12-10"),
            ("same", "2026-12-13"),
            ("far", "2026-12-30")
        ]
    );
}

#[test]
fn prep_pack_bundles_everything() {
    let n = NoteBrief {
        path: "Physics/a.md".into(),
        topic: "Kirchhoff".into(),
        date: "2026-12-01".into(),
        ..Default::default()
    };
    let md = prep_pack_markdown(
        "Physics Exam",
        "Physics",
        "2026-12-14",
        3,
        3,
        &[(n, String::new())],
        &["Loop rule".into()],
        &["\\sum I = 0".into()],
        &["Mixed up signs".into()],
    );
    for part in [
        "Prep pack: Physics Exam",
        "Likely on the Exam",
        "Loop rule",
        "$$\\sum I = 0$$",
        "Mistake Journal",
        "Mixed up signs",
        "Kirchhoff",
        "Mock Exam",
    ] {
        assert!(md.contains(part), "{part}");
    }
    assert_eq!(
        dedup([
            "Loop rule".to_string(),
            "loop  rule!".into(),
            "".into(),
            "Other".into()
        ]),
        ["Loop rule", "Other"]
    );
    assert!(cheat_fallback("t", "s", &["h".into()], &["f".into()]).contains("$$f$$"));
    assert!(
        cheat_prompt("t", "s", &["sum".into()], &["h".into()], &["f".into()])
            .contains("CLASS SUMMARIES")
    );
}
