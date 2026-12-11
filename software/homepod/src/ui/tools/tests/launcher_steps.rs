//! Tools launcher, the alarms screen and the On a Call switch.

use super::fixture::Fixture;
use super::*;

/// One stretch of the Tools wiring test, run in order by `tools_lock_and_settings_behave`.
pub(super) fn tools_and_alarms(fx: &mut Fixture) {
    let win = &fx.win;
    let state = &fx.state;
    let t = win.global::<Tools>();
    let ev = |e: Event| state.borrow_mut().handle_event(win, e);
    let rx = &mut fx.rx;
    // ---- each tool opens and closes with the right commands
    let cases: [(&str, Command, Option<Command>); 6] = [
        (
            "terminal",
            Command::TermOpen { cols: 0, rows: 0 },
            Some(Command::TermClose),
        ),
        ("usb", Command::UsbRefresh, None),
        ("hotspot", Command::HotspotRefresh, None),
        ("mixer", Command::MixerRefresh, None),
        (
            "selftest",
            Command::SelfTestOpen,
            Some(Command::SelfTestClose),
        ),
        ("health", Command::HealthRefresh, None),
    ];
    // The launcher is the Tools / Info slide: `show` goes there, only a tool screen covers the slides.
    t.invoke_show();
    assert!(!t.get_open());
    assert_eq!(
        win.global::<Pack>().get_slide(),
        crate::ui::slides::SLIDE_TOOLS
    );
    drain(rx);
    for (id, open_cmd, close_cmd) in cases {
        t.invoke_open_tool(id.into());
        let got = drain(rx);
        assert_eq!(t.get_tool(), id);
        assert!(t.get_open(), "{id} covers the slides");
        match (&open_cmd, id) {
            (Command::TermOpen { .. }, _) => assert!(
                matches!(got.first(), Some(Command::TermOpen { cols, rows }) if *cols >= 20 && *rows >= 5),
                "{got:?}"
            ),
            (c, _) => assert_eq!(got.first(), Some(c), "{id}"),
        }
        t.invoke_back();
        let got = drain(rx);
        assert_eq!(t.get_tool(), "");
        assert!(
            !t.get_open(),
            "back from {id} lands on the Tools / Info slide"
        );
        assert_eq!(got.first(), close_cmd.as_ref(), "{id}");
    }
    // The former slides and the former stats card are tools now.
    win.global::<Pack>().set_sheet_name("pinout.md".into());
    for (id, open_cmd) in [
        ("cheats", Some(Command::OpenCheatsheet("pinout.md".into()))),
        (
            "markets",
            Some(Command::SlideShown(crate::services::slides::SLIDE_MARKETS)),
        ),
        ("stats", None),
    ] {
        t.invoke_open_tool(id.into());
        assert!(t.get_open() && t.get_tool() == id, "{id}");
        assert_eq!(drain(rx).first(), open_cmd.as_ref(), "{id}");
        t.invoke_back();
        assert!(!t.get_open() && t.get_tool() == "", "{id}");
    }
    win.global::<Pack>().set_sheet_name("".into());
    drain(rx);

    // ---- alarms: the list, the next-alarm indicator, the editor (touch and knob), on / off, delete, bedtime
    win.set_setting_24h(true);
    ev(Event::Alarms(demo::demo_alarms()));
    assert_eq!(t.get_alarms().row_count(), 2);
    let first = t.get_alarms().row_data(0).unwrap();
    assert_eq!(
        (first.time.as_str(), first.sub.as_str(), first.enabled),
        ("06:45", "Every day · Work", true)
    );
    assert_eq!(
        win.global::<Pack>().get_next_alarm(),
        "06:45",
        "the off alarm is never next"
    );
    t.invoke_open_tool("alarms".into());
    assert!(t.get_open() && t.get_tool() == "alarms");
    assert!(drain(rx).is_empty());
    t.invoke_al_new();
    assert!(
        t.get_al_edit_open() && crate::knob::time_edit(),
        "the knob belongs to the editor"
    );
    t.invoke_al_step(60);
    t.invoke_al_step(5);
    state.borrow_mut().tools.al_dial(win, -2);
    assert_eq!(t.get_al_edit_min(), 8 * 60 + 3);
    let out = state.borrow_mut().tools.al_dial_press(win);
    assert_eq!(out.cmds, vec![Command::AlarmAdd { hour: 8, minute: 3 }]);
    assert!(
        !t.get_al_edit_open() && !crate::knob::time_edit(),
        "saved: the knob is free again"
    );
    t.invoke_al_edit("11".into());
    assert_eq!(t.get_al_edit_min(), 6 * 60 + 45);
    t.invoke_al_step(-60);
    t.invoke_al_save();
    assert_eq!(
        drain(rx),
        vec![Command::AlarmSetTime {
            id: 11,
            hour: 5,
            minute: 45
        }]
    );
    t.invoke_al_toggle("12".into(), true);
    assert_eq!(drain(rx), vec![Command::AlarmEnable { id: 12, on: true }]);
    t.invoke_al_delete("12".into());
    assert!(drain(rx).is_empty(), "the first tap only asks");
    assert_eq!(t.get_al_confirm(), "12");
    t.invoke_al_delete("12".into());
    assert_eq!(drain(rx), vec![Command::AlarmDelete(12)]);
    t.invoke_bedtime();
    assert_eq!(drain(rx), vec![Command::Bedtime(true)]);
    win.global::<Pack>().set_bedtime(true);
    t.invoke_open_tool("bedtime".into());
    assert_eq!(
        drain(rx),
        vec![Command::Bedtime(false)],
        "the tile switches a running routine off"
    );
}
