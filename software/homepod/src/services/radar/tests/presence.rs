//! Tests of the presence rules: routing, camera gate, follow-me, meeting, sleep and break nudges.

use super::super::*;
use super::fixtures::{brain, present_input};

#[test]
fn presence_needs_1_2_s_high_and_away_needs_the_hold_time() {
    let t0 = Instant::now();
    let at = |ms: u64| t0 + Duration::from_millis(ms);
    let mut d = PresenceDebouncer::new(45);
    // A 1 s blip is not presence.
    assert_eq!(d.update(true, at(0)), None);
    assert_eq!(d.update(true, at(1000)), None);
    assert_eq!(d.update(false, at(1100)), None);
    // 1.2 s high is.
    assert_eq!(d.update(true, at(2000)), None);
    assert_eq!(d.update(true, at(3100)), None);
    assert_eq!(d.update(true, at(3200)), Some(true));
    assert_eq!(d.update(true, at(4000)), None);
    // Short dropouts do not end it, and the countdown restarts after each.
    assert_eq!(d.update(false, at(5000)), None);
    assert_eq!(d.update(false, at(40_000)), None);
    assert_eq!(d.update(true, at(41_000)), None);
    assert_eq!(d.update(false, at(42_000)), None);
    assert_eq!(d.empty_for(at(50_000)), Duration::from_secs(8));
    assert_eq!(d.update(false, at(86_999)), None);
    assert_eq!(d.update(false, at(87_000)), Some(false));
    assert_eq!(d.update(false, at(90_000)), None);
}

#[test]
fn routing_for_all_five_kinds() {
    let p = route(TargetKind::Person);
    assert!(
        p.wake
            && p.face_gestures
            && p.greeting
            && p.follow_me_resume
            && p.release_notifications
            && p.desk_timer
            && p.away_alert
    );
    assert!(!p.pet_log && !p.night_clock && !p.camera_sleep);
    for pet in [TargetKind::Dog, TargetKind::Cat] {
        let r = route(pet);
        assert!(r.pet_log && r.camera_sleep);
        assert!(
            !r.wake
                && !r.follow_me_resume
                && !r.desk_timer
                && !r.away_alert
                && !r.greeting
                && !r.face_gestures
        );
    }
    let o = route(TargetKind::Other);
    assert_eq!(
        o,
        Routing {
            camera_sleep: true,
            ..Default::default()
        }
    );
    let d = route(TargetKind::UnknownDark);
    assert!(d.night_clock && d.bedside_sleep && !d.away_alert && !d.wake && !d.greeting);
    assert_eq!(
        route(TargetKind::Empty),
        Routing {
            camera_sleep: true,
            ..Default::default()
        }
    );
    assert_eq!(parse_kind("dog"), Some(TargetKind::Dog));
    assert_eq!(parse_kind("unknown_dark"), Some(TargetKind::UnknownDark));
    assert_eq!(parse_kind("banana"), None);
    assert_eq!(kind_name(TargetKind::Cat), "cat");
}

#[test]
fn camera_gate_and_distance_ui() {
    assert!(camera_should_sleep(true, false, None));
    assert!(!camera_should_sleep(true, true, Some(TargetKind::Person)));
    assert!(camera_should_sleep(true, true, Some(TargetKind::Dog)));
    assert!(camera_should_sleep(true, true, Some(TargetKind::Other)));
    assert!(
        !camera_should_sleep(false, false, None),
        "switched off: never held asleep"
    );
    assert!(!camera_should_sleep(true, true, None), "kind not known yet");

    use DistanceMode::*;
    assert_eq!(distance_mode(Normal, Some(151)), Glance);
    assert_eq!(distance_mode(Normal, Some(150)), Normal);
    assert_eq!(distance_mode(Normal, Some(59)), Touch);
    assert_eq!(distance_mode(Normal, Some(60)), Normal);
    // Hysteresis: it takes 10 cm more to leave a mode.
    assert_eq!(distance_mode(Glance, Some(145)), Glance);
    assert_eq!(distance_mode(Glance, Some(139)), Normal);
    assert_eq!(distance_mode(Touch, Some(65)), Touch);
    assert_eq!(distance_mode(Touch, Some(70)), Normal);
    assert_eq!(distance_mode(Glance, None), Normal);
}

#[test]
fn notifications_wait_until_someone_is_near() {
    assert!(should_hold_notifications(true, true, false, None));
    assert!(should_hold_notifications(true, true, true, Some(200)));
    assert!(!should_hold_notifications(true, true, true, Some(149)));
    assert!(
        !should_hold_notifications(false, true, false, None),
        "switched off"
    );
    assert!(
        !should_hold_notifications(true, false, false, None),
        "no radar: never hold"
    );
}

#[test]
fn follow_me_pauses_and_resumes_what_it_paused() {
    let t0 = Instant::now();
    let s = |n: u64| t0 + Duration::from_secs(n);
    let mut f = FollowMe::default();
    assert_eq!(f.step(true, TargetKind::Person, true, s(0)), None);
    assert_eq!(
        f.step(false, TargetKind::Empty, true, s(60)),
        Some(FollowAction::Pause)
    );
    assert_eq!(f.step(false, TargetKind::Empty, false, s(61)), None);
    // A dog walking in does not bring the music back.
    assert_eq!(f.step(true, TargetKind::Dog, false, s(100)), None);
    assert_eq!(
        f.step(true, TargetKind::Person, false, s(200)),
        Some(FollowAction::Resume)
    );
    assert_eq!(f.step(true, TargetKind::Person, true, s(201)), None);
    // Music the user paused is left alone.
    let mut f = FollowMe::default();
    assert_eq!(f.step(false, TargetKind::Empty, false, s(0)), None);
    assert_eq!(f.step(true, TargetKind::Person, false, s(10)), None);
    // Too long away: stay paused.
    let mut f = FollowMe::default();
    assert_eq!(
        f.step(false, TargetKind::Empty, true, s(0)),
        Some(FollowAction::Pause)
    );
    assert_eq!(f.step(true, TargetKind::Person, false, s(3 * 3600)), None);
}

#[test]
fn meeting_stops_after_three_empty_minutes() {
    assert!(!meeting_should_stop(true, true, Duration::from_secs(179)));
    assert!(meeting_should_stop(true, true, Duration::from_secs(180)));
    assert!(!meeting_should_stop(false, true, Duration::from_secs(500)));
    assert!(!meeting_should_stop(true, false, Duration::from_secs(500)));
}

#[test]
fn stillness_for_25_minutes_means_asleep() {
    let t0 = Instant::now();
    let s = |n: u64| t0 + Duration::from_secs(n);
    let mut t = StillnessTracker::default();
    assert!(!t.update(true, false, s(0)));
    assert!(!t.update(true, false, s(24 * 60)));
    assert!(t.update(true, false, s(25 * 60)));
    assert!(!t.update(true, false, s(26 * 60)), "once");
    // A short turn-over does not reset it; real movement does.
    let mut t = StillnessTracker::default();
    t.update(true, false, s(0));
    t.update(true, true, s(600));
    t.update(true, false, s(610));
    assert!(t.update(true, false, s(25 * 60)));
    let mut t = StillnessTracker::default();
    t.update(true, false, s(0));
    for i in 0..4 {
        t.update(true, true, s(600 + i * 10));
    }
    assert!(
        !t.update(true, false, s(25 * 60)),
        "walking about resets the clock"
    );
    assert!(t.update(true, false, s(630 + 25 * 60)));
    // Leaving resets everything.
    let mut t = StillnessTracker::default();
    t.update(true, false, s(0));
    t.update(false, false, s(100));
    assert!(!t.update(true, false, s(25 * 60)));
}

#[test]
fn an_old_bed_check_switch_is_ignored() {
    // The anti-oversleep bed check is gone; a saved `bed_check` in radar_toggles.json is skipped.
    let mut t = Toggles::from_config(&RadarConfig::default());
    assert!(!TOGGLE_KEYS.contains(&"bed_check"));
    assert!(!t.set("bed_check", true));
    assert!(!t.0.contains_key("bed_check"));
    let cfg: RadarConfig = toml::from_str("bed_check = true\ndesk_sleep = false\n").unwrap();
    assert!(!cfg.desk_sleep);
}

#[test]
fn break_nudge_after_an_hour_at_the_desk() {
    let t0 = Instant::now();
    let s = |n: u64| t0 + Duration::from_secs(n);
    let mut n = BreakNudger::default();
    for m in 0..60 {
        assert!(!n.update(true, s(m * 60)));
    }
    assert!(n.update(true, s(3600)));
    assert!(!n.update(true, s(3600 + 59 * 60)), "next one an hour later");
    assert!(n.update(true, s(7200)));
    // A short walk does not reset; a long absence does.
    let mut n = BreakNudger::default();
    n.update(true, s(0));
    n.update(false, s(100));
    n.update(true, s(200));
    assert!(n.update(true, s(3600)));
    let mut n = BreakNudger::default();
    n.update(true, s(0));
    n.update(false, s(400));
    assert!(!n.update(true, s(3600)));
}

#[test]
fn dark_wake_and_adaptive_gain() {
    assert_eq!(
        dark_wake_action(true, true, Some(0.02)),
        DarkAction::WakeDim
    );
    assert_eq!(dark_wake_action(true, true, Some(0.5)), DarkAction::None);
    assert_eq!(dark_wake_action(true, true, None), DarkAction::None);
    assert_eq!(dark_wake_action(false, true, Some(0.0)), DarkAction::None);
    assert_eq!(dark_wake_action(true, false, Some(0.0)), DarkAction::None);
    assert!((adaptive_gain(Some(30)) - 0.7).abs() < 1e-5);
    assert!((adaptive_gain(Some(300)) - 1.6).abs() < 1e-5);
    assert!(adaptive_gain(Some(150)) > adaptive_gain(Some(100)));
    assert_eq!(adaptive_gain(None), 1.0);
}

#[test]
fn desk_sleep_decision_is_pure() {
    let s = Duration::from_secs;
    assert!(desk_sleep_due(true, false, s(120), false));
    assert!(!desk_sleep_due(true, false, s(119), false), "not yet");
    assert!(!desk_sleep_due(false, false, s(600), false), "toggle off");
    assert!(
        !desk_sleep_due(true, true, s(600), false),
        "someone is there"
    );
    assert!(
        !desk_sleep_due(true, false, s(600), true),
        "only once per absence"
    );
    assert!(
        TOGGLE_KEYS.contains(&"desk_sleep")
            && Toggles::from_config(&RadarConfig::default()).get("desk_sleep")
    );
}

#[test]
fn the_screen_sleeps_once_when_the_desk_stays_empty_and_rearms_when_someone_returns() {
    let t0 = Instant::now();
    let s = |ms: u64| t0 + Duration::from_millis(ms);
    let sleeps = |acts: &[Act]| {
        acts.iter()
            .filter(|a| **a == Act::Emit(Event::ScreenSleep))
            .count()
    };
    let mut b = brain(false);
    b.tick(&present_input(120, true), s(0));
    b.tick(&present_input(120, true), s(1300));
    assert!(b.presence.present);
    let gone = Input {
        out_high: Some(false),
        reading: None,
    };
    let mut total = 0;
    let mut ms = 2_000;
    while ms < 60_000 {
        total += sleeps(&b.tick(&gone, s(ms)));
        ms += 1_000;
    }
    assert_eq!(total, 0, "not before two minutes of an empty desk");
    while ms < 400_000 {
        total += sleeps(&b.tick(&gone, s(ms)));
        ms += 1_000;
    }
    assert_eq!(total, 1, "exactly once");
    // Back and gone again: it can fire again.
    b.tick(&present_input(120, true), s(401_000));
    b.tick(&present_input(120, true), s(402_500));
    assert!(b.presence.present);
    let mut again = 0;
    let mut ms = 403_000;
    while ms < 800_000 {
        again += sleeps(&b.tick(&gone, s(ms)));
        ms += 1_000;
    }
    assert_eq!(again, 1);
    // With the toggle off nothing is sent.
    let cfg = RadarConfig {
        desk_sleep: false,
        verify_with_camera: false,
        ..Default::default()
    };
    let mut off = RadarBrain::new(&cfg, Toggles::from_config(&cfg), true);
    off.tick(&present_input(120, true), s(0));
    off.tick(&present_input(120, true), s(1300));
    let mut n = 0;
    for k in 2..400 {
        n += sleeps(&off.tick(&gone, s(k * 1000)));
    }
    assert_eq!(n, 0);
}
