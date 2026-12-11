//! Server-sent-event stream parsing and splitting streamed text into speakable sentences.

use super::ToolCall;
use std::collections::HashMap;

use anyhow::Result;
use serde_json::{json, Value};
use tokio::sync::mpsc;

use crate::bus::{Bus, Event};

enum StreamBlock {
    Text {
        text: String,
    },
    ToolUse {
        id: String,
        name: String,
        input_json: String,
    },
}

/// Extract completed sentences from `buf`, leaving any trailing incomplete fragment in `buf`.
pub fn pop_complete_sentences(buf: &mut String) -> Vec<String> {
    let mut out = Vec::new();
    loop {
        let bytes = buf.as_bytes();
        let mut split_at = None;
        for (idx, ch) in buf.char_indices() {
            if ch == '\n' {
                split_at = Some(idx + ch.len_utf8());
                break;
            }
            if matches!(ch, '.' | '!' | '?') {
                let end = idx + ch.len_utf8();
                // Avoid splitting on decimals like "3.5" or "14.30".
                let next_is_digit = buf[end..]
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_digit());
                let prev_is_digit = idx > 0 && bytes[idx - 1].is_ascii_digit();
                if ch == '.' && prev_is_digit && next_is_digit {
                    continue;
                }
                let next_ok = end == buf.len()
                    || buf[end..]
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_whitespace() || c == '"' || c == ')');
                if next_ok && end < buf.len() {
                    split_at = Some(end);
                    break;
                }
            }
        }
        let Some(pos) = split_at else {
            break;
        };
        let piece = buf[..pos].trim().to_owned();
        buf.drain(..pos);
        let trimmed_start = buf.trim_start().to_owned();
        *buf = trimmed_start;
        if !piece.is_empty() {
            out.push(piece);
        }
    }
    out
}

#[derive(Default)]
pub(super) struct SseState {
    blocks: HashMap<usize, StreamBlock>,
    ordered_indices: Vec<usize>,
    stop_reason: String,
    sentence_buf: String,
    full_text: String,
}

impl SseState {
    pub(super) fn handle_event(
        &mut self,
        payload: &str,
        sentence_tx: &mpsc::Sender<String>,
        bus: &Bus,
    ) -> Result<()> {
        let v: Value = match serde_json::from_str(payload) {
            Ok(v) => v,
            Err(_) => return Ok(()),
        };
        let kind = v.get("type").and_then(Value::as_str).unwrap_or("");
        match kind {
            "content_block_start" => {
                let idx = v.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                if let Some(cb) = v.get("content_block") {
                    let cb_type = cb.get("type").and_then(Value::as_str).unwrap_or("");
                    if cb_type == "tool_use" {
                        let id = cb
                            .get("id")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned();
                        let name = cb
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned();
                        self.blocks.insert(
                            idx,
                            StreamBlock::ToolUse {
                                id,
                                name,
                                input_json: String::new(),
                            },
                        );
                        self.ordered_indices.push(idx);
                    } else if cb_type == "text" {
                        let text = cb
                            .get("text")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned();
                        self.blocks.insert(idx, StreamBlock::Text { text });
                        self.ordered_indices.push(idx);
                    }
                }
            }
            "content_block_delta" => {
                let idx = v.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                if let Some(delta) = v.get("delta") {
                    let d_type = delta.get("type").and_then(Value::as_str).unwrap_or("");
                    if d_type == "text_delta" {
                        if let Some(t) = delta.get("text").and_then(Value::as_str) {
                            if let Some(StreamBlock::Text { text }) = self.blocks.get_mut(&idx) {
                                text.push_str(t);
                            }
                            self.sentence_buf.push_str(t);
                            for sent in pop_complete_sentences(&mut self.sentence_buf) {
                                if !self.full_text.is_empty() {
                                    self.full_text.push(' ');
                                }
                                self.full_text.push_str(&sent);
                                bus.emit(Event::Answer {
                                    text: self.full_text.clone(),
                                });
                                let _ = sentence_tx.try_send(sent);
                            }
                        }
                    } else if d_type == "input_json_delta" {
                        if let Some(part) = delta.get("partial_json").and_then(Value::as_str) {
                            if let Some(StreamBlock::ToolUse { input_json, .. }) =
                                self.blocks.get_mut(&idx)
                            {
                                input_json.push_str(part);
                            }
                        }
                    }
                }
            }
            "content_block_stop" => {
                let idx = v.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                if matches!(self.blocks.get(&idx), Some(StreamBlock::Text { .. })) {
                    self.flush_sentence_tail(sentence_tx, bus);
                }
            }
            "message_delta" => {
                if let Some(sr) = v
                    .get("delta")
                    .and_then(|d| d.get("stop_reason"))
                    .and_then(Value::as_str)
                {
                    self.stop_reason = sr.to_owned();
                }
            }
            "error" => {
                let msg = v
                    .get("error")
                    .and_then(|e| e.get("message"))
                    .and_then(Value::as_str)
                    .unwrap_or("Claude streaming error");
                anyhow::bail!("{msg}");
            }
            _ => {}
        }
        Ok(())
    }

    pub(super) fn flush_sentence_tail(&mut self, sentence_tx: &mpsc::Sender<String>, bus: &Bus) {
        let tail = self.sentence_buf.trim().to_owned();
        self.sentence_buf.clear();
        if !tail.is_empty() {
            if !self.full_text.is_empty() {
                self.full_text.push(' ');
            }
            self.full_text.push_str(&tail);
            bus.emit(Event::Answer {
                text: self.full_text.clone(),
            });
            let _ = sentence_tx.try_send(tail);
        }
    }

    pub(super) fn into_assistant_blocks(mut self) -> (Vec<Value>, Vec<ToolCall>, String, String) {
        let mut assistant_content = Vec::new();
        let mut tool_calls = Vec::new();
        for idx in self.ordered_indices {
            let Some(block) = self.blocks.remove(&idx) else {
                continue;
            };
            match block {
                StreamBlock::Text { text } => {
                    if !text.is_empty() {
                        assistant_content.push(json!({ "type": "text", "text": text }));
                    }
                }
                StreamBlock::ToolUse {
                    id,
                    name,
                    input_json,
                } => {
                    let input: Value = if input_json.trim().is_empty() {
                        json!({})
                    } else {
                        serde_json::from_str(&input_json).unwrap_or_else(|_| json!({}))
                    };
                    assistant_content.push(json!({
                        "type": "tool_use",
                        "id": id,
                        "name": name,
                        "input": input,
                    }));
                    tool_calls.push((id, name, input));
                }
            }
        }
        (
            assistant_content,
            tool_calls,
            self.stop_reason,
            self.full_text,
        )
    }
}
