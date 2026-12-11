//! Linux GPIO character device (uAPI v2): `/dev/gpiochipN` and its ioctls, no sysfs.
//!
//! The Pi 5 header is on the RP1 chip (label `pinctrl-rp1`, usually `/dev/gpiochip4`; older
//! kernels `/dev/gpiochip0`). Everything here is "no hardware" friendly: on a PC, on another OS, with a
//! missing chip or a refused request the constructors return an `Err` / `None`, and callers just carry on
//! without that device. The missing chip is logged once, at info level, and never retried.
//!
//! * [`Chip::request_inputs`]  one or more input lines, pull-up / pull-down / none, optional edge events
//! * [`Chip::request_output`]  one output line
//! * [`Lines::values`] / [`Lines::set`]  polled reads and writes
//! * [`Lines::read_events`]  non-blocking edge events with kernel timestamps

mod flags;
#[cfg(target_os = "linux")]
mod linux;
mod shared;
#[cfg(not(target_os = "linux"))]
mod stub;
#[cfg(test)]
mod tests;
mod types;

#[cfg(target_os = "linux")]
use linux as sys;
#[cfg(not(target_os = "linux"))]
use stub as sys;

pub use shared::{available, chip, inputs, output};
pub use sys::Lines;
pub use types::{Edge, Pull};
