//! Tests of meetings: WAV chunks, transcripts, summaries and search.

use super::*;
use serde_json::json;

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("homepod-meet-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// A finished meeting on disk, as the worker leaves it.
fn save_done(svc: &MeetingService, id: &str, title: &str, transcript: &str, key_point: &str) {
    let meta = Meta {
        id: id.into(),
        date: "2026-12-01 10:00".into(),
        duration_s: 754,
        status: "done".into(),
        title: title.into(),
        ..Default::default()
    };
    svc.save_meta(&meta).unwrap();
    let s = Summary {
        title: title.into(),
        language: "en".into(),
        key_points: vec![key_point.into()],
        decisions: vec![],
        action_items: vec!["Speaker 1 sends the offer".into()],
    };
    let dir = svc.dir.join(id);
    write_json(&dir.join("summary.json"), &s).unwrap();
    std::fs::write(dir.join("summary.md"), summary_markdown(&meta, &s)).unwrap();
    std::fs::write(dir.join("transcript.txt"), transcript).unwrap();
}

#[test]
fn audio_is_cut_into_45_second_wav_chunks() {
    let dir = temp("chunks");
    let per_chunk = (SAMPLE_RATE * CHUNK_SECONDS) as usize;
    assert_eq!(per_chunk, 720_000);
    let mut w = ChunkWriter::new(dir.clone(), per_chunk).unwrap();
    // 100 seconds in 10 ms frames, like the microphone delivers them.
    let frame = [1000i16; 160];
    let mut closed = Vec::new();
    for _ in 0..10_000 {
        closed.extend(w.push(&frame).unwrap());
    }
    assert_eq!(
        closed,
        [dir.join("chunk_0001.wav"), dir.join("chunk_0002.wav")]
    );
    // The open third chunk is already on disk (crash-safe), its header not yet final.
    assert_eq!(
        std::fs::metadata(dir.join("chunk_0003.wav")).unwrap().len(),
        44 + 160_000 * 2
    );
    assert_eq!(repair_wav(&dir.join("chunk_0003.wav")).unwrap(), 160_000);
    assert_eq!(w.finish().unwrap(), Some(dir.join("chunk_0003.wav")));
    assert_eq!(w.finish().unwrap(), None);
    assert_eq!(w.total_samples(), 1_600_000);

    let first = std::fs::read(dir.join("chunk_0001.wav")).unwrap();
    assert_eq!(first.len(), 44 + per_chunk * 2);
    assert_eq!(&first[..4], b"RIFF");
    assert_eq!(
        u32::from_le_bytes(first[24..28].try_into().unwrap()),
        16_000
    );
    assert_eq!(
        u32::from_le_bytes(first[40..44].try_into().unwrap()) as usize,
        per_chunk * 2
    );
    assert_eq!(i16::from_le_bytes([first[44], first[45]]), 1000);
    let last = std::fs::read(dir.join("chunk_0003.wav")).unwrap();
    assert_eq!(
        u32::from_le_bytes(last[40..44].try_into().unwrap()),
        160_000 * 2
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn pending_chunks_survive_a_restart_and_leave_the_queue_one_by_one() {
    let dir = temp("pending");
    let svc = MeetingService::new_in(Bus::new(), &dir);
    assert!(svc.pending().is_empty());
    svc.enqueue("20261208-100000", Path::new("/x/chunks/chunk_0001.wav"))
        .unwrap();
    svc.enqueue("20261208-100000", Path::new("/x/chunks/chunk_0002.wav"))
        .unwrap();
    svc.enqueue("20261208-100000", Path::new("/x/chunks/chunk_0002.wav"))
        .unwrap();

    // "Wi-Fi dropped, the device restarted": the queue is still there.
    let again = MeetingService::new_in(Bus::new(), &dir);
    let queue = again.pending();
    assert_eq!(queue.len(), 2);
    assert_eq!(
        queue[0],
        Pending {
            meeting: "20261208-100000".into(),
            chunk: "chunk_0001.wav".into()
        }
    );
    again
        .update_pending(|p| p.retain(|x| x != &queue[0]))
        .unwrap();
    assert_eq!(
        MeetingService::new_in(Bus::new(), &dir).pending(),
        [queue[1].clone()]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn crash_recovery_queues_untranscribed_chunks() {
    let dir = temp("recover");
    let svc = MeetingService::new_in(Bus::new(), &dir);
    let id = "20261208-110000";
    svc.save_meta(&Meta {
        id: id.into(),
        status: "recording".into(),
        ..Default::default()
    })
    .unwrap();
    let mut w = ChunkWriter::new(svc.dir.join(id).join("chunks"), 16_000).unwrap();
    w.push(&vec![5i16; 16_000 + 8_000]).unwrap(); // one full chunk, half of the next, then "power loss"
    drop(w);
    write_json(
        &svc.chunk_transcript_path(id, "chunk_0001.wav"),
        &vec![Utterance {
            speaker: 1,
            text: "Hi".into(),
        }],
    )
    .unwrap();

    recover(&svc);
    assert_eq!(
        svc.pending(),
        [Pending {
            meeting: id.into(),
            chunk: "chunk_0002.wav".into()
        }]
    );
    let meta = svc.meta(id).unwrap();
    assert_eq!((meta.status.as_str(), meta.duration_s), ("stopped", 1));
    let fixed = std::fs::read(svc.dir.join(id).join("chunks").join("chunk_0002.wav")).unwrap();
    assert_eq!(
        u32::from_le_bytes(fixed[40..44].try_into().unwrap()),
        16_000
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn deepgram_words_become_speaker_lines() {
    let word =
        |w: &str, s: u64| json!({"word": w.to_lowercase(), "punctuated_word": w, "speaker": s});
    let v = json!({"results": {"channels": [{"alternatives": [{"transcript": "x", "words": [
        word("Hello", 0), word("there.", 0), word("Hi!", 1), word("The", 0), word("deadline", 0), word("is", 0), word("Friday.", 0)
    ]}]}]}});
    let first = parse_deepgram(&v);
    assert_eq!(first.len(), 3);
    assert_eq!(
        first[1],
        Utterance {
            speaker: 2,
            text: "Hi!".into()
        }
    );
    let second = vec![Utterance {
        speaker: 1,
        text: "Agreed.".into(),
    }];
    let names = BTreeMap::from([("Speaker 2".to_string(), "Dad".to_string())]);
    assert_eq!(
        assemble_transcript(&[first, second], &names),
        "Speaker 1: Hello there.\nDad: Hi!\nSpeaker 1: The deadline is Friday. Agreed."
    );
    // No word list: the plain transcript is used. Nothing at all: empty.
    let plain = json!({"results": {"channels": [{"alternatives": [{"transcript": "Just text"}]}]}});
    assert_eq!(
        parse_deepgram(&plain),
        [Utterance {
            speaker: 1,
            text: "Just text".into()
        }]
    );
    assert!(parse_deepgram(&json!({})).is_empty());
}

#[test]
fn claude_summaries_are_parsed_plain_fenced_or_wrapped() {
    let json = r#"{"title": "Roof repair plan", "language": "EN", "key_points": ["Leak above the kitchen", "  "],
                   "decisions": ["Hire Novak"], "action_items": ["Dad calls Novak by Friday"]}"#;
    let plain = parse_summary(json).unwrap();
    assert_eq!(plain.title, "Roof repair plan");
    assert_eq!(plain.language, "en");
    assert_eq!(plain.key_points, ["Leak above the kitchen"]);
    assert_eq!(plain.action_items, ["Dad calls Novak by Friday"]);
    assert_eq!(
        parse_summary(&format!("```json\n{json}\n```")).unwrap(),
        plain
    );
    assert_eq!(
        parse_summary(&format!("Here is the summary:\n{json}\nHope it helps.")).unwrap(),
        plain
    );
    // Missing lists are empty; no title or no JSON is an error.
    assert!(parse_summary(r#"{"title": "T"}"#)
        .unwrap()
        .decisions
        .is_empty());
    assert!(parse_summary(r#"{"key_points": []}"#).is_err());
    assert!(parse_summary("I could not read the transcript.").is_err());
    assert!(parse_summary("{broken").is_err());

    let meta = Meta {
        date: "2026-12-08 14:03".into(),
        duration_s: 3725,
        participants: vec!["Daniel".into()],
        ..Default::default()
    };
    let md = summary_markdown(&meta, &plain);
    assert!(md.starts_with("# Roof repair plan\n\n- Date: 2026-12-08 14:03\n- Duration: 1:02:05\n- Participants: Daniel\n"));
    assert!(md.contains("## Action items\n\n- [ ] Dad calls Novak by Friday\n"));
    assert_eq!(format_duration(252), "4:12");
}

#[test]
fn speakers_are_renamed_in_transcript_and_summary() {
    assert_eq!(
        rename_in(
            "Speaker 1: hi\nSpeaker 10: yo\nSpeaker 1 agreed",
            "Speaker 1",
            "Dad"
        ),
        "Dad: hi\nSpeaker 10: yo\nDad agreed"
    );
    assert_eq!(rename_in("abc", "", "x"), "abc");

    let dir = temp("rename");
    let svc = MeetingService::new_in(Bus::new(), &dir);
    let id = "20261201-100000";
    save_done(
        &svc,
        id,
        "Offer",
        "Speaker 1: I will send the offer.\nSpeaker 2: Good.",
        "Speaker 1 prepares the offer",
    );
    svc.rename_speaker(id, "Speaker 1", "Dad").unwrap();
    assert_eq!(
        svc.transcript(id),
        "Dad: I will send the offer.\nSpeaker 2: Good."
    );
    let d = svc.detail(id).unwrap();
    assert_eq!(d.key_points, ["Dad prepares the offer"]);
    assert_eq!(d.action_items, ["Dad sends the offer"]);
    assert!(svc.summary_md(id).contains("- Dad prepares the offer"));
    // Renaming again keeps the link to the original label.
    svc.rename_speaker(id, "Dad", "Father \"Jan\"").unwrap();
    assert_eq!(
        svc.meta(id)
            .unwrap()
            .speakers
            .get("Speaker 1")
            .map(String::as_str),
        Some("Father \"Jan\"")
    );
    assert!(svc.summary(id).is_some(), "summary.json stays valid JSON");
    assert!(svc.rename_speaker(id, "Speaker 9", "X").is_err());
    assert!(svc.rename_speaker(id, "Speaker 2", "a:b").is_err());
    assert!(svc.rename_speaker("../state", "a", "b").is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn meetings_are_listed_searched_and_deleted() {
    let dir = temp("search");
    let svc = MeetingService::new_in(Bus::new(), &dir);
    assert_eq!(
        latest_text(&svc),
        "There are no saved meeting summaries yet."
    );
    save_done(
        &svc,
        "20261201-100000",
        "Roof repair",
        "Speaker 1: The roof leaks.\nDad: The deadline for the offer is Friday.\nSpeaker 1: Fine.",
        "Roof leaks above the kitchen",
    );
    save_done(
        &svc,
        "20261205-090000",
        "Holiday plans",
        "Speaker 1: Let us go to Brno in July.",
        "Trip to Brno",
    );
    svc.save_meta(&Meta {
        id: "20261207-080000".into(),
        status: "stopped".into(),
        ..Default::default()
    })
    .unwrap();

    // Newest first, unfinished ones are not listed; the filter needs every word.
    assert_eq!(
        svc.list("")
            .iter()
            .map(|m| m.title.as_str())
            .collect::<Vec<_>>(),
        ["Holiday plans", "Roof repair"]
    );
    assert_eq!(svc.list("DEADLINE friday")[0].id, "20261201-100000");
    assert!(svc.list("deadline brno").is_empty());
    assert_eq!(svc.list("")[0].duration_s, 754);

    // The voice tool: "What did my father say about the deadline last week?"
    let found = search_text(&svc, "What did Dad say about the deadline last week?", 3);
    assert!(
        found.contains("id 20261201-100000") && !found.contains("Holiday plans"),
        "{found}"
    );
    assert!(found.contains("Dad: The deadline for the offer is Friday."));
    assert!(
        found.contains("Speaker 1: The roof leaks."),
        "the line before the match gives context"
    );
    assert!(search_text(&svc, "budget", 3).starts_with("No saved meeting mentions"));
    assert!(search_text(&svc, "what did the", 3).starts_with("Give some words"));
    assert!(
        latest_text(&svc).contains("Holiday plans") && latest_text(&svc).contains("Brno in July")
    );

    // Delete: only real meetings, never a path outside the folder.
    std::fs::create_dir_all(dir.join("state")).unwrap();
    assert!(!svc.delete("../state").unwrap());
    assert!(!svc.delete("pending.json").unwrap());
    assert!(dir.join("state").is_dir());
    assert!(svc.delete("20261205-090000").unwrap());
    assert!(!svc.delete("20261205-090000").unwrap());
    assert_eq!(svc.list("").len(), 1);
    assert!(svc.detail("20261205-090000").is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn privacy_setting_is_saved() {
    let dir = temp("settings");
    let svc = MeetingService::new_in(Bus::new(), &dir);
    assert!(!svc.settings().delete_audio_after_summary);
    svc.set_delete_audio(true).unwrap();
    assert!(
        MeetingService::new_in(Bus::new(), &dir)
            .settings()
            .delete_audio_after_summary
    );
    assert_eq!(svc.state(), (false, false, 0));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn summary_language_is_asked_for_whatever_was_spoken() {
    for (code, name) in [
        ("EN", "English"),
        ("DE", "German"),
        ("CS", "Czech"),
        ("ES", "Spanish"),
    ] {
        let p = summary_prompt("Hallo zusammen", &[], &[], code);
        assert!(
            p.contains(&format!("Write the summary in {name}")),
            "{code}"
        );
        assert!(p.contains("regardless of the spoken language"));
    }
    assert_eq!(normalize_language("Deutsch"), Some("DE"));
    assert_eq!(normalize_language(" es "), Some("ES"));
    assert_eq!(normalize_language("fr"), None);
    assert_eq!(MeetingSettings::default().summary_language, "EN");
}

#[test]
fn ask_sends_a_short_transcript_whole_with_the_summary_and_caches_it() {
    let transcript = "Speaker 1: Shall we ship on Friday?\nSpeaker 2: Yes, Friday it is.";
    let slice = ask::transcript_slice(transcript, "when do we ship", ask::ASK_BUDGET_CHARS);
    assert_eq!(slice.fixed, transcript);
    assert!(slice.relevant.is_empty());
    let history = vec![(
        "Who was there?".to_owned(),
        "Speaker 1 and Speaker 2.".to_owned(),
    )];
    let (system, messages) = ask::build_request(
        "Release \"sync\"",
        "## Decisions\n- Ship on Friday",
        &slice,
        &history,
        "When do we ship?",
    );
    let blocks = system.as_array().unwrap();
    assert_eq!(blocks.len(), 2);
    let ctx = blocks[1]["text"].as_str().unwrap();
    assert!(
        ctx.contains("Ship on Friday") && ctx.contains("Friday it is"),
        "summary + transcript"
    );
    assert!(ctx.contains("title=\"Release 'sync'\""));
    assert_eq!(
        blocks[1]["cache_control"]["type"], "ephemeral",
        "the meeting context is cached"
    );
    let msgs = messages.as_array().unwrap();
    assert_eq!(msgs.len(), 3, "one earlier turn, then the question");
    assert_eq!(msgs[0]["role"], "user");
    assert_eq!(msgs[1]["role"], "assistant");
    assert_eq!(msgs[2]["content"], "When do we ship?");
}

#[test]
fn ask_keeps_a_long_transcript_within_the_budget_and_picks_matching_parts() {
    // About 200k characters: far over the budget.
    let mut lines: Vec<String> = (0..2000)
        .map(|i| {
            format!(
                "Speaker {}: line {i} about the weather and other small talk here, nothing else.",
                i % 3 + 1
            )
        })
        .collect();
    lines[0] = "Speaker 1: Welcome, today's agenda is the warehouse lease.".into();
    lines[1000] = "Speaker 2: The warehouse lease renewal costs 4200 euros a month.".into();
    lines[1999] = "Speaker 3: So we decided to sign the lease next week.".into();
    let transcript = lines.join("\n");
    assert!(transcript.len() > 150_000);
    let slice = ask::transcript_slice(
        &transcript,
        "How much does the lease renewal cost?",
        ask::ASK_BUDGET_CHARS,
    );
    let total = slice.fixed.chars().count() + slice.relevant.chars().count();
    assert!(
        total <= ask::ASK_BUDGET_CHARS + 200,
        "within the budget: {total}"
    );
    assert!(total > ask::ASK_BUDGET_CHARS / 2, "the budget is used");
    assert!(
        slice.fixed.contains("agenda is the warehouse lease"),
        "the start is always sent"
    );
    assert!(
        slice.fixed.contains("decided to sign the lease"),
        "the end is always sent"
    );
    assert!(
        slice.relevant.contains("4200 euros"),
        "the matching middle part is picked"
    );
    assert!(
        slice.relevant.contains("[…]") || slice.fixed.contains("[…]"),
        "gaps are marked"
    );
    // The fixed part does not depend on the question: the cached prefix stays the same.
    let other = ask::transcript_slice(
        &transcript,
        "who talked about the weather",
        ask::ASK_BUDGET_CHARS,
    );
    assert_eq!(other.fixed, slice.fixed);
    let (_, messages) = ask::build_request("x", "", &slice, &[], "How much?");
    let last = messages.as_array().unwrap().last().unwrap()["content"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(last.contains("4200 euros") && last.ends_with("Question: How much?"));
    // Only the last turns of a long session are sent.
    let history: Vec<(String, String)> = (0..20)
        .map(|i| (format!("q{i}"), format!("a{i}")))
        .collect();
    let (_, messages) = ask::build_request("x", "", &slice, &history, "q");
    assert_eq!(
        messages.as_array().unwrap().len(),
        ask::HISTORY_TURNS * 2 + 1
    );
}
