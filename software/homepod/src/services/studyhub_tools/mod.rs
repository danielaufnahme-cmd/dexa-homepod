//! Pure logic of the Study Hub tools: Markdown to screen blocks, tolerant model-answer parsers, prompts, citations, the
//! exam planner, the subject balance tracker, the formula drill, the speed reader, the vocab deck, the recap and the
//! persisted data. Nothing here touches the network, the model or the hardware, so all of it is unit-tested.

use std::collections::BTreeMap;
use std::path::Path;

use chrono::{Datelike, Duration, NaiveDate};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::schooltypes::HubBlock;
use super::studyhub_ref::DRILL_BANK;

mod citations;
mod drill;
mod markdown_answers;
mod mistakes;
mod mock_exam;
mod planner;
mod recap;
mod speed_reader;
mod store;
mod vocab;

pub use self::citations::*;
pub use self::drill::*;
pub use self::markdown_answers::*;
pub use self::mistakes::*;
pub use self::mock_exam::*;
pub use self::planner::*;
pub use self::recap::*;
pub use self::speed_reader::*;
pub use self::store::*;
pub use self::vocab::*;

// ---- tests ---------------------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests;
