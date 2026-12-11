//! `Pin`: a PIN typed on the screen that never shows its digits in `Debug` output.

use serde::{Deserialize, Serialize};

/// A PIN typed on the screen. Its `Debug` never shows the digits, so a logged or asserted `Command` cannot leak it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pin(String);

impl Pin {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Pin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("***")
    }
}

impl From<String> for Pin {
    fn from(s: String) -> Self {
        Pin(s)
    }
}

impl From<&str> for Pin {
    fn from(s: &str) -> Self {
        Pin(s.to_owned())
    }
}
