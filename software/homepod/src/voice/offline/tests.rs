//! Tests of `offline`.

use super::*;

#[test]
fn spoken_numbers_and_timers() {
    assert_eq!(
        parse_intent("set a timer for five minutes"),
        OfflineIntent::Timer { seconds: 300 }
    );
    assert_eq!(
        parse_intent("timer twenty five minutes"),
        OfflineIntent::Timer { seconds: 1500 }
    );
    assert_eq!(
        parse_intent("set a timer for one hour and thirty minutes"),
        OfflineIntent::Timer { seconds: 5400 }
    );
    assert_eq!(
        parse_intent("start a timer for a minute"),
        OfflineIntent::Timer { seconds: 60 }
    );
    assert_eq!(
        parse_intent("timer for half an hour"),
        OfflineIntent::Timer { seconds: 1800 }
    );
    assert_eq!(
        parse_intent("timer 90 seconds"),
        OfflineIntent::Timer { seconds: 90 }
    );
    assert_eq!(
        parse_intent("timer ten"),
        OfflineIntent::Timer { seconds: 600 }
    );
    assert_eq!(parse_intent("set a timer"), OfflineIntent::Unknown);
}

#[test]
fn alarms_clock_volume_and_music() {
    assert_eq!(
        parse_intent("set an alarm for seven thirty"),
        OfflineIntent::Alarm {
            hour: 7,
            minute: 30
        }
    );
    assert_eq!(
        parse_intent("wake me up at six"),
        OfflineIntent::Alarm { hour: 6, minute: 0 }
    );
    assert_eq!(
        parse_intent("alarm at six forty five p m"),
        OfflineIntent::Alarm {
            hour: 18,
            minute: 45
        }
    );
    assert_eq!(
        parse_intent("set an alarm for half past eight"),
        OfflineIntent::Alarm {
            hour: 8,
            minute: 30
        }
    );
    assert_eq!(parse_intent("alarm at ninety"), OfflineIntent::Unknown);

    assert_eq!(parse_intent("what time is it"), OfflineIntent::Time);
    assert_eq!(parse_intent("what's the date today"), OfflineIntent::Date);
    assert_eq!(parse_intent("volume up"), OfflineIntent::VolumeUp);
    assert_eq!(
        parse_intent("turn the volume down"),
        OfflineIntent::VolumeDown
    );
    assert_eq!(parse_intent("volume forty"), OfflineIntent::Volume(40));
    assert_eq!(parse_intent("play some music"), OfflineIntent::Music(None));
    assert_eq!(
        parse_intent("play miles davis"),
        OfflineIntent::Music(Some("miles davis".into()))
    );
    assert_eq!(parse_intent("stop"), OfflineIntent::Stop);
    assert_eq!(
        parse_intent("what is the capital of peru"),
        OfflineIntent::Unknown
    );
}

#[tokio::test]
async fn local_commands_run_without_any_network() {
    let dir = std::env::temp_dir().join(format!("homepod-offline-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let bus = Bus::new();
    let st = ServiceState::new_for_test(bus.clone(), Arc::new(Config::default()), dir.clone());

    assert_eq!(
        execute(OfflineIntent::Timer { seconds: 300 }, &st, &bus).await,
        "Timer set for 5 minutes."
    );
    assert_eq!(st.timers.list_all().0.len(), 1);
    assert_eq!(
        execute(OfflineIntent::Alarm { hour: 7, minute: 5 }, &st, &bus).await,
        "Alarm set for 07:05."
    );
    assert_eq!(st.timers.list_all().1.len(), 1);
    assert!(execute(OfflineIntent::Music(None), &st, &bus)
        .await
        .contains("No offline music"));
    assert!(execute(OfflineIntent::Time, &st, &bus)
        .await
        .starts_with("It is "));
    assert_eq!(
        execute(OfflineIntent::Unknown, &st, &bus).await,
        OFFLINE_HELP
    );

    // Vosk / Piper are not installed here: an error, never a panic.
    let cfg = OfflineVoiceConfig {
        vosk_model: dir.join("none").to_string_lossy().into(),
        ..Default::default()
    };
    assert!(transcribe(&cfg, &[0i16; 1600]).await.is_err());
    let cfg = OfflineVoiceConfig {
        piper_model: dir.join("none.onnx").to_string_lossy().into(),
        ..Default::default()
    };
    assert!(speak(&cfg, "hello").await.is_err());
    let _ = std::fs::remove_dir_all(&dir);
}
