//! Meeting recorder events, callbacks and real taps on the pill, banner and overlay.

use super::*;
use slint::Model;

use super::fixture::{self, Fixture};

/// One stretch of the wiring test, run in order by `ui_events_and_callbacks_wire_correctly`.
pub(super) fn meeting_events(fx: &mut Fixture) {
    let win = &fx.win;
    let state = &fx.state;
    let cmd_rx = &mut fx.cmd_rx;
    let pk = win.global::<Pack>();
    let drain = fixture::drain;
    // ---- meeting recorder: events fill the pill, the banner, the list and the overlay ----
    {
        let mut st = state.borrow_mut();
        st.handle_event(
            win,
            Event::MeetingState {
                recording: true,
                summarizing: false,
                elapsed_s: 252,
            },
        );
        assert!(pk.get_meeting_recording() && !pk.get_meeting_summarizing());
        assert_eq!(pk.get_meeting_elapsed(), "04:12");
        assert!(!pk.get_meeting_elapsed_long());
        assert!(
            !win.get_home_clean(),
            "the photo frame must not cover the recording pill"
        );
        st.handle_event(
            win,
            Event::MeetingState {
                recording: true,
                summarizing: false,
                elapsed_s: 3725,
            },
        );
        assert_eq!(pk.get_meeting_elapsed(), "01:02:05");
        assert!(pk.get_meeting_elapsed_long());
        st.handle_event(
            win,
            Event::MeetingState {
                recording: false,
                summarizing: true,
                elapsed_s: 0,
            },
        );
        assert!(!pk.get_meeting_recording() && pk.get_meeting_summarizing());
        st.handle_event(
            win,
            Event::MeetingState {
                recording: false,
                summarizing: false,
                elapsed_s: 0,
            },
        );
        assert!(!pk.get_meeting_recording() && !pk.get_meeting_summarizing());

        st.handle_event(win, Event::MeetingsUpdated);
        assert_eq!(pk.get_meetings().row_count(), 0);
        st.handle_event(win, Event::MeetingList(demo_meetings()));
        let rows = pk.get_meetings();
        assert_eq!(rows.row_count(), 5);
        let first = rows.row_data(0).unwrap();
        assert_eq!(
            (
                first.id.as_str(),
                first.date.as_str(),
                first.duration.as_str()
            ),
            ("m-0412", "2026-12-08 14:03", "42 min")
        );
        assert_eq!(rows.row_data(3).unwrap().duration, "48 s");
        assert_eq!(rows.row_data(4).unwrap().duration, "1 h 31 min");

        // The banner wakes a sleeping screen and hides itself (15 s on the device, 40 ms here).
        let mode = st.backlight.mode();
        st.backlight
            .set_mode(crate::bus::DisplayMode::TouchWake, Instant::now());
        assert!(st
            .backlight
            .tick(Instant::now() + Duration::from_secs(24 * 3600)));
        st.sync_screen_off(win);
        assert!(win.get_screen_off());
        st.pack.borrow_mut().meeting_banner_time = Duration::from_millis(40);
        st.handle_event(
            win,
            Event::MeetingSummaryReady {
                id: "m-0411".into(),
                title: "Weekly planning".into(),
                duration_s: 1105,
            },
        );
        assert!(!win.get_screen_off(), "Summary Ready wakes the screen");
        assert!(pk.get_meeting_banner());
        assert_eq!(pk.get_meeting_banner_title(), "Weekly planning");
        st.backlight.set_mode(mode, Instant::now());
        st.sync_screen_off(win);
    }
    std::thread::sleep(Duration::from_millis(80));
    slint::platform::update_timers_and_animations();
    assert!(!pk.get_meeting_banner(), "the banner dismisses itself");
    state.borrow().pack.borrow_mut().meeting_banner_time = pack::MEETING_BANNER_TIME;
    assert_eq!(pack::MEETING_BANNER_TIME, Duration::from_secs(15));

    // ---- meeting recorder: each callback sends exactly its command ----
    while cmd_rx.try_recv().is_ok() {}
    pk.invoke_meeting_toggle();
    assert_eq!(drain(cmd_rx), vec![Command::ToggleMeetingRecording]);
    pk.invoke_meeting_open_summary("m-0410".into());
    pk.invoke_meeting_open_summary("".into()); // no id: nothing is sent
    assert_eq!(
        drain(cmd_rx),
        vec![Command::OpenMeetingSummary("m-0410".into())]
    );
    pk.invoke_meeting_banner_open(); // no banner on screen: nothing to open
    pk.invoke_meeting_add_reminder(0); // no summary open: nothing to add
    assert_eq!(drain(cmd_rx), vec![]);

    state.borrow_mut().handle_event(
        win,
        Event::MeetingSummaryReady {
            id: "m-0412".into(),
            title: "Kitchen".into(),
            duration_s: 2532,
        },
    );
    pk.invoke_meeting_banner_dismiss();
    assert!(!pk.get_meeting_banner());
    pk.invoke_meeting_banner_open(); // dismissed: the tap target is gone
    assert_eq!(drain(cmd_rx), vec![]);
    state.borrow_mut().handle_event(
        win,
        Event::MeetingSummaryReady {
            id: "m-0412".into(),
            title: "Kitchen".into(),
            duration_s: 2532,
        },
    );
    pk.invoke_meeting_banner_open();
    assert!(
        !pk.get_meeting_banner(),
        "opening the summary hides the banner"
    );
    assert_eq!(
        drain(cmd_rx),
        vec![Command::OpenMeetingSummary("m-0412".into())]
    );

    // The services answer with the detail: overlay on the Summary tab
    assert!(!pk.get_meeting_open());
    pk.set_meeting_tab(1);
    let detail = demo_meeting_detail("m-0412");
    state
        .borrow_mut()
        .handle_event(win, Event::MeetingDetail(detail.clone()));
    assert!(pk.get_meeting_open());
    assert_eq!(pk.get_meeting_tab(), 0);
    assert_eq!(pk.get_meeting_title(), detail.title.as_str());
    assert_eq!(pk.get_meeting_date(), "2026-12-08 14:03");
    assert_eq!(pk.get_meeting_duration(), "42 min");
    assert_eq!(pk.get_meeting_key_points().row_count(), 3);
    assert_eq!(pk.get_meeting_decisions().row_count(), 2);
    assert_eq!(pk.get_meeting_actions().row_count(), 3);
    assert!(pk.get_meeting_transcript().starts_with("Speaker 1: Thanks"));
    assert!(pk.get_meeting_transcript().contains("else?\n\nSpeaker 2:"));
    assert!(!win.get_home_clean());

    // "+ Reminder" sends id + index once, then the row reads "Added"
    pk.invoke_meeting_add_reminder(2);
    pk.invoke_meeting_add_reminder(2);
    pk.invoke_meeting_add_reminder(7);
    pk.invoke_meeting_add_reminder(-1);
    assert_eq!(
        drain(cmd_rx),
        vec![Command::MeetingAddReminder {
            id: "m-0412".into(),
            index: 2
        }]
    );
    let added: Vec<bool> = pk.get_meeting_actions().iter().map(|a| a.added).collect();
    assert_eq!(added, vec![false, false, true]);
    // Another meeting starts clean; reopening the first one still shows "Added"
    let other = MeetingDetail {
        id: "m-0411".into(),
        ..detail.clone()
    };
    state
        .borrow_mut()
        .handle_event(win, Event::MeetingDetail(other));
    assert!(pk.get_meeting_actions().iter().all(|a| !a.added));
    state
        .borrow_mut()
        .handle_event(win, Event::MeetingDetail(detail.clone()));
    assert!(pk.get_meeting_actions().row_data(2).unwrap().added);
    // Empty summary: empty sections, overlay still opens
    state.borrow_mut().handle_event(
        win,
        Event::MeetingDetail(MeetingDetail {
            id: "m-x".into(),
            ..Default::default()
        }),
    );
    assert_eq!(pk.get_meeting_title(), "Untitled meeting");
    assert_eq!(
        pk.get_meeting_key_points().row_count() + pk.get_meeting_actions().row_count(),
        0
    );
    pk.set_meeting_open(false);
    assert_eq!(drain(cmd_rx), vec![]);
}
