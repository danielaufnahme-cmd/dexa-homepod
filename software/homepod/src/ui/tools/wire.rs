//! Connects the Slint `Tools` callbacks to the `ToolsUi` methods.

use super::*;

/// Runs a UI call against the tools state and does what it asks (the real UI sends the commands on the bus, the
/// simulator answers them with demo events).
pub type Runner = Rc<dyn Fn(&MainWindow, &mut dyn FnMut(&mut ToolsUi, &MainWindow) -> Out) -> Out>;

/// The runner of the real UI: the tools state lives in `UiState`.
pub(in crate::ui) fn state_runner(state: &Rc<RefCell<UiState>>) -> Runner {
    let st = state.clone();
    Rc::new(move |w, f| {
        let Ok(mut st) = st.try_borrow_mut() else {
            return Out::default();
        };
        let out = f(&mut st.tools, w);
        let ok = out.ok;
        st.finish_tools(w, out);
        Out {
            ok,
            ..Out::default()
        }
    })
}

/// Connect every `Tools` callback to the tools state through `run`.
pub fn wire(win: &MainWindow, run: Runner) {
    let t = win.global::<Tools>();
    macro_rules! cb {
        ($on:ident ($($a:ident),*) => |$s:ident, $w:ident| $body:expr) => {{
            let run = run.clone();
            let weak = win.as_weak();
            t.$on(move |$($a),*| {
                if let Some(w0) = weak.upgrade() {
                    run(&w0, &mut |$s, $w| $body);
                }
            });
        }};
    }
    cb!(on_show() => |s, w| s.show(w));
    cb!(on_open_tool(id) => |s, w| s.open_tool(w, &id));
    cb!(on_back() => |s, w| s.back(w));
    {
        let run = run.clone();
        let weak = win.as_weak();
        t.on_guard(move |area| {
            let Some(w0) = weak.upgrade() else {
                return false;
            };
            run(&w0, &mut |s, w| s.guard(w, &area)).ok
        });
    }
    cb!(on_kb_key(k) => |s, w| s.kb_key(w, &k));
    cb!(on_kb_focus(k) => |s, w| s.kb_focus(w, &k));
    cb!(on_pin_digit(d) => |s, w| s.pin_digit(w, d));
    cb!(on_pin_back() => |s, w| s.pin_back(w));
    cb!(on_pin_cancel() => |s, w| s.pin_cancel(w));
    cb!(on_lock_now() => |s, w| { let _ = (&s, &w); Out::cmd(Command::LockNow) });
    cb!(on_set_guest(on) => |s, w| { let _ = (&s, &w); Out::cmd(Command::SetGuestMode(on)) });
    cb!(on_desktop_go() => |s, w| s.desktop_go(w));
    cb!(on_term_resize(c, r) => |s, w| s.term_resize(w, c, r));
    cb!(on_term_scroll(n) => |s, w| s.term_scroll(w, n));
    cb!(on_term_key(text, ctrl, alt) => |s, w| s.term_key(w, &text, ctrl, alt));
    cb!(on_term_soft(k) => |s, w| s.term_soft(w, &k));
    cb!(on_al_new() => |s, w| s.al_new(w));
    cb!(on_al_edit(id) => |s, w| s.al_edit(w, &id));
    cb!(on_al_step(d) => |s, w| s.al_step(w, d));
    cb!(on_al_save() => |s, w| s.al_save(w));
    cb!(on_al_cancel() => |s, w| { s.close_time_editor(w); Out::default() });
    cb!(on_al_toggle(id, on) => |s, w| { let _ = (&s, &w); alarm_id(&id).map(|id| Out::cmd(Command::AlarmEnable { id, on })).unwrap_or_default() });
    cb!(on_al_delete(id) => |s, w| s.al_delete(w, &id));
    cb!(on_bedtime() => |s, w| s.bedtime(w));
    cb!(on_tn_new() => |s, w| s.tn_new(w));
    cb!(on_tn_edit(id) => |s, w| s.tn_edit(w, &id));
    cb!(on_tn_save() => |s, w| s.tn_save(w));
    cb!(on_tn_cancel() => |s, w| s.tn_cancel(w));
    cb!(on_tn_cycle_kind() => |s, w| s.tn_cycle_kind(w));
    cb!(on_tn_connect(id) => |s, w| s.tn_connect(w, &id));
    cb!(on_tn_toggle(id) => |s, w| { let _ = &w; s.tn_toggle(&id) });
    cb!(on_tn_delete(id) => |s, w| s.tn_delete(w, &id));
    cb!(on_tn_quick(id) => |s, w| s.tn_quick(w, &id));
    cb!(on_qc_close() => |s, w| s.qc_close(w));
    cb!(on_qc_run(id) => |s, w| s.qc_run(w, &id));
    cb!(on_qc_rerun() => |s, w| s.qc_rerun(w));
    cb!(on_qc_terminal() => |s, w| s.qc_terminal(w));
    cb!(on_qc_new() => |s, w| s.qc_new(w));
    cb!(on_qc_edit_cmd(id) => |s, w| s.qc_edit_cmd(w, &id));
    cb!(on_qc_save() => |s, w| s.qc_save(w));
    cb!(on_qc_cancel() => |s, w| s.qc_cancel(w));
    cb!(on_qc_delete() => |s, w| s.qc_delete(w));
    cb!(on_cin_tab_set(n) => |s, w| s.cin_tab_set(w, n));
    cb!(on_cin_tap(id) => |s, w| s.cin_tap(w, &id));
    cb!(on_cin_up() => |s, w| s.cin_up(w));
    cb!(on_cin_watched(id, on) => |s, w| { let _ = (&s, &w); Out::cmd(Command::CinemaWatched { id: id.to_string(), watched: on }) });
    cb!(on_cin_ctl(key, _v) => |s, w| { let _ = &w; s.cin_ctl(&key) });
    cb!(on_cin_seek(f) => |s, w| { let _ = &w; s.cin_seek(f) });
    cb!(on_cin_rescan() => |s, w| { let _ = (&s, &w); Out::cmd(Command::CinemaScan) });
    cb!(on_cin_delete(id) => |s, w| s.cin_delete(w, &id));
    cb!(on_cin_delete_confirm() => |s, w| s.cin_delete_confirm(w));
    cb!(on_cin_delete_cancel() => |s, w| { let _ = &s; w.global::<Tools>().set_cin_del_id("".into()); Out::default() });
    cb!(on_usb_notice_import() => |s, w| { s.hide_usb_notice(w); s.open_tool(w, "usbimport") });
    cb!(on_usb_notice_dismiss() => |s, w| { s.hide_usb_notice(w); Out::default() });
    cb!(on_imp_toggle(id) => |s, w| s.imp_toggle(w, &id));
    cb!(on_imp_all_set(on) => |s, w| s.imp_all_set(w, on));
    cb!(on_imp_start() => |s, w| s.imp_start(w));
    cb!(on_imp_cancel() => |s, w| { let _ = (&s, &w); Out::cmd(Command::UsbImportCancel) });
    cb!(on_imp_rescan() => |s, w| s.open_import(w));
    cb!(on_selftest_run() => |s, w| { let _ = (&s, &w); Out::cmd(Command::SelfTestOpen) });
    cb!(on_selftest_action(id) => |s, w| { let _ = (&s, &w); Out::cmd(Command::SelfTestAction { id: id.to_string() }) });
    cb!(on_health_refresh() => |s, w| { let _ = (&s, &w); Out::cmd(Command::HealthRefresh) });
    cb!(on_usb_refresh() => |s, w| { let _ = (&s, &w); Out::cmd(Command::UsbRefresh) });
    cb!(on_usb_eject(d) => |s, w| s.usb_eject(w, &d));
    cb!(on_hs_off() => |s, w| { let _ = (&s, &w); Out::cmd(Command::HotspotOff) });
    cb!(on_hs_refresh() => |s, w| { let _ = (&s, &w); Out::cmd(Command::HotspotRefresh) });
    cb!(on_mix_refresh() => |s, w| { let _ = (&s, &w); Out::cmd(Command::MixerRefresh) });
    cb!(on_mix_volume(id, p) => |s, w| { let _ = (&s, &w); Out::cmd(Command::MixerStreamVolume { id: id.max(0) as u32, percent: p.clamp(0, 150) as u8 }) });
    cb!(on_mix_mute(id, m) => |s, w| { let _ = (&s, &w); Out::cmd(Command::MixerStreamMute { id: id.max(0) as u32, muted: m }) });
    cb!(on_mix_brightness_set(p) => |s, w| { let _ = (&s, &w); Out::cmd(Command::MixerMonitorBrightness { percent: p.clamp(0, 100) as u8 }) });
    cb!(on_mix_night_set(on, temp) => |s, w| { let _ = (&s, &w); Out::cmd(Command::MixerNightLight { on, temperature: temp.clamp(1000, 10000) as u32 }) });
    cb!(on_mix_pc_brightness(o, p) => |s, w| { let _ = (&s, &w); Out::cmd(Command::MixerPcBrightness { output: o.to_string(), percent: p.clamp(0, 100) as u8 }) });
    cb!(on_mix_pc_night_set(on, temp) => |s, w| { let _ = (&s, &w); Out::cmd(Command::MixerPcNightLight { on, temperature: temp.clamp(1000, 10000) as u32 }) });
    cb!(on_lib_sync() => |s, w| { let _ = (&s, &w); Out::cmd(Command::MusicSync) });
    cb!(on_lib_retry() => |s, w| { let _ = (&s, &w); Out::cmd(Command::MusicRetryDownloads) });
    cb!(on_lib_pin() => |s, w| { let _ = (&s, &w); Out::cmd(Command::MusicPinCurrent) });
    cb!(on_ai_set(m) => |s, w| { let _ = (&s, &w); Out::cmd(Command::SetOfflineAi(m.to_string())) });
    cb!(on_ai_download() => |s, w| { let _ = (&s, &w); Out::cmd(Command::OfflineAiDownload) });
    cb!(on_ai_cancel() => |s, w| { let _ = (&s, &w); Out::cmd(Command::OfflineAiCancel) });
    cb!(on_summary_lang_set(l) => |s, w| { let _ = (&s, &w); Out::cmd(Command::SetSummaryLanguage(l.to_string())) });
}
