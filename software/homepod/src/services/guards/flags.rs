//! Process-wide flags the guards share with the LED thread and the radar.

use std::sync::atomic::{AtomicBool, Ordering};

pub(super) static TRAVEL_ON: AtomicBool = AtomicBool::new(false);
pub(super) static IN_CALL: AtomicBool = AtomicBool::new(false);

/// Travel / Flight battery saver is on (the LED thread and the radar read this).
pub fn travel_mode() -> bool {
    TRAVEL_ON.load(Ordering::Relaxed)
}

/// A call (a Matrix voice call) is running: the fan stays quiet.
pub fn set_in_call(on: bool) {
    IN_CALL.store(on, Ordering::Relaxed);
}
