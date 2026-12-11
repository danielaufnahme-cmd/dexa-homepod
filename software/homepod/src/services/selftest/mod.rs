//! Hardware self-test: one list that says, for every part, OK / failed / not tested / not available with a
//! one-line reason.
//!
//! The checks sit behind the [`Probes`] trait (the real one reads the device, the tests use fakes) and each runs
//! on its own thread with a timeout, so a part that does not answer shows "timed out" instead of hanging the screen.
//! Parts the user has to operate (the four buttons, the knob turn and press) are ticked off live while the
//! screen is open: [`capture_button`], [`capture_power`], [`capture_knob_turn`] and [`capture_knob_press`] are
//! called by the button and knob readers and swallow the input while the test is open, so a test press of POWER
//! does not switch the screen off. Touch and the speaker tone start from a button on the screen.
//!
//! Without hardware (`HOMEPOD_NO_GPIO=1`, or no GPIO chip) every hardware item says "not available on this
//! machine"; nothing is probed, nothing can fail or hang.
mod checks;
mod controller;
mod demo;
mod live_input;
mod model;
mod real_probes;

// Every public name of the former single-file module stays reachable as `selftest::<name>`; some are only used by tests.
#[allow(unused_imports)]
pub use checks::*;
#[allow(unused_imports)]
pub use controller::{snapshot, spawn, SelfTest};
#[allow(unused_imports)]
pub use demo::demo_view;
#[allow(unused_imports)]
pub use live_input::*;
#[allow(unused_imports)]
pub use model::*;
#[allow(unused_imports)]
pub use real_probes::*;

#[cfg(test)]
mod tests;
