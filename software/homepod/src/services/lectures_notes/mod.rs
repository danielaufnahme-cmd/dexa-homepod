//! Pure helpers of the class lecture recorder (`lectures/`): the ffmpeg voice-recovery chain, the zero-audio-retention
//! cleanup, the Deepgram address, the two-layer profanity filter, the Cornell note (parser and Markdown), subject
//! detection, exam cues, the whiteboard photo matcher and the note search scoring. Nothing here touches hardware or
//! the network, so all of it is tested directly.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

mod audio;
mod cornell;
mod exam_cues;
mod profanity;
mod search;
mod subjects;
mod transcript;

pub use self::audio::*;
pub use self::cornell::*;
pub use self::exam_cues::*;
pub use self::profanity::*;
pub use self::search::*;
pub use self::subjects::*;
pub use self::transcript::*;

#[cfg(test)]
mod tests;
