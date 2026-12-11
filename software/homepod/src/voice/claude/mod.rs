//! Anthropic Claude streaming Messages client with tool_use loop and sentence chunking for TTS.

mod ask;
mod history;
mod prompt;
mod stream;
#[cfg(test)]
mod tests;
mod text;
mod vision;

pub use ask::{ask_with_tools, ask_with_tools_policy, TurnPolicy};
pub use history::ConversationHistory;
pub use text::{messages_text, simple_text, text_of_message};
pub use vision::{ask_vision, vision_text};

use serde_json::Value;

/// A tool the model asked for: `(tool_use id, tool name, input)`.
type ToolCall = (String, String, Value);

const MESSAGES_URL: &str = "https://api.anthropic.com/v1/messages";
const MAX_TOOL_ROUNDS: usize = 6;
const MAX_HISTORY_TURNS: usize = 8;

fn is_calendar_tool(name: &str) -> bool {
    matches!(name, "calendar_read" | "calendar_write")
}
