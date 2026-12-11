//! `LinkHub`: the connection state to the PC (stream slot, clipboard, drops, telemetry) and the senders.

use super::macros::{lock_open, macro_needs_unlock, valid_macro_id, valid_output};
use super::token::token_ok;
use crate::bus::{Bus, Command, Event};
use dexa_link::{valid_open_url, ToPc, MAX_TEXT_BYTES};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashSet;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use tokio::sync::mpsc;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DropEntry {
    pub time: String,
    pub kind: String,
    pub content: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Telemetry {
    pub cpu_temp_c: Option<f32>,
    pub gpu_temp_c: Option<f32>,
    pub ram_used_mb: u64,
    pub ram_total_mb: u64,
    pub vram_used_mb: u64,
    pub vram_total_mb: u64,
}

pub(super) struct StreamSlot {
    pub(super) id: u64,
    pub(super) tx: mpsc::UnboundedSender<ToPc>,
    pub(super) peer: Option<IpAddr>,
}

#[derive(Default)]
pub(super) struct Inner {
    pub(super) stream: Option<StreamSlot>,
    pub(super) clipboard: Vec<String>,
    pub(super) drops: Vec<DropEntry>,
    pub(super) telemetry: Option<Telemetry>,
    pub(super) pending_screens: HashSet<u64>,
    pub(super) last_screenshot: Option<String>,
    pub(super) pc_version: Option<String>,
    pub(super) mic_in_use: bool,
}

pub struct LinkHub {
    pub(super) bus: Bus,
    pub(super) data_dir: PathBuf,
    pub(super) token: Option<String>,
    pub(super) inner: Mutex<Inner>,
    pub(super) next_id: AtomicU64,
}

pub(super) static HUB: OnceLock<Arc<LinkHub>> = OnceLock::new();

/// The running link hub (None before `spawn`).
pub fn hub() -> Option<Arc<LinkHub>> {
    HUB.get().cloned()
}

pub(super) fn now_text() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

impl LinkHub {
    pub fn new(bus: Bus, data_dir: &Path, token: Option<String>) -> Self {
        let drops = std::fs::read_to_string(data_dir.join("state").join("drops.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        Self {
            bus,
            data_dir: data_dir.to_path_buf(),
            token: token.filter(|t| !t.trim().is_empty()),
            inner: Mutex::new(Inner {
                drops,
                ..Inner::default()
            }),
            next_id: AtomicU64::new(1),
        }
    }

    pub fn enabled(&self) -> bool {
        self.token.is_some()
    }

    pub fn authorized(&self, presented: Option<&str>) -> bool {
        token_ok(self.token.as_deref(), presented)
    }

    pub fn connected(&self) -> bool {
        self.inner
            .lock()
            .unwrap()
            .stream
            .as_ref()
            .is_some_and(|s| !s.tx.is_closed())
    }

    /// True when the connected PC sits on the USB-C gadget network (10.55.0.0/24).
    pub fn peer_on_usb(&self) -> bool {
        let g = self.inner.lock().unwrap();
        matches!(g.stream.as_ref().and_then(|s| s.peer), Some(IpAddr::V4(ip)) if ip.octets()[..3] == [10, 55, 0])
    }

    pub fn telemetry(&self) -> Option<Telemetry> {
        self.inner.lock().unwrap().telemetry.clone()
    }

    pub fn clipboard(&self) -> Vec<String> {
        self.inner.lock().unwrap().clipboard.clone()
    }

    pub fn drops(&self) -> Vec<DropEntry> {
        self.inner.lock().unwrap().drops.clone()
    }

    pub fn state_json(&self) -> serde_json::Value {
        let drops = self.drops();
        let g = self.inner.lock().unwrap();
        json!({
            "enabled": self.token.is_some(),
            "connected": g.stream.as_ref().is_some_and(|s| !s.tx.is_closed()),
            "pc_version": g.pc_version,
            "telemetry": g.telemetry,
            "clipboard_entries": g.clipboard.len(),
            "drops": drops,
            "last_screenshot": g.last_screenshot,
            "mic_in_use": g.mic_in_use,
        })
    }

    // ------------------------------------------------------------ stream

    pub(super) fn open_stream(&self, peer: Option<IpAddr>) -> (u64, mpsc::UnboundedReceiver<ToPc>) {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::unbounded_channel();
        // A new stream replaces the old one: dropping the old sender ends the old loop.
        self.inner.lock().unwrap().stream = Some(StreamSlot { id, tx, peer });
        tracing::info!("link: PC stream opened");
        (id, rx)
    }

    pub(super) fn close_stream(&self, id: u64) {
        let mut g = self.inner.lock().unwrap();
        if g.stream.as_ref().is_some_and(|s| s.id == id) {
            g.stream = None;
            g.telemetry = None;
            let was_in_use = std::mem::take(&mut g.mic_in_use);
            drop(g);
            if was_in_use {
                self.bus.send(Command::PcMicInUse { active: false });
            }
            tracing::info!("link: PC stream closed");
            self.bus.emit(Event::PcTelemetry {
                cpu_temp_c: None,
                gpu_temp_c: None,
                ram_used_mb: 0,
                ram_total_mb: 0,
                vram_used_mb: 0,
                vram_total_mb: 0,
                online: false,
            });
        }
    }

    /// Queue one frame for the PC. Err = nothing was queued (and why).
    pub fn send(&self, msg: ToPc) -> Result<(), String> {
        if !self.enabled() {
            return Err("PC link is off (no DEXA_LINK_TOKEN configured)".into());
        }
        let mut g = self.inner.lock().unwrap();
        match g.stream.as_ref() {
            Some(s) if s.tx.send(msg).is_ok() => Ok(()),
            Some(_) => {
                g.stream = None;
                Err("PC is not connected".into())
            }
            None => Err("PC is not connected".into()),
        }
    }

    pub(super) fn request_id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }

    pub fn send_chat(&self, text: &str) -> Result<(), String> {
        let text = text.trim();
        if text.is_empty() || text.len() > MAX_TEXT_BYTES {
            return Err(format!("Text must be 1 to {MAX_TEXT_BYTES} bytes"));
        }
        lock_open(crate::services::lock::Area::Macros)?;
        self.send(ToPc::Chat {
            text: text.to_owned(),
        })
    }

    pub fn send_macro(&self, id: &str) -> Result<(), String> {
        if !valid_macro_id(id) {
            return Err("Invalid macro id".into());
        }
        if macro_needs_unlock(id) {
            lock_open(crate::services::lock::Area::Macros)?;
        }
        self.send(ToPc::Macro { id: id.to_owned() })
    }

    pub fn send_restart(&self) -> Result<(), String> {
        lock_open(crate::services::lock::Area::Macros)?;
        self.send(ToPc::Restart)
    }

    pub fn send_brightness(&self, output: &str, percent: u8) -> Result<(), String> {
        if !valid_output(output) || percent > 100 {
            return Err("Invalid output or percent".into());
        }
        self.send(ToPc::Brightness {
            output: output.to_owned(),
            percent,
        })
    }

    pub fn send_night_light(&self, on: bool, temperature: Option<u32>) -> Result<(), String> {
        let temperature = temperature.unwrap_or(4500).clamp(1000, 10000);
        self.send(ToPc::NightLight { on, temperature })
    }

    /// Ask for a screenshot; only the answer to this request id will be accepted.
    pub fn request_screenshot(&self) -> Result<u64, String> {
        lock_open(crate::services::lock::Area::PcScreenshots)?;
        let id = self.request_id();
        self.inner.lock().unwrap().pending_screens.insert(id);
        match self.send(ToPc::Screenshot { request_id: id }) {
            Ok(()) => Ok(id),
            Err(e) => {
                self.inner.lock().unwrap().pending_screens.remove(&id);
                Err(e)
            }
        }
    }

    pub fn send_voice_note(&self, markdown: &str) -> Result<(), String> {
        if markdown.trim().is_empty() || markdown.len() > dexa_link::MAX_MARKDOWN_BYTES {
            return Err("Note is empty or too large".into());
        }
        lock_open(crate::services::lock::Area::Macros)?;
        self.send(ToPc::VoiceNote {
            markdown: markdown.to_owned(),
            created: chrono::Local::now().to_rfc3339(),
        })
    }

    /// Put text on the PC clipboard (the PC companion decides whether it accepts it).
    pub fn send_set_clipboard(&self, text: &str) -> Result<(), String> {
        if text.is_empty() || text.len() > dexa_link::MAX_CLIPBOARD_ENTRY_BYTES {
            return Err(format!(
                "Text must be 1 to {} bytes",
                dexa_link::MAX_CLIPBOARD_ENTRY_BYTES
            ));
        }
        lock_open(crate::services::lock::Area::Macros)?;
        self.send(ToPc::SetClipboard {
            text: text.to_owned(),
        })
    }

    /// Open a web link on the PC (http/https only; the PC shows a notification and may refuse).
    pub fn send_open_url(&self, url: &str) -> Result<(), String> {
        let url = url.trim();
        if !valid_open_url(url) {
            return Err("Only http and https links can be opened on the PC".into());
        }
        self.send(ToPc::OpenUrl {
            url: url.to_owned(),
        })
    }

    pub fn request_git_sync(&self) -> Result<u64, String> {
        lock_open(crate::services::lock::Area::Macros)?;
        let id = self.request_id();
        self.send(ToPc::GitSync { request_id: id }).map(|()| id)
    }

    pub(super) fn toast(&self, text: String) {
        self.bus.emit(Event::Toast(text));
    }

    pub(super) fn notify(&self, title: &str, text: &str) {
        self.bus.emit(Event::Notification {
            kind: "pc".into(),
            title: title.to_owned(),
            text: text.to_owned(),
        });
    }

    // ---------------------------------------------------------- incoming
}
