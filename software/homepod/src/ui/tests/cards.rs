//! Deliveries, trips, flashcards and the touches that send commands.

use super::*;
use slint::Model;

use super::fixture::Fixture;

/// One stretch of the wiring test, run in order by `ui_events_and_callbacks_wire_correctly`.
pub(super) fn cards_and_touches(fx: &mut Fixture) {
    let win = &fx.win;
    let state = &fx.state;
    let cmd_rx = &mut fx.cmd_rx;
    let pk = win.global::<Pack>();
    // ---- Deliveries card, Travel Board card, flashcard quiz ----
    {
        while cmd_rx.try_recv().is_ok() {}
        let rows_of = |n| {
            (0..n)
                .map(|i| pk.get_parcels().row_data(i).unwrap())
                .collect::<Vec<_>>()
        };
        state
            .borrow_mut()
            .handle_event(win, Event::PackagesUpdated(demo_packages()));
        assert_eq!(
            pk.get_parcels().row_count(),
            pack::PARCEL_ROWS,
            "only the rows that fit"
        );
        assert_eq!(
            pk.get_parcels_headline(),
            "Raspberry Pi 5 \u{2014} Out for Delivery Today"
        );
        assert_eq!(pk.get_parcels_note(), "4 active");
        let rows = rows_of(3);
        assert_eq!(
            (rows[0].status.as_str(), rows[0].tone),
            ("Out for Delivery Today", 1)
        );
        assert_eq!(rows[1].tone, 3);
        assert_eq!(rows[2].tone, 0);
        state
            .borrow_mut()
            .handle_event(win, Event::PackagesUpdated(Vec::new()));
        assert_eq!(pk.get_parcels().row_count(), 0);
        assert_eq!(pk.get_parcels_headline(), "");

        state
            .borrow_mut()
            .handle_event(win, Event::TravelUpdated(demo_trips()));
        let trips = pk.get_trips();
        assert_eq!(trips.row_count(), 3);
        let t0 = trips.row_data(0).unwrap();
        assert_eq!(
            (t0.title.as_str(), t0.detail.as_str(), t0.status.as_str()),
            ("FR1234", "T2 \u{b7} Gate B14", "Delayed 25 min")
        );
        assert!(
            t0.late
                && t0.route.as_str() == "Madrid \u{2192} Dublin"
                && t0.countdown.starts_with("Leave")
        );
        let t1 = trips.row_data(1).unwrap();
        assert_eq!(t1.detail, "Platform 7");
        assert!(!t1.late);
        let t2 = trips.row_data(2).unwrap();
        assert_eq!(
            (t2.title.as_str(), t2.route.as_str(), t2.detail.as_str()),
            ("Weekend in Lisbon", "Lisbon", "")
        );

        let mut card = demo_study_cards().remove(0);
        assert!(!pk.get_study_open());
        state
            .borrow_mut()
            .handle_event(win, Event::StudyCard(Some(card.clone())));
        assert!(pk.get_study_open() && !pk.get_study_revealed());
        assert_eq!(pk.get_study_position(), "1 / 3");
        assert!(
            !win.get_home_clean(),
            "the photo frame must not start under the quiz"
        );
        card.revealed = true;
        card.grade = "correct".into();
        state
            .borrow_mut()
            .handle_event(win, Event::StudyCard(Some(card)));
        assert!(pk.get_study_revealed());
        assert_eq!(pk.get_study_grade(), "correct");
        pk.invoke_study_reveal();
        pk.invoke_study_next();
        pk.invoke_study_close();
        state.borrow_mut().handle_event(win, Event::StudyCard(None));
        assert!(!pk.get_study_open());
        assert!(win.get_home_clean());

        state.borrow_mut().handle_event(
            win,
            Event::PhotoPreview {
                path: "/nonexistent/cards.jpg".into(),
            },
        );
        win.invoke_photo_action("flashcards".into());
        assert!(!win.get_photo_preview_open());
        let mut got = Vec::new();
        while let Ok(c) = cmd_rx.try_recv() {
            got.push(c);
        }
        assert_eq!(
            got,
            vec![
                Command::StudyReveal,
                Command::StudyNext,
                Command::StudyClose,
                Command::MakeFlashcards {
                    path: "/nonexistent/cards.jpg".into()
                },
            ]
        );
    }

    // ---- 24-feature pack: touches send exactly the agreed commands ----
    while cmd_rx.try_recv().is_ok() {}
    state.borrow_mut().handle_event(win, Event::TouchTest(true));
    state.borrow_mut().handle_event(
        win,
        Event::PhotoPreview {
            path: "/nonexistent/photo.jpg".into(),
        },
    );
    assert!(win.get_photo_preview_open());
    win.invoke_photo_action("scan".into());
    assert!(!win.get_photo_preview_open());
    pk.invoke_set_pref("clock_face".into(), "analog".into());
    assert_eq!(pk.get_clock_face(), "analog");
    pk.invoke_set_pref("clock_face".into(), "neon".into()); // removed face: rejected, nothing is sent
    assert_eq!(pk.get_clock_face(), "analog");
    pk.invoke_set_pref("clock_face".into(), "sundial".into()); // rejected: nothing is sent
    pk.invoke_set_pref("auto_location".into(), "true".into());
    // Settings: the default Carry profile (shown at once, saved by the prefs service); Travel is no profile.
    pk.invoke_set_pref("carry_profile".into(), "carry".into());
    assert_eq!(pk.get_carry_profile(), "carry");
    pk.invoke_set_pref("carry_profile".into(), "travel".into()); // rejected: nothing is sent
    assert_eq!(pk.get_carry_profile(), "carry");
    // Settings > Modes: what the ACTION button does (knob mode by default).
    assert_eq!(pk.get_action_button(), "knob_mode");
    pk.invoke_set_pref("action_button".into(), "dnd".into());
    assert_eq!(pk.get_action_button(), "dnd");
    pk.invoke_set_pref("action_button".into(), "aux".into()); // rejected: nothing is sent
    assert_eq!(pk.get_action_button(), "dnd");
    pk.invoke_sleep_sound_pick("ocean".into());
    assert_eq!(pk.get_sleep_sound(), "ocean");
    pk.invoke_sleep_sound_pick("".into());
    pk.invoke_set_mirror(true);
    pk.invoke_set_mirror(false);
    pk.invoke_dismiss_nudge();
    assert_eq!(pk.get_nudge_text(), "");
    pk.invoke_touch_tap(0.08, 0.12); // first target (top-left)
    assert_eq!(pk.get_touch_step(), 1);
    pk.invoke_touch_tap(0.5, 0.5); // not the second target
    assert_eq!(pk.get_touch_step(), 1);
    assert_eq!(pk.get_touch_marks().row_count(), 2);
    pk.invoke_touch_done();
    assert!(!pk.get_touch_test());

    let mut received = Vec::new();
    while let Ok(cmd) = cmd_rx.try_recv() {
        received.push(cmd);
    }
    let pref = |key: &str, value: &str| Command::SetUiPref {
        key: key.into(),
        value: value.into(),
    };
    assert_eq!(
        received,
        vec![
            Command::ScanDocument {
                path: "/nonexistent/photo.jpg".into()
            },
            pref("clock_face", "analog"),
            pref("auto_location", "true"),
            pref("carry_profile", "carry"),
            pref("action_button", "dnd"),
            Command::SleepSound {
                kind: "ocean".into(),
                minutes: 0
            },
            Command::SleepSound {
                kind: String::new(),
                minutes: 0
            },
            Command::SetMirror(true),
            Command::SetMirror(false),
            Command::TouchTestTap { x: 0.08, y: 0.12 },
            Command::TouchTestTap { x: 0.5, y: 0.5 },
            Command::TouchTestDone,
        ]
    );
}
