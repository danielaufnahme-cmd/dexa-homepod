//! Screenshot scenes of the Tools screens.

use super::*;

pub(super) fn reset(w: &MainWindow) {
    let t = w.global::<Tools>();
    t.set_open(false);
    t.set_tool("".into());
    t.set_folder("".into());
    t.set_desktop_confirm(false);
    t.set_handover(false);
    t.set_pin_open(false);
    t.set_pin_info("".into());
    t.set_pin_len(0);
    t.set_locked(false);
    t.set_tn_form(false);
    t.set_tn_confirm("".into());
    t.set_qc_server("".into());
    t.set_qc_form(false);
    t.set_qc_sel("".into());
    t.set_qc_running(false);
    t.set_term_kb(false);
    t.set_kb_target("".into());
    t.set_usb_result("".into());
    t.set_usb_notice("".into());
    t.set_cin_del_id("".into());
    t.set_imp_running(false);
    t.set_imp_result("".into());
    t.set_cin_tab(0);
    w.set_settings_open(false);
    w.set_settings_tab(0);
    w.set_voice_state(0);
    let p = w.global::<Pack>();
    p.set_slide(0);
    p.set_in_call(false);
    p.set_travel_mode(false);
    p.set_carry_profile("school".into());
}

/// A fresh tools state with the demo events applied and the launcher open.
pub(super) fn fresh(w: &MainWindow) -> ToolsUi {
    reset(w);
    let mut t = ToolsUi::default();
    for ev in base_events() {
        t.apply(w, ev);
    }
    t
}

/// Open `id` through the real code path and apply the events the backend would answer with.
pub(super) fn open(t: &mut ToolsUi, w: &MainWindow, id: &str, replies: Vec<Event>) {
    t.show(w);
    t.open_tool(w, id);
    for ev in replies {
        t.apply(w, ev);
    }
}

pub fn render_tools(window: &MinimalSoftwareWindow, w: &MainWindow, out_dir: &Path) -> Result<()> {
    let shot = |name: &str| render_to_png(window, &out_dir.join(name));
    let tl = w.global::<Tools>();
    let p = w.global::<Pack>();

    // Launcher: switches first, then the launchers; plain and with the lock closed (the PIN-locked tools are in the
    // System folder, so the main grid only says "Locked")
    let mut t = fresh(w);
    t.show(w);
    shot("60_tools_launcher.png")?;
    t.apply(
        w,
        Event::LockState {
            locked: true,
            areas: all_areas(),
            lockout_until: 0,
            guest: false,
        },
    );
    shot("60b_tools_launcher_locked.png")?;
    // The switches on: Bedtime, a call, Carry (the Carry profile, Travel Mode too); then at night
    let mut t = fresh(w);
    t.apply(
        w,
        Event::LockState {
            locked: false,
            areas: all_areas(),
            lockout_until: 0,
            guest: false,
        },
    );
    t.show(w);
    p.set_bedtime(true);
    shot("60c_tools_launcher_bedtime_on.png")?;
    // (a running call puts the full-screen call sign up, so the On a Call switch is shown off here)
    crate::ui::school::apply(w, Event::Carry(carry_view("carry")));
    shot("60d_tools_launcher_switches_on.png")?;
    p.set_travel_mode(true);
    w.set_night_mode(true);
    shot("60e_tools_launcher_switches_on_night.png")?;
    w.set_night_mode(false);
    p.set_travel_mode(false);
    p.set_bedtime(false);
    crate::ui::school::apply(w, Event::Carry(carry_view("off")));
    // The default profile is Carry (Settings): the switch says so while off
    p.set_carry_profile("carry".into());
    shot("60f_tools_launcher_default_carry.png")?;
    p.set_carry_profile("school".into());

    // The System folder: plain, locked (Terminal, SSH Tunnels and Desktop ask for the PIN), at night
    let mut t = fresh(w);
    t.show(w);
    t.open_tool(w, "system");
    shot("60g_tools_system_folder.png")?;
    t.apply(
        w,
        Event::LockState {
            locked: true,
            areas: all_areas(),
            lockout_until: 0,
            guest: false,
        },
    );
    shot("60h_tools_system_folder_locked.png")?;
    w.set_night_mode(true);
    shot("60i_tools_system_folder_locked_night.png")?;
    w.set_night_mode(false);
    t.apply(
        w,
        Event::LockState {
            locked: false,
            areas: all_areas(),
            lockout_until: 0,
            guest: false,
        },
    );
    // A tool from the folder; its back button returns to the folder
    t.open_tool(w, "hotspot");
    t.apply(w, Event::HotspotState(hotspot(true)));
    t.back(w);
    shot("60j_tools_system_folder_after_back.png")?;

    // Alarms: the list, a delete question, the empty list, the time editor (24 h, 12 h), night mode
    let mut t = fresh(w);
    open(&mut t, w, "alarms", vec![]);
    shot("80_tool_alarms.png")?;
    t.al_delete(w, "12");
    shot("80b_tool_alarms_delete_confirm.png")?;
    t.al_delete(w, "");
    t.apply(w, Event::Alarms(Vec::new()));
    shot("80c_tool_alarms_empty.png")?;
    t.apply(w, Event::Alarms(demo_alarms()));
    t.al_edit(w, "11");
    shot("80d_tool_alarms_time_editor.png")?;
    w.set_setting_24h(false);
    t.al_new(w);
    t.al_step(w, 5);
    shot("80e_tool_alarms_new_12h.png")?;
    t.close_time_editor(w);
    t.fill_alarms(w);
    p.set_bedtime(true);
    w.set_night_mode(true);
    shot("80f_tool_alarms_night_12h_bedtime.png")?;
    t.al_edit(w, "11");
    shot("80g_tool_alarms_editor_night.png")?;
    t.close_time_editor(w);
    w.set_night_mode(false);
    w.set_setting_24h(true);
    p.set_bedtime(false);

    // Terminal
    let mut t = fresh(w);
    open(
        &mut t,
        w,
        "terminal",
        vec![Event::TermOutput(term_screen("git sta", 20, 0))],
    );
    shot("61_tool_terminal.png")?;
    tl.set_term_kb(true);
    t.apply(w, Event::TermOutput(term_screen("git sta", 10, 0)));
    tl.set_term_ctrl(true);
    shot("61b_tool_terminal_keyboard.png")?;
    tl.set_term_kb(false);
    tl.set_term_ctrl(false);
    t.apply(w, Event::TermOutput(term_screen("", 20, 24)));
    shot("61c_tool_terminal_scrolled_back.png")?;
    t.apply(
        w,
        Event::TermOutput(TermScreen {
            open: false,
            note: "Locked. Unlock with Face ID or your PIN to use the terminal.".into(),
            ..TermScreen::default()
        }),
    );
    shot("61d_tool_terminal_locked_note.png")?;

    // Tunnels
    let mut t = fresh(w);
    open(&mut t, w, "tunnels", vec![Event::Tunnels(tunnels())]);
    shot("62_tool_tunnels.png")?;
    t.tn_delete(w, "2");
    shot("62b_tool_tunnels_delete_confirm.png")?;
    t.tn_delete(w, "");
    t.tn_edit(w, "1");
    tl.set_kb_target("tn-bind".into());
    shot("62c_tool_tunnel_form.png")?;
    t.tn_cancel(w);
    // Quick commands of the Pi: the list (docker works there), a running one, a result, the add form.
    t.tn_quick(w, "4");
    t.apply(w, Event::SshDocker { id: 4, ok: true });
    shot("62e_tool_ssh_quick.png")?;
    t.qc_run(w, "b:uptime");
    shot("62f_tool_ssh_quick_running.png")?;
    let (output, code) = quick_output("b:disk");
    tl.set_qc_running(false);
    t.qc_run(w, "b:disk");
    t.apply(
        w,
        Event::SshQuick(QuickResult {
            server: 4,
            cmd: "b:disk".into(),
            title: "Disk space".into(),
            output,
            exit_code: Some(code),
            duration_ms: 640,
            ..QuickResult::default()
        }),
    );
    shot("62g_tool_ssh_quick_result.png")?;
    t.qc_new(w);
    tl.set_qc_name("Restart app".into());
    tl.set_qc_cmd("systemctl --user restart app".into());
    tl.set_kb_target("qc-cmd".into());
    shot("62h_tool_ssh_quick_form.png")?;
    t.qc_cancel(w);
    t.qc_close(w);
    t.apply(w, Event::Tunnels(Vec::new()));
    shot("62d_tool_tunnels_empty.png")?;

    // Movies & TV
    let mut t = fresh(w);
    open(
        &mut t,
        w,
        "cinema",
        vec![Event::CinemaLibrary(cinema_library())],
    );
    shot("64_tool_cinema_movies.png")?;
    t.cin_tab_set(w, 1);
    shot("64b_tool_cinema_series.png")?;
    t.cin_tap(w, "The Expanse");
    t.cin_tap(w, "1");
    shot("64c_tool_cinema_episodes.png")?;
    t.cin_tab_set(w, 0);
    // Delete from the list asks first.
    t.cin_delete(w, "moon.mkv");
    shot("64g_tool_cinema_delete_confirm.png")?;
    tl.set_cin_del_id("".into());
    t.apply(w, Event::CinemaPlayback(playback("playing", 2410.0)));
    shot("64d_tool_cinema_playing.png")?;
    // ... and from the player bar (the playing title).
    t.cin_delete(w, &tl.get_pb_id());
    shot("64h_tool_cinema_player_delete.png")?;
    tl.set_cin_del_id("".into());
    t.apply(w, Event::DisplayHandover { to_player: true });
    shot("64e_tool_cinema_handover.png")?;
    t.apply(w, Event::DisplayHandover { to_player: false });
    t.apply(
        w,
        Event::CinemaPlayback(CinemaPlayback {
            state: "stopped".into(),
            ..CinemaPlayback::default()
        }),
    );
    t.apply(
        w,
        Event::CinemaLibrary(CinemaLibrary {
            available: false,
            ..CinemaLibrary::default()
        }),
    );
    shot("64f_tool_cinema_no_player.png")?;

    // USB
    let mut t = fresh(w);
    open(&mut t, w, "usb", vec![Event::UsbDrives(usb_drives())]);
    shot("67_tool_usb.png")?;
    t.apply(
        w,
        Event::UsbEjectResult {
            device: "/dev/sda1".into(),
            ok: true,
            message: "BACKUP_2026 can be removed".into(),
        },
    );
    t.apply(w, Event::UsbDrives(usb_drives()[1..].to_vec()));
    shot("67b_tool_usb_after_eject.png")?;
    t.apply(w, Event::UsbDrives(Vec::new()));
    tl.set_usb_result("".into());
    shot("67c_tool_usb_empty.png")?;

    // USB movie import: the notice on the home screen, the list (a selection, then too much for the free space),
    // the copy in progress and the result
    let mut t = fresh(w);
    t.apply(w, usb_notice_event());
    shot("68_usb_notice.png")?;
    t.hide_usb_notice(w);
    open(
        &mut t,
        w,
        "usbimport",
        vec![Event::UsbImportList(usb_import_list(48.0))],
    );
    t.imp_toggle(w, "/dev/sda1:Movies/Arrival.2016.1080p.BluRay.mkv");
    t.imp_toggle(w, "/dev/sda1:TV/Severance/Season 1/Severance S01E01.mkv");
    shot("68b_usb_import_list.png")?;
    t.apply(w, Event::UsbImportList(usb_import_list(9.0)));
    t.imp_all_set(w, true);
    shot("68c_usb_import_no_space.png")?;
    t.apply(w, Event::UsbImportList(usb_import_list(48.0)));
    t.imp_all_set(w, false);
    t.imp_toggle(w, "/dev/sda1:Movies/Arrival.2016.1080p.BluRay.mkv");
    t.imp_toggle(w, "/dev/sda1:Movies/The Martian (2015).mp4");
    t.imp_toggle(w, "/dev/sda1:Spirited Away.mkv");
    t.apply(w, Event::UsbImportProgress(usb_import_running()));
    shot("68d_usb_import_progress.png")?;
    t.apply(
        w,
        Event::UsbImportProgress(UsbImportProgress {
            ok: true,
            message: "3 files imported. The originals stay on the drive.".into(),
            ..UsbImportProgress::default()
        }),
    );
    shot("68e_usb_import_done.png")?;
    let _ = t.open_import(w); // opened again with no drive in
    t.apply(w, Event::UsbImportList(UsbImportList::default()));
    shot("68f_usb_import_empty.png")?;

    // Self-test: a mix of every state, then the desktop case (nothing to test here), then Health
    let mut t = fresh(w);
    open(
        &mut t,
        w,
        "selftest",
        vec![Event::SelfTest(crate::services::selftest::demo_view())],
    );
    shot("67d_tool_selftest.png")?;
    let none = {
        let mut v = crate::services::selftest::demo_view();
        for i in v
            .items
            .iter_mut()
            .filter(|i| i.kind != "auto" || i.id != "network")
        {
            i.status = crate::services::selftest::Status::Unavailable;
            i.detail = "not available on this machine".into();
        }
        v.summary = crate::services::selftest::summary(&v.items);
        v.mic_db = None;
        v
    };
    t.apply(w, Event::SelfTest(none));
    shot("67e_tool_selftest_desktop.png")?;
    let mut t = fresh(w);
    open(
        &mut t,
        w,
        "health",
        vec![Event::HealthReport(crate::services::health::demo_view())],
    );
    shot("67f_tool_health.png")?;
    t.apply(
        w,
        Event::HealthReport(crate::services::health::HealthView {
            problems: Vec::new(),
            summary: "No problems recorded".into(),
            ..crate::services::health::demo_view()
        }),
    );
    shot("67g_tool_health_empty.png")?;

    // Hotspot
    let mut t = fresh(w);
    open(
        &mut t,
        w,
        "hotspot",
        vec![Event::HotspotState(hotspot(true))],
    );
    shot("68_tool_hotspot_on.png")?;
    t.apply(w, Event::HotspotState(hotspot(false)));
    shot("68b_tool_hotspot_off.png")?;
    t.apply(
        w,
        Event::HotspotState(HotspotView {
            available: false,
            ..HotspotView::default()
        }),
    );
    shot("68c_tool_hotspot_unavailable.png")?;

    // Mixer
    let mut t = fresh(w);
    open(&mut t, w, "mixer", vec![Event::Mixer(mixer(true))]);
    shot("71_tool_mixer.png")?;
    t.apply(
        w,
        Event::Mixer(MixerView {
            monitor_available: false,
            night_light_available: false,
            ..mixer(false)
        }),
    );
    shot("71b_tool_mixer_minimal.png")?;

    // Desktop Mode dialog, asked from the System folder (it shows over the folder)
    let mut t = fresh(w);
    open(&mut t, w, "system", vec![]);
    t.open_tool(w, "desktop");
    shot("72_tool_desktop_confirm.png")?;
    t.desktop_go(w);
    shot("72b_tool_desktop_after_confirm.png")?;

    // PIN pad
    let mut t = fresh(w);
    t.apply(
        w,
        Event::LockState {
            locked: true,
            areas: all_areas(),
            lockout_until: 0,
            guest: false,
        },
    );
    t.show(w);
    let out = t.open_tool(w, "terminal");
    debug_assert!(out.cmds.is_empty());
    t.pin_digit(w, 4);
    t.pin_digit(w, 2);
    shot("73_pin_pad.png")?;
    t.pin_cancel(w);
    t.open_tool(w, "terminal");
    t.pin_digit(w, 1);
    t.pin_digit(w, 1);
    t.pin_digit(w, 1);
    t.pin_digit(w, 1);
    t.pin_feedback(w, "Wrong PIN (3 tries left)", daily::now_ms());
    shot("73b_pin_pad_wrong.png")?;
    t.pin_feedback(w, "Too many tries. Wait 60 s", daily::now_ms());
    t.apply(
        w,
        Event::LockState {
            locked: true,
            areas: all_areas(),
            lockout_until: daily::now_ms() + 42_000,
            guest: false,
        },
    );
    t.pin_cancel(w);
    t.open_tool(w, "terminal");
    shot("73c_pin_pad_lockout.png")?;
    t.pin_cancel(w);
    t.apply(
        w,
        Event::LockState {
            locked: true,
            areas: all_areas(),
            lockout_until: 0,
            guest: false,
        },
    );
    reset(w);
    t.apply(
        w,
        Event::LockState {
            locked: true,
            areas: all_areas(),
            lockout_until: 0,
            guest: false,
        },
    );
    shot("73d_home_lock_badge.png")?;
    reset(w);

    // Settings: library, AI, lock
    let mut t = fresh(w);
    w.set_settings_open(true);
    w.set_settings_tab(crate::ui::SETTINGS_TAB_SOUND);
    w.set_has_track(true);
    shot("74_settings_library.png")?;
    w.set_settings_tab(crate::ui::SETTINGS_TAB_PRIVACY);
    shot("74b_settings_ai_lock.png")?;
    t.apply(w, Event::OfflineAi(offline_ai("3b", false, true, true)));
    shot("74c_settings_ai_downloading.png")?;
    t.apply(w, Event::OfflineAi(offline_ai("3b", true, false, false)));
    shot("74d_settings_ai_no_llama.png")?;
    t.apply(
        w,
        Event::LockState {
            locked: true,
            areas: all_areas(),
            lockout_until: 0,
            guest: false,
        },
    );
    shot("74e_settings_locked.png")?;
    t.apply(
        w,
        Event::LockState {
            locked: true,
            areas: all_areas(),
            lockout_until: 0,
            guest: true,
        },
    );
    shot("74f_settings_guest_on.png")?;
    reset(w);
    w.set_has_track(false);

    // Offline answer tag on the voice answer
    let mut t = fresh(w);
    w.set_voice_state(3);
    w.set_voice_heard_text("What is the capital of Austria?".into());
    t.apply(
        w,
        Event::OfflineAnswer {
            text: "The capital of Austria is Vienna.".into(),
            model: "gemma-2b-q4".into(),
        },
    );
    shot("75_voice_offline_answer.png")?;
    reset(w);
    w.set_voice_answer_text("".into());
    tl.set_answer_offline(false);

    // Stream Deck (Tools / Info is the next slide, so the deck has no Tools button any more)
    p.set_slide(crate::ui::slides::SLIDE_DECK);
    shot("76_deck.png")?;
    reset(w);
    Ok(())
}
