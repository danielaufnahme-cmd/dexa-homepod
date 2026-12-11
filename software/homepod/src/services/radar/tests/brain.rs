//! Tests of the radar brain (camera verification, logs, saved toggles) and the config defaults.

use super::super::*;

use super::fixtures::{brain, has, present_input};

#[test]
fn a_person_arrives_with_camera_verification() {
    let t0 = Instant::now();
    let s = |ms: u64| t0 + Duration::from_millis(ms);
    let mut b = brain(true);
    assert!(b
        .tick(&present_input(120, true), s(0))
        .iter()
        .all(|a| matches!(a, Act::HoldNotifications(_))));
    let acts = b.tick(&present_input(120, true), s(1300));
    assert!(has(&acts, |a| *a == Act::RequestVerify));
    assert!(has(&acts, |a| *a == Act::CameraSleep(false)));
    assert!(
        !has(&acts, |a| matches!(
            a,
            Act::Emit(Event::RadarPresence { .. })
        )),
        "no verdict before the camera answers"
    );
    // The answer: a person.
    let acts = b.on_verify(TargetKind::Person, 0.9, s(2000));
    assert!(has(&acts, |a| matches!(
        a,
        Act::Emit(Event::RadarPresence {
            present: true,
            target: TargetKind::Person,
            ..
        })
    )));
    assert!(has(&acts, |a| *a == Act::Emit(Event::WakeScreen)));
    assert!(has(&acts, |a| *a == Act::Greeting));
    assert!(has(&acts, |a| *a == Act::AwayAlert));
    assert!(!has(&acts, |a| matches!(a, Act::PetLog(_))));
    // Someone within 150 cm releases held notifications.
    let acts = b.tick(&present_input(120, true), s(2500));
    assert!(has(&acts, |a| *a == Act::HoldNotifications(false)));
}

#[test]
fn a_dog_wakes_nothing_and_is_logged() {
    let t0 = Instant::now();
    let s = |ms: u64| t0 + Duration::from_millis(ms);
    let mut b = brain(true);
    b.tick(&present_input(100, true), s(0));
    b.tick(&present_input(100, true), s(1300));
    let acts = b.on_verify(TargetKind::Dog, 0.8, s(1500));
    assert!(has(&acts, |a| *a == Act::PetLog(TargetKind::Dog)));
    assert!(
        has(&acts, |a| *a == Act::CameraSleep(true)),
        "camera back to sleep"
    );
    for bad in [Act::Emit(Event::WakeScreen), Act::Greeting, Act::AwayAlert] {
        assert!(!has(&acts, |a| *a == bad), "{bad:?}");
    }
    // No music change and no desk timer for a pet.
    let mut b = brain(false);
    b.playing = true;
    b.tick(&present_input(100, true), s(0));
    let a = b.tick(&present_input(100, true), s(1300));
    assert!(
        has(&a, |x| *x == Act::Greeting),
        "radar only: assumed person"
    );
}

#[test]
fn an_unknown_dark_target_gets_a_dim_clock_and_never_an_alarm() {
    let t0 = Instant::now();
    let s = |ms: u64| t0 + Duration::from_millis(ms);
    let mut b = brain(true);
    b.tick(&present_input(100, false), s(0));
    b.tick(&present_input(100, false), s(1300));
    let acts = b.on_verify(TargetKind::UnknownDark, 0.5, s(1500));
    assert!(has(&acts, |a| matches!(
        a,
        Act::Cmd(Command::SetBrightness(_))
    )));
    assert!(has(&acts, |a| *a == Act::Emit(Event::WakeScreen)));
    assert!(!has(&acts, |a| *a == Act::AwayAlert || *a == Act::Greeting));
}

#[test]
fn the_camera_not_answering_falls_back_to_person() {
    let t0 = Instant::now();
    let s = |ms: u64| t0 + Duration::from_millis(ms);
    let mut b = brain(true);
    b.tick(&present_input(100, true), s(0));
    b.tick(&present_input(100, true), s(1300));
    assert!(!has(
        &b.tick(&present_input(100, true), s(5000)),
        |a| matches!(a, Act::Emit(Event::RadarPresence { .. }))
    ));
    let acts = b.tick(&present_input(100, true), s(10_000));
    assert!(has(&acts, |a| matches!(
        a,
        Act::Emit(Event::RadarPresence {
            target: TargetKind::Person,
            ..
        })
    )));
}

#[test]
fn leaving_pauses_music_gates_the_camera_and_stops_a_meeting() {
    let t0 = Instant::now();
    let s = |ms: u64| t0 + Duration::from_millis(ms);
    let mut b = brain(false);
    b.tick(&present_input(100, true), s(0));
    b.tick(&present_input(100, true), s(1300));
    b.on_event(&Event::Playing(true), s(1400));
    b.on_event(
        &Event::MeetingState {
            recording: true,
            summarizing: false,
            elapsed_s: 5,
        },
        s(1400),
    );
    let empty = Input {
        out_high: Some(false),
        reading: None,
    };
    b.tick(&empty, s(2000));
    // 45 s later: away -> camera sleeps and the music pauses.
    let acts = b.tick(&empty, s(47_000));
    assert!(has(&acts, |a| matches!(
        a,
        Act::Emit(Event::RadarPresence { present: false, .. })
    )));
    assert!(has(&acts, |a| *a == Act::CameraSleep(true)));
    assert!(has(&acts, |a| *a == Act::Cmd(Command::MusicTogglePlay)));
    assert!(!has(&acts, |a| *a == Act::StopMeeting));
    // 180 s of empty room: the meeting stops (once).
    let acts = b.tick(&empty, s(2000 + 180_000));
    assert!(has(&acts, |a| *a == Act::StopMeeting));
    assert!(!has(&b.tick(&empty, s(2000 + 181_000)), |a| *a
        == Act::StopMeeting));
}

#[test]
fn stillness_in_the_dark_logs_sleep_and_stops_the_sound() {
    let t0 = Instant::now();
    let s = |ms: u64| t0 + Duration::from_millis(ms);
    let mut b = brain(false);
    b.on_event(&Event::SleepSound("rain".into()), s(0));
    b.tick(&present_input(150, false), s(0));
    b.tick(&present_input(150, false), s(1300));
    let mut fired = Vec::new();
    for m in 1..=26u64 {
        fired.extend(b.tick(&present_input(150, false), s(1300 + m * 60_000)));
    }
    assert_eq!(
        fired
            .iter()
            .filter(|a| matches!(a, Act::SleepLog { still_minutes: 25 }))
            .count(),
        1
    );
    assert!(has(&fired, |a| *a == Act::StopSleepSound));
}

#[test]
fn distance_ui_follows_the_target_and_the_switch() {
    let t0 = Instant::now();
    let s = |ms: u64| t0 + Duration::from_millis(ms);
    let mut b = brain(false);
    b.tick(&present_input(200, true), s(0));
    let acts = b.tick(&present_input(200, true), s(1300));
    assert!(has(&acts, |a| *a
        == Act::Emit(Event::DistanceUi {
            glance: true,
            touch: false
        })));
    let acts = b.tick(&present_input(40, true), s(1600));
    assert!(has(&acts, |a| *a
        == Act::Emit(Event::DistanceUi {
            glance: false,
            touch: true
        })));
    let mut t = b.toggles.clone();
    t.set("distance_ui", false);
    b.set_toggles(t);
    assert!(has(&b.tick(&present_input(40, true), s(1900)), |a| *a
        == Act::Emit(Event::DistanceUi {
            glance: false,
            touch: false
        })));
}

#[test]
fn toggles_and_logs_are_saved() {
    let dir = std::env::temp_dir().join(format!("homepod-radar-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let svc = RadarService::new_in(crate::bus::Bus::new(), &Config::default(), &dir);
    assert!(!svc.toggles().get("adaptive_volume"), "off by default");
    assert!(svc.toggles().get("camera_gate"));
    svc.set_toggle("adaptive_volume", true).unwrap();
    svc.set_toggle("pet_log", false).unwrap();
    assert!(svc.set_toggle("nonsense", true).is_err());
    let again = RadarService::new_in(crate::bus::Bus::new(), &Config::default(), &dir);
    assert!(again.toggles().get("adaptive_volume") && !again.toggles().get("pet_log"));
    // Pet log: newest first, capped at 50, repeats within 5 minutes are not logged twice.
    again.log_pet(TargetKind::Cat);
    again.log_pet(TargetKind::Cat);
    assert_eq!(again.pet_log().len(), 1);
    assert_eq!(again.pet_log()[0].kind, "cat");
    for i in 0..60 {
        push_capped(
            &pet_log_path(&dir),
            PetSighting {
                time: format!("t{i}"),
                kind: "dog".into(),
            },
            PET_LOG_MAX,
        );
    }
    assert_eq!(again.pet_log().len(), PET_LOG_MAX);
    assert_eq!(again.pet_log()[0].time, "t59");
    // Sleep log is JSON in the state folder and feeds the briefing.
    again.log_sleep(25, "rain");
    assert!(sleep_log_path(&dir).is_file());
    let today = chrono::Local::now().date_naive();
    assert!(last_sleep_sentence(&dir, today).is_some());
    assert!(last_sleep_sentence(&dir, today + chrono::Duration::days(5)).is_none());
    // The snapshot has the fields the panel draws.
    let j = again.snapshot_json();
    assert_eq!(j["online"], false);
    assert_eq!(j["target"], "empty");
    assert_eq!(j["toggles"]["adaptive_volume"], true);
    assert_eq!(again.status_text(), "no radar");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn held_notifications_wait_on_the_bus_and_come_out_in_order() {
    let bus = crate::bus::Bus::new();
    let mut rx = bus.subscribe();
    assert_eq!(bus.hold_notifications(true), 0);
    bus.emit(Event::HealthNudge("stretch".into()));
    bus.emit(Event::Toast("not held".into()));
    bus.emit(Event::HealthNudge("again".into()));
    assert_eq!(bus.held_count(), 2);
    assert_eq!(rx.try_recv().unwrap(), Event::Toast("not held".into()));
    assert!(rx.try_recv().is_err());
    assert_eq!(bus.hold_notifications(false), 2);
    assert_eq!(rx.try_recv().unwrap(), Event::HealthNudge("stretch".into()));
    assert_eq!(rx.try_recv().unwrap(), Event::HealthNudge("again".into()));
}

#[test]
fn config_defaults_match_the_spec() {
    let c = RadarConfig::default();
    assert_eq!(
        (c.out_gpio, c.uart_baud, c.max_distance_cm, c.hold_away_secs),
        (16, 256_000, 300, 45)
    );
    assert_eq!(c.uart_device, "/dev/ttyAMA0");
    assert!(c.verify_with_camera && c.enabled && !c.adaptive_volume);
    assert!(c.ignored_gates.is_empty());
}
