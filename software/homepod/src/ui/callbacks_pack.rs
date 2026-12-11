//! Slint callbacks of the `Pack` global (feature pack), forwarded as bus commands.

use super::*;

/// Callbacks of the Slint `Pack` global (24-feature pack) -> bus commands.
pub(super) fn wire_pack_callbacks(state: &Rc<RefCell<UiState>>, win: &MainWindow) {
    let pack = win.global::<Pack>();
    // Run `f` with the UI state and the window, if both are still alive and free.
    fn bound<A: 'static>(
        state: &Rc<RefCell<UiState>>,
        win: &MainWindow,
        f: impl Fn(&mut UiState, &MainWindow, A) + 'static,
    ) -> impl Fn(A) + 'static {
        let st = state.clone();
        let weak = win.as_weak();
        move |arg| {
            let Some(w) = weak.upgrade() else { return };
            if let Ok(mut st) = st.try_borrow_mut() {
                f(&mut st, &w, arg);
            }
        }
    }

    let f = bound(state, win, |st, _w, ()| {
        st.pack.borrow_mut().note_activity(Instant::now())
    });
    pack.on_activity(move || f(()));

    let f = bound(
        state,
        win,
        |st, w, (key, value): (SharedString, SharedString)| {
            // Shown at once; the service saves it and confirms with Event::UiPrefs.
            if st.pack.borrow_mut().set_pref_local(w, &key, &value) {
                st.emit_ui_cmd(
                    w,
                    Command::SetUiPref {
                        key: key.into(),
                        value: value.into(),
                    },
                );
            }
        },
    );
    pack.on_set_pref(move |key, value| f((key, value)));

    let f = bound(state, win, |st, w, kind: SharedString| {
        if kind.is_empty() || pack::SLEEP_SOUNDS.contains(&kind.as_str()) {
            let pack = w.global::<Pack>();
            pack.set_sleep_sound(kind.clone());
            // The sleep timer from Settings (0 = until stopped).
            let minutes = pack.get_sleep_minutes().max(0) as u32;
            st.emit_ui_cmd(
                w,
                Command::SleepSound {
                    kind: kind.into(),
                    minutes,
                },
            );
        }
    });
    pack.on_sleep_sound_pick(f);

    let f = bound(state, win, |st, w, on: bool| {
        if !on {
            // Close at once; turning on waits for Event::Mirror, which brings the frame path.
            st.pack.borrow_mut().set_mirror(w, false, String::new());
        }
        st.emit_ui_cmd(w, Command::SetMirror(on));
    });
    pack.on_set_mirror(f);

    let f = bound(state, win, |_st, w, ()| {
        w.global::<Pack>().set_nudge_text("".into());
    });
    pack.on_dismiss_nudge(move || f(()));

    let f = bound(state, win, |st, w, (x, y): (f32, f32)| {
        st.pack.borrow_mut().touch_tap(w, x, y);
        st.emit_ui_cmd(
            w,
            Command::TouchTestTap {
                x: x.clamp(0.0, 1.0),
                y: y.clamp(0.0, 1.0),
            },
        );
    });
    pack.on_touch_tap(move |x, y| f((x, y)));
    let f = bound(state, win, |st, w, ()| {
        st.pack.borrow_mut().set_touch_test(w, false);
        st.emit_ui_cmd(w, Command::TouchTestDone);
    });
    pack.on_touch_done(move || f(()));

    // Meeting recorder: the services answer with Event::MeetingState / Event::MeetingDetail.
    let f = bound(state, win, |st, w, ()| {
        st.emit_ui_cmd(w, Command::ToggleMeetingRecording)
    });
    pack.on_meeting_toggle(move || f(()));
    let f = bound(state, win, |st, w, id: SharedString| {
        if !id.is_empty() && st.tools.allow_meeting(w, &id) {
            st.emit_ui_cmd(w, Command::OpenMeetingSummary(id.into()));
        }
    });
    pack.on_meeting_open_summary(f);
    let f = bound(state, win, |st, w, ()| {
        let id = st.pack.borrow_mut().hide_meeting_banner(w);
        if !id.is_empty() && st.tools.allow_meeting(w, &id) {
            st.emit_ui_cmd(w, Command::OpenMeetingSummary(id));
        }
    });
    pack.on_meeting_banner_open(move || f(()));
    let f = bound(state, win, |st, w, ()| {
        st.pack.borrow_mut().hide_meeting_banner(w);
    });
    pack.on_meeting_banner_dismiss(move || f(()));
    let f = bound(state, win, |st, w, index: i32| {
        let added = st.pack.borrow_mut().add_meeting_reminder(index);
        if let Some((id, index)) = added {
            st.emit_ui_cmd(w, Command::MeetingAddReminder { id, index });
        }
    });
    pack.on_meeting_add_reminder(f);
    // The "Ask" tab: typed questions go out on Enter / send, the mic asks the voice loop to listen.
    let f = bound(state, win, |st, w, key: SharedString| {
        let sent = st.pack.borrow_mut().meeting_ask_key(w, &key);
        if let Some((id, question)) = sent {
            st.emit_ui_cmd(w, Command::MeetingAsk { id, question });
        }
    });
    pack.on_meeting_ask_key(f);
    let f = bound(state, win, |st, w, ()| {
        let sent = st.pack.borrow_mut().meeting_ask_send(w);
        if let Some((id, question)) = sent {
            st.emit_ui_cmd(w, Command::MeetingAsk { id, question });
        }
    });
    pack.on_meeting_ask_send(move || f(()));
    let f = bound(state, win, |st, w, ()| {
        let id = st.pack.borrow_mut().meeting_ask_mic(w);
        if let Some(id) = id {
            st.emit_ui_cmd(w, Command::MeetingAskVoice { id });
        }
    });
    pack.on_meeting_ask_mic(move || f(()));

    // Flashcard quiz: the study service answers with a new Event::StudyCard.
    let f = bound(state, win, |st, w, ()| {
        st.emit_ui_cmd(w, Command::StudyReveal)
    });
    pack.on_study_reveal(move || f(()));
    let f = bound(state, win, |st, w, ()| {
        st.emit_ui_cmd(w, Command::StudyNext)
    });
    pack.on_study_next(move || f(()));
    let f = bound(state, win, |st, w, ()| {
        st.emit_ui_cmd(w, Command::StudyClose)
    });
    pack.on_study_close(move || f(()));

    // Daily helpers: QR views, clipboard, call sign, quick card.
    let f = bound(state, win, |st, w, ()| st.daily.close_qr(w));
    pack.on_qr_close(move || f(()));
    let f = bound(state, win, |st, w, index: i32| {
        if index >= 0 {
            st.emit_ui_cmd(
                w,
                Command::QrFromClipboard {
                    index: index as usize,
                },
            );
        }
    });
    pack.on_clip_qr(f);
    let f = bound(state, win, |st, w, index: i32| {
        if index >= 0 {
            st.emit_ui_cmd(
                w,
                Command::ClipboardSendBack {
                    index: index as usize,
                },
            );
            st.show_toast(w, "Sent to PC".to_string());
        }
    });
    pack.on_clip_send(f);
    let f = bound(state, win, |st, w, ()| {
        st.emit_ui_cmd(w, Command::RecordMeetingFromCall)
    });
    pack.on_call_record(move || f(()));
    let f = bound(state, win, |st, w, ()| {
        st.emit_ui_cmd(w, Command::SetInCall(false))
    });
    pack.on_call_end(move || f(()));
    let f = bound(state, win, |st, w, ()| st.daily.close_quick_card(w));
    pack.on_qcard_close(move || f(()));

    let f = bound(state, win, |st, w, on: bool| {
        st.emit_ui_cmd(w, Command::SetTravelMode(on))
    });
    pack.on_set_travel(f);

    // ---- Top-level slides ----
    let f = bound(state, win, |st, w, index: i32| {
        st.pack.borrow_mut().note_activity(Instant::now());
        st.bus.send(Command::SlideShown(index.max(0) as u32));
        let _ = w;
    });
    pack.on_slide_changed(f);
    let f = bound(state, win, |st, w, ()| {
        st.emit_ui_cmd(w, Command::NotificationsClear)
    });
    pack.on_notes_clear(move || f(()));
    let f = bound(state, win, |st, w, name: SharedString| {
        st.slides.open_sheet = name.to_string();
        st.emit_ui_cmd(w, Command::OpenCheatsheet(name.to_string()));
    });
    pack.on_open_sheet(f);
    let f = bound(state, win, |st, w, id: SharedString| {
        // Behind the privacy lock the tile waits for the PIN.
        if st.tools.allow_deck_tap(w, &id) {
            st.emit_ui_cmd(
                w,
                Command::DeckAction {
                    tile_id: id.to_string(),
                },
            );
        }
    });
    pack.on_deck_tap(f);
    let f = bound(state, win, |st, w, key: SharedString| {
        st.slides.ticker_key(w, &key)
    });
    pack.on_ticker_key(f);
    let f = bound(state, win, |st, w, ()| match st.slides.take_draft(w) {
        Some(t) => st.emit_ui_cmd(w, Command::WatchlistAdd(t)),
        None => st.show_toast(w, "That is not a ticker".into()),
    });
    pack.on_watch_add(move || f(()));
    let f = bound(state, win, |st, w, sym: SharedString| {
        st.emit_ui_cmd(w, Command::WatchlistRemove(sym.to_string()))
    });
    pack.on_watch_remove(f);

    tools::wire(win, tools::state_runner(state));
}
