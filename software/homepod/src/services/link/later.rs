//! The `#later` / `#desktop` queue: what is sent to the PC when it connects.

use super::hub;
use dexa_link::valid_open_url;

/// What the `#later` flush does with one queue item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaterAction {
    /// The item holds a web link: open it on the PC.
    Open(String),
    /// Plain text: show it in the PC companion's chat.
    Chat(String),
}

/// The first http/https link in `text`, without trailing punctuation.
pub fn first_url(text: &str) -> Option<String> {
    text.split_whitespace()
        .map(|w| {
            w.trim_matches(|c: char| {
                matches!(
                    c,
                    '<' | '>' | '(' | ')' | '[' | ']' | '"' | '\'' | ',' | ';' | '.'
                )
            })
        })
        .find(|w| valid_open_url(w))
        .map(str::to_owned)
}

/// Queue item to action: a link opens, anything else is a chat line.
pub fn plan_later(items: &[crate::services::matrix::LaterItem]) -> Vec<(u64, LaterAction)> {
    items
        .iter()
        .map(|i| {
            (
                i.id,
                first_url(&i.text)
                    .map_or_else(|| LaterAction::Chat(i.text.clone()), LaterAction::Open),
            )
        })
        .collect()
}

/// Send the `#later` / `#desktop` queue to the PC. Sent items leave the queue; the first failure stops the
/// run and keeps the rest. Returns (sent, left) or why nothing could be sent.
pub fn flush_later() -> Result<(usize, usize), String> {
    let queue = crate::services::matrix::later().ok_or("The desktop queue is not running")?;
    let hub = hub().filter(|h| h.enabled()).ok_or("PC link is off")?;
    if !hub.connected() {
        return Err("PC is not connected".into());
    }
    let mut sent = 0;
    for (id, action) in plan_later(&queue.list()) {
        let r = match &action {
            LaterAction::Open(url) => hub.send_open_url(url),
            LaterAction::Chat(text) => hub.send_chat(text),
        };
        match r {
            Ok(()) => {
                queue.remove(id);
                sent += 1;
            }
            Err(e) if sent == 0 => return Err(e),
            Err(_) => break,
        }
    }
    Ok((sent, queue.list().len()))
}

// ------------------------------------------------------------------ spawn
