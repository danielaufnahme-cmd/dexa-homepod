//! Daily helpers: QR, clipboard, call sign, quick card, sunrise, listen-in and chat.

use super::*;
use slint::Model;

use super::fixture::{self, Fixture};

/// One stretch of the wiring test, run in order by `ui_events_and_callbacks_wire_correctly`.
pub(super) fn daily_helpers(fx: &mut Fixture) {
    let win = &fx.win;
    let state = &fx.state;
    let cmd_rx = &mut fx.cmd_rx;
    let pk = win.global::<Pack>();
    let drain = fixture::drain;
    let drag = |from: (f32, f32), to: (f32, f32)| fixture::drag(win, from, to);
    let tap = |x: f32, y: f32| drag((x, y), (x, y));
    let settle = fixture::settle;
    // ---- daily helpers: QR, clipboard, call sign, quick card, sunrise, listen-in, chat ----
    {
        use slint::Model;
        win.set_has_track(false);
        win.set_player_expanded(false);
        win.set_settings_open(false);
        win.set_recipe_visible(false);
        pk.set_slide(0);
        settle();
        while cmd_rx.try_recv().is_ok() {}
        let clean = win.get_home_clean();
        assert!(clean, "baseline: plain home screen");

        // QR drop: opens with the text, picture arrives from the worker, stale pictures are dropped, close
        let dir = std::env::temp_dir().join(format!("dexa-qr-ui-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = dir.join("drop.png");
        image::RgbaImage::from_pixel(21, 21, image::Rgba([0, 0, 0, 255]))
            .save(&png)
            .unwrap();
        let png = png.to_string_lossy().to_string();
        state.borrow_mut().handle_event(
            win,
            Event::QrDrop {
                id: 1,
                text: "https://example.com/a".into(),
                qr_png_path: png.clone(),
            },
        );
        let first_gen = daily::qr_generation();
        assert!(pk.get_qr_open() && !pk.get_qr_wifi());
        assert_eq!(pk.get_qr_text(), "https://example.com/a");
        assert!(pk.get_qr_loading() && !pk.get_qr_has_image());
        assert!(!win.get_home_clean());
        state.borrow_mut().handle_event(
            win,
            Event::QrDrop {
                id: 2,
                text: "second".into(),
                qr_png_path: png.clone(),
            },
        );
        daily::qr_loaded(win, first_gen, daily::decode_qr(&png, 64));
        assert!(
            !pk.get_qr_has_image(),
            "the picture of the older drop is dropped"
        );
        daily::qr_loaded(win, daily::qr_generation(), daily::decode_qr(&png, 64));
        assert!(pk.get_qr_has_image() && !pk.get_qr_loading());
        assert_eq!(pk.get_qr_text(), "second");
        settle();
        tap(448.0, 30.0);
        assert!(!pk.get_qr_open(), "close button");
        assert!(win.get_home_clean());
        state.borrow_mut().handle_event(
            win,
            Event::GuestWifi {
                ssid: "HomePod Guest".into(),
                password: "welcome-2026".into(),
                qr_png_path: String::new(),
            },
        );
        assert!(
            pk.get_qr_open() && pk.get_qr_wifi() && !pk.get_qr_loading() && !pk.get_qr_has_image()
        );
        assert_eq!(
            (pk.get_qr_ssid().as_str(), pk.get_qr_password().as_str()),
            ("HomePod Guest", "welcome-2026")
        );
        pk.invoke_qr_close();
        assert!(!pk.get_qr_open());

        // Clipboard history: last 20, tap an entry for its two actions
        let entries: Vec<String> = (0..25).map(|i| format!("entry {i}")).collect();
        state
            .borrow_mut()
            .handle_event(win, Event::ClipboardHistory(entries));
        assert_eq!(pk.get_clip_items().row_count(), 20);
        assert_eq!(pk.get_clip_items().row_data(0).unwrap(), "entry 0");
        pk.set_clip_open(true);
        settle();
        assert!(!win.get_home_clean());
        tap(100.0, 80.0);
        tap(130.0, 190.0);
        assert_eq!(drain(cmd_rx), vec![Command::QrFromClipboard { index: 0 }]);
        tap(300.0, 80.0);
        tap(350.0, 190.0);
        assert_eq!(drain(cmd_rx), vec![Command::ClipboardSendBack { index: 1 }]);
        assert!(win.get_toast_text().contains("Sent to PC"));
        pk.set_clip_open(false);
        // Reached from the PC slide header (next to Chat); the notifications slide no longer has it
        pk.set_slide(slides::SLIDE_NOTIFICATIONS);
        settle();
        tap(420.0, 30.0);
        assert!(
            !pk.get_clip_open(),
            "no Clipboard button on the notifications slide"
        );
        pk.set_pc_online(false);
        pk.set_pc_seen("".into());
        pk.set_slide(slides::SLIDE_PC);
        settle();
        tap(322.0, 30.0);
        assert!(pk.get_clip_open(), "Clipboard button on the PC slide");
        assert!(!pk.get_chat_open());
        pk.set_clip_open(false);
        pk.set_slide(0);
        settle();

        // On a call: sign, two buttons, the mini player bar stays usable
        win.set_has_track(true);
        win.set_track_title("Midnight City".into());
        state.borrow_mut().handle_event(win, Event::InCall(true));
        settle();
        assert!(pk.get_in_call() && win.get_call_sign_shown());
        assert!(!win.get_home_clean());
        assert_eq!(
            win.get_call_sign_height() as i32,
            pack::LOGICAL_HEIGHT as i32 - 62,
            "the bar strip stays free"
        );
        while cmd_rx.try_recv().is_ok() {}
        tap(150.0, 220.0);
        assert_eq!(drain(cmd_rx), vec![Command::RecordMeetingFromCall]);
        tap(390.0, 220.0);
        assert_eq!(drain(cmd_rx), vec![Command::SetInCall(false)]);
        tap(240.0, 285.0); // the mini player bar under the sign
        assert_eq!(
            drain(cmd_rx),
            vec![Command::ExpandPlayer],
            "now playing still opens during a call"
        );
        assert!(
            win.get_player_expanded() && !win.get_call_sign_shown(),
            "the sign gives way to the full player"
        );
        win.set_player_expanded(false);
        state.borrow_mut().handle_event(win, Event::InCall(false));
        assert!(!pk.get_in_call() && !win.get_call_sign_shown());
        win.set_has_track(false);
        settle();
        assert!(win.get_home_clean());

        // Quick card: shows up to 5 lines, dismisses itself, or on tap
        state.borrow_mut().daily.qcard_time = Duration::from_millis(40);
        let lines: Vec<String> = (1..=7).map(|i| format!("line {i}")).collect();
        state.borrow_mut().handle_event(
            win,
            Event::QuickCard {
                title: "Conversion".into(),
                lines,
            },
        );
        assert!(pk.get_qcard_open());
        assert_eq!(pk.get_qcard_title(), "Conversion");
        assert_eq!(pk.get_qcard_lines().row_count(), 5);
        assert!(!win.get_home_clean());
    }
    std::thread::sleep(Duration::from_millis(80));
    slint::platform::update_timers_and_animations();
    {
        assert!(!pk.get_qcard_open(), "the quick card dismisses itself");
        state.borrow_mut().daily.qcard_time = daily::QUICK_CARD_TIME;
        assert_eq!(daily::QUICK_CARD_TIME, Duration::from_secs(12));
        state.borrow_mut().handle_event(
            win,
            Event::QuickCard {
                title: "Time".into(),
                lines: vec!["22:42".into()],
            },
        );
        settle();
        tap(240.0, 30.0);
        assert!(!pk.get_qcard_open(), "tap dismisses");
        assert!(win.get_home_clean());

        // Sunrise merges with SunriseProgress
        state.borrow_mut().handle_event(
            win,
            Event::Sunrise {
                progress: 0.4,
                brightness: 0.5,
                rgb: [255, 150, 60],
            },
        );
        assert!((win.get_sunrise_progress() - 0.4).abs() < 1e-4);
        assert!((pk.get_sunrise_brightness() - 0.5).abs() < 1e-4);
        assert_eq!(
            pk.get_sunrise_color(),
            slint::Color::from_rgb_u8(255, 150, 60)
        );
        state.borrow_mut().handle_event(
            win,
            Event::Sunrise {
                progress: 0.0,
                brightness: 0.0,
                rgb: [0, 0, 0],
            },
        );
        assert_eq!(
            win.get_sunrise_progress(),
            0.0,
            "the glow ends with progress 0"
        );

        // Listen-in badge: on until ListenIn(false), nothing on screen closes it
        state.borrow_mut().handle_event(win, Event::ListenIn(true));
        assert!(pk.get_listen_in());
        for (x, y) in [(240.0, 4.0), (240.0, 16.0), (225.0, 16.0), (255.0, 20.0)] {
            tap(x, y);
        }
        pk.invoke_qr_close();
        pk.invoke_qcard_close();
        win.set_settings_open(true);
        settle();
        win.set_settings_open(false);
        assert!(pk.get_listen_in(), "the UI has no way to dismiss the badge");
        state.borrow_mut().handle_event(win, Event::InCall(true));
        assert!(pk.get_listen_in());
        state.borrow_mut().handle_event(win, Event::InCall(false));
        state.borrow_mut().handle_event(win, Event::ListenIn(false));
        assert!(!pk.get_listen_in());

        // PC chat: toast, newest first, last 20 kept
        for i in 0..22 {
            state.borrow_mut().handle_event(
                win,
                Event::PcChat {
                    text: format!("message {i}"),
                },
            );
        }
        assert!(win.get_toast_text().starts_with("PC: message 21"));
        let rows = pk.get_chat();
        assert_eq!(rows.row_count(), 20);
        assert_eq!(rows.row_data(0).unwrap().text, "message 21");
        assert_eq!(rows.row_data(19).unwrap().text, "message 2");
        assert!(!rows.row_data(0).unwrap().outgoing);
        // Reached from the PC slide
        pk.set_pc_online(false);
        pk.set_pc_seen("".into());
        pk.set_slide(slides::SLIDE_PC);
        settle();
        tap(350.0, 30.0);
        assert!(pk.get_chat_open(), "Chat button on the PC slide");
        assert!(!win.get_home_clean());
        pk.set_chat_open(false);
        pk.set_slide(0);
        state.borrow_mut().handle_event(
            win,
            Event::PcDrop {
                kind: "link".into(),
                content: "https://example.com".into(),
            },
        );
        assert!(win.get_toast_text().contains("link"));
        settle();
        assert!(win.get_home_clean());
        while cmd_rx.try_recv().is_ok() {}
    }
}
