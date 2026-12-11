//! The Study Hub state machine. One [`Session`] (a tool and its state) at a time. Every transition is a plain function
//! (`open_session`, `step`, `on_result`, `render`) that returns [`Effect`]s for the caller to carry out (model calls,
//! speech, calendar, files), so all of it is tested without the model, the network or the hardware.

use chrono::NaiveDate;

use super::schooltypes::{HubBlock, HubChip, HubScreen};
use super::studyhub_ref::{reference_blocks, ALGO_BANK, REF_SECTIONS};
use super::studyhub_tools::*;

mod actions;
mod open;
mod results;
mod screens;
mod tool_screens;
mod types;

pub use self::actions::*;
pub use self::open::*;
pub use self::results::*;
pub use self::screens::*;
pub use self::types::*;

#[cfg(test)]
mod tests;
