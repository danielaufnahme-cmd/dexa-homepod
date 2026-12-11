//! Simulator versions of the Pack callbacks: same behaviour as on the device, without the services behind them.

use super::apply::trigger_toast;
use super::state::SharedSim;
use super::*;

/// Activity, preferences, travel mode, sleep sound, mirror, nudge and touch test.
pub(super) fn wire_pack_basics(
    win: &MainWindow,
    sim: &SharedSim,
    pack_state: &Rc<RefCell<pack::PackState>>,
) {
    let p = win.global::<Pack>();
    let ps = pack_state.clone();
    p.on_activity(move || {
        if let Ok(mut ps) = ps.try_borrow_mut() {
            ps.note_activity(Instant::now());
        }
    });
    let (ps, weak) = (pack_state.clone(), win.as_weak());
    p.on_set_pref(move |key, value| {
        if let Some(w) = weak.upgrade() {
            ps.borrow_mut().set_pref_local(&w, &key, &value);
        }
    });
    // Travel Mode (its switch is in the Carry panel): the service's answer is the new state and a toast.
    let (weak, sim2) = (win.as_weak(), sim.clone());
    p.on_set_travel(move |on| {
        let Some(w) = weak.upgrade() else { return };
        w.global::<Pack>().set_travel_mode(on);
        trigger_toast(
            &w,
            &sim2,
            if on {
                "Travel mode on"
            } else {
                "Travel mode off"
            },
        );
    });
    let (weak, sim2) = (win.as_weak(), sim.clone());
    p.on_sleep_sound_pick(move |kind| {
        let Some(w) = weak.upgrade() else { return };
        w.global::<Pack>().set_sleep_sound(kind.clone());
        let msg = if kind.is_empty() {
            "Sleep sound stopped".to_string()
        } else {
            format!("Sleep sound: {}", kind.replace('_', " "))
        };
        trigger_toast(&w, &sim2, &msg);
    });
    let (ps, weak) = (pack_state.clone(), win.as_weak());
    p.on_set_mirror(move |on| {
        let Some(w) = weak.upgrade() else { return };
        let frame = if on {
            demo_photo_paths().into_iter().next().unwrap_or_default()
        } else {
            String::new()
        };
        ps.borrow_mut().set_mirror(&w, on, frame);
    });
    let weak = win.as_weak();
    p.on_dismiss_nudge(move || {
        if let Some(w) = weak.upgrade() {
            w.global::<Pack>().set_nudge_text("".into());
        }
    });
    let (ps, weak) = (pack_state.clone(), win.as_weak());
    p.on_touch_tap(move |x, y| {
        if let Some(w) = weak.upgrade() {
            ps.borrow_mut().touch_tap(&w, x, y);
        }
    });
    let (ps, weak) = (pack_state.clone(), win.as_weak());
    p.on_touch_done(move || {
        if let Some(w) = weak.upgrade() {
            ps.borrow_mut().set_touch_test(&w, false);
        }
    });
}

/// The meeting recorder: record, banner, summary and the Ask tab with canned answers.
pub(super) fn wire_meeting_callbacks(
    win: &MainWindow,
    sim: &SharedSim,
    pack_state: &Rc<RefCell<pack::PackState>>,
) {
    let p = win.global::<Pack>();
    // Meeting recorder: Start counts up; Stop "summarizes" for a moment, then the banner arrives.
    let (ps, weak, sim2) = (pack_state.clone(), win.as_weak(), sim.clone());
    p.on_meeting_toggle(move || {
        let Some(w) = weak.upgrade() else { return };
        let was_recording = sim2.borrow_mut().meeting_secs.take().is_some();
        if !was_recording {
            sim2.borrow_mut().meeting_secs = Some(0);
            pack::apply_meeting_state(&w, true, false, 0);
            return;
        }
        pack::apply_meeting_state(&w, false, true, 0);
        let (ps, weak) = (ps.clone(), w.as_weak());
        slint::Timer::single_shot(Duration::from_secs(3), move || {
            let Some(w) = weak.upgrade() else { return };
            if !w.global::<Pack>().get_meeting_recording() {
                pack::apply_meeting_state(&w, false, false, 0);
            }
            pack::apply_meeting_list(&w, &demo_meetings());
            let m = demo_meetings().remove(0);
            ps.borrow_mut().show_meeting_banner(&w, m.id, &m.title);
        });
    });
    let (ps, weak) = (pack_state.clone(), win.as_weak());
    p.on_meeting_open_summary(move |id| {
        if let Some(w) = weak.upgrade() {
            ps.borrow_mut().open_meeting(&w, &demo_meeting_detail(&id));
        }
    });
    let (ps, weak) = (pack_state.clone(), win.as_weak());
    p.on_meeting_banner_open(move || {
        let Some(w) = weak.upgrade() else { return };
        let id = ps.borrow_mut().hide_meeting_banner(&w);
        if !id.is_empty() {
            ps.borrow_mut().open_meeting(&w, &demo_meeting_detail(&id));
        }
    });
    let (ps, weak) = (pack_state.clone(), win.as_weak());
    p.on_meeting_banner_dismiss(move || {
        if let Some(w) = weak.upgrade() {
            ps.borrow_mut().hide_meeting_banner(&w);
        }
    });
    // The meeting "Ask" tab: canned answers after a short think (no Claude, no microphone).
    let sim_answer = |ps: Rc<RefCell<pack::PackState>>,
                      weak: slint::Weak<MainWindow>,
                      id: String,
                      q: String,
                      spoken: bool| {
        slint::Timer::single_shot(Duration::from_millis(900), move || {
            if let Some(w) = weak.upgrade() {
                let a = demo_meeting_answer(&q);
                ps.borrow_mut()
                    .apply_meeting_qa(&w, &id, &q, &a, "answered", spoken);
            }
        });
    };
    let (ps, weak) = (pack_state.clone(), win.as_weak());
    p.on_meeting_ask_key(move |k| {
        let Some(w) = weak.upgrade() else { return };
        let sent = ps.borrow_mut().meeting_ask_key(&w, &k);
        if let Some((id, q)) = sent {
            sim_answer(ps.clone(), weak.clone(), id, q, false);
        }
    });
    let (ps, weak) = (pack_state.clone(), win.as_weak());
    p.on_meeting_ask_send(move || {
        let Some(w) = weak.upgrade() else { return };
        let sent = ps.borrow_mut().meeting_ask_send(&w);
        if let Some((id, q)) = sent {
            sim_answer(ps.clone(), weak.clone(), id, q, false);
        }
    });
    let (ps, weak) = (pack_state.clone(), win.as_weak());
    p.on_meeting_ask_mic(move || {
        let Some(w) = weak.upgrade() else { return };
        let Some(id) = ps.borrow_mut().meeting_ask_mic(&w) else {
            return;
        };
        // "Heard" after a moment of listening, then the answer.
        let (ps2, weak2) = (ps.clone(), weak.clone());
        slint::Timer::single_shot(Duration::from_millis(1800), move || {
            let Some(w) = weak2.upgrade() else { return };
            let q = "What did we decide in this meeting?".to_owned();
            ps2.borrow_mut()
                .apply_meeting_qa(&w, &id, &q, "", "thinking", true);
            sim_answer(ps2.clone(), weak2.clone(), id, q, true);
        });
    });
    let (ps, weak, sim2) = (pack_state.clone(), win.as_weak(), sim.clone());
    p.on_meeting_add_reminder(move |index| {
        let Some(w) = weak.upgrade() else { return };
        if ps.borrow_mut().add_meeting_reminder(index).is_some() {
            trigger_toast(&w, &sim2, "Reminder added (simulator)");
        }
    });
}

/// Flashcard quiz on demo cards: reveal flips, next shows the following card, close closes.
pub(super) fn wire_study_callbacks(win: &MainWindow) {
    let p = win.global::<Pack>();
    let weak = win.as_weak();
    p.on_study_reveal(move || {
        let Some(w) = weak.upgrade() else { return };
        let q = w.global::<Pack>().get_study_question();
        if let Some(mut c) = demo_study_cards()
            .into_iter()
            .find(|c| c.question.as_str() == q.as_str())
        {
            c.revealed = true;
            c.grade = "partial".into();
            c.feedback = "Close. Say it in your own words next time.".into();
            pack::apply_study(&w, Some(&c));
        }
    });
    let weak = win.as_weak();
    p.on_study_next(move || {
        let Some(w) = weak.upgrade() else { return };
        let q = w.global::<Pack>().get_study_question();
        let cards = demo_study_cards();
        let at = cards
            .iter()
            .position(|c| c.question.as_str() == q.as_str())
            .map_or(0, |i| i + 1);
        pack::apply_study(&w, Some(&cards[at % cards.len()]));
    });
    let weak = win.as_weak();
    p.on_study_close(move || {
        if let Some(w) = weak.upgrade() {
            pack::apply_study(&w, None);
        }
    });
}

/// Daily helpers with local behaviour: QR drop, clipboard, calls and the quick card.
pub(super) fn wire_daily_callbacks(
    win: &MainWindow,
    sim: &SharedSim,
    sim_daily: &Rc<RefCell<daily::DailyUi>>,
) {
    let p = win.global::<Pack>();
    let (sd, weak) = (sim_daily.clone(), win.as_weak());
    p.on_qr_close(move || {
        if let Some(w) = weak.upgrade() {
            sd.borrow_mut().close_qr(&w);
        }
    });
    let (sd, weak) = (sim_daily.clone(), win.as_weak());
    p.on_clip_qr(move |index| {
        let Some(w) = weak.upgrade() else { return };
        let text = demo_clipboard()
            .get(index.max(0) as usize)
            .cloned()
            .unwrap_or_default();
        show_demo_qr_drop(&w, &mut sd.borrow_mut(), &text);
    });
    let (weak, sim2) = (win.as_weak(), sim.clone());
    p.on_clip_send(move |_| {
        if let Some(w) = weak.upgrade() {
            trigger_toast(&w, &sim2, "Sent to PC (simulator)");
        }
    });
    let weak = win.as_weak();
    let sim2 = sim.clone();
    p.on_call_record(move || {
        let Some(w) = weak.upgrade() else { return };
        sim2.borrow_mut().meeting_secs = Some(0);
        pack::apply_meeting_state(&w, true, false, 0);
    });
    let (sd, weak) = (sim_daily.clone(), win.as_weak());
    p.on_call_end(move || {
        if let Some(w) = weak.upgrade() {
            sd.borrow_mut().set_in_call(&w, false);
        }
    });
    let (sd, weak) = (sim_daily.clone(), win.as_weak());
    p.on_qcard_close(move || {
        if let Some(w) = weak.upgrade() {
            sd.borrow_mut().close_quick_card(&w);
        }
    });
}
