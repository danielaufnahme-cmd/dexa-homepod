//! Everyday utility voice tools: parcels, trips and study cards.

mod parcels;
mod study;
mod travel;

pub use parcels::{PackageListTool, PackageTrackTool};
pub use study::{StudyAnswerTool, StudyListDecksTool, StudyMakeFlashcardsTool, StudyQuizStartTool};
pub use travel::{TravelStatusTool, TravelTrackTool};

use serde_json::Value;

/// The trimmed, non-empty string at `key` in a tool's JSON input.
fn text<'a>(input: &'a Value, key: &str) -> Option<&'a str> {
    input
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}
