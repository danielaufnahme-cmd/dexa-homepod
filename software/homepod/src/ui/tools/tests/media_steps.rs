//! The terminal grid, eject, USB movie import, movies, hotspot, display hand-over and offline AI.

use super::fixture::Fixture;
use super::*;

/// One stretch of the Tools wiring test, run in order by `tools_lock_and_settings_behave`.
pub(super) fn terminal_and_media(fx: &mut Fixture) {
    let win = &fx.win;
    let state = &fx.state;
    let t = win.global::<Tools>();
    let ev = |e: Event| state.borrow_mut().handle_event(win, e);
    let rx = &mut fx.rx;
    // ---- On a Call switch: the tile asks the call-sign service; its answer turns the switch and the sign on
    let pk = win.global::<Pack>();
    t.invoke_open_tool("call".into());
    assert_eq!(drain(rx), vec![Command::SetInCall(true)]);
    ev(Event::InCall(true));
    assert!(
        pk.get_in_call() && win.get_call_sign_shown(),
        "switch On, call sign up"
    );
    t.invoke_open_tool("call".into());
    assert_eq!(drain(rx), vec![Command::SetInCall(false)]);
    ev(Event::InCall(false));
    assert!(!pk.get_in_call() && !win.get_call_sign_shown());
    // The simulator has no call-sign service: its stand-in answers the switch itself.
    {
        let sim = MainWindow::new().unwrap();
        super::wire(&sim, demo::demo_runner(&sim));
        let st = sim.global::<Tools>();
        st.invoke_open_tool("call".into());
        assert!(sim.global::<Pack>().get_in_call() && sim.get_call_sign_shown());
        st.invoke_open_tool("call".into());
        assert!(!sim.global::<Pack>().get_in_call());
    }
    // Back to the Alarms screen for the knob checks below.
    t.invoke_open_tool("alarms".into());
    // A stale knob capture heals itself: the turn is dropped and the knob is free again.
    t.invoke_al_new();
    t.invoke_back();
    assert!(!crate::knob::time_edit(), "leaving the tool frees the knob");
    crate::knob::set_time_edit(true);
    assert!(state.borrow_mut().tools.al_dial(win, 3).cmds.is_empty());
    assert!(!crate::knob::time_edit());
    win.global::<Pack>().set_bedtime(false);
    ev(Event::Alarms(Vec::new()));
    assert_eq!(win.global::<Pack>().get_next_alarm(), "");
    assert!(
        win.get_toast_visible() && win.get_toast_text().starts_with("Alarm set for"),
        "saving says so"
    );
    win.set_toast_visible(false);
    drain(rx);

    // ---- terminal grid fills from a TermScreen, hardware keys become bytes
    t.invoke_show();
    t.invoke_open_tool("terminal".into());
    drain(rx);
    ev(Event::TermOutput(demo::term_screen("ls", 12, 0)));
    assert_eq!(t.get_term_lines().row_count(), 12);
    let first = t.get_term_lines().row_data(0).unwrap();
    assert!(first.runs.row_count() >= 3);
    assert_eq!(first.runs.row_data(0).unwrap().col, 0);
    assert!(t.get_term_cursor_visible());
    t.invoke_term_key("a".into(), false, false);
    t.invoke_term_key("c".into(), true, false);
    t.invoke_term_soft("esc".into());
    t.invoke_term_soft("ctrl".into());
    assert!(t.get_term_ctrl());
    t.invoke_term_soft("d".into());
    assert!(!t.get_term_ctrl());
    t.invoke_term_scroll(3);
    assert_eq!(
        drain(rx),
        vec![
            Command::TermInput(b"a".to_vec()),
            Command::TermInput(vec![3]),
            Command::TermInput(vec![0x1b]),
            Command::TermInput(vec![4]),
            Command::TermScroll(3)
        ]
    );
    t.invoke_back();
    drain(rx);

    // ---- eject sends the chosen device only
    t.invoke_open_tool("usb".into());
    ev(Event::UsbDrives(demo::usb_drives()));
    drain(rx);
    t.invoke_usb_eject("/dev/sdb1".into());
    t.invoke_usb_eject("/dev/nothing".into());
    assert_eq!(
        drain(rx),
        vec![Command::UsbEject {
            device: "/dev/sdb1".into()
        }]
    );
    t.invoke_back();

    // ---- USB movie import: the notice opens the import screen, ticks, start, cancel, the space check
    ev(demo::usb_notice_event());
    assert_eq!(t.get_usb_notice(), "BACKUP_2026 · 5 videos");
    t.invoke_usb_notice_import();
    assert_eq!(t.get_usb_notice(), "");
    assert_eq!(t.get_tool(), "usbimport");
    assert_eq!(drain(rx), vec![Command::UsbImportScan]);
    ev(Event::UsbImportList(demo::usb_import_list(48.0)));
    assert_eq!(t.get_imp_rows().row_count(), 5);
    t.invoke_imp_start(); // nothing ticked: nothing is sent
    t.invoke_imp_toggle("/dev/sda1:Spirited Away.mkv".into());
    t.invoke_imp_toggle("/dev/sda1:../../etc/passwd".into()); // not in the list: ignored
    assert_eq!(t.get_imp_count(), 1);
    assert!(t.get_imp_fits());
    t.invoke_imp_start();
    assert_eq!(
        drain(rx),
        vec![Command::UsbImportStart {
            ids: vec!["/dev/sda1:Spirited Away.mkv".into()]
        }]
    );
    ev(Event::UsbImportProgress(demo::usb_import_running()));
    assert!(t.get_imp_running());
    assert_eq!(t.get_imp_step(), "File 2 of 3");
    t.invoke_imp_toggle("/dev/sda1:Movies/The Martian (2015).mp4".into()); // no changes while copying
    t.invoke_imp_all_set(true);
    assert_eq!(t.get_imp_count(), 1);
    t.invoke_imp_cancel();
    assert_eq!(drain(rx), vec![Command::UsbImportCancel]);
    ev(Event::UsbImportProgress(UsbImportProgress {
        message: "Import cancelled: 1 of 3 copied".into(),
        ..UsbImportProgress::default()
    }));
    assert!(!t.get_imp_running());
    assert_eq!(t.get_imp_result(), "Import cancelled: 1 of 3 copied");
    // Too big for the free space (with the margin): refused before anything is sent.
    ev(Event::UsbImportList(demo::usb_import_list(9.0)));
    t.invoke_imp_all_set(true);
    assert_eq!(t.get_imp_count(), 5);
    assert!(!t.get_imp_fits());
    assert!(t.get_imp_warn().starts_with("Not enough space"));
    t.invoke_imp_start();
    assert!(drain(rx).is_empty());
    assert!(win.get_toast_visible(), "the reason is shown");
    win.set_toast_visible(false);
    t.invoke_back();
    // The notice goes when its drive is gone, and the dismiss button hides it.
    ev(demo::usb_notice_event());
    ev(Event::UsbDrives(demo::usb_drives()[1..].to_vec()));
    assert_eq!(t.get_usb_notice(), "");
    ev(demo::usb_notice_event());
    t.invoke_usb_notice_dismiss();
    assert_eq!(t.get_usb_notice(), "");
    drain(rx);

    // ---- Movies & TV: Delete asks first (a movie, a whole series, the playing title)
    t.invoke_open_tool("cinema".into());
    ev(Event::CinemaLibrary(demo::cinema_library()));
    drain(rx);
    t.invoke_cin_delete("moon.mkv".into());
    assert_eq!(t.get_cin_del_name(), "Moon (2009)");
    t.invoke_cin_delete_cancel();
    assert_eq!(t.get_cin_del_id(), "");
    assert!(drain(rx).is_empty(), "cancel deletes nothing");
    t.invoke_cin_delete("moon.mkv".into());
    t.invoke_cin_delete_confirm();
    assert_eq!(
        drain(rx),
        vec![Command::CinemaDelete {
            id: "moon.mkv".into()
        }]
    );
    t.invoke_cin_delete("nothing.mkv".into());
    assert_eq!(t.get_cin_del_id(), "", "unknown ids ask nothing");
    t.invoke_cin_tab_set(1);
    t.invoke_cin_delete("The Expanse".into());
    assert_eq!(t.get_cin_del_id(), "show:The Expanse");
    t.invoke_cin_delete_cancel();
    t.invoke_cin_tab_set(0);
    ev(Event::CinemaPlayback(demo::playback("playing", 2410.0)));
    t.invoke_cin_delete(t.get_pb_id());
    assert_eq!(t.get_cin_del_id(), "arrival.mkv");
    t.invoke_cin_delete_cancel();
    ev(Event::CinemaPlayback(CinemaPlayback {
        state: "stopped".into(),
        ..CinemaPlayback::default()
    }));
    t.invoke_back();
    drain(rx);

    // ---- hotspot OFF
    t.invoke_open_tool("hotspot".into());
    ev(Event::HotspotState(demo::hotspot(true)));
    assert!(t.get_hs_on());
    assert_eq!(t.get_hs_clients(), 3);
    assert_eq!(t.get_hs_client_list().row_count(), 3);
    assert_eq!(
        t.get_hs_client_list().row_data(0).unwrap().name.as_str(),
        "pixel-7"
    );
    drain(rx);
    t.invoke_hs_off();
    assert_eq!(drain(rx), vec![Command::HotspotOff]);
    t.invoke_back();

    // ---- display hand-over keeps animations off until it ends
    win.set_animations_enabled(true);
    ev(Event::DisplayHandover { to_player: true });
    assert!(t.get_handover());
    assert!(!win.get_animations_enabled());
    ev(Event::DisplayHandover { to_player: false });
    assert!(!t.get_handover());
    assert!(win.get_animations_enabled());

    // ---- offline AI buttons and the size text before the download
    ev(Event::OfflineAi(demo::offline_ai(
        "2b", false, false, false,
    )));
    assert_eq!(t.get_ai_size(), "about 1.6 GB");
    assert!(!t.get_ai_llama());
    drain(rx);
    t.invoke_ai_set("3b".into());
    t.invoke_ai_download();
    t.invoke_ai_cancel();
    t.invoke_summary_lang_set("DE".into());
    t.invoke_lib_sync();
    assert_eq!(
        drain(rx),
        vec![
            Command::SetOfflineAi("3b".into()),
            Command::OfflineAiDownload,
            Command::OfflineAiCancel,
            Command::SetSummaryLanguage("DE".into()),
            Command::MusicSync,
        ]
    );
    ev(Event::OfflineAnswer {
        text: "Vienna.".into(),
        model: "x".into(),
    });
    assert!(t.get_answer_offline());
    ev(Event::Answer {
        text: "Something else".into(),
    });
    assert!(!t.get_answer_offline());
}
