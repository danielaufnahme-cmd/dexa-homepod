//! Tests of the password gate, command parser, later queue, call session rules and sync parsing.

use super::*;

pub(super) fn sha_of(pw: &str) -> String {
    use sha2::{Digest, Sha256};
    let d = Sha256::digest(pw.as_bytes());
    format!(
        "sha256:{}",
        d.iter().map(|b| format!("{b:02x}")).collect::<String>()
    )
}

fn gate(pw: &str, minutes: u64) -> PasswordGate {
    PasswordGate::new(parse_stored_hash(&sha_of(pw)), minutes)
}

#[test]
fn stored_hash_forms() {
    assert!(parse_stored_hash(&sha_of("x")).is_some());
    assert!(parse_stored_hash("sha256:zz").is_none());
    assert!(parse_stored_hash("plain text").is_none());
    assert!(parse_stored_hash("").is_none());
    let phc = hash_password("correct horse battery").unwrap();
    assert!(phc.starts_with("$argon2id$"), "{phc}");
    let h = parse_stored_hash(&phc).unwrap();
    assert!(h.verify("correct horse battery"));
    assert!(!h.verify("correct horse batter"));
    assert!(!h.verify(""));
    assert_ne!(
        hash_password("x").unwrap(),
        hash_password("x").unwrap(),
        "random salt"
    );
}

#[test]
fn password_gate_right_wrong_and_no_hash() {
    let mut g = gate("hunter22", 10);
    assert_eq!(g.check("@o:x", "backup", None, 100), Access::NeedPassword);
    assert_eq!(
        g.check("@o:x", "backup", Some("nope"), 100),
        Access::WrongPassword { attempts_left: 4 }
    );
    assert_eq!(
        g.check("@o:x", "backup", Some("hunter22"), 101),
        Access::Granted
    );
    assert_eq!(
        g.check("@o:x", "backup", None, 102),
        Access::NeedPassword,
        "a one-off password opens no session"
    );
    assert_eq!(
        PasswordGate::new(None, 10).check("@o:x", "backup", Some("hunter22"), 1),
        Access::Disabled
    );
    assert_eq!(
        PasswordGate::new(None, 10).open_session("@o:x", "x", 1),
        Access::Disabled
    );
}

#[test]
fn five_wrong_attempts_lock_out_for_fifteen_minutes() {
    let mut g = gate("hunter22", 10);
    for left in (1..=4).rev() {
        assert_eq!(
            g.check("@o:x", "pc-on", Some("bad"), 1000),
            Access::WrongPassword {
                attempts_left: left
            }
        );
    }
    assert_eq!(
        g.check("@o:x", "pc-on", Some("bad"), 1000),
        Access::LockedOut { retry_secs: 900 }
    );
    // Even the right password is refused while locked.
    assert_eq!(
        g.check("@o:x", "pc-on", Some("hunter22"), 1100),
        Access::LockedOut { retry_secs: 800 }
    );
    assert_eq!(
        g.open_session("@o:x", "hunter22", 1100),
        Access::LockedOut { retry_secs: 800 }
    );
    assert_eq!(
        g.check("@o:x", "pc-on", Some("hunter22"), 1900),
        Access::Granted,
        "after 15 minutes"
    );
    // Counting restarts, and other senders are not affected.
    assert_eq!(
        g.check("@o:x", "pc-on", Some("bad"), 1901),
        Access::WrongPassword { attempts_left: 4 }
    );
    assert_eq!(
        g.check("@other:x", "pc-on", Some("hunter22"), 1000),
        Access::Granted
    );
}

#[test]
fn a_right_password_resets_the_counter() {
    let mut g = gate("pw-pw-pw", 10);
    for _ in 0..4 {
        g.check("@o:x", "backup", Some("bad"), 1);
    }
    assert_eq!(
        g.check("@o:x", "backup", Some("pw-pw-pw"), 2),
        Access::Granted
    );
    assert_eq!(
        g.check("@o:x", "backup", Some("bad"), 3),
        Access::WrongPassword { attempts_left: 4 }
    );
}

#[test]
fn session_window_opens_expires_and_ends() {
    let mut g = gate("hunter22", 10);
    assert_eq!(
        g.open_session("@o:x", "wrong", 0),
        Access::WrongPassword { attempts_left: 4 }
    );
    assert_eq!(g.open_session("@o:x", "hunter22", 1000), Access::Granted);
    assert_eq!(g.session_left("@o:x", 1000), 600);
    assert_eq!(g.check("@o:x", "hotspot", None, 1599), Access::Granted);
    assert_eq!(
        g.check("@o:x", "hotspot", None, 1600),
        Access::NeedPassword,
        "expired after 10 minutes"
    );
    g.open_session("@o:x", "hunter22", 2000);
    g.end_session("@o:x");
    assert_eq!(g.check("@o:x", "hotspot", None, 2001), Access::NeedPassword);
    // A session belongs to one sender only.
    g.open_session("@o:x", "hunter22", 3000);
    assert_eq!(
        g.check("@friend:x", "hotspot", None, 3001),
        Access::NeedPassword
    );
    // Lockout kills the session.
    for _ in 0..5 {
        g.check("@o:x", "hotspot", Some("bad"), 3002);
    }
    assert!(matches!(
        g.check("@o:x", "hotspot", None, 3003),
        Access::LockedOut { .. }
    ));
}

#[test]
fn commands_are_parsed() {
    assert_eq!(
        parse_message("/status"),
        Parsed::Command {
            name: "status".into(),
            args: String::new()
        }
    );
    assert_eq!(
        parse_message("  /PC-Restart  my secret  pw "),
        Parsed::Command {
            name: "pc-restart".into(),
            args: "my secret  pw".into()
        }
    );
    assert_eq!(
        parse_message("what's the weather"),
        Parsed::Chat("what's the weather".into())
    );
    assert_eq!(
        parse_message("buy milk #later"),
        Parsed::Later("buy milk".into())
    );
    assert_eq!(
        parse_message("#Desktop open https://x.org"),
        Parsed::Later("open https://x.org".into())
    );
    assert_eq!(
        parse_message("see #laterfoo"),
        Parsed::Chat("see #laterfoo".into())
    );
    assert_eq!(parse_message("   "), Parsed::Empty);
    assert_eq!(Cmd::lookup("hotspot"), Some(Cmd::Hotspot));
    assert_eq!(Cmd::lookup("rm"), None);
    for c in [Cmd::Hotspot, Cmd::Backup, Cmd::PcOn, Cmd::PcRestart] {
        assert!(c.sensitive());
    }
    for c in [Cmd::Status, Cmd::Temps, Cmd::Help, Cmd::Auth, Cmd::Lock] {
        assert!(!c.sensitive());
    }
    assert_eq!(
        split_password(Cmd::Auth, "hunter2 x"),
        (vec![], Some("hunter2 x".into()))
    );
    assert_eq!(
        split_password(Cmd::Hotspot, "off hunter2"),
        (vec!["off".to_owned()], Some("hunter2".into()))
    );
    assert_eq!(
        split_password(Cmd::Hotspot, "off"),
        (vec!["off".to_owned()], None)
    );
    assert_eq!(split_password(Cmd::Hotspot, ""), (vec![], None));
    assert_eq!(
        split_password(Cmd::PcOn, " hunter2 "),
        (vec![], Some("hunter2".into()))
    );
    assert_eq!(split_password(Cmd::Backup, ""), (vec![], None));
}

#[test]
fn only_the_owner_is_obeyed_by_default() {
    let cfg = MatrixConfig {
        owner: "@me:x.org".into(),
        ..MatrixConfig::default()
    };
    let a = AllowList::from_config(&cfg);
    assert!(a.obeys("@me:x.org", "!any:x.org"));
    assert!(!a.obeys("@evil:x.org", "!any:x.org"));
    assert!(!a.obeys("", "!any:x.org"));
    assert!(!a.obeys("@me:x.org.evil.org", "!any:x.org"));
    let cfg = MatrixConfig {
        owner: "@me:x.org".into(),
        allowed_rooms: vec!["!home:x.org".into()],
        allowed_senders: vec!["@wife:x.org".into()],
        ..MatrixConfig::default()
    };
    let a = AllowList::from_config(&cfg);
    assert!(a.obeys("@me:x.org", "!home:x.org") && a.obeys("@wife:x.org", "!home:x.org"));
    assert!(!a.obeys("@me:x.org", "!other:x.org"));
    assert!(
        !AllowList::from_config(&MatrixConfig::default()).obeys("@me:x.org", "!r"),
        "no owner configured = nobody"
    );
}

#[test]
fn later_queue_saves_lists_and_deletes() {
    let dir = std::env::temp_dir().join(format!("homepod-later-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let q = LaterQueue::new_in(&dir);
    assert!(q.add("   ").is_err());
    let a = q.add("read the paper").unwrap();
    let b = q.add("https://example.org").unwrap();
    assert_eq!((a.id, b.id), (1, 2));
    assert_eq!(
        LaterQueue::new_in(&dir).list().len(),
        2,
        "survives a restart"
    );
    assert!(q.remove(1) && !q.remove(1));
    assert_eq!(q.list()[0].id, 2);
    assert_eq!(q.add("c").unwrap().id, 3);
    assert_eq!(q.clear(), 2);
    assert!(q.list().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn call_session_rules() {
    let mut c = CallSession::new("Listen Mode!");
    assert!(!c.speaker_muted());
    assert_eq!(c.tts_route(), TtsRoute::Room);
    c.ring();
    assert!(!c.speaker_muted(), "still ringing: nobody is talking yet");
    c.accept();
    assert!(c.speaker_muted());
    assert_eq!(c.tts_route(), TtsRoute::CallOnly);
    assert_eq!(c.on_speech("hello there"), SpeechAction::Process);
    assert_eq!(c.listen_in_event(), None);
    // The passphrase starts listen-in; the indicator event is always produced.
    assert_eq!(
        c.on_speech("listen mode"),
        SpeechAction::ListenInChanged(true)
    );
    assert!(c.speaker_muted() && c.listening_in());
    assert_eq!(c.tts_route(), TtsRoute::CallOnly);
    assert_eq!(c.listen_in_event(), Some(true));
    assert_eq!(c.listen_in_event(), None, "taken once");
    // During listen-in everything else is ignored, even near-misses.
    for s in [
        "hello",
        "listen",
        "listen mode please",
        "stop listening",
        "",
    ] {
        assert_eq!(c.on_speech(s), SpeechAction::Ignore, "{s:?}");
        assert!(c.speaker_muted() && c.listening_in());
    }
    assert_eq!(c.listen_in_event(), None);
    assert_eq!(
        c.on_speech("  LISTEN   mode. "),
        SpeechAction::ListenInChanged(false)
    );
    assert_eq!(c.listen_in_event(), Some(false));
    assert!(c.speaker_muted() && !c.listening_in());
    c.end();
    assert!(!c.speaker_muted());
    assert_eq!(c.tts_route(), TtsRoute::Room);
}

#[test]
fn ending_a_call_during_listen_in_clears_the_badge() {
    let bus = Bus::new();
    let mut rx = bus.subscribe();
    let mut c = CallSession::new("");
    c.ring();
    c.accept();
    assert_eq!(
        c.on_speech("listen mode"),
        SpeechAction::ListenInChanged(true),
        "empty passphrase falls back to the default"
    );
    c.emit_indicator(&bus);
    assert_eq!(rx.try_recv().unwrap(), Event::ListenIn(true));
    c.end();
    c.emit_indicator(&bus);
    assert_eq!(rx.try_recv().unwrap(), Event::ListenIn(false));
    c.emit_indicator(&bus);
    assert!(rx.try_recv().is_err());
    assert_eq!(CALLS_SUPPORTED, cfg!(feature = "calls"));
}

#[test]
fn sync_answer_is_digested() {
    let v = json!({
        "next_batch": "s2",
        "rooms": {
            "join": {
                "!r:x": {
                    "state": {"events": [{"type": "m.room.encryption", "sender": "@me:x"}]},
                    "timeline": {"events": [
                        {"type": "m.room.message", "sender": "@me:x", "event_id": "$1", "content": {"msgtype": "m.text", "body": "/status"}},
                        {"type": "m.room.message", "sender": "@dexa:x", "event_id": "$2", "content": {"msgtype": "m.text", "body": "my own reply"}},
                        {"type": "m.room.message", "sender": "@me:x", "event_id": "$3", "content": {"msgtype": "m.notice", "body": "notice"}},
                        {"type": "m.room.message", "sender": "@me:x", "event_id": "$4", "content": {"msgtype": "m.text", "body": "* fixed", "m.relates_to": {"rel_type": "m.replace"}}},
                        {"type": "m.call.invite", "sender": "@me:x", "event_id": "$5", "content": {"call_id": "c1"}},
                        {"type": "m.room.encrypted", "sender": "@me:x", "event_id": "$6", "content": {}}
                    ]}
                }
            },
            "invite": {"!inv:x": {"invite_state": {"events": [{"type": "m.room.member", "sender": "@me:x", "state_key": "@dexa:x", "content": {"membership": "invite"}}]}}}
        }
    });
    let d = digest_sync(&v, "@dexa:x");
    assert_eq!(d.next_batch.as_deref(), Some("s2"));
    assert_eq!(
        d.messages,
        vec![Incoming {
            room: "!r:x".into(),
            sender: "@me:x".into(),
            event_id: "$1".into(),
            body: "/status".into()
        }]
    );
    assert_eq!(d.encrypted_rooms, vec!["!r:x".to_owned()]);
    assert_eq!(
        d.calls,
        vec![CallInvite {
            room: "!r:x".into(),
            sender: "@me:x".into(),
            call_id: "c1".into(),
            ..CallInvite::default()
        }]
    );
    assert_eq!(d.unreadable, vec![("!r:x".to_owned(), "@me:x".to_owned())]);
    assert_eq!(d.invites, vec![("!inv:x".to_owned(), "@me:x".to_owned())]);
    assert_eq!(digest_sync(&json!({}), "@dexa:x"), Digest::default());
}

#[test]
fn lecture_tag_and_media_are_found() {
    assert_eq!(lecture_tag("#lecture Physics"), Some("Physics".into()));
    assert_eq!(
        lecture_tag("board #Lecture Computer Science #later"),
        Some("Computer Science".into())
    );
    assert_eq!(lecture_tag("#lecture"), Some(String::new()));
    assert_eq!(lecture_tag("lecture notes"), None);
    let v = json!({"rooms": {"join": {"!r:x": {"timeline": {"events": [
        {"type": "m.room.message", "sender": "@me:x", "event_id": "$a", "origin_server_ts": 5000, "content": {"msgtype": "m.audio", "body": "#lecture Math", "filename": "memo.m4a", "url": "mxc://x/abc"}},
        {"type": "m.room.message", "sender": "@me:x", "event_id": "$b", "origin_server_ts": 6000, "content": {"msgtype": "m.image", "body": "IMG_1.jpg", "url": "mxc://x/def"}},
        {"type": "m.room.message", "sender": "@me:x", "event_id": "$c", "origin_server_ts": 7000, "content": {"msgtype": "m.image", "body": "#lecture", "url": "mxc://x/ghi"}}
    ]}}}}});
    let d = digest_sync(&v, "@dexa:x");
    assert_eq!(
        d.lecture_media
            .iter()
            .map(|m| (m.kind, m.mxc.as_str()))
            .collect::<Vec<_>>(),
        [("audio", "mxc://x/abc"), ("image", "mxc://x/ghi")]
    );
    assert_eq!(d.lecture_media[0].ts_ms, 5000);
}

#[test]
fn homeserver_must_be_https() {
    assert_eq!(
        clean_homeserver("https://matrix.org/"),
        Some("https://matrix.org".into())
    );
    assert_eq!(
        clean_homeserver("http://127.0.0.1:8008"),
        Some("http://127.0.0.1:8008".into())
    );
    assert_eq!(clean_homeserver("http://matrix.org"), None);
    assert_eq!(clean_homeserver("http://127.0.0.1.evil.org"), None);
    assert_eq!(clean_homeserver(""), None);
    assert_eq!(enc("!room:x.org"), "%21room%3Ax.org");
}

// ---- the whole message flow against a local mock homeserver
