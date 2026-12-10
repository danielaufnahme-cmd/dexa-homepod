//! HomePod side of the `dexa_link` protocol (the PC companion talks to this).
//!
//! * `GET  /api/status`       `HomepodStatus`, when the request carries `X-Dexa-Token`
//! * `POST /api/link/event`   one `Frame<ToHomepod>`
//! * `GET  /api/link/stream`  long-lived NDJSON of `Frame<ToPc>`, a ping every 15 s
//!
//! Every one of these needs the pairing token (`DEXA_LINK_TOKEN` in secrets.toml) in the
//! `X-Dexa-Token` header, compared in constant time. No token configured = the link is off and
//! every call answers 403. The PC never listens: anything for the PC is queued to its stream, and
//! dropped with a clear error when no PC is connected.
//!
//! The older request/response client for a PC web service lives in `dexa_link.rs` and is kept.

use std::collections::HashSet;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use dexa_link::{
    cap_clipboard, decode_line, decode_png, encode_line, valid_open_url, DropKind, Frame,
    HomepodStatus, NowPlaying, ToHomepod, ToPc, MAX_TEXT_BYTES, PROTOCOL_VERSION, TOKEN_HEADER,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc;

use crate::bus::{Bus, Command, Event};
use crate::services::web_panel::{respond_json, Request};
use crate::services::ServiceState;

const KEEP_ENTRIES: usize = 20;
const KEEP_SCREENSHOTS: usize = 20;
const PING_EVERY: Duration = Duration::from_secs(15);

/// Compare two byte strings without stopping at the first difference.
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    let mut diff = (a.len() ^ b.len()) as u64;
    for i in 0..a.len().max(b.len()) {
        diff |= u64::from(a.get(i).copied().unwrap_or(0) ^ b.get(i).copied().unwrap_or(0));
    }
    diff == 0
}

/// Is `presented` the configured pairing token? No (or empty) configured token = never.
pub fn token_ok(configured: Option<&str>, presented: Option<&str>) -> bool {
    match (configured, presented) {
        (Some(c), Some(p)) if !c.is_empty() => ct_eq(c.as_bytes(), p.trim().as_bytes()),
        _ => false,
    }
}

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

struct StreamSlot {
    id: u64,
    tx: mpsc::UnboundedSender<ToPc>,
    peer: Option<IpAddr>,
}

#[derive(Default)]
struct Inner {
    stream: Option<StreamSlot>,
    clipboard: Vec<String>,
    drops: Vec<DropEntry>,
    telemetry: Option<Telemetry>,
    pending_screens: HashSet<u64>,
    last_screenshot: Option<String>,
    pc_version: Option<String>,
    mic_in_use: bool,
}

pub struct LinkHub {
    bus: Bus,
    data_dir: PathBuf,
    token: Option<String>,
    inner: Mutex<Inner>,
    next_id: AtomicU64,
}

static HUB: OnceLock<Arc<LinkHub>> = OnceLock::new();

/// The running link hub (None before `spawn`).
pub fn hub() -> Option<Arc<LinkHub>> {
    HUB.get().cloned()
}

fn now_text() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

/// Names the PC may be asked to run: letters, digits and `_ - .`, never a command line.
pub fn valid_macro_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

fn valid_output(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':'))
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

    fn open_stream(&self, peer: Option<IpAddr>) -> (u64, mpsc::UnboundedReceiver<ToPc>) {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::unbounded_channel();
        // A new stream replaces the old one: dropping the old sender ends the old loop.
        self.inner.lock().unwrap().stream = Some(StreamSlot { id, tx, peer });
        tracing::info!("link: PC stream opened");
        (id, rx)
    }

    fn close_stream(&self, id: u64) {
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

    fn request_id(&self) -> u64 {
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

    fn toast(&self, text: String) {
        self.bus.emit(Event::Toast(text));
    }

    fn notify(&self, title: &str, text: &str) {
        self.bus.emit(Event::Notification {
            kind: "pc".into(),
            title: title.to_owned(),
            text: text.to_owned(),
        });
    }

    // ---------------------------------------------------------- incoming

    /// Act on one frame the PC posted.
    pub fn handle_frame(&self, msg: ToHomepod) {
        match msg {
            ToHomepod::Hello { version } => {
                tracing::info!("link: PC companion {version} says hello");
                self.inner.lock().unwrap().pc_version = Some(version);
                self.toast("PC connected".into());
            }
            ToHomepod::Telemetry {
                cpu_temp_c,
                gpu_temp_c,
                ram_used_mb,
                ram_total_mb,
                vram_used_mb,
                vram_total_mb,
                ..
            } => {
                self.inner.lock().unwrap().telemetry = Some(Telemetry {
                    cpu_temp_c,
                    gpu_temp_c,
                    ram_used_mb,
                    ram_total_mb,
                    vram_used_mb,
                    vram_total_mb,
                });
                self.bus.emit(Event::PcTelemetry {
                    cpu_temp_c,
                    gpu_temp_c,
                    ram_used_mb,
                    ram_total_mb,
                    vram_used_mb,
                    vram_total_mb,
                    online: true,
                });
            }
            ToHomepod::JobDone {
                command,
                exit_code,
                duration_ms,
            } => {
                let name: String = command.chars().take(60).collect();
                let text = format!(
                    "{name} {} after {}",
                    if exit_code == 0 {
                        "finished".to_owned()
                    } else {
                        format!("failed (exit {exit_code})")
                    },
                    fmt_duration(duration_ms)
                );
                self.bus.emit(Event::PcJobDone {
                    command,
                    exit_code,
                    duration_ms,
                });
                self.notify("PC job done", &text);
                self.toast(format!("PC: {text}"));
            }
            ToHomepod::Chat { text } => {
                let text: String = text.chars().take(MAX_TEXT_BYTES).collect();
                self.bus.emit(Event::PcChat { text: text.clone() });
                self.notify("From your PC", &text);
                self.toast(format!("PC: {}", text.chars().take(80).collect::<String>()));
            }
            ToHomepod::Drop { kind, content } => {
                let kind = match kind {
                    DropKind::Link => "link",
                    DropKind::Text => "text",
                    DropKind::File => "file",
                };
                let content: String = content.chars().take(MAX_TEXT_BYTES).collect();
                self.store_drop(DropEntry {
                    time: now_text(),
                    kind: kind.into(),
                    content: content.clone(),
                });
                self.bus.emit(Event::PcDrop {
                    kind: kind.into(),
                    content: content.clone(),
                });
                self.notify(&format!("Drop box ({kind})"), &content);
            }
            ToHomepod::Clipboard { entries } => {
                let list: Vec<String> =
                    cap_clipboard(entries).into_iter().map(|e| e.text).collect();
                self.inner.lock().unwrap().clipboard = list;
            }
            ToHomepod::MacroResult { id, ok, message } => {
                self.toast(format!("PC macro {id}: {}", result_text(ok, &message)));
            }
            ToHomepod::RestartResult { ok, message } => {
                self.toast(format!("PC restart: {}", result_text(ok, &message)));
            }
            ToHomepod::ControlResult { what, ok, message } => {
                self.toast(format!("PC {what}: {}", result_text(ok, &message)));
            }
            ToHomepod::ScreenshotReply {
                request_id,
                ok,
                png_base64,
                error,
            } => {
                let pending = self
                    .inner
                    .lock()
                    .unwrap()
                    .pending_screens
                    .remove(&request_id);
                if !pending {
                    tracing::warn!(
                        "link: screenshot reply {request_id} was not asked for; dropped"
                    );
                    return;
                }
                if !ok {
                    self.toast(format!(
                        "PC screenshot failed: {}",
                        error
                            .unwrap_or_default()
                            .chars()
                            .take(80)
                            .collect::<String>()
                    ));
                    return;
                }
                match png_base64.as_deref().map(decode_png) {
                    Some(Ok(png)) if png.starts_with(b"\x89PNG\r\n\x1a\n") => {
                        match self.save_screenshot(request_id, &png) {
                            Ok(path) => {
                                self.inner.lock().unwrap().last_screenshot = Some(path.clone());
                                self.bus.emit(Event::PcScreenshot { path });
                                self.toast("PC screenshot saved".into());
                            }
                            Err(e) => tracing::warn!("link: could not save screenshot: {e}"),
                        }
                    }
                    _ => self.toast("PC screenshot was not a valid picture".into()),
                }
            }
            ToHomepod::MicInUse { active } => {
                let changed =
                    std::mem::replace(&mut self.inner.lock().unwrap().mic_in_use, active) != active;
                if changed {
                    self.bus.send(Command::PcMicInUse { active });
                }
            }
            ToHomepod::GitSyncResult { repos, .. } => {
                let behind = repos.iter().filter(|r| r.behind > 0).count();
                let dirty = repos.iter().filter(|r| r.dirty > 0).count();
                let failed = repos.iter().filter(|r| r.error.is_some()).count();
                self.toast(format!(
                    "Git sync: {} repos, {behind} behind, {dirty} dirty, {failed} errors",
                    repos.len()
                ));
            }
        }
    }

    fn store_drop(&self, entry: DropEntry) {
        let mut g = self.inner.lock().unwrap();
        g.drops.insert(0, entry);
        g.drops.truncate(KEEP_ENTRIES);
        let dir = self.data_dir.join("state");
        let _ = std::fs::create_dir_all(&dir);
        if let Ok(text) = serde_json::to_string_pretty(&g.drops) {
            let _ = std::fs::write(dir.join("drops.json"), text);
        }
    }

    fn save_screenshot(&self, request_id: u64, png: &[u8]) -> std::io::Result<String> {
        let dir = self.data_dir.join("pc_screens");
        std::fs::create_dir_all(&dir)?;
        let file = dir.join(format!(
            "pc-{}-{request_id}.png",
            chrono::Utc::now().timestamp()
        ));
        std::fs::write(&file, png)?;
        // Keep the newest few; the names sort by time.
        let mut all: Vec<PathBuf> = std::fs::read_dir(&dir)?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                p.extension().is_some_and(|x| x == "png")
                    && p.file_name()
                        .is_some_and(|n| n.to_string_lossy().starts_with("pc-"))
            })
            .collect();
        all.sort();
        let extra = all.len().saturating_sub(KEEP_SCREENSHOTS);
        for old in &all[..extra] {
            let _ = std::fs::remove_file(old);
        }
        Ok(file.to_string_lossy().into_owned())
    }
}

fn result_text(ok: bool, message: &str) -> String {
    let m: String = message.chars().take(80).collect();
    match (ok, m.is_empty()) {
        (true, true) => "done".into(),
        (true, false) => m,
        (false, true) => "failed".into(),
        (false, false) => format!("failed: {m}"),
    }
}

fn fmt_duration(ms: u64) -> String {
    let s = ms / 1000;
    if s >= 3600 {
        format!("{}h {}m", s / 3600, s % 3600 / 60)
    } else if s >= 60 {
        format!("{}m {}s", s / 60, s % 60)
    } else {
        format!("{s}s")
    }
}

// ------------------------------------------------------------------- HTTP

/// Is this one of the PC companion link requests (the ones that carry the pairing token)?
fn is_link_request(req: &Request) -> bool {
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/api/link/stream") | ("POST", "/api/link/event") => true,
        // The panel's own status call has no token header and keeps its old answer.
        ("GET", "/api/status") => req.header("x-dexa-token").is_some(),
        _ => false,
    }
}

/// A PC link request that presents the valid `X-Dexa-Token`. The web server's source-address check lets exactly
/// these through from any address: the token is their own protection. No token configured = never true.
pub(super) fn token_authorized(req: &Request) -> bool {
    is_link_request(req) && hub().is_some_and(|h| h.authorized(req.header("x-dexa-token")))
}

/// Called by the web server before its own routes. Returns true when it answered the request.
pub(super) async fn early(
    req: &Request,
    stream: &mut TcpStream,
    st: &Arc<ServiceState>,
) -> anyhow::Result<bool> {
    let token = req.header("x-dexa-token");
    if !is_link_request(req) {
        return Ok(false);
    }
    let Some(hub) = hub().filter(|h| h.authorized(token)) else {
        tracing::warn!(
            "link: {} {} refused (missing, wrong or unconfigured token)",
            req.method,
            req.path
        );
        respond_json(
            stream,
            "403 Forbidden",
            &json!({"error": format!("forbidden: send the {TOKEN_HEADER} pairing token")}),
        )
        .await?;
        return Ok(true);
    };
    match req.path.as_str() {
        "/api/status" => {
            let power = st.power.snapshot();
            let now_playing = st.music.current_track_and_lyrics().0.map(|t| NowPlaying {
                title: t.title,
                artist: Some(t.artist).filter(|a| !a.is_empty()),
                playing: true,
            });
            let status = HomepodStatus {
                protocol: PROTOCOL_VERSION,
                name: Some("Dexa HomePod".into()),
                version: Some(env!("CARGO_PKG_VERSION").into()),
                battery_percent: power
                    .available
                    .then(|| power.percent.round().clamp(0.0, 100.0) as u8),
                charging: power.available.then_some(power.charging),
                now_playing,
            };
            respond_json(stream, "200 OK", &serde_json::to_value(status)?).await?;
        }
        "/api/link/event" => match std::str::from_utf8(&req.body)
            .map_err(|e| e.to_string())
            .and_then(|t| decode_line::<ToHomepod>(t).map_err(|e| e.to_string()))
        {
            Ok(frame) => {
                hub.handle_frame(frame.msg);
                crate::services::web_panel::respond(stream, "204 No Content", "text/plain", b"")
                    .await?;
            }
            Err(e) => respond_json(stream, "400 Bad Request", &json!({"error": e})).await?,
        },
        _ => serve_stream(&hub, stream).await?,
    }
    Ok(true)
}

async fn serve_stream(hub: &Arc<LinkHub>, stream: &mut TcpStream) -> anyhow::Result<()> {
    let peer = stream.peer_addr().ok().map(|a| a.ip());
    let (id, mut rx) = hub.open_stream(peer);
    let result = stream_loop(stream, &mut rx).await;
    hub.close_stream(id);
    result
}

async fn stream_loop(
    stream: &mut TcpStream,
    rx: &mut mpsc::UnboundedReceiver<ToPc>,
) -> anyhow::Result<()> {
    let (mut rd, mut wr) = stream.split();
    wr.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n").await?;
    let mut tick = tokio::time::interval(PING_EVERY);
    let mut sink = [0u8; 256];
    loop {
        let msg = tokio::select! {
            _ = tick.tick() => ToPc::Ping,
            m = rx.recv() => match m { Some(m) => m, None => return Ok(()) },
            n = rd.read(&mut sink) => { if n? == 0 { return Ok(()) } else { continue } }
        };
        let line = encode_line(&Frame::new(msg)).map_err(|e| anyhow::anyhow!("{e}"))?;
        wr.write_all(line.as_bytes()).await?;
        wr.write_all(b"\n").await?;
        wr.flush().await?;
    }
}

// -------------------------------------------------------------- Wake-on-LAN

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct LinkConfig {
    /// MAC address of the PC for `/pc-on` (Wake-on-LAN).
    pub pc_mac: String,
    /// Where the magic packet goes; default `255.255.255.255:9`.
    pub wol_broadcast: String,
}

pub fn parse_mac(s: &str) -> Option<[u8; 6]> {
    let parts: Vec<&str> = s.trim().split([':', '-']).collect();
    if parts.len() != 6 {
        return None;
    }
    let mut mac = [0u8; 6];
    for (b, p) in mac.iter_mut().zip(parts) {
        if p.len() != 2 {
            return None;
        }
        *b = u8::from_str_radix(p, 16).ok()?;
    }
    Some(mac)
}

/// The Wake-on-LAN packet: 6 x 0xFF, then the MAC 16 times.
pub fn magic_packet(mac: [u8; 6]) -> [u8; 102] {
    let mut p = [0xFFu8; 102];
    for i in 0..16 {
        p[6 + i * 6..12 + i * 6].copy_from_slice(&mac);
    }
    p
}

/// Wake the PC (`/pc-on`). Needs `[link] pc_mac`.
pub async fn wake_pc(config: &crate::config::Config) -> anyhow::Result<String> {
    let cfg: LinkConfig = config.section("link");
    let mac = parse_mac(&cfg.pc_mac)
        .ok_or_else(|| anyhow::anyhow!("[link] pc_mac is not set (like AA:BB:CC:DD:EE:FF)"))?;
    let target = if cfg.wol_broadcast.trim().is_empty() {
        "255.255.255.255:9"
    } else {
        cfg.wol_broadcast.trim()
    };
    let sock = tokio::net::UdpSocket::bind("0.0.0.0:0").await?;
    sock.set_broadcast(true)?;
    sock.send_to(&magic_packet(mac), target).await?;
    Ok("Wake-on-LAN packet sent. The PC needs a moment to start.".into())
}

// ------------------------------------------------------- privacy lock and later queue

/// Err while the privacy lock keeps `area` closed (always Ok when no PIN is set).
fn lock_open(area: crate::services::lock::Area) -> Result<(), String> {
    if crate::services::lock::allowed(area) {
        Ok(())
    } else {
        Err("The privacy lock is closed. Unlock Dexa first.".into())
    }
}

/// Macros that still run while the privacy lock is closed: locking the PC screen only protects.
pub fn macro_needs_unlock(id: &str) -> bool {
    id != "lock"
}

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

pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    let token = st.config.secret("DEXA_LINK_TOKEN");
    let hub = Arc::new(LinkHub::new(st.bus.clone(), &st.data_dir, token));
    if HUB.set(hub.clone()).is_err() {
        return;
    }
    if !hub.enabled() {
        tracing::info!("link: PC link disabled (DEXA_LINK_TOKEN not set)");
        return;
    }
    tracing::info!("link: PC link enabled (endpoints on the web port, token required)");
    let mut cmds = st.bus.subscribe_commands();
    let mut events = st.bus.subscribe();
    let bus = st.bus.clone();
    let h = hub.clone();
    rt.spawn(async move {
        let mut was_connected = false;
        let mut poll = tokio::time::interval(Duration::from_secs(2));
        loop {
            tokio::select! {
                // The PC just connected: hand over what was queued with #later / #desktop.
                _ = poll.tick() => {
                    let now = h.connected();
                    if now && !was_connected {
                        match flush_later() {
                            Ok((sent, _)) if sent > 0 => bus.emit(Event::Toast(format!("Sent {sent} queued item(s) to your PC"))),
                            Ok(_) | Err(_) => {}
                        }
                    }
                    was_connected = now;
                }
                c = cmds.recv() => match c {
                    // The macro and restart senders check the privacy lock themselves (`send_macro`, `send_restart`).
                    Ok(Command::PcMacro { id }) => if let Err(e) = h.send_macro(&id) { bus.emit(Event::Toast(format!("PC macro not sent: {e}"))) },
                    Ok(Command::PcRestart) => if let Err(e) = h.send_restart() { bus.emit(Event::Toast(format!("PC restart not sent: {e}"))) },
                    Ok(Command::LaterFlush) => match flush_later() {
                        Ok((0, _)) => bus.emit(Event::Toast("Nothing queued for the PC".into())),
                        Ok((n, _)) => bus.emit(Event::Toast(format!("Sent {n} queued item(s) to your PC"))),
                        Err(e) => bus.emit(Event::Toast(format!("Queue not sent: {e}"))),
                    },
                    Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(_) => break,
                },
                e = events.recv() => match e {
                    Ok(Event::PcWheel { delta }) => { let _ = h.send(ToPc::Wheel { delta }); }
                    Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(_) => break,
                },
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use dexa_link::{ClipEntry, RepoSync};

    fn hub_in(name: &str, token: Option<&str>) -> (LinkHub, PathBuf) {
        let dir = std::env::temp_dir().join(format!("homepot-link-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        (
            LinkHub::new(Bus::new(), &dir, token.map(str::to_owned)),
            dir,
        )
    }

    #[test]
    fn token_check_is_strict() {
        assert!(token_ok(Some("s3cret"), Some("s3cret")));
        assert!(token_ok(Some("s3cret"), Some(" s3cret ")));
        assert!(!token_ok(Some("s3cret"), Some("s3cres")));
        assert!(!token_ok(Some("s3cret"), Some("s3cret2")));
        assert!(!token_ok(Some("s3cret"), None));
        assert!(!token_ok(None, Some("anything")));
        assert!(!token_ok(Some(""), Some("")));
        assert!(ct_eq(b"abc", b"abc") && !ct_eq(b"abc", b"abd") && !ct_eq(b"abc", b"ab"));
    }

    #[test]
    fn no_token_means_link_off() {
        let (h, _) = hub_in("off", None);
        assert!(!h.enabled());
        assert!(!h.authorized(Some("x")));
        assert!(h.send(ToPc::Ping).unwrap_err().contains("off"));
    }

    #[test]
    fn telemetry_and_job_frames_become_events() {
        let (h, _) = hub_in("tel", Some("t"));
        let mut rx = h.bus.subscribe();
        h.handle_frame(ToHomepod::Telemetry {
            cpu_temp_c: Some(55.5),
            gpu_temp_c: None,
            ram_used_mb: 1000,
            ram_total_mb: 16000,
            load: [1.5, 1.0, 0.5],
            vram_used_mb: 2048,
            vram_total_mb: 8192,
        });
        assert_eq!(
            rx.try_recv().unwrap(),
            Event::PcTelemetry {
                cpu_temp_c: Some(55.5),
                gpu_temp_c: None,
                ram_used_mb: 1000,
                ram_total_mb: 16000,
                vram_used_mb: 2048,
                vram_total_mb: 8192,
                online: true
            }
        );
        assert_eq!(h.telemetry().unwrap().ram_total_mb, 16000);
        h.handle_frame(ToHomepod::JobDone {
            command: "make".into(),
            exit_code: 2,
            duration_ms: 125_000,
        });
        assert!(matches!(
            rx.try_recv().unwrap(),
            Event::PcJobDone { exit_code: 2, .. }
        ));
        match rx.try_recv().unwrap() {
            Event::Notification { text, .. } => assert!(
                text.contains("failed (exit 2)") && text.contains("2m 5s"),
                "{text}"
            ),
            e => panic!("{e:?}"),
        }
        assert!(matches!(rx.try_recv().unwrap(), Event::Toast(_)));
    }

    #[test]
    fn drops_are_kept_to_twenty_and_survive_restart() {
        let (h, dir) = hub_in("drop", Some("t"));
        for i in 0..25 {
            h.handle_frame(ToHomepod::Drop {
                kind: DropKind::Link,
                content: format!("https://x/{i}"),
            });
        }
        assert_eq!(h.drops().len(), 20);
        assert_eq!(h.drops()[0].content, "https://x/24");
        let again = LinkHub::new(Bus::new(), &dir, Some("t".into()));
        assert_eq!(again.drops().len(), 20);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn clipboard_is_capped_and_filtered() {
        let (h, _) = hub_in("clip", Some("t"));
        let mut entries: Vec<ClipEntry> = (0..30)
            .map(|i| ClipEntry {
                text: format!("e{i}"),
            })
            .collect();
        entries.insert(0, ClipEntry { text: "   ".into() });
        h.handle_frame(ToHomepod::Clipboard { entries });
        let c = h.clipboard();
        assert_eq!(c.len(), 20);
        assert_eq!(c[0], "e0");
    }

    #[test]
    fn screenshot_must_have_been_asked_for_and_be_a_png() {
        let (h, dir) = hub_in("shot", Some("t"));
        let (_, mut stream_rx) = h.open_stream(None);
        let png = b"\x89PNG\r\n\x1a\nrest".to_vec();
        let b64 = dexa_link::encode_png(&png).unwrap();
        // Unsolicited: dropped.
        h.handle_frame(ToHomepod::ScreenshotReply {
            request_id: 999,
            ok: true,
            png_base64: Some(b64.clone()),
            error: None,
        });
        assert!(!dir.join("pc_screens").exists());
        // Asked for: saved.
        let id = h.request_screenshot().unwrap();
        assert_eq!(
            stream_rx.try_recv().unwrap(),
            ToPc::Screenshot { request_id: id }
        );
        h.handle_frame(ToHomepod::ScreenshotReply {
            request_id: id,
            ok: true,
            png_base64: Some(b64),
            error: None,
        });
        let saved = std::fs::read_dir(dir.join("pc_screens")).unwrap().count();
        assert_eq!(saved, 1);
        // Not a picture: refused even when asked for.
        let id2 = h.request_screenshot().unwrap();
        h.handle_frame(ToHomepod::ScreenshotReply {
            request_id: id2,
            ok: true,
            png_base64: Some(dexa_link::encode_png(b"<html>").unwrap()),
            error: None,
        });
        assert_eq!(
            std::fs::read_dir(dir.join("pc_screens")).unwrap().count(),
            1
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn outgoing_frames_need_a_connected_pc_and_valid_input() {
        let (h, _) = hub_in("out", Some("t"));
        assert_eq!(h.send_chat("hi").unwrap_err(), "PC is not connected");
        let (id, mut rx) = h.open_stream(Some("10.55.0.2".parse().unwrap()));
        assert!(h.peer_on_usb());
        h.send_macro("lock-screen").unwrap();
        assert!(h.send_macro("rm -rf /").is_err());
        assert!(h.send_macro("").is_err());
        assert!(h.send_brightness("DP-1", 101).is_err());
        h.send_brightness("DP-1", 40).unwrap();
        h.send_night_light(true, None).unwrap();
        assert!(h.send_chat("   ").is_err());
        assert_eq!(
            rx.try_recv().unwrap(),
            ToPc::Macro {
                id: "lock-screen".into()
            }
        );
        assert_eq!(
            rx.try_recv().unwrap(),
            ToPc::Brightness {
                output: "DP-1".into(),
                percent: 40
            }
        );
        assert_eq!(
            rx.try_recv().unwrap(),
            ToPc::NightLight {
                on: true,
                temperature: 4500
            }
        );
        // A new stream replaces the old one; closing the old id leaves the new one alone.
        let (id2, _rx2) = h.open_stream(None);
        h.close_stream(id);
        assert!(h.connected());
        h.close_stream(id2);
        assert!(!h.connected());
    }

    #[test]
    fn mic_frames_become_commands_once_per_change() {
        let (h, _) = hub_in("mic", Some("t"));
        let mut rx = h.bus.subscribe_commands();
        h.handle_frame(ToHomepod::MicInUse { active: true });
        h.handle_frame(ToHomepod::MicInUse { active: true });
        assert_eq!(rx.try_recv().unwrap(), Command::PcMicInUse { active: true });
        assert!(rx.try_recv().is_err(), "no repeat");
        assert_eq!(h.state_json()["mic_in_use"], true);
        // A dropped stream releases the sign.
        let (id, _s) = h.open_stream(None);
        h.close_stream(id);
        assert_eq!(
            rx.try_recv().unwrap(),
            Command::PcMicInUse { active: false }
        );
        assert_eq!(h.state_json()["mic_in_use"], false);
    }

    #[test]
    fn clipboard_and_url_frames_are_validated() {
        let (h, _) = hub_in("cu", Some("t"));
        let (_id, mut rx) = h.open_stream(None);
        h.send_set_clipboard("hello").unwrap();
        assert!(h.send_set_clipboard("").is_err());
        h.send_open_url(" https://example.org/a ").unwrap();
        for bad in [
            "file:///etc/passwd",
            "javascript:x",
            "-oFoo",
            "https://a b",
            "ftp://x",
        ] {
            assert!(h.send_open_url(bad).is_err(), "{bad}");
        }
        assert_eq!(
            rx.try_recv().unwrap(),
            ToPc::SetClipboard {
                text: "hello".into()
            }
        );
        assert_eq!(
            rx.try_recv().unwrap(),
            ToPc::OpenUrl {
                url: "https://example.org/a".into()
            }
        );
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn later_items_become_open_or_chat() {
        use crate::services::matrix::LaterItem;
        let item = |id, text: &str| LaterItem {
            id,
            time: String::new(),
            text: text.into(),
        };
        let plan = plan_later(&[
            item(1, "read https://example.org/a, later"),
            item(2, "buy milk"),
            item(3, "see ftp://x and file:///etc/passwd"),
        ]);
        assert_eq!(
            plan[0],
            (1, LaterAction::Open("https://example.org/a".into()))
        );
        assert_eq!(plan[1], (2, LaterAction::Chat("buy milk".into())));
        assert_eq!(
            plan[2].1,
            LaterAction::Chat("see ftp://x and file:///etc/passwd".into())
        );
        assert_eq!(first_url("(http://a.b/c)"), Some("http://a.b/c".into()));
    }

    #[test]
    fn locked_macros_are_held_back_but_locking_the_pc_is_not() {
        assert!(!macro_needs_unlock("lock"));
        for id in ["restart", "audio_switch", "screenshot_to_qr", "my_macro"] {
            assert!(macro_needs_unlock(id), "{id}");
        }
    }

    #[test]
    fn wake_on_lan_packet() {
        assert_eq!(
            parse_mac("aa:BB:cc:00:11:22"),
            Some([0xaa, 0xbb, 0xcc, 0, 0x11, 0x22])
        );
        assert_eq!(
            parse_mac("aa-bb-cc-00-11-22"),
            Some([0xaa, 0xbb, 0xcc, 0, 0x11, 0x22])
        );
        for bad in [
            "",
            "aa:bb:cc:00:11",
            "aa:bb:cc:00:11:2",
            "aa:bb:cc:00:11:zz",
            "aabbcc001122",
        ] {
            assert_eq!(parse_mac(bad), None, "{bad:?}");
        }
        let p = magic_packet([1, 2, 3, 4, 5, 6]);
        assert_eq!(&p[..6], &[0xFF; 6]);
        assert_eq!(&p[6..12], &[1, 2, 3, 4, 5, 6]);
        assert_eq!(&p[96..], &[1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn frames_use_the_shared_protocol() {
        let line = r#"{"v":1,"msg":{"type":"chat","text":"hello"}}"#;
        assert_eq!(
            decode_line::<ToHomepod>(line).unwrap().msg,
            ToHomepod::Chat {
                text: "hello".into()
            }
        );
        assert!(
            decode_line::<ToHomepod>(r#"{"v":2,"msg":{"type":"hello","version":"1"}}"#).is_err()
        );
        assert!(decode_line::<ToHomepod>("nonsense").is_err());
        let git = ToHomepod::GitSyncResult {
            request_id: 1,
            repos: vec![RepoSync {
                path: "p".into(),
                branch: "b".into(),
                ahead: 0,
                behind: 2,
                dirty: 0,
                action: String::new(),
                error: None,
            }],
        };
        let (h, _) = hub_in("git", Some("t"));
        let mut rx = h.bus.subscribe();
        h.handle_frame(git);
        assert!(matches!(rx.try_recv().unwrap(), Event::Toast(t) if t.contains("1 behind")));
    }
}
