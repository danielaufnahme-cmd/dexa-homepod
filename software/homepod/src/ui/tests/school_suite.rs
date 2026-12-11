//! The school suite, the meeting Ask tab and the segmented pickers.

use super::*;

use super::fixture::Fixture;
use slint::Model;

/// One stretch of the wiring test, run in order by `ui_events_and_callbacks_wire_correctly`.
pub(super) fn school_and_pickers(fx: &mut Fixture) {
    let win = &fx.win;
    let state = &fx.state;
    let cmd_rx = &mut fx.cmd_rx;
    // School & Learning suite: bus events reach `ui/school.rs`, its callbacks reach the bus.
    {
        let sc = win.global::<School>();
        state
            .borrow_mut()
            .handle_event(win, Event::PowerCountdown(Some(2)));
        assert_eq!(sc.get_countdown(), 2);
        state
            .borrow_mut()
            .handle_event(win, Event::PowerCountdown(None));
        assert_eq!(sc.get_countdown(), -1);
        while cmd_rx.try_recv().is_ok() {}
        sc.invoke_lecture_confused();
        sc.invoke_set_carry("school".into());
        assert_eq!(cmd_rx.try_recv().ok(), Some(Command::LectureConfused));
        assert_eq!(
            cmd_rx.try_recv().ok(),
            Some(Command::SetCarryMode("school".into()))
        );
    }

    // The meeting "Ask" tab: typed question -> one MeetingAsk; answers land in this meeting's chat only.
    {
        while cmd_rx.try_recv().is_ok() {}
        let pk = win.global::<Pack>();
        let detail = crate::bus::MeetingDetail {
            id: "m-ask".into(),
            title: "Budget".into(),
            ..Default::default()
        };
        state
            .borrow_mut()
            .handle_event(win, Event::MeetingDetail(detail.clone()));
        pk.set_meeting_tab(2);
        pk.invoke_meeting_ask_send();
        assert!(cmd_rx.try_recv().is_err(), "an empty question is not sent");
        for k in ["W", "h", "y", "?", "back", "?"] {
            pk.invoke_meeting_ask_key(k.into());
        }
        assert_eq!(pk.get_meeting_ask_text(), "Why?");
        pk.invoke_meeting_ask_key("enter".into());
        assert_eq!(
            cmd_rx.try_recv().ok(),
            Some(Command::MeetingAsk {
                id: "m-ask".into(),
                question: "Why?".into()
            })
        );
        assert_eq!(pk.get_meeting_ask_text(), "");
        assert_eq!(pk.get_meeting_ask_state(), "thinking");
        assert_eq!(pk.get_meeting_qa().row_count(), 1);
        assert!(pk.get_meeting_qa().row_data(0).unwrap().pending);
        pk.invoke_meeting_ask_mic();
        assert!(
            cmd_rx.try_recv().is_err(),
            "no second question while one is thinking"
        );
        let qa = |q: &str, a: &str, state: &str, spoken: bool| Event::MeetingQa {
            id: "m-ask".into(),
            question: q.into(),
            answer: a.into(),
            state: state.into(),
            spoken,
        };
        state
            .borrow_mut()
            .handle_event(win, qa("Why?", "", "thinking", false));
        assert_eq!(
            pk.get_meeting_qa().row_count(),
            1,
            "the typed question is not doubled"
        );
        state.borrow_mut().handle_event(
            win,
            qa("Why?", "Because of the plumbing.", "answered", false),
        );
        let row = pk.get_meeting_qa().row_data(0).unwrap();
        assert!(!row.pending && row.a == "Because of the plumbing.");
        assert_eq!(pk.get_meeting_ask_state(), "");
        // By voice: listening, then the heard question, then the answer.
        pk.invoke_meeting_ask_mic();
        assert_eq!(
            cmd_rx.try_recv().ok(),
            Some(Command::MeetingAskVoice { id: "m-ask".into() })
        );
        assert_eq!(pk.get_meeting_ask_state(), "listening");
        state
            .borrow_mut()
            .handle_event(win, qa("When?", "", "thinking", true));
        state
            .borrow_mut()
            .handle_event(win, qa("When?", "Friday.", "answered", true));
        assert_eq!(pk.get_meeting_qa().row_count(), 2);
        assert!(pk.get_meeting_qa().row_data(1).unwrap().spoken);
        // Another meeting's answer does not show here; reopening that meeting shows its own chat.
        state.borrow_mut().handle_event(
            win,
            Event::MeetingQa {
                id: "m-other".into(),
                question: "Q".into(),
                answer: "A".into(),
                state: "answered".into(),
                spoken: false,
            },
        );
        assert_eq!(pk.get_meeting_qa().row_count(), 2);
        state.borrow_mut().handle_event(
            win,
            Event::MeetingDetail(crate::bus::MeetingDetail {
                id: "m-other".into(),
                ..detail.clone()
            }),
        );
        assert_eq!(pk.get_meeting_qa().row_count(), 1);
        state
            .borrow_mut()
            .handle_event(win, Event::MeetingDetail(detail));
        assert_eq!(pk.get_meeting_qa().row_count(), 2, "kept for the session");
        pk.set_meeting_open(false);
        while cmd_rx.try_recv().is_ok() {}
    }

    // Segmented pickers set the picked value directly: one command, no values in between.
    {
        while cmd_rx.try_recv().is_ok() {}
        win.set_setting_display_mode("Off".into());
        win.invoke_set_display_mode("AlwaysOn".into());
        assert_eq!(win.get_setting_display_mode(), "AlwaysOn");
        assert_eq!(
            cmd_rx.try_recv().ok(),
            Some(Command::SetDisplayMode(crate::bus::DisplayMode::AlwaysOn))
        );
        assert!(cmd_rx.try_recv().is_err(), "no TouchWake on the way");
        win.invoke_set_display_mode("AlwaysOn".into());
        assert!(
            cmd_rx.try_recv().is_err(),
            "the same value again sends nothing"
        );
        win.invoke_set_display_mode("Sideways".into());
        assert!(cmd_rx.try_recv().is_err(), "unknown value is ignored");
        assert_eq!(win.get_setting_display_mode(), "AlwaysOn");

        let before = crate::voice::tts::current_eq_preset();
        win.set_setting_eq_preset("Normal".into());
        win.invoke_set_eq_preset("LateNight".into());
        assert_eq!(win.get_setting_eq_preset(), "LateNight");
        assert_eq!(
            crate::voice::tts::current_eq_preset(),
            crate::voice::tts::EqPreset::LateNight
        );
        win.invoke_set_eq_preset("Loud".into());
        assert_eq!(win.get_setting_eq_preset(), "LateNight");
        crate::voice::tts::set_eq_preset(before);
    }
}
