//! Privacy lock: Face ID or a 4-digit PIN opens the protected areas (meetings, receipts, emails, desktop mode,
//! SSH tunnels, PC macros, terminal, PC screenshots).
//!
//! - State lives in `<data_dir>/state/lock.json`: the PIN is stored only as an Argon2id hash with a random salt.
//! - 5 wrong PINs in a row lock the PIN pad for 60 s; every further block of 5 doubles it, up to 15 minutes.
//! - Unlock: a recognised known face (`Event::FaceRecognized { known: true }`, optionally limited to a name list)
//!   or the PIN. Lock: `Command::LockNow`, guest mode, idle for N minutes, or an unknown face while no known face is around.
//! - Without a PIN the lock is off and `allowed()` is always true (nothing could open it again).
//! - The PIN is never logged, never put on an event, never returned by an endpoint.
//!
//! The web panel has no login. So the FIRST PIN can only be set from the device itself (a request from
//! loopback, `127.0.0.1`): otherwise anyone on the LAN or hotspot could set one and lock the owner out.
//! Changing or removing a PIN from another device needs the current PIN even while unlocked
//! (`pin_change_gate`). On the device itself an open session may change it without.
//!
//! Other code asks `lock::allowed(Area::X)`. The web panel and the assistant's tool loop also use the tables
//! `path_area` and `tool_area`, so one check covers every endpoint and tool that is listed there.

mod areas;
mod gate;
mod pin;
mod service;
mod worker;

// Every public name of the former single-file module stays reachable as `lock::<name>`; some are only used by tests.
#[allow(unused_imports)]
pub use areas::{path_area, tool_area, Area, TOOL_AREAS};
#[allow(unused_imports)]
pub use gate::{ensure, pin_change_gate, PinChangeGate};
#[allow(unused_imports)]
pub use pin::{ct_eq, hash_pin, lockout_secs, pin_matches, valid_pin, PinRecord};
#[allow(unused_imports)]
pub use service::{
    allowed, global, now_ms, LockConfig, LockInfo, LockService, PinResult, MAX_TRIES,
};
#[allow(unused_imports)]
pub use worker::spawn;

#[cfg(test)]
mod tests;
