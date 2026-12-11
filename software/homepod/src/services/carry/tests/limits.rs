//! Tests of the thermal guard, time limits and power-bank cut-off.

use super::support::{battery, svc, wall};

use super::*;

#[test]
fn thermal_guard_warns_at_62_and_powers_off_at_68() {
    assert_eq!(thermal_action(Some(61.9), 62.0, 68.0), Thermal::Ok);
    assert_eq!(thermal_action(Some(62.0), 62.0, 68.0), Thermal::Warn);
    assert_eq!(thermal_action(Some(67.9), 62.0, 68.0), Thermal::Warn);
    assert_eq!(thermal_action(Some(68.0), 62.0, 68.0), Thermal::Shutdown);
    assert_eq!(thermal_action(Some(80.0), 62.0, 68.0), Thermal::Shutdown);
    assert_eq!(thermal_action(None, 62.0, 68.0), Thermal::Ok);
}

#[test]
fn both_modes_power_off_cleanly_at_68_degrees() {
    let _g = school::TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    for mode in [CarryKind::General, CarryKind::School] {
        let (s, _bus) = svc(&format!("hot-{}", mode.as_str()));
        s.set_mode(mode, 1000);
        let away = HomeSignals::default();
        assert!(!s
            .tick(1010, Some(55.0), away, false, false)
            .iter()
            .any(|e| matches!(e, Effect::Shutdown(_))));
        let warm = s.tick(1020, Some(63.0), away, false, false);
        assert!(!warm.iter().any(|e| matches!(e, Effect::Shutdown(_))));
        if mode == CarryKind::General {
            assert!(
                warm.iter()
                    .any(|e| matches!(e, Effect::Emit(Event::UrgentAlert { .. }))),
                "warning at 62 °C"
            );
            assert!(
                s.tick(1025, Some(63.0), away, false, false).is_empty(),
                "warned once"
            );
            assert!(s.view().thermal_warn);
        }
        let hot = s.tick(1030, Some(68.0), away, false, false);
        assert!(
            matches!(hot.as_slice(), [Effect::Shutdown(_)]),
            "{mode:?}: sync && poweroff at 68 °C"
        );
        s.set_mode(CarryKind::Off, 1040);
    }
    // With no carry mode the guard is not this module's business.
    let (s, _bus) = svc("hot-off");
    assert!(s
        .tick(10, Some(90.0), HomeSignals::default(), false, false)
        .is_empty());
}

#[test]
fn school_carry_powers_off_after_the_time_limit() {
    assert!(!auto_off_due(1000, 1000 + 4 * 3600 - 1, 4));
    assert!(auto_off_due(1000, 1000 + 4 * 3600, 4));
    assert!(!auto_off_due(1000, 1000 + 99 * 3600, 0), "0 = never");
    let _g = school::TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let (s, _bus) = svc("autooff");
    s.set_mode(CarryKind::School, 1000);
    assert!(s
        .tick(
            1000 + 3600,
            Some(40.0),
            HomeSignals::default(),
            false,
            false
        )
        .is_empty());
    assert!(matches!(
        s.tick(
            1000 + 4 * 3600,
            Some(40.0),
            HomeSignals::default(),
            false,
            false
        )
        .as_slice(),
        [Effect::Shutdown(_)]
    ));
    s.set_mode(CarryKind::Off, 0);
}

#[test]
fn school_carry_goes_dark_and_silent_at_once() {
    let _g = school::TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    school::test_set(false, true, CarryKind::Off, false);
    let (s, _bus) = svc("school");
    let _ = school::take_sleep_request();
    s.set_mode(CarryKind::School, 1000);
    assert!(
        school::take_sleep_request(),
        "the screen goes off immediately"
    );
    assert_eq!(school::carry_kind(), CarryKind::School);
    assert!(
        !school::audio_allowed(),
        "muted even with allow_sound_at_school = true"
    );
    assert!(!school::wake_word_allowed() && !school::camera_allowed());
    let guard = school::current_guard().unwrap();
    assert_eq!(guard.brightness, Some(0.30));
    assert!((15..=20).contains(&guard.idle.as_secs()));
    assert_eq!(s.view().mode, "school");
    // A double click of the knob is not a marker here (screen off or on).
    for screen_off in [true, false] {
        school::set_screen_off(screen_off);
        assert_eq!(
            school::knob_override(crate::knob::KnobPress::Double, &school::inputs()),
            school::KnobOverride::Ignore
        );
    }
    s.set_mode(CarryKind::Off, 2000);
    assert!(school::current_guard().is_none());
    school::test_set(false, false, CarryKind::Off, false);
}

#[test]
fn the_power_bank_stops_at_20_percent_and_comes_back_on_wall_power() {
    assert!(usb_allowed(true, 20.1, 20.0));
    assert!(!usb_allowed(true, 20.0, 20.0));
    assert!(!usb_allowed(true, 5.0, 20.0));
    assert!(usb_allowed(false, 5.0, 20.0));
    let _g = school::TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let (s, _bus) = svc("usb");
    s.set_mode(CarryKind::General, 1000);
    assert!(s.on_power(&battery(45.0, 9.0)).is_empty());
    assert!(s.view().usb_on && !s.view().usb_cut);
    let cut = s.on_power(&battery(20.0, 9.0));
    assert!(cut
        .iter()
        .any(|e| matches!(e, Effect::Emit(Event::UrgentAlert { .. }))));
    assert!(s.view().usb_cut && !s.view().usb_on && s.flags().usb_cut);
    // Asking for it again at 18 % is refused.
    s.action("usb", "on");
    assert!(!s.view().usb_on);
    assert!(s.on_power(&battery(18.0, 5.0)).is_empty(), "one alert only");
    // Wall power lifts the cut.
    s.on_power(&wall());
    assert!(!s.view().usb_cut && s.view().usb_on);
    // The switch itself.
    s.action("usb", "off");
    assert!(!s.view().usb_on);
    s.set_mode(CarryKind::Off, 1100);
}

#[test]
fn usb_watts_are_the_draw_above_the_ports_off_baseline() {
    let mut e = UsbEstimator::default();
    assert_eq!(e.update(true, 9.0), 0.0, "no baseline yet: no guess");
    assert_eq!(e.update(false, 4.0), 0.0);
    assert!((e.update(true, 11.5) - 7.5).abs() < 0.01);
    assert_eq!(e.update(true, 3.0), 0.0, "never negative");
}
