//! Real taps on the meeting pill, the banner and the Meetings tool.

use super::*;
use slint::Model;

use super::fixture::{self, Fixture};

/// One stretch of the wiring test, run in order by `ui_events_and_callbacks_wire_correctly`.
pub(super) fn meeting_taps(fx: &mut Fixture) {
    let win = &fx.win;
    let state = &fx.state;
    let cmd_rx = &mut fx.cmd_rx;
    let pk = win.global::<Pack>();
    let drain = fixture::drain;
    let drag = |from: (f32, f32), to: (f32, f32)| fixture::drag(win, from, to);
    let tap = |x: f32, y: f32| drag((x, y), (x, y));
    let settle = fixture::settle;
    // ---- real taps on the meeting pill, the banner and its close button ----
    state.borrow_mut().handle_event(
        win,
        Event::MeetingState {
            recording: true,
            summarizing: false,
            elapsed_s: 252,
        },
    );
    while cmd_rx.try_recv().is_ok() {}
    // The status pills share the lane with the knob HUD: the HUD (left up by an earlier step) gives way.
    pk.set_hud_visible(false);
    settle();
    tap(240.0, 29.0);
    assert_eq!(
        drain(cmd_rx),
        vec![Command::ToggleMeetingRecording],
        "one tap on the REC pill"
    );
    tap(240.0, 38.0); // below the 26 px pill, still inside its 44 px touch target
    assert_eq!(drain(cmd_rx), vec![Command::ToggleMeetingRecording]);
    state.borrow_mut().handle_event(
        win,
        Event::MeetingState {
            recording: false,
            summarizing: true,
            elapsed_s: 0,
        },
    );
    tap(240.0, 29.0);
    assert_eq!(
        drain(cmd_rx),
        vec![Command::Touched],
        "the Summarizing pill is not a button"
    );
    state.borrow_mut().handle_event(
        win,
        Event::MeetingState {
            recording: false,
            summarizing: false,
            elapsed_s: 0,
        },
    );

    let ready = || Event::MeetingSummaryReady {
        id: "m-0411".into(),
        title: "Weekly planning".into(),
        duration_s: 1105,
    };
    state.borrow_mut().handle_event(win, ready());
    settle();
    tap(452.0, 30.0); // the banner's close button
    assert!(!pk.get_meeting_banner());
    assert_eq!(drain(cmd_rx), vec![]);
    state.borrow_mut().handle_event(win, ready());
    settle();
    tap(200.0, 30.0);
    assert!(!pk.get_meeting_banner());
    assert_eq!(
        drain(cmd_rx),
        vec![Command::OpenMeetingSummary("m-0411".into())]
    );

    // Summary overlay: tab toggle, "+ Reminder" on the first action item, Close
    let short = MeetingDetail {
        key_points: Vec::new(),
        decisions: Vec::new(),
        ..demo_meeting_detail("m-0411")
    };
    state
        .borrow_mut()
        .handle_event(win, Event::MeetingDetail(short));
    settle();
    tap(240.0, 64.0);
    assert_eq!(pk.get_meeting_tab(), 1, "Transcript tab");
    tap(400.0, 64.0);
    assert_eq!(pk.get_meeting_tab(), 2, "Ask tab");
    tap(120.0, 64.0);
    assert_eq!(pk.get_meeting_tab(), 0, "Summary tab");
    assert_eq!(pk.get_meeting_actions().row_count(), 3);
    tap(410.0, 221.0);
    assert_eq!(
        drain(cmd_rx),
        vec![Command::MeetingAddReminder {
            id: "m-0411".into(),
            index: 0
        }]
    );
    tap(410.0, 221.0); // "Added" is disabled
    assert_eq!(drain(cmd_rx), vec![]);
    tap(450.0, 27.0);
    assert!(!pk.get_meeting_open(), "Close hides the overlay");

    // The Meetings tool (Tools / Info grid): Start recording button and a row
    state
        .borrow_mut()
        .handle_event(win, Event::MeetingList(demo_meetings()));
    win.global::<Tools>().invoke_open_tool("meetings".into());
    settle();
    assert_eq!(win.global::<Tools>().get_tool(), "meetings");
    tap(400.0, 58.0);
    assert_eq!(drain(cmd_rx), vec![Command::ToggleMeetingRecording]);
    tap(200.0, 136.0); // second row
    assert_eq!(
        drain(cmd_rx),
        vec![Command::OpenMeetingSummary("m-0411".into())]
    );
    win.global::<Tools>().invoke_back();
    settle();
    assert!(!win.global::<Tools>().get_open());
}
