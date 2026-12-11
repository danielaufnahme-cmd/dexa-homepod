//! Commands from the window (chat, drop box, save settings) and drop-box text helpers.

use std::sync::Arc;

use dexa_link::{DropKind, ToHomepod, MAX_TEXT_BYTES};
use tokio::sync::mpsc;

use super::shared::Shared;
use super::ui::{UiCommand, UiEvent};
use crate::config;

pub(super) async fn command_task(shared: Arc<Shared>, mut rx: mpsc::UnboundedReceiver<UiCommand>) {
    while let Some(cmd) = rx.recv().await {
        match cmd {
            UiCommand::Chat(text) => {
                let text = truncate_text(text.trim());
                if text.is_empty() {
                    continue;
                }
                shared.emit(UiEvent::Chat {
                    mine: true,
                    text: text.clone(),
                });
                if let Err(e) = shared.post(ToHomepod::Chat { text }).await {
                    shared.log(format!("Chat not delivered: {e}"));
                }
            }
            UiCommand::Drop(text) => {
                let (kind, content) = classify_drop(&text, |p| config::expand_tilde(p).exists());
                if content.is_empty() {
                    continue;
                }
                let res = shared.post(ToHomepod::Drop { kind, content }).await;
                shared.log(match res {
                    Ok(()) => "Dropped to the HomePod".to_string(),
                    Err(e) => format!("Drop failed: {e}"),
                });
            }
            UiCommand::Save(new_cfg) => match config::save(&shared.config_path, &new_cfg) {
                Ok(()) => {
                    *shared.cfg.write().expect("config lock") = Arc::new(*new_cfg);
                    shared.log("Settings saved");
                }
                Err(e) => shared.log(format!("Could not save settings: {e}")),
            },
        }
    }
}

/// Decide what a drop-box entry is. `exists` checks whether a path exists.
pub fn classify_drop(input: &str, exists: impl Fn(&str) -> bool) -> (DropKind, String) {
    let t = input.trim();
    if t.starts_with("file://") {
        return (DropKind::File, t.trim_start_matches("file://").to_string());
    }
    if (t.starts_with("http://") || t.starts_with("https://")) && !t.contains(char::is_whitespace) {
        return (DropKind::Link, t.to_string());
    }
    if !t.contains('\n') && (t.starts_with('/') || t.starts_with("~/")) && exists(t) {
        return (DropKind::File, t.to_string());
    }
    (DropKind::Text, truncate_text(t))
}

/// Cut text to [`MAX_TEXT_BYTES`] on a character boundary.
pub fn truncate_text(s: &str) -> String {
    if s.len() <= MAX_TEXT_BYTES {
        return s.to_string();
    }
    let mut end = MAX_TEXT_BYTES;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}
