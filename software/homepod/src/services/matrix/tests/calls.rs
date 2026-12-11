//! Tests of whole voice calls with fake media and a fake brain: answer, timeouts and strangers.

use super::call_events::inv;
use super::call_rig::{call_rig, drain_bus, long_limits, sent, signal, until};

use super::*;

#[tokio::test]
#[allow(clippy::await_holding_lock)] // the speaker-gate test lock is held for the whole test on purpose
async fn a_call_is_answered_talks_only_into_the_call_and_releases_everything_on_hangup() {
    let _gate = crate::voice::tts::CALL_GATE_TEST
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let mut r = call_rig("call", long_limits()).await;
    r.m.handle_digest(
        Digest {
            calls: vec![inv("c1", "@me:x")],
            ..Digest::default()
        },
        false,
    )
    .await;
    until("answer + candidates sent", || {
        !sent(&r.log, "m.call.answer").is_empty() && !sent(&r.log, "m.call.candidates").is_empty()
    })
    .await;
    let answer = &sent(&r.log, "m.call.answer")[0];
    assert_eq!(
        (
            answer["call_id"].as_str(),
            answer["version"].as_str(),
            answer["answer"]["sdp"].as_str()
        ),
        (Some("c1"), Some("1"), Some("ANSWER-SDP"))
    );
    assert_eq!(answer["party_id"].as_str().unwrap(), r.m.party_id);
    let cands = &sent(&r.log, "m.call.candidates")[0]["candidates"];
    assert_eq!(cands[0]["sdpMid"], "audio0");
    assert_eq!(cands[1]["candidate"], "", "end of candidates (version 1)");
    assert!(
        r.log
            .lock()
            .unwrap()
            .iter()
            .any(|(l, _)| l.contains("/voip/turnServer")),
        "TURN servers are asked for"
    );
    assert!(r
        .log
        .lock()
        .unwrap()
        .iter()
        .all(|(l, b)| !l.contains("tok_secret") && !b.contains("tok_secret")));
    // The room speaker is held silent from the answer on (alarms still ring).
    assert!(!crate::voice::tts::local_output_allowed(
        crate::voice::tts::LocalSound::Speech
    ));
    assert!(!crate::voice::tts::local_output_allowed(
        crate::voice::tts::LocalSound::Chime
    ));
    assert!(crate::voice::tts::local_output_allowed(
        crate::voice::tts::LocalSound::Alarm
    ));
    assert_eq!(r.m.status_json()["in_call"], true);

    let (mut ctl, ev) = r.media.ends.lock().unwrap().pop().unwrap();
    let mut ctls = Vec::new();
    let take = |ctl: &mut tokio::sync::mpsc::UnboundedReceiver<MediaCtl>,
                ctls: &mut Vec<MediaCtl>| {
        while let Ok(c) = ctl.try_recv() {
            ctls.push(c);
        }
    };
    // Trickle from the caller reaches the media; another sender's candidates do not.
    r.m.handle_digest(
        Digest {
            call_signals: vec![signal(
                "c1",
                CallSignalKind::Candidates(vec![
                    "candidate:9 1 udp 1 10.0.0.9 6000 typ host".into(),
                    String::new(),
                ]),
            )],
            ..Digest::default()
        },
        false,
    )
    .await;
    let mut evil = signal("c1", CallSignalKind::Hangup("x".into()));
    evil.sender = "@evil:x".into();
    r.m.handle_digest(
        Digest {
            call_signals: vec![evil],
            ..Digest::default()
        },
        false,
    )
    .await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    take(&mut ctl, &mut ctls);
    assert_eq!(
        ctls,
        vec![MediaCtl::RemoteCandidate(
            "candidate:9 1 udp 1 10.0.0.9 6000 typ host".into()
        )]
    );
    assert!(
        r.m.active_call.lock().unwrap().is_some(),
        "a stranger cannot hang up the call"
    );

    // The caller speaks: transcribed, answered, the answer is synthesized INTO THE CALL.
    ev.send(MediaEvent::Connected).unwrap();
    r.brain.heard.lock().unwrap().extend([
        "What time is it?".to_owned(),
        "Listen mode.".into(),
        "anything else".into(),
        "listen mode".into(),
    ]);
    let utt = || MediaEvent::Utterance(vec![500; 8000]);
    ev.send(utt()).unwrap();
    until("the reply is played into the call", || {
        take(&mut ctl, &mut ctls);
        ctls.iter().any(|c| matches!(c, MediaCtl::Play { .. }))
    })
    .await;
    assert!(ctls
        .iter()
        .any(|c| matches!(c, MediaCtl::Play { rate: 24_000, pcm } if !pcm.is_empty())));
    assert_eq!(r.brain.replies.load(Ordering::SeqCst), 1);
    // A too short sound is not sent to speech-to-text.
    ev.send(MediaEvent::Utterance(vec![500; 100])).unwrap();

    // The passphrase: listen-in on (mic into the call, badge + LED event), the assistant stops answering.
    ctls.clear();
    ev.send(utt()).unwrap();
    until("listen-in starts", || {
        take(&mut ctl, &mut ctls);
        ctls.contains(&MediaCtl::RoomMic(true))
    })
    .await;
    assert!(ctls.contains(&MediaCtl::ClearPlayback));
    assert!(drain_bus(&mut r.bus_rx).contains(&Event::ListenIn(true)));
    ev.send(utt()).unwrap(); // "anything else": ignored
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(
        r.brain.replies.load(Ordering::SeqCst),
        1,
        "no assistant during listen-in"
    );

    // A second call while in this one: busy.
    r.m.handle_digest(
        Digest {
            calls: vec![inv("c2", "@me:x")],
            ..Digest::default()
        },
        false,
    )
    .await;
    let hangups = sent(&r.log, "m.call.hangup");
    assert!(
        hangups
            .iter()
            .any(|h| h["call_id"] == "c2" && h["reason"] == "user_busy"),
        "{hangups:?}"
    );
    assert_eq!(r.media.started.load(Ordering::SeqCst), 1);

    // The caller hangs up during listen-in: media stopped, badge off, speaker free, nothing sent for c1.
    ctls.clear();
    r.m.handle_digest(
        Digest {
            call_signals: vec![signal("c1", CallSignalKind::Hangup("user_hangup".into()))],
            ..Digest::default()
        },
        false,
    )
    .await;
    until("the call is over", || {
        r.m.active_call.lock().unwrap().is_none()
    })
    .await;
    take(&mut ctl, &mut ctls);
    assert!(ctls.contains(&MediaCtl::Stop));
    assert!(drain_bus(&mut r.bus_rx).contains(&Event::ListenIn(false)));
    assert!(crate::voice::tts::local_output_allowed(
        crate::voice::tts::LocalSound::Speech
    ));
    assert!(
        !sent(&r.log, "m.call.hangup")
            .iter()
            .any(|h| h["call_id"] == "c1"),
        "the caller ended it"
    );
    let _ = std::fs::remove_dir_all(&r.dir);
}

#[tokio::test]
#[allow(clippy::await_holding_lock)] // the speaker-gate test lock is held for the whole test on purpose
async fn timeouts_hang_up_and_release_the_speaker() {
    let _gate = crate::voice::tts::CALL_GATE_TEST
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    // No audio connection within the connect timeout.
    let limits = CallLimits {
        connect: Duration::from_millis(300),
        ..long_limits()
    };
    let r = call_rig("timeout", limits).await;
    r.m.handle_digest(
        Digest {
            calls: vec![inv("c1", "@me:x")],
            ..Digest::default()
        },
        false,
    )
    .await;
    until("hangup after the connect timeout", || {
        sent(&r.log, "m.call.hangup")
            .iter()
            .any(|h| h["call_id"] == "c1")
    })
    .await;
    assert_eq!(sent(&r.log, "m.call.hangup")[0]["reason"], "ice_failed");
    until("released", || r.m.active_call.lock().unwrap().is_none()).await;
    assert!(crate::voice::tts::local_output_allowed(
        crate::voice::tts::LocalSound::Speech
    ));
    let (mut ctl, _ev) = r.media.ends.lock().unwrap().pop().unwrap();
    let mut got = Vec::new();
    while let Ok(c) = ctl.try_recv() {
        got.push(c);
    }
    assert!(got.contains(&MediaCtl::Stop));

    // Maximum call length, and the listen-in cap, with the media connected.
    let limits = CallLimits {
        max_call: Duration::from_millis(1200),
        listen_cap: Duration::from_millis(300),
        ..long_limits()
    };
    let mut r = call_rig("maxlen", limits).await;
    r.m.handle_digest(
        Digest {
            calls: vec![inv("c5", "@me:x")],
            ..Digest::default()
        },
        false,
    )
    .await;
    until("answered", || !sent(&r.log, "m.call.answer").is_empty()).await;
    let (mut ctl, ev) = r.media.ends.lock().unwrap().pop().unwrap();
    ev.send(MediaEvent::Connected).unwrap();
    r.brain
        .heard
        .lock()
        .unwrap()
        .push_back("listen mode".into());
    ev.send(MediaEvent::Utterance(vec![500; 8000])).unwrap();
    let mut ctls = Vec::new();
    until("listen-in capped", || {
        while let Ok(c) = ctl.try_recv() {
            ctls.push(c);
        }
        ctls.contains(&MediaCtl::RoomMic(true)) && ctls.contains(&MediaCtl::RoomMic(false))
    })
    .await;
    let events = drain_bus(&mut r.bus_rx);
    assert!(
        events.contains(&Event::ListenIn(true)) && events.contains(&Event::ListenIn(false)),
        "{events:?}"
    );
    until("hangup at the maximum length", || {
        sent(&r.log, "m.call.hangup")
            .iter()
            .any(|h| h["call_id"] == "c5" && h["reason"] == "user_hangup")
    })
    .await;
    until("released", || r.m.active_call.lock().unwrap().is_none()).await;
    assert!(crate::voice::tts::local_output_allowed(
        crate::voice::tts::LocalSound::Speech
    ));

    // The media itself ends (no audio from the caller for too long): hang up.
    let r = call_rig("nomedia", long_limits()).await;
    r.m.handle_digest(
        Digest {
            calls: vec![inv("c6", "@me:x")],
            ..Digest::default()
        },
        false,
    )
    .await;
    until("answered", || !sent(&r.log, "m.call.answer").is_empty()).await;
    let (_ctl, ev) = r.media.ends.lock().unwrap().pop().unwrap();
    ev.send(MediaEvent::Connected).unwrap();
    ev.send(MediaEvent::Ended("no audio from the caller".into()))
        .unwrap();
    until("hangup", || {
        sent(&r.log, "m.call.hangup")
            .iter()
            .any(|h| h["call_id"] == "c6")
    })
    .await;
    until("released", || r.m.active_call.lock().unwrap().is_none()).await;
    let _ = std::fs::remove_dir_all(&r.dir);
}

#[tokio::test]
#[allow(clippy::await_holding_lock)] // the speaker-gate test lock is held for the whole test on purpose
async fn strangers_and_encrypted_rooms_get_no_call() {
    let _gate = crate::voice::tts::CALL_GATE_TEST
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let r = call_rig("deny", long_limits()).await;
    r.m.handle_digest(
        Digest {
            calls: vec![inv("c7", "@evil:x")],
            ..Digest::default()
        },
        false,
    )
    .await;
    assert!(
        r.log.lock().unwrap().is_empty(),
        "a stranger's call gets no answer at all"
    );
    r.m.handle_digest(
        Digest {
            encrypted_rooms: vec!["!r:x".into()],
            calls: vec![inv("c8", "@me:x")],
            ..Digest::default()
        },
        false,
    )
    .await;
    assert!(sent(&r.log, "m.call.reject")
        .iter()
        .any(|v| v["call_id"] == "c8"));
    assert!(sent(&r.log, "m.room.message")
        .iter()
        .any(|v| v["body"] == CALL_ENCRYPTED_TEXT));
    assert_eq!(r.media.started.load(Ordering::SeqCst), 0);
    // Config switch: calls_enabled = false declines politely, like a build without the feature.
    let mut r2 = call_rig("disabled", long_limits()).await;
    Arc::get_mut(&mut r2.m).unwrap().cfg.calls_enabled = false;
    r2.m.handle_digest(
        Digest {
            calls: vec![inv("c9", "@me:x")],
            ..Digest::default()
        },
        false,
    )
    .await;
    assert!(sent(&r2.log, "m.room.message")
        .iter()
        .any(|v| v["body"] == CALL_REJECT_TEXT));
    assert_eq!(r2.media.started.load(Ordering::SeqCst), 0);
    for d in [&r.dir, &r2.dir] {
        let _ = std::fs::remove_dir_all(d);
    }
}
