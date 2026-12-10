//! Clipboard and QR drop.
//!
//! * A link or text that arrives from the PC (`Event::PcDrop`) or the web panel (`POST /api/drop`) is kept
//!   (last 20, `state/qr_drops.json`) and shown as a big scannable QR code (`Event::QrDrop`).
//! * The PC's synced clipboard history (up to 20 entries) is mirrored as `Event::ClipboardHistory`;
//!   `Command::ClipboardSendBack { index }` puts one entry back on the PC clipboard through the link (`ToPc::SetClipboard`),
//!   `Command::QrFromClipboard { index }` shows one as a QR code.
//!
//! The PC companion runs `wl-copy` for it (switch `[clipboard] receive` on the PC); an older companion ignores the frame.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::bus::{Bus, Command, Event};
use crate::services::{link, ServiceState};

pub const MAX_DROPS: usize = 20;
/// What a QR code of reasonable size can carry.
pub const MAX_QR_CHARS: usize = 1200;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DropItem {
    pub id: u64,
    pub time: String,
    pub kind: String,
    pub text: String,
}

#[derive(Default, Serialize, Deserialize)]
struct Stored {
    next_id: u64,
    items: Vec<DropItem>,
}

pub struct DropStore {
    bus: Bus,
    dir: PathBuf,
    inner: Mutex<Stored>,
    last_clip: Mutex<Vec<String>>,
}

/// A black-on-white QR code PNG (8 px modules, 4 module quiet zone), in memory.
pub fn qr_png_bytes(payload: &str) -> Result<Vec<u8>> {
    let code = qrcode::QrCode::new(payload.as_bytes())
        .map_err(|e| anyhow::anyhow!("The text is too long for a QR code: {e}"))?;
    let n = code.width();
    let colors = code.to_colors();
    const SCALE: usize = 8;
    const QUIET: usize = 4;
    let side = ((n + 2 * QUIET) * SCALE) as u32;
    let mut img = image::GrayImage::from_pixel(side, side, image::Luma([255u8]));
    for (i, color) in colors.iter().enumerate() {
        if *color == qrcode::Color::Dark {
            let (mx, my) = (i % n + QUIET, i / n + QUIET);
            for dy in 0..SCALE {
                for dx in 0..SCALE {
                    img.put_pixel(
                        (mx * SCALE + dx) as u32,
                        (my * SCALE + dy) as u32,
                        image::Luma([0u8]),
                    );
                }
            }
        }
    }
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png)?;
    Ok(out.into_inner())
}

/// Write the QR PNG for `payload` to `path` and return the path as text.
pub fn write_qr(payload: &str, path: &Path) -> Result<String> {
    let bytes = qr_png_bytes(payload)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, bytes).with_context(|| format!("write {}", path.display()))?;
    Ok(path.to_string_lossy().into_owned())
}

/// Text that may go into a QR code: not empty, not too long, no control characters (except line breaks and tabs).
pub fn clean_text(raw: &str) -> Result<String> {
    let t = raw.trim();
    if t.is_empty() {
        bail!("There is nothing to show");
    }
    if t.chars().count() > MAX_QR_CHARS {
        bail!("That is too long for a QR code (more than {MAX_QR_CHARS} characters)");
    }
    if t.chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
    {
        bail!("The text contains control characters");
    }
    Ok(t.to_owned())
}

impl DropStore {
    pub fn new_in(bus: Bus, data_dir: &Path) -> Self {
        let dir = data_dir.join("state");
        let stored: Stored = std::fs::read_to_string(dir.join("qr_drops.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        Self {
            bus,
            dir,
            inner: Mutex::new(stored),
            last_clip: Mutex::new(Vec::new()),
        }
    }

    fn persist(&self, s: &Stored) {
        let _ = std::fs::create_dir_all(&self.dir);
        let tmp = self.dir.join("qr_drops.json.tmp");
        if let Ok(text) = serde_json::to_string_pretty(s) {
            if std::fs::write(&tmp, text).is_ok() {
                let _ = std::fs::rename(&tmp, self.dir.join("qr_drops.json"));
            }
        }
    }

    pub fn list(&self) -> Vec<DropItem> {
        self.inner.lock().unwrap().items.clone()
    }

    pub fn get(&self, id: u64) -> Option<DropItem> {
        self.inner
            .lock()
            .unwrap()
            .items
            .iter()
            .find(|d| d.id == id)
            .cloned()
    }

    /// Keep a drop (newest first, at most 20) and show it as a QR code.
    pub fn add(&self, kind: &str, text: &str) -> Result<DropItem> {
        let text = clean_text(text)?;
        qr_png_bytes(&text)?; // refuse what cannot be a QR code before it is stored
        let drop = {
            let mut g = self.inner.lock().unwrap();
            g.next_id = g.next_id.max(1);
            let id = g.next_id;
            g.next_id += 1;
            let d = DropItem {
                id,
                time: chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
                kind: kind.to_owned(),
                text,
            };
            g.items.insert(0, d.clone());
            g.items.truncate(MAX_DROPS);
            self.persist(&g);
            d
        };
        self.show(drop.id, &drop.text);
        Ok(drop)
    }

    /// Put `text` on the screen as a QR code (`id` 0 = not a stored drop).
    pub fn show(&self, id: u64, text: &str) {
        let path = self.dir.join("qr").join("drop.png");
        match write_qr(text, &path) {
            Ok(p) => {
                self.bus.emit(Event::WakeScreen);
                self.bus.emit(Event::QrDrop {
                    id,
                    text: text.to_owned(),
                    qr_png_path: p,
                });
            }
            Err(e) => self.bus.emit(Event::Toast(format!("QR code failed: {e}"))),
        }
    }

    pub fn set_clipboard(&self, entries: Vec<String>) {
        let entries: Vec<String> = entries
            .into_iter()
            .take(MAX_DROPS)
            .map(|e| e.chars().take(500).collect())
            .collect();
        let mut g = self.last_clip.lock().unwrap();
        if *g != entries {
            *g = entries.clone();
            drop(g);
            self.bus.emit(Event::ClipboardHistory(entries));
        }
    }

    pub fn clipboard(&self) -> Vec<String> {
        self.last_clip.lock().unwrap().clone()
    }

    pub fn emit_state(&self) {
        self.bus.emit(Event::ClipboardHistory(self.clipboard()));
    }
}

/// Send clipboard entry `index` back to the PC's clipboard (`ToPc::SetClipboard`). Err = why not.
pub fn send_back(index: usize) -> Result<(), String> {
    let hub = link::hub()
        .filter(|h| h.enabled())
        .ok_or("PC link is off")?;
    let text = hub
        .clipboard()
        .get(index)
        .cloned()
        .ok_or("That clipboard entry is gone")?;
    hub.send_set_clipboard(&text)
}

pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    // PC drops become QR codes.
    let mut ev = st.bus.subscribe();
    let st1 = st.clone();
    rt.spawn(async move {
        loop {
            match ev.recv().await {
                Ok(Event::PcDrop { kind, content }) if kind == "link" || kind == "text" => {
                    if let Err(e) = st1.daily.drops.add(&kind, &content) {
                        tracing::debug!("qr drop skipped: {e}");
                    }
                }
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
    // Commands from the screen.
    let mut cmds = st.bus.subscribe_commands();
    let st2 = st.clone();
    rt.spawn(async move {
        while let Ok(cmd) = cmds.recv().await {
            match cmd {
                Command::ClipboardSendBack { index } => match send_back(index) {
                    Ok(()) => st2.bus.emit(Event::Toast("Sent to your PC".into())),
                    Err(e) => st2.bus.emit(Event::Toast(format!("Not sent: {e}"))),
                },
                Command::QrFromClipboard { index } => {
                    match st2.daily.drops.clipboard().get(index) {
                        Some(t) => match clean_text(t) {
                            Ok(t) => st2.daily.drops.show(0, &t),
                            Err(e) => st2.bus.emit(Event::Toast(e.to_string())),
                        },
                        None => st2
                            .bus
                            .emit(Event::Toast("That clipboard entry is gone".into())),
                    }
                }
                _ => {}
            }
        }
    });
    // Mirror the PC clipboard.
    rt.spawn(async move {
        loop {
            if let Some(h) = link::hub() {
                st.daily.drops.set_clipboard(h.clipboard());
            }
            tokio::time::sleep(Duration::from_secs(3)).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("homepot-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn qr_png_is_a_valid_png_and_text_is_checked() {
        let png = qr_png_bytes("https://example.com/a?b=1").unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        assert!(clean_text("   ").is_err());
        assert!(clean_text("a\u{0}b").is_err());
        assert!(clean_text(&"x".repeat(MAX_QR_CHARS + 1)).is_err());
        assert_eq!(clean_text("  hi\nthere ").unwrap(), "hi\nthere");
    }

    #[test]
    fn the_last_twenty_drops_are_kept_and_survive_a_restart() {
        let dir = tmp("drops");
        let bus = Bus::new();
        let mut rx = bus.subscribe();
        let store = DropStore::new_in(bus.clone(), &dir);
        for i in 0..25 {
            store
                .add("link", &format!("https://example.com/{i}"))
                .unwrap();
        }
        let list = store.list();
        assert_eq!(list.len(), MAX_DROPS);
        assert_eq!(list[0].text, "https://example.com/24");
        assert!(store.get(list[0].id).is_some());
        let mut shown = 0;
        while let Ok(ev) = rx.try_recv() {
            if let Event::QrDrop { qr_png_path, .. } = ev {
                assert!(Path::new(&qr_png_path).is_file());
                shown += 1;
            }
        }
        assert_eq!(shown, 25);
        let again = DropStore::new_in(bus, &dir);
        assert_eq!(again.list().len(), MAX_DROPS);
        again.add("text", "next").unwrap();
        assert!(again.list()[0].id > list[0].id);
    }

    #[test]
    fn clipboard_history_is_capped_and_only_sent_on_change() {
        let bus = Bus::new();
        let mut rx = bus.subscribe();
        let store = DropStore::new_in(bus, &tmp("clip"));
        store.set_clipboard((0..30).map(|i| format!("e{i}")).collect());
        store.set_clipboard((0..30).map(|i| format!("e{i}")).collect());
        let mut n = 0;
        while let Ok(ev) = rx.try_recv() {
            if let Event::ClipboardHistory(v) = ev {
                assert_eq!(v.len(), 20);
                n += 1;
            }
        }
        assert_eq!(n, 1);
    }
}
