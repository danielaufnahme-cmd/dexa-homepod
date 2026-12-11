//! Tests of the lecture note helpers.

use super::*;

fn temp(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("homepod-lecn-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn dsp_args_have_the_four_filters_in_order() {
    let a = ffmpeg_dsp_args(Path::new("in.wav"), Path::new("out.wav"));
    let chain = &a[a.iter().position(|x| x == "-af").unwrap() + 1];
    let pos: Vec<usize> = [
        "highpass=f=100",
        "equalizer=f=3500:t=h:w=2000:g=5",
        "afftdn",
        "dynaudnorm",
    ]
    .iter()
    .map(|f| chain.find(f).expect(f))
    .collect();
    assert!(pos.windows(2).all(|w| w[0] < w[1]), "{chain}");
    assert_eq!(a.last().unwrap(), "out.wav");
    assert!(a.contains(&"in.wav".to_string()));
    let imp = ffmpeg_import_args(
        Path::new("lecture.m4a"),
        Path::new("audio/chunk_%04d.wav"),
        50,
    );
    assert!(
        imp.iter().any(|x| x.contains("dynaudnorm"))
            && imp.contains(&"segment".to_string())
            && imp.contains(&"50".to_string())
    );
}

#[test]
fn cleanup_leaves_no_audio() {
    let d = temp("cleanup");
    let audio = d.join("audio");
    std::fs::create_dir_all(audio.join("sub")).unwrap();
    for f in [
        "chunk_0001.wav",
        "chunk_0001.dsp.wav",
        "voice.M4A",
        "sub/x.mp3",
        "sub/y.opus",
        "notes.txt",
    ] {
        std::fs::write(audio.join(f), b"RIFF").unwrap();
    }
    assert_eq!(remove_audio_files(&audio), 5);
    assert!(audio.join("notes.txt").exists());
    std::fs::write(audio.join("late.wav"), b"x").unwrap();
    assert_eq!(cleanup(&audio), 1);
    assert!(!audio.exists());
    fn any_audio(p: &Path) -> bool {
        std::fs::read_dir(p)
            .into_iter()
            .flatten()
            .flatten()
            .any(|e| {
                if e.path().is_dir() {
                    any_audio(&e.path())
                } else {
                    is_audio_file(&e.path())
                }
            })
    }
    assert!(!any_audio(&d));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn deepgram_url_has_all_flags() {
    let u = deepgram_url();
    for f in [
        "model=nova-3",
        "profanity_filter=true",
        "smart_format=true",
        "diarize=true",
        "detect_language=true",
        "utterances=true",
    ] {
        assert!(u.contains(f), "{f}");
    }
}

#[test]
fn sanitizer_strips_profanity_in_four_languages() {
    assert_eq!(
        sanitize_text("This fucking integral is shit and easy"),
        "This integral is and easy"
    );
    assert_eq!(
        sanitize_text("Esta mierda es la derivada, joder"),
        "Esta es la derivada,"
    );
    assert_eq!(
        sanitize_text("Das ist Scheiße, der Akkusativ kommt"),
        "Das ist der Akkusativ kommt"
    );
    assert_eq!(sanitize_text("Ta kurva rovnice je hovno"), "Ta rovnice je");
    assert_eq!(sanitize_text("what the f*** is this"), "what the is this");
    assert_eq!(
        sanitize_text("Kirchhoff's law: sum of currents is zero\n  - the shell"),
        "Kirchhoff's law: sum of currents is zero\n  - the shell"
    );
}

const ANSWER: &str = "Here you go:\n```json\n{\"topic\":\"Kirchhoff's laws\",\"subject\":\"Physics\",\"cues\":[\"What does the junction rule say?\"],\
\"notes\":[{\"heading\":\"Junction rule\",\"t_s\":\"01:30\",\"points\":[\"Sum of currents in a node is 0\"]},{\"heading\":\"Loop rule\",\"t_s\":300,\"points\":\"Sum of voltages in a loop is 0\"}],\
\"summary\":\"Two laws.\",\"exam_hints\":[\"Loop rule will be on the test\"],\"confused\":[{\"t_s\":200,\"simple_explanation\":\"A node is a junction.\",\"worked_example\":\"I1 = I2 + I3\"}],\
\"formulas\":[\"$$\\\\sum I = 0$$\"],\"announcements\":[{\"kind\":\"Test\",\"title\":\"Circuits test\",\"date\":\"2026-12-14\"},{\"kind\":\"homework\",\"title\":\"Page 40\",\"date\":\"next friday\"}]}\n```";

#[test]
fn cornell_parses_and_renders() {
    let mut c = parse_cornell(ANSWER).unwrap();
    assert_eq!(c.notes[0].t_s, Some(90));
    assert_eq!(c.notes[1].points, ["Sum of voltages in a loop is 0"]);
    assert_eq!(c.formulas, ["\\sum I = 0"]);
    assert_eq!(c.announcements[0].kind, "test");
    assert_eq!(
        c.announcements[1].date, "",
        "a date that is not YYYY-MM-DD is dropped"
    );
    c.date = "2026-12-09".into();
    c.notes[0].images.push("$$U = R I$$".into());
    let md = cornell_markdown(&c);
    assert!(md.starts_with("# Kirchhoff's laws\n"));
    assert!(md.find("🔥 **Likely on the Exam**").unwrap() < md.find("## Notes").unwrap());
    assert!(md.contains("### Junction rule (01:30)") && md.contains("$$U = R I$$"));
    assert!(
        md.contains("## ❓ Confused Here")
            && md.contains("**Simple Explanation**")
            && md.contains("**Worked Example**")
    );
    // JSON round trip.
    let back: Cornell = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
    assert_eq!(back, c);
    assert!(parse_cornell("no json here").is_err());
    assert!(parse_cornell("{\"topic\":\"x\"}").is_err());
}

#[test]
fn sanitized_note_has_no_swear_words() {
    let c = Cornell {
        topic: "Shit integrals".into(),
        summary: "damn this fuck".into(),
        notes: vec![Section {
            heading: "h".into(),
            points: vec!["fucking".into(), "ok".into()],
            ..Default::default()
        }],
        ..Default::default()
    }
    .sanitized();
    assert_eq!(c.topic, "integrals");
    assert_eq!(c.summary, "this");
    assert_eq!(c.notes[0].points, ["ok"]);
}

#[test]
fn subjects_come_from_hand_timetable_then_keywords() {
    assert_eq!(
        detect_subject("so the integral of x squared"),
        Some("Math".into())
    );
    assert_eq!(
        detect_subject("Kirchhoff's current law and the voltage"),
        Some("Physics".into())
    );
    assert_eq!(
        detect_subject("Heute der Konjunktiv II und Akkusativ"),
        Some("German".into())
    );
    assert_eq!(
        detect_subject("during mitosis the cell divides"),
        Some("Biology".into())
    );
    assert_eq!(
        detect_subject("la célula y la mitosis"),
        Some("Biology".into())
    );
    assert_eq!(detect_subject("hello class"), None);
    assert_eq!(
        resolve_subject("physics", Some("Math"), "integral"),
        "Physics"
    );
    assert_eq!(resolve_subject("", Some("Fyzika"), "integral"), "Physics");
    assert_eq!(resolve_subject("", None, "integral integral"), "Math");
    assert_eq!(resolve_subject("", None, "blah"), "General");
    assert_eq!(resolve_subject("../etc", None, ""), "Etc");
}

#[test]
fn timetable_parses_and_finds_the_lesson() {
    let mut t = BTreeMap::new();
    t.insert(
        "mon".to_string(),
        vec![
            "08:00-08:45 Math".to_string(),
            "08:55-09:40 Physics".into(),
            "bad".into(),
        ],
    );
    t.insert("Friday".to_string(), vec!["10:00-10:45 German".to_string()]);
    let slots = parse_timetable(&t);
    assert_eq!(slots.len(), 3);
    assert_eq!(
        timetable_subject(&slots, 0, 8 * 60 + 50),
        Some("Physics".into())
    );
    assert_eq!(
        timetable_subject(&slots, 0, 7 * 60 + 55),
        Some("Math".into()),
        "10 minutes of leeway"
    );
    assert_eq!(
        timetable_subject(&slots, 4, 10 * 60 + 5),
        Some("German".into())
    );
    assert_eq!(timetable_subject(&slots, 1, 9 * 60), None);
}

#[test]
fn exam_cues_in_four_languages() {
    let t = "[00:10] Today we do circuits. [00:20] Remember this formula: U = R I. This will be on the test!\n\
[01:00] Esto entra en el examen.\n[02:00] Das kommt in der Klausur. Und ein häufiger Fehler ist das Vorzeichen.\n[03:00] Tohle bude v testu.\n[04:00] Nice weather.";
    let cues = detect_exam_cues(t);
    assert_eq!(cues.len(), 6, "{cues:?}");
    assert!(
        cues.iter().any(|c| c.contains("entra en el examen"))
            && cues.iter().any(|c| c.contains("Klausur"))
            && cues.iter().any(|c| c.contains("bude v testu"))
    );
    assert!(!cues.iter().any(|c| c.contains("weather")));
    let merged = merge_hints(&["This will be on the test".into()], &cues);
    assert_eq!(
        merged
            .iter()
            .filter(|h| h.to_lowercase().contains("on the test") && h.contains("This"))
            .count(),
        1
    );
}

#[test]
fn confused_window_is_plus_minus_90_seconds() {
    let chunks: Vec<ChunkText> = (0..10)
        .map(|i| ChunkText {
            start_s: i * 50,
            len_s: 50,
            text: format!("part{i}"),
        })
        .collect();
    let w = confused_window(&chunks, 250, 90);
    for i in 3..=6 {
        assert!(w.contains(&format!("part{i}")), "{w}");
    }
    assert!(
        !w.contains("part1") && !w.contains("part2") && !w.contains("part8"),
        "{w}"
    );
    assert!(confused_window(&chunks, 10, 90).contains("part0"));
    assert!(transcript_with_times(&chunks).starts_with("[00:00] part0\n[00:50] part1"));
}

#[test]
fn photos_land_in_the_nearest_section() {
    let secs = vec![
        Section {
            heading: "a".into(),
            t_s: Some(0),
            ..Default::default()
        },
        Section {
            heading: "b".into(),
            t_s: Some(600),
            ..Default::default()
        },
        Section {
            heading: "c".into(),
            t_s: Some(1200),
            ..Default::default()
        },
    ];
    assert_eq!(match_photo_to_section(700, &secs), Some(1));
    assert_eq!(match_photo_to_section(5000, &secs), Some(2));
    assert_eq!(match_photo_to_section(0, &secs), Some(0));
    assert_eq!(match_photo_to_section(5, &[Section::default()]), None);
    assert_eq!(
        match_photo_to_section(
            5,
            &[Section {
                t_s: Some(30),
                ..Default::default()
            }]
        ),
        Some(0)
    );
    assert_eq!(photo_offset_s(1_000_700, 1_000_000, 3000), Some(700));
    assert_eq!(photo_offset_s(999_900, 1_000_000, 3000), Some(0));
    assert_eq!(photo_offset_s(900_000, 1_000_000, 3000), None);
    assert_eq!(photo_offset_s(1_100_000, 1_000_000, 3000), None);
}

#[test]
fn exif_time_is_read_from_a_jpeg_header() {
    let mut jpg = vec![0xFF, 0xD8, 0xFF, 0xE1, 0, 0];
    jpg.extend_from_slice(
        b"Exif\0\0 2026:12:09 08:00:00\0 2026:12:09 08:30:15\0 2026:12:09 08:30:15\0",
    );
    let t = exif_unix(&jpg).unwrap();
    let expected =
        chrono::NaiveDateTime::parse_from_str("2026-12-09 08:30:15", "%Y-%m-%d %H:%M:%S").unwrap();
    use chrono::TimeZone;
    assert_eq!(
        t,
        chrono::Local
            .from_local_datetime(&expected)
            .single()
            .unwrap()
            .timestamp()
    );
    assert_eq!(exif_unix(b"not a jpeg"), None);
}

#[test]
fn slugs_and_search_scoring() {
    assert_eq!(
        slugify("Kirchhoff's Laws: Ohm & Co", 40),
        "kirchhoffs-laws-ohm-co"
    );
    assert_eq!(slugify("Zkouška z fyziky", 40), "zkouska-z-fyziky");
    assert_eq!(slugify("???", 40), "class");
    let q = query_tokens("What did my physics teacher say about Kirchhoff's laws?");
    assert_eq!(q, ["physics", "kirchhoff", "laws"]);
    let text = "# Circuits\n- Kirchhoff's law says currents sum to zero\n- other";
    assert!(score_note(&q, &text.to_lowercase(), "circuits") > 0);
    assert_eq!(score_note(&q, "nothing here", "x"), 0);
    assert_eq!(
        snippet_for(text, &q),
        "Kirchhoff's law says currents sum to zero"
    );
}
