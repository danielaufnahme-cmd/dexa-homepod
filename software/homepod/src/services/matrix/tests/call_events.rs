//! Tests of call event parsing, invite rules, call contents and read-only call tools.

use super::*;

const OFFER: &str = "v=0\r\no=- 1 2 IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\na=mid:audio0\r\na=rtpmap:111 opus/48000/2\r\n";

fn invite_json(call_id: &str, sender: &str, v1: bool) -> Value {
    let mut c =
        json!({"call_id": call_id, "lifetime": 60000, "offer": {"type": "offer", "sdp": OFFER}});
    if v1 {
        c["version"] = json!("1");
        c["party_id"] = json!("PHONE1");
    } else {
        c["version"] = json!(0);
    }
    json!({"type": "m.call.invite", "sender": sender, "event_id": format!("$i{call_id}"), "content": c, "unsigned": {"age": 1200}})
}

#[test]
fn call_events_are_parsed_in_both_versions() {
    let v = json!({"next_batch": "s9", "rooms": {"join": {"!r:x": {"timeline": {"events": [
        invite_json("c1", "@me:x", true),
        invite_json("c0", "@me:x", false),
        {"type": "m.call.candidates", "sender": "@me:x", "content": {"call_id": "c1", "version": "1", "party_id": "PHONE1",
            "candidates": [{"candidate": "candidate:1 1 udp 2122260223 192.168.1.20 54400 typ host", "sdpMid": "audio0", "sdpMLineIndex": 0}, {"candidate": "", "sdpMid": "audio0"}]}},
        {"type": "m.call.hangup", "sender": "@me:x", "content": {"call_id": "c1", "version": "1", "party_id": "PHONE1", "reason": "user_hangup"}},
        {"type": "m.call.hangup", "sender": "@me:x", "content": {"call_id": "c0", "version": 0}},
        {"type": "m.call.reject", "sender": "@me:x", "content": {"call_id": "c1", "version": "1"}},
        {"type": "m.call.select_answer", "sender": "@me:x", "content": {"call_id": "c1", "version": "1", "selected_party_id": "DEXA1"}},
        {"type": "m.call.negotiate", "sender": "@me:x", "content": {"call_id": "c1", "version": "1"}},
        {"type": "m.call.hangup", "sender": "@dexa:x", "content": {"call_id": "c1"}},
        {"type": "m.call.invite", "sender": "@me:x", "content": {"lifetime": 1}}
    ]}}}}});
    let d = digest_sync(&v, "@dexa:x");
    assert_eq!(d.calls.len(), 2, "an invite without call_id is dropped");
    let i1 = &d.calls[0];
    assert_eq!(
        (
            i1.call_id.as_str(),
            i1.version,
            i1.party_id.as_deref(),
            i1.lifetime_ms,
            i1.age_ms
        ),
        ("c1", CallVersion::V1, Some("PHONE1"), 60000, 1200)
    );
    assert!(i1.offer_sdp.contains("m=audio"));
    assert_eq!(
        (d.calls[1].version, d.calls[1].party_id.as_deref()),
        (CallVersion::V0, None)
    );
    let kinds: Vec<&CallSignalKind> = d.call_signals.iter().map(|s| &s.kind).collect();
    assert_eq!(
        kinds,
        vec![
            &CallSignalKind::Candidates(vec![
                "candidate:1 1 udp 2122260223 192.168.1.20 54400 typ host".into(),
                String::new()
            ]),
            &CallSignalKind::Hangup("user_hangup".into()),
            &CallSignalKind::Hangup("user_hangup".into()),
            &CallSignalKind::Reject,
            &CallSignalKind::SelectAnswer("DEXA1".into()),
            &CallSignalKind::Negotiate,
        ],
        "our own hangup is not an incoming signal"
    );
    assert_eq!(d.call_signals[0].party_id.as_deref(), Some("PHONE1"));
    assert_eq!(d.call_signals[2].call_id, "c0");
    assert_eq!(CallVersion::parse(&json!("2")), CallVersion::V1);
    assert_eq!(CallVersion::parse(&Value::Null), CallVersion::V0);
}

pub(super) fn inv(call_id: &str, sender: &str) -> CallInvite {
    CallInvite {
        room: "!r:x".into(),
        sender: sender.into(),
        call_id: call_id.into(),
        version: CallVersion::V1,
        party_id: Some("PHONE1".into()),
        offer_sdp: OFFER.into(),
        lifetime_ms: 60000,
        age_ms: 500,
        ..CallInvite::default()
    }
}

#[test]
fn invite_rules_owner_only_unencrypted_one_at_a_time() {
    let allow = AllowList::from_config(&MatrixConfig {
        owner: "@me:x".into(),
        ..MatrixConfig::default()
    });
    let d = |i: &CallInvite, enc: bool, avail: bool, active: Option<&str>| {
        decide_invite(i, &allow, "@dexa:x", enc, avail, active)
    };
    assert_eq!(
        d(&inv("c1", "@me:x"), false, true, None),
        InviteDecision::Accept
    );
    assert!(
        matches!(
            d(&inv("c1", "@evil:x"), false, true, None),
            InviteDecision::Ignore(_)
        ),
        "strangers get no answer"
    );
    assert_eq!(
        d(&inv("c1", "@me:x"), true, true, None),
        InviteDecision::Decline(CALL_ENCRYPTED_TEXT)
    );
    assert_eq!(
        d(&inv("c1", "@me:x"), false, false, None),
        InviteDecision::Decline(CALL_REJECT_TEXT)
    );
    assert_eq!(
        d(&inv("c2", "@me:x"), false, true, Some("c1")),
        InviteDecision::Busy,
        "glare / second call"
    );
    assert!(
        matches!(
            d(&inv("c1", "@me:x"), false, true, Some("c1")),
            InviteDecision::Ignore(_)
        ),
        "a repeated invite"
    );
    let old = CallInvite {
        age_ms: 60000,
        ..inv("c1", "@me:x")
    };
    assert!(
        matches!(d(&old, false, true, None), InviteDecision::Ignore(_)),
        "expired"
    );
    let video_only = CallInvite {
        offer_sdp: "v=0\r\nm=video 9 UDP/TLS/RTP/SAVPF 96\r\n".into(),
        ..inv("c1", "@me:x")
    };
    assert_eq!(
        d(&video_only, false, true, None),
        InviteDecision::Decline(CALL_BAD_OFFER_TEXT)
    );
    let for_other = CallInvite {
        invitee: Some("@someone:x".into()),
        ..inv("c1", "@me:x")
    };
    assert!(matches!(
        d(&for_other, false, true, None),
        InviteDecision::Ignore(_)
    ));
    let for_us = CallInvite {
        invitee: Some("@dexa:x".into()),
        ..inv("c1", "@me:x")
    };
    assert_eq!(d(&for_us, false, true, None), InviteDecision::Accept);
}

#[test]
fn call_contents_follow_the_invite_version() {
    let v1 = inv("c1", "@me:x");
    let a = answer_content(&v1, "DEXA1", "SDP");
    assert_eq!(
        a,
        json!({"call_id": "c1", "version": "1", "party_id": "DEXA1", "answer": {"type": "answer", "sdp": "SDP"}})
    );
    let v0 = CallInvite {
        version: CallVersion::V0,
        party_id: None,
        ..inv("c0", "@me:x")
    };
    let a0 = answer_content(&v0, "DEXA1", "SDP");
    assert_eq!(a0["version"], json!(0));
    assert!(a0.get("party_id").is_none(), "version 0 has no party_id");
    let c = candidates_content(
        &v1,
        "DEXA1",
        "audio0",
        &[
            "candidate:1 1 udp 1 10.0.0.2 5000 typ host".into(),
            String::new(),
        ],
    );
    assert_eq!(
        c["candidates"][0],
        json!({"candidate": "candidate:1 1 udp 1 10.0.0.2 5000 typ host", "sdpMid": "audio0", "sdpMLineIndex": 0})
    );
    assert_eq!(c["candidates"][1]["candidate"], "");
    assert_eq!(
        hangup_content(&v1, "DEXA1", "user_busy")["reason"],
        "user_busy"
    );
    assert_eq!(decline_event(&v1, "DEXA1").0, "m.call.reject");
    assert_eq!(decline_event(&v0, "DEXA1").0, "m.call.hangup");
    assert_eq!(audio_mid(OFFER), "audio0");
    assert_eq!(
        audio_mid("v=0\r\nm=video 9 X 96\r\na=mid:v\r\nm=audio 9 X 111\r\na=mid:a\r\n"),
        "a"
    );
    assert_eq!(audio_mid("v=0"), "0");
}

#[test]
fn stun_targets_come_from_turn_and_stun_uris() {
    let uris: Vec<String> = [
        "turn:turn.example.org:3478?transport=udp",
        "turn:turn.example.org:3478?transport=tcp",
        "turns:turn.example.org:5349?transport=tcp",
        "stun:stun.example.org",
        "stun:[2001:db8::1]:3479",
        "turn:turn.example.org:3478?transport=udp",
        "http://bad",
        "stun:host:notaport",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    assert_eq!(
        stun_targets(&uris),
        vec![
            ("turn.example.org".to_owned(), 3478),
            ("stun.example.org".to_owned(), 3478),
            ("2001:db8::1".to_owned(), 3479)
        ]
    );
}

#[test]
fn passphrase_is_the_whole_utterance_only() {
    let mut c = CallSession::new("listen mode");
    c.ring();
    c.accept();
    for s in [
        "please listen mode",
        "listen mode now",
        "I said listen mode",
        "listen",
        "listen-mode",
        "listenmode",
    ] {
        assert_eq!(
            c.on_speech(s),
            SpeechAction::Process,
            "{s:?} must not trigger"
        );
    }
    for s in [
        "Listen mode.",
        "LISTEN MODE!",
        "  listen,   mode ",
        "¿Listen mode?",
    ] {
        let mut c = CallSession::new("listen mode");
        c.ring();
        c.accept();
        assert_eq!(
            c.on_speech(s),
            SpeechAction::ListenInChanged(true),
            "{s:?} must trigger"
        );
    }
    // Switched off by config: the passphrase is just speech, no listen-in, no indicator.
    let mut off = CallSession::with_listen_in("listen mode", false);
    off.ring();
    off.accept();
    assert_eq!(off.on_speech("listen mode"), SpeechAction::Process);
    assert!(!off.listening_in() && off.listen_in_event().is_none());
    // Not before the call is accepted.
    let mut ringing = CallSession::new("listen mode");
    ringing.ring();
    assert_eq!(ringing.on_speech("listen mode"), SpeechAction::Process);
}

#[test]
fn listen_in_has_a_hard_cap_and_ends_with_the_call() {
    let bus = Bus::new();
    let mut rx = bus.subscribe();
    let mut c = CallSession::new("listen mode");
    c.ring();
    c.accept();
    c.on_speech("listen mode");
    c.emit_indicator(&bus);
    assert_eq!(rx.try_recv().unwrap(), Event::ListenIn(true));
    let cap = Duration::from_secs(30 * 60);
    assert!(
        !c.enforce_listen_cap(std::time::Instant::now(), cap),
        "not yet"
    );
    assert!(c.listening_in());
    assert!(
        c.enforce_listen_cap(std::time::Instant::now() + cap, cap),
        "30 minutes later"
    );
    assert!(
        !c.listening_in() && c.speaker_muted(),
        "back to a normal call, speaker still silent"
    );
    c.emit_indicator(&bus);
    assert_eq!(rx.try_recv().unwrap(), Event::ListenIn(false));
    assert!(
        !c.enforce_listen_cap(std::time::Instant::now() + cap * 2, cap),
        "only once"
    );
    // Again, and the call ends during it: the badge goes off.
    c.on_speech("listen mode");
    c.emit_indicator(&bus);
    c.end();
    c.emit_indicator(&bus);
    assert_eq!(rx.try_recv().unwrap(), Event::ListenIn(true));
    assert_eq!(rx.try_recv().unwrap(), Event::ListenIn(false));
    assert!(!c.speaker_muted());
}

#[test]
fn call_tools_are_read_only() {
    for t in ["calendar_read", "system_status"] {
        assert!(call_tool_allowed(t), "{t}");
    }
    for t in [
        "calendar_write",
        "device_settings",
        "privacy_lock",
        "hotspot",
        "find_my_phone",
        "play_music",
        "timer_alarm_reminder",
        "memory",
        "dexa_pc_link",
        "shopping_list",
        "bluetooth_control",
        "ssh_tunnels",
    ] {
        assert!(!call_tool_allowed(t), "{t} must not run from a call");
    }
    // Every allowed name is a real tool (a rename would silently drop it).
    let names: Vec<String> = crate::tools::all()
        .iter()
        .filter_map(|t| t.spec()["name"].as_str().map(str::to_owned))
        .collect();
    for t in CALL_TOOLS {
        assert!(names.iter().any(|n| n == t), "{t} is not a tool");
    }
}

// ---- calls: the whole call against the mock homeserver, with fake media and a fake brain
