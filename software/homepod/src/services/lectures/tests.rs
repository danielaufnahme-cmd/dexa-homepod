//! Tests of lecture recording, transcription, notes and calendar proposals.

use super::*;

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("homepod-lec-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn svc_in(dir: &Path, toml: &str) -> LectureService {
    LectureService::new_in(Bus::new(), &Config::from_toml_str(toml).unwrap(), dir)
}

/// Writes a finished note the way `finalize` does (without the model).
fn save_note(
    svc: &LectureService,
    subject: &str,
    date: &str,
    topic: &str,
    hints: &[&str],
    formulas: &[&str],
    body: &str,
) -> String {
    let c = Cornell {
        topic: topic.into(),
        subject: subject.into(),
        date: date.into(),
        summary: format!("About {topic}."),
        notes: vec![Section {
            heading: topic.into(),
            t_s: Some(0),
            points: vec![body.into()],
            images: Vec::new(),
        }],
        exam_hints: hints.iter().map(|s| s.to_string()).collect(),
        formulas: formulas.iter().map(|s| s.to_string()).collect(),
        ..Default::default()
    };
    let dir = svc.study_dir.join(subject);
    std::fs::create_dir_all(&dir).unwrap();
    let name = format!("{date}_{}", nt::slugify(topic, 40));
    std::fs::write(dir.join(format!("{name}.md")), nt::cornell_markdown(&c)).unwrap();
    std::fs::write(
        dir.join(format!("{name}.json")),
        serde_json::to_vec(&c).unwrap(),
    )
    .unwrap();
    format!("{subject}/{name}.md")
}

fn start_live(svc: &LectureService, subject: &str, texts: &[&str]) {
    *svc.live.lock().unwrap() = Some(Live {
        id: "live1".into(),
        subject: subject.into(),
        started: Instant::now(),
        markers: Vec::new(),
        texts: texts.iter().map(|s| s.to_string()).collect(),
        stop: Arc::new(AtomicBool::new(false)),
    });
}

#[test]
fn config_reads_its_sections() {
    let svc = svc_in(&temp("cfg"), "[lectures]\nchunk_seconds = 99\n[school.timetable]\nmon = [\"08:00-08:45 Math\"]\n[school]\nallow_sound = true\n");
    assert_eq!(svc.cfg.chunk_s(), 60);
    assert_eq!(svc.slots.len(), 1);
    assert_eq!(LecturesConfig::default().chunk_s(), 50);
    assert_eq!(svc_in(&temp("cfg2"), "").slots.len(), 0);
}

#[test]
fn marker_is_ignored_when_not_recording() {
    let svc = svc_in(&temp("marker"), "");
    assert_eq!(svc.add_marker(), None);
    assert_eq!(svc.view().markers, 0);
    assert!(!svc.view().recording);
    start_live(&svc, "Physics", &[]);
    assert!(svc.add_marker().is_some());
    assert!(svc.add_marker().is_some());
    let v = svc.view();
    assert!(v.recording && v.markers == 2 && v.subject == "Physics");
    *svc.live.lock().unwrap() = None;
    assert_eq!(svc.add_marker(), None);
}

#[test]
fn startup_purge_removes_audio_of_finished_sessions() {
    let dir = temp("purge");
    let svc = svc_in(&dir, "");
    let note = save_note(&svc, "Physics", "2026-12-09", "Kirchhoff", &[], &[], "x");
    // A finished session that still has audio (crash between note and cleanup), and a running one.
    for (id, status, note) in [
        ("a-done", "stopped", note.as_str()),
        ("b-open", "stopped", ""),
    ] {
        let audio = svc.session_dir(id).join("audio");
        std::fs::create_dir_all(&audio).unwrap();
        std::fs::write(audio.join("chunk_0001.wav"), b"RIFF").unwrap();
        std::fs::write(audio.join("chunk_0001.dsp.wav"), b"RIFF").unwrap();
        svc.save_meta(&SessionMeta {
            id: id.into(),
            status: status.into(),
            note: note.into(),
            ..Default::default()
        })
        .unwrap();
    }
    assert_eq!(svc.purge_leftover_audio(), 2);
    assert!(!svc.session_dir("a-done").exists());
    assert_eq!(
        svc.pending_chunks("b-open").len(),
        1,
        "a class that is not finished keeps its chunks until they are transcribed"
    );
    // No audio file survives anywhere below a finished session.
    fn audio_count(p: &Path) -> usize {
        std::fs::read_dir(p)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| {
                if e.path().is_dir() {
                    audio_count(&e.path())
                } else {
                    nt::is_audio_file(&e.path()) as usize
                }
            })
            .sum()
    }
    assert_eq!(audio_count(&svc.session_dir("a-done")), 0);
}

#[test]
fn notes_listing_and_safe_paths() {
    let dir = temp("notes");
    let svc = svc_in(&dir, "");
    let a = save_note(
        &svc,
        "Physics",
        "2026-12-08",
        "Kirchhoff's laws",
        &["Loop rule"],
        &["\\sum I=0"],
        "Currents at a node sum to zero.",
    );
    save_note(
        &svc,
        "Math",
        "2026-12-09",
        "Integrals",
        &[],
        &[],
        "Antiderivatives.",
    );
    std::fs::write(svc.study_dir.join("Math/cheatsheet_x.md"), "# sheet").unwrap();
    let notes = svc.notes();
    assert_eq!(
        notes.iter().map(|n| n.topic.as_str()).collect::<Vec<_>>(),
        ["Integrals", "Kirchhoff's laws"]
    );
    assert_eq!(notes[1].exam_hints, 1);
    assert_eq!(svc.subjects(), ["Math", "Physics"]);
    assert!(svc
        .note_markdown(&a)
        .unwrap()
        .contains("Likely on the Exam"));
    for bad in [
        "../x.md",
        "Physics/../../etc/passwd",
        "/etc/passwd",
        "Physics/a.json",
        "Physics",
        ".hidden/a.md",
        "Physics/.a.md",
        "a\\b.md",
    ] {
        assert!(svc.note_markdown(bad).is_none(), "{bad}");
    }
}

#[test]
fn search_finds_the_kirchhoff_note() {
    let svc = svc_in(&temp("search"), "");
    save_note(
        &svc,
        "Physics",
        "2026-10-02",
        "Kirchhoff's laws",
        &[],
        &[],
        "Kirchhoff's junction law: the currents in a node sum to zero.",
    );
    save_note(
        &svc,
        "Physics",
        "2026-10-09",
        "Optics",
        &[],
        &[],
        "Lenses bend light.",
    );
    save_note(
        &svc,
        "Math",
        "2026-10-03",
        "Integrals",
        &[],
        &[],
        "The integral of x is x squared over two.",
    );
    let hits = svc.search("What did my physics teacher say about Kirchhoff's laws?", 5);
    assert_eq!(hits[0].note.topic, "Kirchhoff's laws");
    assert!(
        hits[0].snippet.contains("Kirchhoff"),
        "{:?}",
        hits[0].snippet
    );
    assert!(hits.iter().all(|h| h.score > 0));
    assert!(svc.search("mitochondria", 5).is_empty());
    assert!(svc.search("what did the", 5).is_empty());
    assert_eq!(svc.search("integral", 5)[0].note.subject, "Math");
}

#[test]
fn class_context_has_transcript_notes_and_exam_topics() {
    let svc = svc_in(&temp("ctx"), "");
    save_note(
        &svc,
        "Physics",
        "2026-12-01",
        "Kirchhoff's laws",
        &["Loop rule"],
        &[],
        "Currents in a node.",
    );
    save_note(
        &svc,
        "Physics",
        "2026-12-04",
        "RC circuits",
        &[],
        &[],
        "Charging a capacitor.",
    );
    save_note(&svc, "Math", "2026-12-04", "Integrals", &[], &[], "Area.");
    let exam_date = (chrono::Local::now() + chrono::Duration::days(5))
        .format("%Y-%m-%d")
        .to_string();
    svc.state.lock().unwrap().exams = vec![ExamRec {
        uid: "u1".into(),
        title: "Physics Exam".into(),
        subject: "Physics".into(),
        date: exam_date.clone(),
    }];
    let texts: Vec<String> = (1..=9)
        .map(|i| format!("chunk number {i} about the voltage"))
        .collect();
    start_live(
        &svc,
        "Physics",
        &texts.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    let ctx = svc.class_context("");
    assert!(ctx.live && ctx.subject == "Physics");
    assert_eq!(ctx.transcript.len(), 6, "the rolling window");
    assert!(
        ctx.transcript.last().unwrap().contains("number 9")
            && !ctx.transcript.iter().any(|t| t.contains("number 3"))
    );
    assert_eq!(ctx.notes.len(), 2);
    assert!(ctx.notes.iter().all(|n| !n.contains("Integrals")));
    assert!(
        ctx.exam_topics[0].contains(&exam_date)
            && ctx.exam_topics[0].contains("RC circuits")
            && ctx.exam_topics[0].contains("Kirchhoff")
    );

    let prompt = ask_prompt("Why is the current the same?", &ctx);
    for part in [
        "chunk number 9",
        "Kirchhoff's laws",
        "RC circuits",
        "Physics exam",
        "Live class transcript",
        "Recent notes of Physics",
        "Upcoming exam topics",
        "DATA",
        "Why is the current the same?",
    ] {
        assert!(prompt.contains(part), "{part}\n{prompt}");
    }
    assert!(prompt.find("chunk number 9").unwrap() < prompt.find("## Question").unwrap());

    // After class: the last subject, no transcript; a picked subject wins.
    *svc.live.lock().unwrap() = None;
    svc.state.lock().unwrap().last_subject = "Math".into();
    let after = svc.class_context("");
    assert!(
        !after.live
            && after.transcript.is_empty()
            && after.subject == "Math"
            && after.notes.len() == 1
    );
    assert_eq!(svc.class_context("fyzika").subject, "Physics");
    assert_eq!(ask_prompt("hi", &ClassContext::default()), "hi");
}

#[test]
fn bundles_and_material_follow_the_calendar() {
    let svc = svc_in(&temp("bundles"), "");
    for (d, t) in [
        ("2026-12-01", "A"),
        ("2026-12-02", "B"),
        ("2026-12-03", "C"),
        ("2026-12-04", "D"),
    ] {
        save_note(
            &svc,
            "Physics",
            d,
            t,
            &[&format!("hint {t}")],
            &[&format!("f_{t}")],
            "body",
        );
    }
    let date = (chrono::Local::now() + chrono::Duration::days(5))
        .format("%Y-%m-%d")
        .to_string();
    svc.state.lock().unwrap().exams = vec![ExamRec {
        uid: "u1".into(),
        title: "Physics Exam".into(),
        subject: "Physics".into(),
        date,
    }];
    // The notes are dated 2026-12; keep the test independent of today's date by checking the label shape.
    let b = svc.bundles();
    assert_eq!(b.len(), 1);
    assert_eq!(
        b[0].label,
        format!("Physics Exam in 5 days — {} classes linked", b[0].lectures)
    );
    assert_eq!(b[0].lectures, 4);
    let m = svc.bundle_material("u1").unwrap();
    assert_eq!(m.notes.len(), 4);
    assert_eq!(m.exam_hints.len(), 4);
    assert!(m.formulas.contains(&"f_C".to_string()));
    assert!(svc.bundle_material("nope").is_none());
    assert_eq!(svc.overview().bundles.len(), 1);
}

#[test]
fn a_lecture_link_from_the_pc_is_parsed() {
    assert_eq!(
        parse_pc_lecture("#lecture Physics https://youtu.be/abc"),
        Some(("https://youtu.be/abc".into(), "Physics".into()))
    );
    assert_eq!(
        parse_pc_lecture("https://youtu.be/abc #lecture"),
        Some(("https://youtu.be/abc".into(), String::new()))
    );
    assert_eq!(parse_pc_lecture("#lecture Math"), None);
    assert_eq!(parse_pc_lecture("watch https://youtu.be/abc"), None);
}

#[test]
fn proposals_ids_are_stable() {
    let a = nt::Announcement {
        kind: "test".into(),
        title: "Circuits test".into(),
        date: "2026-12-14".into(),
    };
    assert_eq!(proposal_id("Physics", &a), proposal_id("Physics", &a));
    assert_eq!(
        proposal_id("Physics", &a),
        "physics-circuits-test-2026-12-14"
    );
}

#[test]
fn photos_wait_in_the_inbox_or_join_a_session() {
    let dir = temp("photos");
    let svc = svc_in(&dir, "");
    let mut jpg = vec![0xFF, 0xD8, 0xFF];
    jpg.extend_from_slice(b"data");
    assert!(svc.add_photo(b"nope", None).is_err());
    svc.add_photo(&jpg, Some(1_000_100)).unwrap();
    assert_eq!(
        std::fs::read_dir(dir.join("lectures/inbox"))
            .unwrap()
            .count(),
        1
    );
    let mut meta = SessionMeta {
        id: "s1".into(),
        status: "stopped".into(),
        started_unix: 1_000_000,
        duration_s: 600,
        ..Default::default()
    };
    svc.save_meta(&meta).unwrap();
    svc.claim_inbox_photos(&mut meta);
    assert_eq!(meta.photos.len(), 1);
    assert_eq!(meta.photos[0].taken_unix, 1_000_100);
    svc.add_photo(&jpg, Some(1_000_200)).unwrap();
    assert_eq!(
        svc.meta("s1").unwrap().photos.len(),
        1,
        "a photo goes to the newest open class"
    );
}

#[test]
fn transcribed_chunks_are_listed_in_time_order() {
    let svc = svc_in(&temp("texts"), "");
    for (i, t) in [(2u64, "second"), (1, "first")] {
        write_atomic(
            &svc.text_dir("s").join(format!("chunk_{i:04}.json")),
            &serde_json::to_vec(&ChunkText {
                start_s: (i - 1) * 50,
                len_s: 50,
                text: t.into(),
            })
            .unwrap(),
        )
        .unwrap();
    }
    assert_eq!(
        svc.chunk_texts("s")
            .iter()
            .map(|c| c.text.as_str())
            .collect::<Vec<_>>(),
        ["first", "second"]
    );
    assert_eq!(chunk_index(Path::new("a/chunk_0007.wav")), 7);
    assert!(!recording());
}
