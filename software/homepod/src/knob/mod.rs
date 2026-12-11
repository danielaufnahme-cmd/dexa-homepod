//! Rotary knob with a push switch (KY-040 style): CLK / DT quadrature pins and a SW button.
//!
//! The ACTION button (when Settings > Action button is "Knob mode", the default) cycles what turning the
//! knob does ([`KnobMode`]); a short HUD pill on the
//! screen says which mode is on. All the decisions are pure functions or small state machines that are
//! tested without hardware ([`QuadratureDecoder`], [`PressTracker`], [`resolve_press`], [`rotate`]).
//! The hardware thread only feeds them GPIO edges and levels. No GPIO chip = no knob, quietly.

mod config;
mod decoder;
mod mode;
mod press;
mod rotate;
mod service;
#[cfg(test)]
mod tests;

pub use config::KnobConfig;
#[cfg(test)]
pub use mode::time_edit;
pub use mode::{set_time_edit, KnobCtx, KnobMode, QuickTimer};
pub use press::{resolve_press, KnobAction, KnobPress};
pub use rotate::rotate;
pub use service::spawn;
