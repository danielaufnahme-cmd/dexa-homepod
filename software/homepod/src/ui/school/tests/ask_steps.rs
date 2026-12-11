//! Ask Dexa, the on-screen keys and the knob wake-up.

use super::fixture::Fixture;
use super::*;

/// One stretch of the school wiring test, run in order by `school_suite_behaves`.
pub(super) fn ask_and_knob(fx: &Fixture) {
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
    let (lw, lh) = (1280.0 / 1.8, 400.0_f32);
    // ---- Ask Dexa: on-screen keys (letters, math, diacritics), a USB keyboard, one command on Enter
    s.invoke_open_ask();
    assert!(s.get_ask_open() && s.get_typing());
    for k in [
        "W", "h", "y", " ", "∫", "√", "π", "≤", "Δ", "²", " ", "ř", "ň", "ü", "¿",
    ] {
        s.invoke_key(k.into());
    }
    assert_eq!(s.get_entry_text(), "Why ∫√π≤Δ² řňü¿");
    s.invoke_key("back".into());
    assert_eq!(s.get_entry_text(), "Why ∫√π≤Δ² řňü");
    for k in ["?", "x", "\u{8}"] {
        key(k);
    }
    assert_eq!(
        s.get_entry_text(),
        "Why ∫√π≤Δ² řňü?",
        "USB keyboard types and deletes"
    );
    assert!(drain().is_empty(), "nothing is sent while typing");
    key("\n");
    assert_eq!(
        drain(),
        vec![Command::AskDexa("Why ∫√π≤Δ² řňü?".into())],
        "exactly one AskDexa"
    );
    assert!(!s.get_ask_open());
    assert!(
        s.get_screen_open() && s.get_screen_busy(),
        "the question waits on screen for its answer"
    );
    assert_eq!(
        (
            s.get_screen_tool().as_str(),
            s.get_screen_subtitle().as_str()
        ),
        ("ask", "Why ∫√π≤Δ² řňü?")
    );
    key("\n");
    assert!(drain().is_empty(), "Enter on an empty field sends nothing");
    ev(Event::StudyHub(demo::ask_answer("Why ∫√π≤Δ² řňü?")));
    assert!(!s.get_screen_busy() && s.get_blocks().row_count() > 0);
    // The on-screen keyboard of the modal: its math layer puts "∫" where "a" is.
    s.invoke_hub_close();
    drain();
    s.invoke_open_ask();
    slint::platform::update_timers_and_animations();
    let kb_y0 = lh - 8.0 - (5.0 * 27.0 + 4.0 * 3.0);
    let kw = (lw - 28.0 - 27.0) / 10.0;
    tap(14.0 + 0.5 * kw, kb_y0 + 2.0 * 30.0 + 13.0);
    assert_eq!(s.get_entry_text(), "a", "letter layer");
    tap(14.0 + 2.0 * kw + 3.0, kb_y0 + 4.0 * 30.0 + 13.0); // the math layer key
    tap(14.0 + 0.5 * kw, kb_y0 + 2.0 * 30.0 + 13.0);
    assert_eq!(s.get_entry_text(), "a∫", "math layer");
    tap(14.0 + 3.0 * kw + 6.0, kb_y0 + 4.0 * 30.0 + 13.0); // the diacritics layer key
    tap(14.0 + 0.5 * kw, kb_y0 + 2.0 * 30.0 + 13.0);
    assert_eq!(s.get_entry_text(), "a∫č", "diacritics layer");
    key("\u{1b}");
    assert!(!s.get_ask_open(), "Escape closes the modal");
    assert!(drain().is_empty());

    // ---- School Carry Mode: the knob wakes into the Study Hub front page
    s.set_hub_open(false);
    show_hub_front(win);
    assert!(s.get_hub_open() && !s.get_ask_open() && !s.get_screen_open());

    s.set_hub_open(false);
}
