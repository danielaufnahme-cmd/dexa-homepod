//! School mode: the school mute, the class-recording input lock and the screen guard.
//!
//! * `[school] school_mode` (by hand on the screen / web panel, or the weekday schedule `mon_fri_start`..`mon_fri_end`).
//!   While school mode is on, a class recording runs or School Carry Mode is on, NOTHING may leave the speaker: no voice,
//!   no chime, no alarm tone, no beep, no music. Only `allow_sound_at_school = true` lifts that (never in School Carry Mode).
//! * While a class records: the wake word and every voice trigger are off, the camera is off, and with the screen off the
//!   touchscreen is dead. One click on the knob wakes the screen (touch works while it is awake); a double click drops a
//!   "❓ Confused Here" marker, screen on or off, without waking it. Outside a recording a double click never does that.
//! * The screen guard is what the UI follows while standby, a carry mode or a class recording holds the screen: forced
//!   brightness, a short idle time, and only the knob or POWER may wake it.
//!
//! Every decision is a pure function of [`LockInputs`] and tested without hardware. The few globals are what other parts
//! ask without holding the service (`audio_allowed`, `wake_word_allowed`, `camera_allowed`, `touch_locked`).

mod config;
mod globals;
mod rules;
mod service;

// Every public name of the former single-file module stays reachable as `school::<name>`; some are only used by tests.
#[allow(unused_imports)]
pub use config::*;
#[allow(unused_imports)]
pub use globals::*;
#[allow(unused_imports)]
pub use rules::*;
#[allow(unused_imports)]
pub use service::*;

#[cfg(test)]
pub(crate) use globals::{test_set, TEST_LOCK};

#[cfg(test)]
mod tests;
