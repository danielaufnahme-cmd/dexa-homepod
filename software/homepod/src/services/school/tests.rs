//! Tests of `school`.

use super::*;
use crate::bus::{Bus, Event};
use crate::knob::KnobPress;
use crate::voice::tts::{local_output_allowed, LocalSound};
use std::time::Duration;

fn at(y: i32, m: u32, d: u32, h: u32, min: u32) -> chrono::NaiveDateTime {
    chrono::NaiveDate::from_ymd_opt(y, m, d)
        .unwrap()
        .and_hms_opt(h, min, 0)
        .unwrap()
}

fn rec() -> LockInputs {
    LockInputs {
        recording: true,
        ..Default::default()
    }
}

#[test]
fn school_mode_mutes_everything_and_only_the_explicit_setting_lifts_it() {
    let school = LockInputs {
        school_mode: true,
        ..Default::default()
    };
    assert!(!audio_allowed_for(&school));
    assert!(audio_allowed_for(&LockInputs {
        allow_sound: true,
        ..school
    }));
    assert!(
        audio_allowed_for(&LockInputs::default()),
        "at home nothing is muted"
    );
    // A class recording mutes too, even with school mode off.
    assert!(!audio_allowed_for(&rec()));
    assert!(audio_allowed_for(&LockInputs {
        allow_sound: true,
        ..rec()
    }));
    // School Carry Mode is silent whatever the setting says.
    assert!(!audio_allowed_for(&LockInputs {
        carry: CarryKind::School,
        allow_sound: true,
        ..Default::default()
    }));
    // General Carry Mode is speaker-ready.
    assert!(audio_allowed_for(&LockInputs {
        carry: CarryKind::General,
        ..Default::default()
    }));
}

#[test]
fn the_speaker_gate_refuses_voice_chime_and_alarm_at_school() {
    let _g = TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    test_set(true, false, CarryKind::Off, false);
    for kind in [LocalSound::Speech, LocalSound::Chime, LocalSound::Alarm] {
        assert!(
            !local_output_allowed(kind),
            "{kind:?} must be silent at school"
        );
    }
    let before = crate::voice::tts::blocked_playbacks();
    crate::voice::tts::play_chime();
    crate::voice::tts::play_chime();
    assert_eq!(
        crate::voice::tts::blocked_playbacks(),
        before + 2,
        "both sounds were refused, none was played"
    );
    // allow_sound_at_school = true lifts the mute.
    test_set(true, true, CarryKind::Off, false);
    for kind in [LocalSound::Speech, LocalSound::Chime, LocalSound::Alarm] {
        assert!(local_output_allowed(kind));
    }
    test_set(false, false, CarryKind::Off, false);
    assert!(local_output_allowed(LocalSound::Speech));
}

#[test]
fn the_service_switch_drives_the_gate_and_the_view() {
    let _g = TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    test_set(false, false, CarryKind::Off, false);
    let bus = Bus::new();
    let mut rx = bus.subscribe();
    let svc = SchoolService::for_test(bus, SchoolConfig::default());
    svc.saved.lock().unwrap().manual = Some(true);
    let v = svc.apply();
    assert!(v.school_mode && v.audio_muted && !v.allow_sound);
    assert!(!audio_allowed());
    svc.saved.lock().unwrap().allow_sound = Some(true);
    let v = svc.apply();
    assert!(v.school_mode && !v.audio_muted && v.allow_sound);
    assert!(audio_allowed());
    svc.emit();
    assert!(matches!(rx.try_recv(), Ok(Event::School(v)) if v.school_mode));
    test_set(false, false, CarryKind::Off, false);
}

#[test]
fn recording_lock_camera_wake_word_and_touch() {
    let on = rec();
    assert!(
        !camera_allowed_for(&on),
        "camera is 100 % off while recording"
    );
    assert!(
        !wake_word_allowed_for(&on),
        "the wake word is off while recording"
    );
    assert!(
        camera_allowed_for(&LockInputs::default()) && wake_word_allowed_for(&LockInputs::default())
    );
    // Touch: dead with the screen off, alive while it is awake.
    assert!(touch_locked_for(&LockInputs {
        screen_off: true,
        ..on
    }));
    assert!(!touch_locked_for(&LockInputs {
        screen_off: false,
        ..on
    }));
    // Without a recording or a carry mode a dark screen still wakes on touch.
    assert!(!touch_locked_for(&LockInputs {
        screen_off: true,
        ..Default::default()
    }));
}

#[test]
fn knob_single_click_wakes_and_double_click_marks_only_while_recording() {
    let off = LockInputs {
        screen_off: true,
        ..rec()
    };
    assert_eq!(knob_override(KnobPress::Short, &off), KnobOverride::Wake);
    // The marker works with the screen off and is not a wake-up.
    assert_eq!(
        knob_override(KnobPress::Double, &off),
        KnobOverride::Confused
    );
    assert_ne!(knob_override(KnobPress::Double, &off), KnobOverride::Wake);
    assert_eq!(
        knob_override(
            KnobPress::Double,
            &LockInputs {
                screen_off: false,
                ..rec()
            }
        ),
        KnobOverride::Confused
    );
    // After the wake-up the screen is on: touch is unlocked.
    assert!(!touch_locked_for(&LockInputs {
        screen_off: false,
        ..rec()
    }));
    // School Carry Mode without a recording: never a marker.
    for screen_off in [true, false] {
        let carry = LockInputs {
            carry: CarryKind::School,
            screen_off,
            ..Default::default()
        };
        assert_eq!(
            knob_override(KnobPress::Double, &carry),
            KnobOverride::Ignore
        );
        assert_eq!(knob_override(KnobPress::Short, &carry), KnobOverride::Wake);
    }
    // A recording inside School Carry Mode: the marker is back.
    let both = LockInputs {
        carry: CarryKind::School,
        screen_off: true,
        recording: true,
        ..Default::default()
    };
    assert_eq!(
        knob_override(KnobPress::Double, &both),
        KnobOverride::Confused
    );
    // No recording, no carry mode: nothing special, and certainly no marker.
    for press in [KnobPress::Short, KnobPress::Double, KnobPress::Long] {
        assert_eq!(
            knob_override(press, &LockInputs::default()),
            KnobOverride::Normal
        );
    }
    // General Carry Mode never marks either.
    for (screen_off, audio) in [(true, false), (true, true), (false, false)] {
        let i = LockInputs {
            carry: CarryKind::General,
            screen_off,
            screen_off_audio: audio,
            ..Default::default()
        };
        assert_ne!(knob_override(KnobPress::Double, &i), KnobOverride::Confused);
    }
}

#[test]
fn bag_guard_in_the_carry_modes() {
    for carry in [CarryKind::School, CarryKind::General] {
        let dark = LockInputs {
            carry,
            screen_off: true,
            ..Default::default()
        };
        assert!(
            touch_locked_for(&dark),
            "{carry:?}: touch ignored with the screen off"
        );
        assert!(
            buttons_need_hold_for(&dark),
            "{carry:?}: side buttons need the long hold"
        );
        let lit = LockInputs {
            screen_off: false,
            ..dark
        };
        assert!(!touch_locked_for(&lit) && !buttons_need_hold_for(&lit));
        assert!(!camera_allowed_for(&dark));
    }
    assert!(!wake_word_allowed_for(&LockInputs {
        carry: CarryKind::School,
        ..Default::default()
    }));
    assert!(
        wake_word_allowed_for(&LockInputs {
            carry: CarryKind::General,
            ..Default::default()
        }),
        "hands-free Dexa stays in Carry Mode"
    );
    // Screen-off audio keeps the knob's music job; otherwise a dark Carry Mode screen is woken by one click.
    let audio = LockInputs {
        carry: CarryKind::General,
        screen_off: true,
        screen_off_audio: true,
        ..Default::default()
    };
    assert_eq!(
        knob_override(KnobPress::Short, &audio),
        KnobOverride::Normal
    );
    assert!(knob_turn_allowed_for(&audio));
    let plain = LockInputs {
        screen_off_audio: false,
        ..audio
    };
    assert_eq!(knob_override(KnobPress::Short, &plain), KnobOverride::Wake);
    assert!(!knob_turn_allowed_for(&plain));
    assert!(knob_turn_allowed_for(&LockInputs::default()));
}

#[test]
fn standby_is_woken_by_one_knob_click() {
    let s = LockInputs {
        standby: true,
        screen_off: true,
        ..Default::default()
    };
    assert_eq!(knob_override(KnobPress::Short, &s), KnobOverride::Wake);
    assert!(touch_locked_for(&s));
}

#[test]
fn weekday_schedule() {
    // 2026-12-09 is a Wednesday, 2026-12-12 a Saturday.
    assert!(schedule_active("08:00", "15:30", at(2026, 12, 9, 8, 0)));
    assert!(schedule_active("08:00", "15:30", at(2026, 12, 9, 15, 29)));
    assert!(!schedule_active("08:00", "15:30", at(2026, 12, 9, 15, 30)));
    assert!(!schedule_active("08:00", "15:30", at(2026, 12, 9, 7, 59)));
    assert!(
        !schedule_active("08:00", "15:30", at(2026, 12, 12, 10, 0)),
        "not at the weekend"
    );
    assert!(!schedule_active("", "", at(2026, 12, 9, 10, 0)));
    assert!(!schedule_active("15:30", "08:00", at(2026, 12, 9, 10, 0)));
    assert!(
        school_mode_on(None, true)
            && !school_mode_on(Some(false), true)
            && school_mode_on(Some(true), false)
    );
}

#[test]
fn the_schedule_turns_school_mode_on_and_forgets_the_hand_switch_when_it_flips() {
    let _g = TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    test_set(false, false, CarryKind::Off, false);
    let cfg = SchoolConfig {
        mon_fri_start: "08:00".into(),
        mon_fri_end: "15:30".into(),
        ..Default::default()
    };
    let svc = SchoolService::for_test(Bus::new(), cfg);
    assert!(svc.tick_schedule(at(2026, 12, 9, 9, 0)));
    assert!(svc.view().school_mode && svc.view().scheduled);
    // Switched off by hand during a free period: stays off until the schedule changes.
    svc.saved.lock().unwrap().manual = Some(false);
    svc.apply();
    assert!(!svc.view().school_mode);
    assert!(!svc.tick_schedule(at(2026, 12, 9, 10, 0)));
    assert!(!svc.view().school_mode);
    svc.tick_schedule(at(2026, 12, 9, 16, 0));
    assert!(!svc.view().school_mode && svc.saved.lock().unwrap().manual.is_none());
    test_set(false, false, CarryKind::Off, false);
}

#[test]
fn the_screen_guard_follows_recording_carry_and_standby() {
    let _g = TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    test_set(false, false, CarryKind::Off, false);
    let cfg = SchoolConfig::default();
    assert_eq!(screen_guard(&cfg, None, Duration::from_secs(18)), None);
    test_set(false, false, CarryKind::School, true);
    let g = screen_guard(&cfg, Some(0.30), Duration::from_secs(18)).unwrap();
    assert_eq!(g.brightness, Some(0.30));
    assert_eq!(g.idle, Duration::from_secs(18));
    test_set(false, false, CarryKind::Off, false);
    set_standby(true);
    assert!(screen_guard(&cfg, None, Duration::from_secs(18)).is_some());
    set_standby(false);
}
