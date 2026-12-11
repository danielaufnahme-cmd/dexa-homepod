//! Tests of `buttons`.

use super::*;

#[test]
fn side_buttons_need_a_long_hold_in_the_bag() {
    // Screen off in a carry mode: a bump (short press) and a 0.7 s press do nothing.
    assert_eq!(
        side_button(true, Some(Press::Short), false),
        SideButton::Nothing
    );
    assert_eq!(
        side_button(true, Some(Press::Long), false),
        SideButton::Nothing
    );
    assert_eq!(side_button(true, None, true), SideButton::Wake);
    // Otherwise the buttons work as always.
    assert_eq!(
        side_button(false, Some(Press::Short), false),
        SideButton::Pass(Press::Short)
    );
    assert_eq!(
        side_button(false, Some(Press::Long), true),
        SideButton::Pass(Press::Long)
    );
    assert_eq!(side_button(false, None, true), SideButton::Nothing);
    // The 1.5 s tracker itself.
    let t0 = Instant::now();
    let mut tr = ButtonTracker::new(Button::Mute, true, 1500);
    let mut got = Vec::new();
    for ms in (0..2000).step_by(15) {
        if let Some(e) = tr.update(false, t0 + Duration::from_millis(ms)) {
            got.push((ms, e.1));
        }
    }
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].1, Press::Long);
    assert!(
        (1500..1600).contains(&got[0].0),
        "fires at about 1.5 s, was {} ms",
        got[0].0
    );
}

#[test]
fn debounce_and_short_vs_long_press() {
    let t0 = Instant::now();
    let mut tr = ButtonTracker::new(Button::Power, true, 700);

    // Bounce < 40 ms -> ignored
    assert_eq!(tr.update(false, t0), None);
    assert_eq!(tr.update(true, t0 + Duration::from_millis(15)), None);

    // Clean press held for 100 ms then released -> Short
    let t1 = t0 + Duration::from_millis(50);
    assert_eq!(tr.update(false, t1), None);
    assert_eq!(tr.update(false, t1 + Duration::from_millis(45)), None);
    assert_eq!(tr.update(true, t1 + Duration::from_millis(120)), None);
    assert_eq!(
        tr.update(true, t1 + Duration::from_millis(165)),
        Some((Button::Power, Press::Short))
    );

    // Long press held past 700 ms -> Long fires once, release does not emit Short
    let t2 = t1 + Duration::from_millis(300);
    assert_eq!(tr.update(false, t2), None);
    assert_eq!(tr.update(false, t2 + Duration::from_millis(50)), None);
    assert_eq!(
        tr.update(false, t2 + Duration::from_millis(750)),
        Some((Button::Power, Press::Long))
    );
    assert_eq!(tr.update(true, t2 + Duration::from_millis(800)), None);
    assert_eq!(tr.update(true, t2 + Duration::from_millis(850)), None);
}

#[test]
fn four_buttons_have_their_own_pins_and_trackers() {
    let c = ButtonsConfig::default();
    assert_eq!((c.power, c.mute, c.mode, c.action), (17, 27, 22, 6));
    let t0 = Instant::now();
    let mut trackers = [
        ButtonTracker::new(Button::Power, true, 700),
        ButtonTracker::new(Button::Mute, true, 700),
        ButtonTracker::new(Button::Mode, true, 700),
        ButtonTracker::new(Button::Action, true, 700),
    ];
    // Only ACTION (index 3) is pressed and released; the others stay high (not pressed).
    let mut out = Vec::new();
    for (ms, aux_high) in [(0u64, false), (50, false), (120, true), (170, true)] {
        for (i, t) in trackers.iter_mut().enumerate() {
            let high = if i == 3 { aux_high } else { true };
            if let Some(ev) = t.update(high, t0 + Duration::from_millis(ms)) {
                out.push(ev);
            }
        }
    }
    assert_eq!(out, vec![(Button::Action, Press::Short)]);
    // A config file can move any of the four pins.
    let c: ButtonsConfig = toml::from_str("action = 12\npower = 5").unwrap();
    assert_eq!((c.power, c.mute, c.action), (5, 27, 12));
    // An older config names the 4th pin `aux_mode`: it still moves the ACTION pin, without a problem message.
    let cfg = crate::config::Config::from_toml_str_checked("[buttons]\naux_mode = 12\n");
    assert!(cfg.problems.is_empty(), "{:?}", cfg.problems);
    let c: ButtonsConfig = cfg.section("buttons");
    assert_eq!(c.action, 12);
    // ... and `action` wins when a file has both.
    let cfg =
        crate::config::Config::from_toml_str_checked("[buttons]\naux_mode = 12\naction = 13\n");
    assert!(cfg.problems.is_empty(), "{:?}", cfg.problems);
    assert_eq!(cfg.section::<ButtonsConfig>("buttons").action, 13);
}

#[test]
fn the_action_button_choices_and_default() {
    assert_eq!(
        action_choice(""),
        "knob_mode",
        "default: what the 4th button always did"
    );
    assert_eq!(action_choice("dnd"), "dnd");
    assert_eq!(action_choice("aux"), "knob_mode", "unknown falls back");
    let keys: Vec<&str> = ACTION_CHOICES.iter().map(|(k, _)| *k).collect();
    assert_eq!(keys.len(), 8);
    for k in keys {
        assert_eq!(action_choice(k), k);
    }
    // Without services (tests, a bare start) the default holds.
    assert_eq!(current_action(), "knob_mode");
}

#[test]
fn display_mode_cycles_in_order() {
    let (m1, _) = next_display_mode(DisplayMode::Off);
    assert_eq!(m1, DisplayMode::TouchWake);
    let (m2, _) = next_display_mode(m1);
    assert_eq!(m2, DisplayMode::AlwaysOn);
    let (m3, _) = next_display_mode(m2);
    assert_eq!(m3, DisplayMode::Off);
}
