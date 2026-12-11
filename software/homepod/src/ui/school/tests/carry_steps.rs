//! POWER countdown, the Carry profile and its panel.

use super::fixture::Fixture;
use super::*;

/// One stretch of the school wiring test, run in order by `school_suite_behaves`.
pub(super) fn power_and_carry(fx: &Fixture) {
    let win = &fx.win;
    let s = win.global::<School>();
    let t = win.global::<crate::ui::Tools>();
    let sent = &fx.sent;
    let drain = || std::mem::take(&mut *sent.borrow_mut());
    let ev = |e: Event| apply(win, e);
    // ---- POWER countdown: 3 → 2 → 1 → 0, gone at once on None
    assert_eq!(s.get_countdown(), -1, "hidden at the start");
    for n in [3u8, 2, 1, 0] {
        ev(Event::PowerCountdown(Some(n)));
        assert_eq!(s.get_countdown(), i32::from(n));
    }
    ev(Event::PowerCountdown(None));
    assert_eq!(s.get_countdown(), -1);
    ev(Event::PowerCountdown(Some(3)));
    ev(Event::PowerCountdown(None));
    assert_eq!(s.get_countdown(), -1, "released early");

    // ---- The Carry profile's numbers
    let mut tools = ToolsUi::default();
    ev(Event::Carry(CarryView {
        mode: "carry".into(),
        on_battery: true,
        battery_pct: 77.6,
        draw_w: 6.42,
        runtime_label: "5 h 20 min (screen-off audio)".into(),
        temp_c: 41.2,
        usb_on: true,
        usb_watts: 4.25,
        charge_limit_pct: 80,
        ..Default::default()
    }));
    assert_eq!(
        (
            s.get_carry_mode().as_str(),
            s.get_battery_pct(),
            s.get_draw_text().as_str()
        ),
        ("carry", 78, "6.4 W")
    );
    assert_eq!(
        (
            s.get_usb_text().as_str(),
            s.get_temp_text().as_str(),
            s.get_runtime_label().as_str()
        ),
        ("≈ 4.2 W", "41 °C", "5 h 20 min (screen-off audio)")
    );
    s.set_hub_open(false);
    s.set_carry_open(false);
    t.set_open(false);
    t.set_tool("".into());

    // ---- The one Carry switch: the default profile (School unless Settings says Carry), off from any profile
    let pk = win.global::<crate::ui::Pack>();
    ev(Event::Carry(CarryView {
        mode: "off".into(),
        ..Default::default()
    }));
    assert_eq!(
        pk.get_carry_profile(),
        "school",
        "School Carry is the default"
    );
    assert_eq!(
        tools.open_tool(win, "carry").cmds,
        vec![Command::SetCarryMode("school".into())]
    );
    assert!(!s.get_carry_open(), "the switch only switches");
    ev(Event::Carry(CarryView {
        mode: "school".into(),
        keep_wifi: true,
        ..Default::default()
    }));
    assert!(s.get_keep_wifi());
    assert_eq!(
        tools.open_tool(win, "carry").cmds,
        vec![Command::SetCarryMode("off".into())]
    );
    ev(Event::Carry(CarryView {
        mode: "off".into(),
        ..Default::default()
    }));
    pk.set_carry_profile("carry".into());
    assert_eq!(
        tools.open_tool(win, "carry").cmds,
        vec![Command::SetCarryMode("carry".into())],
        "default changed in Settings"
    );
    ev(Event::Carry(CarryView {
        mode: "carry".into(),
        ..Default::default()
    }));
    assert_eq!(
        tools.open_tool(win, "carry").cmds,
        vec![Command::SetCarryMode("off".into())]
    );
    pk.set_carry_profile("school".into());
    ev(Event::Carry(CarryView {
        mode: "off".into(),
        ..Default::default()
    }));
    // The rest of the tile opens the panel, with Carry on or off, and asks for nothing.
    assert!(tools.open_tool(win, "carry_panel").cmds.is_empty());
    assert!(s.get_carry_open(), "the Carry tile opens its panel");
    // Every old mode is still reachable: the panel's picker picks a profile for this time ...
    s.invoke_set_carry("carry".into());
    s.invoke_set_carry("school".into());
    assert_eq!(
        drain(),
        vec![
            Command::SetCarryMode("carry".into()),
            Command::SetCarryMode("school".into())
        ]
    );
    s.invoke_set_carry("off".into());
    assert_eq!(
        drain(),
        vec![Command::SetCarryMode("off".into())],
        "the switch in the panel turns it off"
    );
    // ... Travel Mode is its own switch in the panel (Pack.set-travel, wired in ui/callbacks_pack.rs) ...
    // ... and the former tile ids still work for anything that sends them.
    assert_eq!(
        tools.open_tool(win, "schoolcarry").cmds,
        vec![Command::SetCarryMode("school".into())]
    );
    assert_eq!(
        tools.open_tool(win, "travel").cmds,
        vec![Command::SetTravelMode(!pk.get_travel_mode())]
    );
    assert_eq!(
        tools.open_tool(win, "record").cmds,
        vec![Command::LectureToggle {
            subject: String::new()
        }]
    );
    assert_eq!(
        tools.open_tool(win, "stemref").cmds,
        vec![Command::HubOpen {
            tool: "reference".into(),
            arg: String::new()
        }]
    );
    assert!(tools.open_tool(win, "studyhub").cmds.is_empty());
    assert!(s.get_hub_open(), "the Study Hub tile opens the front page");
    assert!(s.get_tiles().row_count() >= 20, "launcher tiles");
    s.set_hub_open(false);

    // ---- Carry panel: actions, Deep Off asks first, monitor picker, trip card
    for (action, value) in [
        ("pretrip", ""),
        ("usb", "off"),
        ("sun_boost", ""),
        ("offline_first", ""),
        ("screen_off_audio", ""),
        ("hotel_router", ""),
        ("captive", ""),
        ("privacy_lock", ""),
        ("trip_card", ""),
        ("keep_wifi", ""),
        ("cinema", ""),
    ] {
        s.invoke_carry_action(action.into(), value.into());
        assert_eq!(
            drain(),
            vec![Command::CarryAction {
                action: action.into(),
                value: value.into()
            }]
        );
    }
    ev(Event::Carry(CarryView {
        mode: "carry".into(),
        captive_url: "http://login.hotel.example/".into(),
        usb_cut: true,
        thermal_warn: true,
        ..Default::default()
    }));
    assert_eq!(s.get_captive_url(), "http://login.hotel.example/");
    assert!(s.get_usb_cut() && s.get_thermal_warn());
    ev(Event::MonitorPicker(true));
    assert!(s.get_monitor_picker());
    s.invoke_carry_action("monitor".into(), "desktop".into());
    assert_eq!(
        drain(),
        vec![Command::CarryAction {
            action: "monitor".into(),
            value: "desktop".into()
        }]
    );
    ev(Event::MonitorPicker(false));
    assert!(!s.get_monitor_picker());
    ev(Event::TripCard(demo::trip_card()));
    assert!(s.get_trip_open());
    assert!(s.get_trip_phrases().row_count() > 0 && s.get_trip_emergency().row_count() > 0);
    assert!(
        !s.get_trip_phrases().row_data(0).unwrap().cs.is_empty(),
        "EN / ES / DE / CS"
    );
    s.set_trip_open(false);
    s.set_carry_open(false);
}
