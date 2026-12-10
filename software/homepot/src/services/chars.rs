//! Special characters page (Tools tab): the character table, a small compose buffer, and where it goes.
//!
//! `Event::SpecialChars(groups)` is the table (data only). `Command::InsertChar(c)` appends to a compose buffer shown by
//! `Event::CharBuffer(text)`; the on-device text field that has the focus takes the character from that event.
//! `Command::CharsAction { action }`: `backspace`, `clear`, `copy` (into the drop / clipboard list) or `pc` (typed on the
//! PC through the link as a chat message: the link protocol has no "type text" frame).

use std::sync::{Arc, Mutex};

use crate::bus::{Command, Event};
use crate::services::tooltypes::CharGroup;
use crate::services::ServiceState;

const MAX_BUFFER: usize = 200;

pub fn table() -> Vec<CharGroup> {
    let g = |name: &str, chars: &str| CharGroup {
        name: name.into(),
        chars: chars.split_whitespace().map(str::to_owned).collect(),
    };
    vec![
        g("Symbols", "€ £ ¥ ° → ← ↑ ↓ ± × ÷ ≤ ≥ ≠ ≈ ∞ √ π µ Ω"),
        g("German", "ä ö ü ß Ä Ö Ü"),
        g(
            "Czech",
            "č ř š ž ě ý á í é ó ů ú ň ť ď Č Ř Š Ž Ě Ý Á Í É Ó Ů Ú Ň Ť Ď",
        ),
        g("Typography", "„ “ ” ‚ ‘ ’ « » ‹ › – — … • · § © ® ™ ¶ † ‰"),
    ]
}

/// May this character go into the compose buffer? Any printable character (no controls, no format characters).
pub fn acceptable(c: char) -> bool {
    !c.is_control()
        && !matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
}

#[derive(Default)]
pub struct CharsService {
    buf: Mutex<String>,
}

impl CharsService {
    pub fn insert(&self, c: char) -> Option<String> {
        if !acceptable(c) {
            return None;
        }
        let mut b = self.buf.lock().unwrap();
        if b.chars().count() >= MAX_BUFFER {
            return None;
        }
        b.push(c);
        Some(b.clone())
    }

    pub fn text(&self) -> String {
        self.buf.lock().unwrap().clone()
    }

    pub fn backspace(&self) -> String {
        let mut b = self.buf.lock().unwrap();
        b.pop();
        b.clone()
    }

    pub fn clear(&self) -> String {
        let mut b = self.buf.lock().unwrap();
        b.clear();
        String::new()
    }

    pub fn emit_state(&self, st: &ServiceState) {
        st.bus.emit(Event::SpecialChars(table()));
        st.bus.emit(Event::CharBuffer(self.text()));
    }
}

pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    let mut rx = st.bus.subscribe_commands();
    rt.spawn(async move {
        loop {
            match rx.recv().await {
                Ok(Command::InsertChar(c)) => {
                    if let Some(t) = st.tools.chars.insert(c) {
                        st.bus.emit(Event::CharBuffer(t));
                    }
                }
                Ok(Command::CharsAction { action }) => {
                    let text = st.tools.chars.text();
                    match action.as_str() {
                        "backspace" => st.bus.emit(Event::CharBuffer(st.tools.chars.backspace())),
                        "clear" => st.bus.emit(Event::CharBuffer(st.tools.chars.clear())),
                        "copy" if !text.is_empty() => match st.daily.drops.add("chars", &text) {
                            Ok(_) => st.bus.emit(Event::Toast("Copied to the drop list".into())),
                            Err(e) => st.bus.emit(Event::Toast(format!("Copy failed: {e}"))),
                        },
                        "pc" if !text.is_empty() => {
                            match crate::services::link::hub().map(|h| h.send_chat(&text)) {
                                Some(Ok(())) => st.bus.emit(Event::Toast("Sent to the PC".into())),
                                Some(Err(e)) => st.bus.emit(Event::Toast(e)),
                                None => st.bus.emit(Event::Toast("PC link is off".into())),
                            }
                        }
                        _ => {}
                    }
                }
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_has_the_required_characters_without_duplicates() {
        let t = table();
        let all: Vec<&String> = t.iter().flat_map(|g| g.chars.iter()).collect();
        for want in [
            "€", "°", "→", "←", "↑", "↓", "±", "×", "÷", "≤", "≥", "≠", "≈", "∞", "√", "π", "µ",
            "Ω", "ä", "ö", "ü", "ß", "Ä", "Ö", "Ü", "č", "ř", "š", "ž", "ě", "ý", "á", "í", "é",
            "ů", "ú", "ň", "ť", "ď", "Č", "Ď", "„", "“", "–", "—",
        ] {
            assert!(all.iter().any(|c| c.as_str() == want), "missing {want}");
        }
        let mut seen = std::collections::HashSet::new();
        assert!(all
            .iter()
            .all(|c| c.chars().count() == 1 && seen.insert(c.as_str())));
        assert!(t.iter().all(|g| !g.name.is_empty()));
    }

    #[test]
    fn buffer_takes_printable_characters_only() {
        let s = CharsService::default();
        assert_eq!(s.insert('€').as_deref(), Some("€"));
        assert_eq!(s.insert('ä').as_deref(), Some("€ä"));
        assert!(
            s.insert('\n').is_none()
                && s.insert('\u{202e}').is_none()
                && s.insert('\u{0}').is_none()
        );
        assert_eq!(s.backspace(), "€");
        assert_eq!(s.clear(), "");
        for _ in 0..MAX_BUFFER {
            s.insert('x');
        }
        assert!(s.insert('y').is_none());
        assert_eq!(s.text().chars().count(), MAX_BUFFER);
    }
}
