//! School mode and the class recording pill.

use super::fixture::Fixture;
use super::*;

/// One stretch of the school wiring test, run in order by `school_suite_behaves`.
pub(super) fn school_mode_and_recording(fx: &Fixture) {
    let win = &fx.win;
    let window = &fx.window;
    let s = win.global::<School>();
    let sent = &fx.sent;
    let drain = || std::mem::take(&mut *sent.borrow_mut());
    let ev = |e: Event| apply(win, e);
    let tap = |x: f32, y: f32| {
        let pos = slint::LogicalPosition::new(x, y);
        window.dispatch_event(WindowEvent::PointerPressed {
            position: pos,
            button: slint::platform::PointerEventButton::Left,
        });
        window.dispatch_event(WindowEvent::PointerReleased {
            position: pos,
            button: slint::platform::PointerEventButton::Left,
        });
        window.dispatch_event(WindowEvent::PointerExited);
    };
    let (lw, lh) = (1280.0 / 1.8, 400.0_f32);
    // ---- School mode
    s.invoke_set_school_mode(true);
    s.invoke_set_allow_sound(true);
    assert_eq!(
        drain(),
        vec![
            Command::SetSchoolMode(true),
            Command::SetAllowSchoolSound(true)
        ]
    );
    ev(Event::School(SchoolView {
        school_mode: true,
        manual: true,
        scheduled: false,
        allow_sound: false,
        audio_muted: true,
    }));
    assert!(s.get_school_mode() && s.get_audio_muted() && !s.get_allow_sound());
    // The chip on the Home screen toggles it.
    win.window().request_redraw();
    tap(lw / 2.0 - 150.0, lh - 48.0);
    assert_eq!(drain(), vec![Command::SetSchoolMode(false)], "Home chip");
    ev(Event::School(SchoolView::default()));

    // ---- Class recording: the pill follows the event
    assert!(!s.get_rec());
    ev(Event::Lecture(LectureView {
        recording: true,
        processing: false,
        elapsed_s: 754,
        subject: "Physics".into(),
        markers: 2,
        chunks_done: 3,
        chunks_total: 4,
    }));
    assert!(s.get_rec() && !s.get_rec_processing());
    assert_eq!(
        (
            s.get_rec_time().as_str(),
            s.get_rec_subject().as_str(),
            s.get_rec_markers()
        ),
        ("12:34", "Physics", 2)
    );
    // Pill (bottom left) → its panel → "Confused Here".
    tap(40.0, lh - 20.0);
    assert!(
        s.get_rec_panel(),
        "a tap on the REC pill opens its controls"
    );
    s.invoke_lecture_confused();
    assert_eq!(drain(), vec![Command::LectureConfused]);
    // The panel replaces the pill (one indicator); a tap on its label folds it back.
    win.window().request_redraw();
    tap(40.0, lh - 44.0);
    assert!(
        !s.get_rec_panel(),
        "a tap on the panel label folds it back into the pill"
    );
    assert!(drain().is_empty());
    s.invoke_lecture_toggle();
    assert_eq!(
        drain(),
        vec![Command::LectureToggle {
            subject: String::new()
        }],
        "Stop"
    );
    ev(Event::Lecture(LectureView {
        recording: false,
        processing: true,
        elapsed_s: 760,
        subject: "Physics".into(),
        markers: 2,
        chunks_done: 3,
        chunks_total: 8,
    }));
    assert!(!s.get_rec() && s.get_rec_processing() && !s.get_rec_panel());
    assert_eq!(s.get_rec_progress(), "3 / 8");
    ev(Event::Lecture(LectureView::default()));
    assert!(!s.get_rec() && !s.get_rec_processing());
}
