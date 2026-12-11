//! UI side of the School & Learning suite (school mode, carry modes, POWER countdown, class recorder, Study Hub).
//! Events fill the `School` global ([`apply`]); its callbacks become bus commands ([`wire`]). Everything on screen lives
//! in that global, so the device, the simulator and the tests share the same two functions.

mod apply;
mod format;
mod formula;
#[cfg(test)]
pub(crate) mod tests;
mod tiles;
mod wire;

pub use apply::apply;

#[cfg(test)]
pub use format::{fmt_elapsed, fmt_minutes};
#[cfg(test)]
pub use formula::{pretty_formula, pretty_inline};
pub use tiles::{fallback_tiles, knob_woke, show_hub_front};
#[cfg(test)]
pub use tiles::{phys_key, PhysKey};
#[cfg(test)]
pub use wire::edit_entry;
pub use wire::wire;

use std::rc::Rc;

use crate::bus::{Command, Event};
use crate::ui::{MainWindow, UiState};

/// Where a command of the suite goes: the bus on the device, the pretend backend in the simulator.
pub type Sender = Rc<dyn Fn(&MainWindow, Command)>;

/// Longest text the Ask Dexa / tool field takes.
const MAX_ENTRY: usize = 400;

impl UiState {
    /// One suite event for the window.
    pub(super) fn school_event(&mut self, w: &MainWindow, ev: Event) {
        apply(w, ev);
    }
}
