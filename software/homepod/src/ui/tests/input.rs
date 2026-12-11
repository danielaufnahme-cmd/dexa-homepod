//! Real pointer input, the settings tabs and the slide data.

use super::*;
use slint::Model;

use super::fixture::{self, Fixture};

/// One stretch of the wiring test, run in order by `ui_events_and_callbacks_wire_correctly`.
pub(super) fn input_and_slides(fx: &mut Fixture) {
    let win = &fx.win;
    let state = &fx.state;
    let cmd_rx = &mut fx.cmd_rx;
    let pk = win.global::<Pack>();
    let drain = fixture::drain;
    let drag = |from: (f32, f32), to: (f32, f32)| fixture::drag(win, from, to);
    // ---- real pointer input: swipe the home cards, tap, bottom-edge swipe-up for settings ----
    win.show().unwrap();
    assert!(win.get_home_clean());
    assert_eq!(pk.get_home_page(), 0);
    // Home cards: vertical swipes inside the Home slide
    drag((240.0, 250.0), (240.0, 90.0));
    assert_eq!(pk.get_home_page(), 1, "swipe up shows the Today card");
    drag((240.0, 250.0), (240.0, 90.0));
    assert_eq!(pk.get_home_page(), 2, "then the Now Playing card");
    drag((240.0, 250.0), (240.0, 90.0));
    assert_eq!(pk.get_home_page(), 2, "the last card does not wrap");
    drag((240.0, 90.0), (240.0, 250.0));
    assert_eq!(pk.get_home_page(), 1, "swipe down goes back");
    drag((240.0, 150.0), (240.0, 165.0));
    assert_eq!(pk.get_home_page(), 1, "a short drag is not a swipe");
    assert_eq!(pk.get_slide(), 0, "vertical swipes never move the carousel");
    pk.set_home_page(0);

    // Carousel: horizontal swipes move between the 6 slides, without wrapping
    while cmd_rx.try_recv().is_ok() {}
    drag((120.0, 150.0), (380.0, 150.0));
    assert_eq!(
        pk.get_slide(),
        slides::SLIDE_TOOLS,
        "the slides loop: left of Home is the last slide"
    );
    drag((380.0, 150.0), (120.0, 150.0));
    assert_eq!(pk.get_slide(), 0, "and after the last slide comes Home");
    while cmd_rx.try_recv().is_ok() {}
    drag((380.0, 150.0), (120.0, 150.0));
    assert_eq!(
        pk.get_slide(),
        1,
        "swipe left shows the Notifications slide"
    );
    assert_eq!(
        pk.get_home_page(),
        0,
        "horizontal swipes leave the home cards alone"
    );
    assert_eq!(drain(cmd_rx), vec![Command::SlideShown(1)]);
    for _ in 0..4 {
        drag((380.0, 150.0), (120.0, 150.0));
    }
    assert_eq!(
        pk.get_slide(),
        slides::SLIDE_TOOLS,
        "Tools / Info is the last slide"
    );
    drag((120.0, 150.0), (380.0, 150.0));
    assert_eq!(pk.get_slide(), 4, "swipe right goes back");
    drag((200.0, 150.0), (215.0, 150.0));
    assert_eq!(pk.get_slide(), 4, "a short drag is not a swipe");
    // An open overlay freezes the carousel
    win.set_settings_open(true);
    drag((120.0, 150.0), (380.0, 150.0));
    assert_eq!(pk.get_slide(), 4, "no slide change under an overlay");
    win.set_settings_open(false);
    pk.set_slide(0);
    assert!(win.get_home_clean());

    // ---- Settings: five tabs whose order is the Rust tab ids; Demo only in the simulator ----
    {
        use slint::Model;
        let tabs: Vec<String> = (0..pk.get_settings_tabs().row_count())
            .map(|i| pk.get_settings_tabs().row_data(i).unwrap().to_string())
            .collect();
        assert_eq!(tabs, ["General", "Display", "Sound", "Camera", "Privacy"]);
        for (id, name) in [
            (SETTINGS_TAB_GENERAL, "General"),
            (SETTINGS_TAB_DISPLAY, "Display"),
            (SETTINGS_TAB_SOUND, "Sound"),
            (SETTINGS_TAB_CAMERA, "Camera"),
            (SETTINGS_TAB_PRIVACY, "Privacy"),
        ] {
            assert_eq!(tabs[id as usize], name);
        }
        assert_eq!(
            SETTINGS_TAB_DEMO as usize,
            tabs.len(),
            "Demo comes after the five"
        );
        win.set_settings_open(true);
        win.set_simulator_mode(false);
        std::thread::sleep(Duration::from_millis(450));
        slint::platform::update_timers_and_animations();
        // The tab row (logical y 66..106, frame y 53..85) splits the width in five: the last one is Privacy.
        drag((430.0, 69.0), (430.0, 69.0));
        assert_eq!(win.get_settings_tab(), SETTINGS_TAB_PRIVACY);
        drag((50.0, 69.0), (50.0, 69.0));
        assert_eq!(win.get_settings_tab(), SETTINGS_TAB_GENERAL);
        win.set_settings_open(false);
    }

    // ---- slide data from bus events ----
    while cmd_rx.try_recv().is_ok() {}
    {
        let mut st = state.borrow_mut();
        st.handle_event(
            win,
            Event::PcTelemetry {
                cpu_temp_c: Some(55.0),
                gpu_temp_c: None,
                ram_used_mb: 8192,
                ram_total_mb: 32768,
                vram_used_mb: 6144,
                vram_total_mb: 16384,
                online: true,
            },
        );
        st.handle_event(
            win,
            Event::PcJobDone {
                command: "cargo  build".into(),
                exit_code: 0,
                duration_ms: 252_000,
            },
        );
        st.handle_event(
            win,
            Event::PcJobDone {
                command: "pytest".into(),
                exit_code: 2,
                duration_ms: 900,
            },
        );
    }
    assert!(pk.get_pc_online());
    assert_eq!((pk.get_pc_cpu_temp(), pk.get_pc_gpu_temp()), (55.0, -1.0));
    assert_eq!(pk.get_pc_ram_text(), "8.0 / 32 GB");
    assert_eq!(pk.get_pc_vram_text(), "6.0 / 16 GB");
    assert_eq!(pk.get_pc_vram_frac(), 0.375);
    let jobs: Vec<(String, bool, String)> = pk
        .get_pc_jobs()
        .iter()
        .map(|j| (j.command.to_string(), j.ok, j.duration.to_string()))
        .collect();
    assert_eq!(
        jobs,
        vec![
            ("pytest".into(), false, "900 ms".into()),
            ("cargo build".into(), true, "4m 12s".into())
        ]
    );
    state.borrow_mut().handle_event(
        win,
        Event::PcTelemetry {
            cpu_temp_c: None,
            gpu_temp_c: None,
            ram_used_mb: 0,
            ram_total_mb: 0,
            vram_used_mb: 0,
            vram_total_mb: 0,
            online: false,
        },
    );
    assert!(!pk.get_pc_online());
    assert!(pk.get_pc_seen().starts_with("Last seen "));
    assert_eq!(pk.get_pc_cpu_temp(), 55.0, "offline keeps the last numbers");

    let feed = slides::demo_feed(Local::now());
    state
        .borrow_mut()
        .handle_event(win, Event::NotificationsUpdated(feed.clone()));
    assert_eq!(pk.get_notes().row_count(), feed.len());
    assert_eq!(pk.get_notes().row_data(0).unwrap().kind, "urgent");
    pk.invoke_notes_clear();
    assert_eq!(drain(cmd_rx), vec![Command::NotificationsClear]);

    state
        .borrow_mut()
        .handle_event(win, Event::CheatsheetsUpdated(slides::demo_sheets()));
    assert_eq!(pk.get_sheets().row_count(), 4);
    assert_eq!(
        drain(cmd_rx),
        vec![Command::OpenCheatsheet("desktop-mode-keys.md".into())],
        "first sheet opens"
    );
    state.borrow_mut().handle_event(
        win,
        Event::CheatsheetOpened(slides::demo_sheet_view("desktop-mode-keys.md")),
    );
    assert_eq!(pk.get_sheet_name(), "desktop-mode-keys.md");
    assert!(pk.get_sheet_blocks().row_count() > 5);
    state
        .borrow_mut()
        .handle_event(win, Event::CheatsheetsUpdated(Vec::new()));
    assert_eq!(pk.get_sheet_name(), "", "a removed sheet leaves the viewer");

    state.borrow_mut().handle_event(
        win,
        Event::DeckUpdated(crate::services::slides::default_deck()),
    );
    let deck: Vec<(String, bool)> = pk
        .get_deck()
        .iter()
        .map(|t| (t.id.to_string(), t.confirm))
        .collect();
    assert!(deck.contains(&("restart".into(), true)) && deck.contains(&("lock".into(), false)));
    pk.invoke_deck_tap("lock".into());
    assert_eq!(
        drain(cmd_rx),
        vec![Command::DeckAction {
            tile_id: "lock".into()
        }]
    );

    state.borrow_mut().handle_event(
        win,
        Event::MarketsUpdated(slides::demo_markets(Local::now())),
    );
    assert_eq!(
        (pk.get_fx().row_count(), pk.get_stocks().row_count()),
        (2, 6)
    );
    for k in ["t", "s", "l", "a", "a", "back", "!"] {
        pk.invoke_ticker_key(k.into());
    }
    assert_eq!(pk.get_ticker_draft(), "TSLA");
    pk.invoke_watch_add();
    assert_eq!(pk.get_ticker_draft(), "");
    pk.invoke_watch_remove("AAPL".into());
    assert_eq!(
        drain(cmd_rx),
        vec![
            Command::WatchlistAdd("TSLA".into()),
            Command::WatchlistRemove("AAPL".into())
        ]
    );
    pk.invoke_watch_add();
    assert_eq!(drain(cmd_rx), vec![], "an empty draft adds nothing");
    assert_eq!(win.get_toast_text(), "That is not a ticker");
    win.set_toast_visible(false);
    // Let the carousel slide back to Home before the taps below.
    std::thread::sleep(Duration::from_millis(600));
    slint::platform::update_timers_and_animations();
    pk.set_home_page(0);

    while cmd_rx.try_recv().is_ok() {}
    drag((240.0, 150.0), (240.0, 150.0));
    // (The carousel reports its return to Home lazily, so SlideShown(0) may come along.)
    let got: Vec<Command> = drain(cmd_rx)
        .into_iter()
        .filter(|c| *c != Command::SlideShown(0))
        .collect();
    assert_eq!(
        got,
        vec![Command::Touched],
        "a tap on the home screen still wakes the screen"
    );

    assert!(!win.get_settings_open());
    drag((240.0, 314.0), (240.0, 270.0));
    assert!(
        win.get_settings_open(),
        "bottom-edge swipe-up still opens settings"
    );
    win.set_settings_open(false);
}
