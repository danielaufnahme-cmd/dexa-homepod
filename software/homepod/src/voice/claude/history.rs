//! The conversation history kept between voice turns.

use super::MAX_HISTORY_TURNS;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: String,
    pub content: Value,
}

#[derive(Default)]
pub struct ConversationHistory {
    messages: Vec<ChatMessage>,
}

impl ConversationHistory {
    pub fn push_turn(&mut self, user_text: &str, assistant_text: &str) {
        if user_text.trim().is_empty() || assistant_text.trim().is_empty() {
            return;
        }
        self.messages.push(ChatMessage {
            role: "user".into(),
            content: Value::String(user_text.to_owned()),
        });
        self.messages.push(ChatMessage {
            role: "assistant".into(),
            content: Value::String(assistant_text.to_owned()),
        });
        let max_msgs = MAX_HISTORY_TURNS * 2;
        if self.messages.len() > max_msgs {
            let excess = self.messages.len() - max_msgs;
            self.messages.drain(0..excess);
        }
    }

    pub fn messages(&self) -> &[ChatMessage] {
        &self.messages
    }
}
