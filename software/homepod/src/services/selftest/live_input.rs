//! Live input for the parts the user operates (buttons, knob, touch): captured while the screen is open.

use std::sync::Mutex;
use std::time::Duration;

use super::model::{Item, Status, TOUCH_TAPS_NEEDED};
use crate::bus::Button;

#[derive(Default)]
struct Capture {
    active: bool,
    seen: Vec<&'static str>,
}

static CAPTURE: Mutex<Capture> = Mutex::new(Capture {
    active: false,
    seen: Vec::new(),
});

pub fn set_capturing(on: bool) {
    let mut c = CAPTURE.lock().unwrap();
    c.active = on;
    c.seen.clear();
}

pub fn capturing() -> bool {
    CAPTURE.lock().unwrap().active
}

fn note(id: &'static str) -> bool {
    let mut c = CAPTURE.lock().unwrap();
    if c.active && !c.seen.contains(&id) {
        c.seen.push(id);
    }
    c.active
}

/// A side button was pressed. True = the self-test took it (the normal action must not run).
pub fn capture_button(b: Button) -> bool {
    note(match b {
        Button::Power => "btn_power",
        Button::Mute => "btn_mute",
        Button::Mode => "btn_mode",
        Button::Action => "btn_action",
    })
}

/// The POWER pin changed level. True = taken (so holding it does not count down to a shutdown).
pub fn capture_power(down: bool) -> bool {
    if down {
        note("btn_power")
    } else {
        capturing()
    }
}

pub fn capture_knob_turn(_steps: i32) -> bool {
    note("knob_turn")
}

pub fn capture_knob_press() -> bool {
    note("knob_press")
}

pub(super) fn take_seen() -> Vec<&'static str> {
    std::mem::take(&mut CAPTURE.lock().unwrap().seen)
}

/// Tick off what the user operated; returns true when something changed.
pub fn mark_operated(items: &mut [Item], seen: &[&str]) -> bool {
    let mut changed = false;
    for id in seen {
        if let Some(i) = items
            .iter_mut()
            .find(|i| i.id == *id && i.kind == "operate" && i.status == Status::Waiting)
        {
            i.status = Status::Ok;
            i.detail = if id.starts_with("knob_turn") {
                "turn detected".into()
            } else {
                "press detected".into()
            };
            changed = true;
        }
    }
    changed
}

/// Items still waiting for the user after `waited` become "timed out".
pub fn expire_waiting(items: &mut [Item], waited: Duration, limit: Duration) -> bool {
    if waited < limit {
        return false;
    }
    let mut changed = false;
    for i in items.iter_mut().filter(|i| i.status == Status::Waiting) {
        i.status = Status::Timeout;
        i.detail = format!("not operated within {} s", limit.as_secs());
        changed = true;
    }
    changed
}

/// The touch test is over: enough taps = OK.
pub fn touch_result(taps: usize) -> (Status, String) {
    if taps >= TOUCH_TAPS_NEEDED {
        (Status::Ok, format!("{taps} taps registered"))
    } else {
        (
            Status::NotTested,
            format!("test ended after {taps} of {TOUCH_TAPS_NEEDED} taps"),
        )
    }
}
