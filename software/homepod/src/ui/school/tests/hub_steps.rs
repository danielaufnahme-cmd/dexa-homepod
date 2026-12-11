//! The Study Hub front page and tool screens.

use super::fixture::Fixture;
use super::*;

/// One stretch of the school wiring test, run in order by `school_suite_behaves`.
pub(super) fn study_hub(fx: &Fixture) {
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
    let key = |text: &str| {
        window.dispatch_event(WindowEvent::KeyPressed { text: text.into() });
        window.dispatch_event(WindowEvent::KeyReleased { text: text.into() });
    };
    let lh = 400.0_f32;
    // ---- Study Hub front page
    ev(Event::StudyOverview(demo::study_overview()));
    let b0 = s.get_bundles().row_data(0).unwrap();
    assert_eq!((b0.uid.as_str(), b0.stage), ("exam-physics-1214", 3));
    assert_eq!(
        s.get_bundles().row_data(1).unwrap().stage,
        0,
        "only 7 / 3 / 1 are prep stages"
    );
    assert!(s.get_notes().row_count() > 0 && s.get_balance().row_count() > 0);
    assert_eq!(
        s.get_balance().row_data(0).unwrap().frac,
        1.0,
        "the longest bar is full"
    );
    let p0 = s.get_proposals().row_data(0).unwrap();
    s.invoke_hub_open_tool("prep".into(), b0.uid.clone());
    s.invoke_hub_open_tool("note".into(), s.get_notes().row_data(0).unwrap().path);
    s.invoke_hub_open_tool("drill".into(), "".into());
    s.invoke_lecture_calendar(p0.id.clone(), true);
    s.invoke_lecture_calendar(p0.id.clone(), false);
    assert_eq!(
        drain(),
        vec![
            Command::HubOpen {
                tool: "prep".into(),
                arg: "exam-physics-1214".into()
            },
            Command::HubOpen {
                tool: "note".into(),
                arg: "Physics/2026-12-09_kirchhoff.md".into()
            },
            Command::HubOpen {
                tool: "drill".into(),
                arg: String::new()
            },
            Command::LectureCalendar {
                id: p0.id.to_string(),
                add: true
            },
            Command::LectureCalendar {
                id: p0.id.to_string(),
                add: false
            },
        ]
    );

    // ---- Tool screen: every block kind, chips, close
    ev(Event::StudyHub(every_block_kind()));
    assert!(s.get_screen_open());
    let blocks: Vec<HubBlockUi> = s.get_blocks().iter().collect();
    let kinds: Vec<&str> = blocks.iter().map(|b| b.kind.as_str()).collect();
    assert_eq!(
        kinds,
        [
            "text", "heading", "formula", "callout", "exam", "confused", "question", "option",
            "option", "good", "bad", "row"
        ]
    );
    assert_eq!(blocks[0].text, "Energy is E = mc².", "inline formula");
    assert_eq!(blocks[2].text, "U = R · I²");
    assert_eq!(
        (blocks[7].index, blocks[8].index),
        (0, 1),
        "options are numbered"
    );
    let cells: Vec<String> = blocks[11].cells.iter().map(|c| c.to_string()).collect();
    assert_eq!(cells, ["c", "299 792 458 m/s", "3 · 10⁸"]);
    assert_eq!(
        (
            s.get_timer_text().as_str(),
            s.get_score().as_str(),
            s.get_knob().as_str()
        ),
        ("01:45", "7 / 10", "pick")
    );
    assert!((s.get_progress() - 0.4).abs() < 1e-6 && s.get_screen_input() && s.get_screen_camera());
    win.window().request_redraw();
    slint::platform::update_timers_and_animations();
    s.invoke_hub_chip("hint".into());
    s.invoke_hub_chip("opt:1".into());
    s.invoke_hub_photo();
    s.invoke_hub_knob(-1);
    assert_eq!(
        drain(),
        vec![
            Command::HubChip("hint".into()),
            Command::HubChip("opt:1".into()),
            Command::HubPhoto,
            Command::HubKnob(-1)
        ]
    );
    // The first chip sits at the left of the chips row, above the text field.
    tap(40.0, lh - 62.0);
    assert_eq!(
        drain(),
        vec![Command::HubChip("next".into())],
        "a tap on a chip"
    );
    // Typing into the tool's field: a USB keyboard, then Enter.
    for k in ["4", "2", "\n"] {
        key(k);
    }
    assert_eq!(drain(), vec![Command::HubInput("42".into())]);
    assert_eq!(s.get_entry_text(), "");
    // Close button, top left.
    tap(30.0, 29.0);
    assert_eq!(drain(), vec![Command::HubClose]);
    assert!(!s.get_screen_open());
    // An unknown kind still shows; `open: false` closes.
    ev(Event::StudyHub(HubScreen {
        open: true,
        blocks: vec![HubBlock::new("mystery", "x")],
        progress: -1.0,
        ..Default::default()
    }));
    assert_eq!(s.get_blocks().row_data(0).unwrap().kind, "text");
    assert!(s.get_progress() < 0.0 && s.get_timer_text().is_empty());
    ev(Event::StudyHub(HubScreen::default()));
    assert!(!s.get_screen_open());
}
