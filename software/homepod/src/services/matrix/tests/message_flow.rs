//! Tests of the message flow against a mock homeserver: gating, password echo, missing hash.

use super::rules::sha_of;
use super::*;

#[tokio::test]
async fn message_flow_gates_commands_and_never_echoes_the_password() {
    let (base, log) = mock_server().await;
    let dir = std::env::temp_dir().join(format!("homepod-matrix-flow-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let host = Arc::new(FakeHost {
        asked: AtomicUsize::new(0),
        restarts: AtomicUsize::new(0),
    });
    let m = bot(
        base.clone(),
        Some(&sha_of("open-sesame")),
        host.clone(),
        &dir,
    );
    let bodies = |log: &Arc<Mutex<Vec<(String, String)>>>| {
        log.lock()
            .unwrap()
            .iter()
            .map(|(l, b)| format!("{l} {b}"))
            .collect::<Vec<_>>()
    };

    // A stranger is ignored: nothing is sent, nothing is run.
    m.handle_message(&msg("@evil:x", "/pc-restart open-sesame"))
        .await;
    m.handle_message(&msg("@evil:x", "hello")).await;
    assert!(log.lock().unwrap().is_empty());
    assert_eq!(
        host.asked.load(Ordering::SeqCst) + host.restarts.load(Ordering::SeqCst),
        0
    );

    // The owner: an open command, then a sensitive one without and with a wrong password.
    m.handle_message(&msg("@me:x", "/status")).await;
    m.handle_message(&msg("@me:x", "/pc-restart")).await;
    m.handle_message(&msg("@me:x", "/pc-restart wrong-pass"))
        .await;
    assert_eq!(
        host.restarts.load(Ordering::SeqCst),
        0,
        "not run without the right password"
    );
    m.handle_message(&msg("@me:x", "/pc-restart open-sesame"))
        .await;
    assert_eq!(host.restarts.load(Ordering::SeqCst), 1);
    m.handle_message(&msg("@me:x", "/pc-restart")).await;
    assert_eq!(
        host.restarts.load(Ordering::SeqCst),
        1,
        "a one-off password opens no session"
    );
    m.handle_message(&msg("@me:x", "/auth open-sesame")).await;
    m.handle_message(&msg("@me:x", "/hotspot off")).await;
    m.handle_message(&msg("@me:x", "buy milk #later")).await;
    m.handle_message(&msg("@me:x", "What is the capital of France?"))
        .await;
    assert_eq!(host.asked.load(Ordering::SeqCst), 1);
    assert_eq!(m.later.list()[0].text, "buy milk");

    let all = bodies(&log);
    // The password never appears in anything the bot sent, and every password message was redacted.
    assert!(
        all.iter()
            .all(|l| !l.contains("open-sesame") && !l.contains("wrong-pass")),
        "{all:#?}"
    );
    let sends: Vec<&String> = all
        .iter()
        .filter(|l| l.contains("/send/m.room.message/"))
        .collect();
    let redacts = all.iter().filter(|l| l.contains("/redact/%24e1/")).count();
    assert_eq!(
        redacts, 4,
        "wrong, right, /pc-restart again does not count (no args), /auth: {all:#?}"
    );
    assert!(sends.iter().any(|l| l.contains("status-ok")));
    assert!(sends
        .iter()
        .any(|l| l.contains("needs the command password")));
    assert!(sends
        .iter()
        .any(|l| l.contains("Wrong password. 4 attempts left")));
    assert!(sends.iter().any(|l| l.contains("restarting")));
    assert!(sends.iter().any(|l| l.contains("Unlocked for 10 minutes")));
    assert!(
        sends.iter().any(|l| l.contains("hotspot false")),
        "session lets /hotspot off through"
    );
    assert!(sends.iter().any(|l| l.contains("Saved for the desktop")));
    assert!(sends
        .iter()
        .any(|l| l.contains("answer to: What is the capital of France?")));
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn without_a_hash_sensitive_commands_are_off_and_calls_are_rejected() {
    let (base, log) = mock_server().await;
    let dir = std::env::temp_dir().join(format!("homepod-matrix-nohash-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let host = Arc::new(FakeHost {
        asked: AtomicUsize::new(0),
        restarts: AtomicUsize::new(0),
    });
    let m = Arc::new(bot(base, None, host.clone(), &dir));
    m.handle_message(&msg("@me:x", "/pc-restart anything"))
        .await;
    assert_eq!(host.restarts.load(Ordering::SeqCst), 0);
    let digest = Digest {
        calls: vec![
            CallInvite {
                room: "!r:x".into(),
                sender: "@me:x".into(),
                call_id: "c9".into(),
                version: CallVersion::V1,
                ..CallInvite::default()
            },
            CallInvite {
                room: "!r:x".into(),
                sender: "@evil:x".into(),
                call_id: "c10".into(),
                ..CallInvite::default()
            },
        ],
        encrypted_rooms: vec!["!enc:x".into()],
        ..Digest::default()
    };
    m.handle_digest(digest, false).await;
    let all: Vec<String> = log
        .lock()
        .unwrap()
        .iter()
        .map(|(l, b)| format!("{l} {b}"))
        .collect();
    assert!(all.iter().any(|l| l.contains("switched off")), "{all:#?}");
    assert!(all
        .iter()
        .any(|l| l.contains("/send/m.call.reject/") && l.contains("c9")));
    assert!(all
        .iter()
        .any(|l| l.contains("Voice calls are not available yet")));
    assert!(
        !all.iter().any(|l| l.contains("c10")),
        "calls from others get no answer"
    );
    assert_eq!(m.status_json()["encrypted_rooms"][0], "!enc:x");
    assert_eq!(m.status_json()["commands_enabled"], false);
    // Initial sync: old messages are not acted on.
    let before = log.lock().unwrap().len();
    m.handle_digest(
        Digest {
            messages: vec![msg("@me:x", "/status")],
            ..Digest::default()
        },
        true,
    )
    .await;
    assert_eq!(log.lock().unwrap().len(), before);
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- calls: event parsing, rules, content
