//! UI side of the Tools area (`ui/tools.slint` and friends), the privacy lock PIN pad and the settings cards for the
//! music library, offline AI, audio routing and playback speed. Fills the `Tools` global from the bus events, turns the
//! callbacks into commands and holds the small amount of state that is not on screen (the PIN digits, the terminal size,
//! the cinema navigation, the pending action behind a locked area).
//!
//! Every method works on the window only and returns an [`Out`] (commands to send, a toast to show), so the real UI
//! (`UiState`), the simulator and the tests share it: the real wiring sends the commands on the bus, the simulator
//! answers them with demo events, the tests read them from the bus.

use std::cell::RefCell;
use std::rc::Rc;

use slint::{Color, ComponentHandle, Model, ModelRc, SharedString, VecModel};

use super::{
    daily, pack, ActionUi, AlarmRowUi, CharGroupUi, CinemaRowUi, HealthRowUi, HealthStatUi, HitUi,
    HsClientUi, LanRowUi, MainWindow, MixStreamUi, Pack, PcOutUi, School, SelfRowUi, TermLineUi,
    TermRunUi, Tools, TunnelRowUi, UiState, UsbRowUi, WikiPackUi,
};
use crate::bus::{AlarmView, Command, Event};
use crate::services::tooltypes::{
    CinemaLibrary, CinemaPlayback, DbReading, ForwardSpec, HotspotView, MixerView, NetTestView,
    TermScreen, TunnelSpec, TunnelView, WikiHit, WikiPackView, DEFAULT_COLOR,
};

/// Terminal cell in logical px (Liberation Mono 11 px); must match `ui/term.slint`.
const CELL_W: f32 = 6.6;
const CELL_H: f32 = 13.0;
const KB_H: f32 = 126.0;
/// Longest text a field of the on-screen keyboard takes.
const MAX_FIELD: usize = 80;

/// What a UI call wants done outside the window.
#[derive(Default)]
pub struct Out {
    pub cmds: Vec<Command>,
    pub toast: Option<String>,
    /// `guard`: the area may open now.
    pub ok: bool,
}

impl Out {
    fn cmd(c: Command) -> Self {
        Self {
            cmds: vec![c],
            ..Self::default()
        }
    }
    fn push(&mut self, c: Command) -> &mut Self {
        self.cmds.push(c);
        self
    }
    fn toast(t: impl Into<String>) -> Self {
        Self {
            toast: Some(t.into()),
            ..Self::default()
        }
    }
    fn extend(&mut self, o: Out) {
        self.cmds.extend(o.cmds);
        if o.toast.is_some() {
            self.toast = o.toast;
        }
    }
}

/// What to do when the PIN pad unlocks.
#[derive(Debug, Clone, PartialEq)]
enum Pending {
    Tool(String),
    DeckTap(String),
    MeetingOpen(String),
    MeetingsTab,
    Chat,
}

pub fn area_label(area: &str) -> &'static str {
    match area {
        "terminal" => "Terminal",
        "tunnels" => "SSH Tunnels",
        "desktop" => "Desktop Mode",
        "meetings" => "Meetings",
        "macros" => "Stream Deck",
        "pc_screenshots" => "PC chat",
        "mixer" => "Mixer",
        "qr_scan" => "QR scan",
        "hotspot" => "Hotspot",
        "usb" => "USB drives",
        "packages" => "Parcels",
        _ => "",
    }
}

/// The tools of the System folder (`Tools.system-tiles`); back from one of them, opened from the folder, returns there.
pub const SYSTEM_TOOLS: [&str; 11] = [
    "net", "hotspot", "usb", "db", "wiki", "chars", "terminal", "tunnels", "desktop", "selftest",
    "health",
];

fn tool_area(tool: &str) -> Option<&'static str> {
    match tool {
        "terminal" => Some("terminal"),
        "tunnels" => Some("tunnels"),
        "desktop" => Some("desktop"),
        "mixer" => Some("mixer"),
        "qr" => Some("qr_scan"),
        "hotspot" => Some("hotspot"),
        "usb" => Some("usb"),
        _ => None,
    }
}

/// Everything the Tools screens remember between events.
#[derive(Default)]
pub struct ToolsUi {
    term_cols: u16,
    term_rows: u16,
    term_ctrl: bool,
    tunnels: Vec<TunnelView>,
    editing: TunnelSpec,
    cinema: CinemaLibrary,
    cin_show: Option<String>,
    cin_season: Option<u32>,
    pb_dur: f64,
    pb_state: String,
    wiki_packs: Vec<WikiPackView>,
    wiki_hits: Vec<WikiHit>,
    prev_anim: Option<bool>,
    // privacy lock
    locked: bool,
    areas: Vec<String>,
    lockout_until: u64,
    lockout_shown: bool,
    pin: String,
    awaiting: bool,
    pending: Option<Pending>,
    offline_text: String,
    alarms: Vec<AlarmView>,
}

/// Fill the self-test screen from the service's list.
fn apply_selftest(t: &Tools, v: &crate::services::selftest::SelfTestView) {
    use crate::services::selftest::Status;
    let rows: Vec<SelfRowUi> = v
        .items
        .iter()
        .map(|i| SelfRowUi {
            id: ss(&i.id),
            label: ss(&i.label),
            detail: ss(&i.detail),
            state: ss(match i.status {
                Status::Ok => "ok",
                Status::Failed | Status::Timeout => "failed",
                Status::Waiting => "waiting",
                Status::NotTested => "none",
                Status::Unavailable => "na",
            }),
            word: ss(i.status.word()),
            // The two parts started from a button: touch (opens the touch test) and the speaker tone.
            action: ss(match (i.kind.as_str(), i.status) {
                ("action", Status::NotTested) => {
                    if i.id == "touch" {
                        "Test"
                    } else {
                        "Play"
                    }
                }
                ("action", Status::Ok | Status::Failed | Status::Timeout) => "Again",
                _ => "",
            }),
        })
        .collect();
    t.set_selftest_rows(model(rows));
    t.set_selftest_summary(ss(&v.summary));
    t.set_selftest_running(v.running);
    // -80 dBFS (silence) .. -10 dBFS (loud) as 0..1.
    t.set_selftest_mic_level(
        v.mic_db
            .map_or(0.0, |db| ((db + 80.0) / 70.0).clamp(0.0, 1.0)),
    );
}

/// Fill the Health screen: the numbers and the list of problems.
fn apply_health(t: &Tools, v: &crate::services::health::HealthView) {
    t.set_health_rows(model(
        v.problems
            .iter()
            .map(|p| HealthRowUi {
                when: ss(&p.when),
                kind: ss(&p.kind),
                text: ss(&p.text),
            })
            .collect(),
    ));
    t.set_health_stats(model(
        v.numbers
            .iter()
            .map(|(a, b)| HealthStatUi {
                title: ss(a),
                value: ss(b),
            })
            .collect(),
    ));
    t.set_health_summary(ss(&v.summary));
}

/// A library folder for a header note: `~/Movies` under the home folder, `Movies` under the HomePot data
/// folder, else its last two parts (`…/media/Movies`).
pub fn short_dir(path: &str, home: &str) -> String {
    let p = path.trim_end_matches('/');
    let home = home.trim_end_matches('/');
    if !home.is_empty() {
        if p == home {
            return "~".into();
        }
        if let Some(rest) = p.strip_prefix(home).and_then(|r| r.strip_prefix('/')) {
            return format!("~/{rest}");
        }
    }
    if let Some(rest) = p.strip_prefix("/var/lib/homepot/") {
        return rest.into();
    }
    let parts: Vec<&str> = p.split('/').filter(|s| !s.is_empty()).collect();
    if parts.len() > 2 {
        format!("…/{}", parts[parts.len() - 2..].join("/"))
    } else {
        p.into()
    }
}

fn ss(s: impl AsRef<str>) -> SharedString {
    SharedString::from(s.as_ref())
}

fn model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(v))
}

/// "3.2 GB", "512 MB", "40 KB".
pub fn fmt_bytes(b: u64) -> String {
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let f = b as f64;
    if f >= GB {
        format!("{:.1} GB", f / GB)
    } else if f >= 1024.0 * 1024.0 {
        format!("{:.0} MB", f / (1024.0 * 1024.0))
    } else {
        format!("{:.0} KB", f / 1024.0)
    }
}

fn lockout_text(secs: u64) -> String {
    format!(
        "Too many tries. Try again in {}:{:02}",
        secs / 60,
        secs % 60
    )
}

/// Bytes for a key of the USB keyboard (`text` as Slint reports it). Arrow and editing keys are Slint's private-use
/// characters; Ctrl + letter gives the control code; Alt sends Escape first.
pub fn key_bytes(text: &str, ctrl: bool, alt: bool) -> Vec<u8> {
    use slint::platform::Key;
    let k = |key: Key| String::from(char::from(key));
    let seq: Option<&str> = if text == k(Key::UpArrow) {
        Some("\x1b[A")
    } else if text == k(Key::DownArrow) {
        Some("\x1b[B")
    } else if text == k(Key::RightArrow) {
        Some("\x1b[C")
    } else if text == k(Key::LeftArrow) {
        Some("\x1b[D")
    } else if text == k(Key::Home) {
        Some("\x1b[H")
    } else if text == k(Key::End) {
        Some("\x1b[F")
    } else if text == k(Key::PageUp) {
        Some("\x1b[5~")
    } else if text == k(Key::PageDown) {
        Some("\x1b[6~")
    } else if text == k(Key::Delete) {
        Some("\x1b[3~")
    } else if text == k(Key::Backspace) {
        Some("\x7f")
    } else if text == k(Key::Tab) {
        Some("\t")
    } else if text == k(Key::Return) {
        Some("\r")
    } else if text == k(Key::Escape) {
        Some("\x1b")
    } else {
        None
    };
    let mut out: Vec<u8> = Vec::new();
    if let Some(s) = seq {
        out.extend_from_slice(s.as_bytes());
    } else {
        let mut chars = text.chars();
        let (Some(c), None) = (chars.next(), chars.next()) else {
            return Vec::new();
        };
        // Other private-use characters are keys without a terminal meaning (F-keys, modifiers).
        if ('\u{f700}'..='\u{f8ff}').contains(&c) {
            return Vec::new();
        }
        if ctrl && c.is_ascii() && (c.is_ascii_alphabetic() || "@[\\]^_".contains(c)) {
            out.push((c.to_ascii_uppercase() as u8) & 0x1f);
        } else if c.is_control() {
            out.extend_from_slice(c.to_string().as_bytes());
        } else {
            out.extend_from_slice(c.to_string().as_bytes());
        }
    }
    if alt {
        out.insert(0, 0x1b);
    }
    out
}

/// Bytes for the key row and the on-screen keyboard of the terminal; the Ctrl latch applies to one letter.
fn soft_bytes(key: &str, ctrl: bool) -> Vec<u8> {
    match key {
        "esc" => vec![0x1b],
        "tab" => vec![b'\t'],
        "enter" => vec![b'\r'],
        "back" => vec![0x7f],
        "up" => b"\x1b[A".to_vec(),
        "down" => b"\x1b[B".to_vec(),
        "right" => b"\x1b[C".to_vec(),
        "left" => b"\x1b[D".to_vec(),
        other => key_bytes(other, ctrl, false),
    }
}

fn term_color(idx: u16) -> Option<Color> {
    if idx >= DEFAULT_COLOR {
        return None;
    }
    crate::services::term::palette_rgb(idx).map(|(r, g, b)| Color::from_rgb_u8(r, g, b))
}

const TERM_FG: Color = Color::from_rgb_u8(0xf2, 0xf4, 0xee);
const TERM_BG: Color = Color::from_rgb_u8(0x06, 0x09, 0x06);

/// One screen row as runs with their first column (inverse swaps the colours; the default background draws nothing).
fn term_line(runs: &[crate::services::tooltypes::TermRun]) -> TermLineUi {
    let mut col = 0i32;
    let mut out = Vec::new();
    for r in runs {
        let n = r.text.chars().count() as i32;
        if n == 0 {
            continue;
        }
        let (mut fg, mut bg) = (term_color(r.fg), term_color(r.bg));
        if r.inverse {
            let f = fg.unwrap_or(TERM_FG);
            let b = bg.unwrap_or(TERM_BG);
            fg = Some(b);
            bg = Some(f);
        }
        out.push(TermRunUi {
            col,
            text: ss(&r.text),
            fg: fg.unwrap_or(TERM_FG),
            bg: bg.unwrap_or(Color::from_argb_u8(0, 0, 0, 0)),
            has_bg: bg.is_some(),
            bold: r.bold,
            underline: r.underline,
        });
        col += n;
    }
    TermLineUi { runs: model(out) }
}

fn forward_text(f: &ForwardSpec) -> String {
    match f.kind.as_str() {
        "remote" => format!("R {} -> {}", f.bind, f.target),
        "dynamic" => format!("D {}", f.bind),
        _ => format!("L {} -> {}", f.bind, f.target),
    }
}

fn duration_text(secs: f64) -> String {
    if secs <= 0.0 {
        return String::new();
    }
    let m = (secs / 60.0).round() as u64;
    if m >= 60 {
        format!("{}h {:02}m", m / 60, m % 60)
    } else {
        format!("{m} min")
    }
}

fn item_sub(i: &crate::services::tooltypes::CinemaItem) -> String {
    let mut parts = Vec::new();
    let d = duration_text(i.duration_s);
    if !d.is_empty() {
        parts.push(d);
    }
    if i.watched {
        parts.push("Watched".to_string());
    } else if i.duration_s > 0.0 && i.position_s > 5.0 {
        parts.push(format!(
            "{} % in",
            (i.position_s / i.duration_s * 100.0).round() as u32
        ));
    }
    parts.join("  ·  ")
}

fn item_progress(i: &crate::services::tooltypes::CinemaItem) -> f32 {
    if i.duration_s > 0.0 {
        (i.position_s / i.duration_s).clamp(0.0, 1.0) as f32
    } else {
        0.0
    }
}

/// Build a tunnel from the form fields (`editing` keeps the key path, expose flag and further forwards of an edit).
pub fn build_spec(
    editing: &TunnelSpec,
    name: &str,
    host: &str,
    user: &str,
    port: &str,
    kind: &str,
    bind: &str,
    dest: &str,
) -> Result<TunnelSpec, String> {
    let name = name.trim();
    let host = host.trim();
    if name.is_empty() {
        return Err("Give the tunnel a name".into());
    }
    if host.is_empty() {
        return Err("The host is missing".into());
    }
    let port = if port.trim().is_empty() {
        22
    } else {
        port.trim()
            .parse::<u16>()
            .ok()
            .filter(|p| *p > 0)
            .ok_or("Port must be 1 to 65535")?
    };
    if bind.trim().is_empty() {
        return Err("The bind port is missing".into());
    }
    let dest = dest.trim();
    if kind != "dynamic" && !dest.contains(':') {
        return Err("Target must look like host:port".into());
    }
    let fwd = ForwardSpec {
        kind: kind.into(),
        bind: bind.trim().into(),
        target: if kind == "dynamic" {
            String::new()
        } else {
            dest.into()
        },
    };
    let mut spec = editing.clone();
    spec.name = name.into();
    spec.host = host.into();
    spec.user = user.trim().into();
    spec.port = port;
    if spec.forwards.is_empty() {
        spec.forwards.push(fwd);
    } else {
        spec.forwards[0] = fwd;
    }
    Ok(spec)
}

impl ToolsUi {
    // ---------------------------------------------------------------- privacy lock helpers

    fn gated(&self, area: &str) -> bool {
        self.locked && self.areas.iter().any(|a| a == area)
    }

    fn apply_lock_flags(&self, w: &MainWindow) {
        let t = w.global::<Tools>();
        t.set_locked(self.locked);
        t.set_lock_terminal(self.gated("terminal"));
        t.set_lock_tunnels(self.gated("tunnels"));
        t.set_lock_desktop(self.gated("desktop"));
        t.set_lock_meetings(self.gated("meetings"));
        t.set_lock_deck(self.gated("macros") || self.gated("pc_screenshots"));
    }

    fn ask_pin(&mut self, w: &MainWindow, area: &str, pending: Option<Pending>, now: u64) -> Out {
        let t = w.global::<Tools>();
        self.pin.clear();
        self.awaiting = false;
        self.pending = pending;
        t.set_pin_len(0);
        t.set_pin_area(ss(area_label(area)));
        t.set_pin_open(true);
        self.show_lockout(w, now);
        if !self.lockout_shown {
            t.set_pin_info("".into());
        }
        Out::default()
    }

    /// Is the PIN pad blocked by a lockout? Updates the line under the dots.
    fn show_lockout(&mut self, w: &MainWindow, now: u64) {
        let t = w.global::<Tools>();
        if self.lockout_until > now {
            let secs = (self.lockout_until - now).div_ceil(1000);
            t.set_pin_info(ss(lockout_text(secs)));
            t.set_pin_locked_out(true);
            self.lockout_shown = true;
        } else if self.lockout_shown {
            self.lockout_shown = false;
            t.set_pin_locked_out(false);
            t.set_pin_info("".into());
        }
    }

    /// `guard` callback: may this area open now? If not, the PIN pad opens and the action waits for the unlock.
    pub fn guard(&mut self, w: &MainWindow, area: &str) -> Out {
        let now = daily::now_ms();
        if area.is_empty() {
            let mut o = self.ask_pin(w, "", None, now);
            o.ok = false;
            return o;
        }
        if !self.gated(area) {
            return Out {
                ok: true,
                ..Out::default()
            };
        }
        let pending = match area {
            "meetings" => Some(Pending::MeetingsTab),
            "pc_screenshots" => Some(Pending::Chat),
            _ => None,
        };
        self.ask_pin(w, area, pending, now)
    }

    /// Gate for code paths in `mod.rs` (Stream Deck tile, meeting summary): true = go ahead.
    pub fn allow_deck_tap(&mut self, w: &MainWindow, tile: &str) -> bool {
        if self.gated("macros") || self.gated("pc_screenshots") {
            let area = if self.gated("macros") {
                "macros"
            } else {
                "pc_screenshots"
            };
            self.ask_pin(
                w,
                area,
                Some(Pending::DeckTap(tile.to_string())),
                daily::now_ms(),
            );
            false
        } else {
            true
        }
    }

    pub fn allow_meeting(&mut self, w: &MainWindow, id: &str) -> bool {
        if self.gated("meetings") {
            self.ask_pin(
                w,
                "meetings",
                Some(Pending::MeetingOpen(id.to_string())),
                daily::now_ms(),
            );
            false
        } else {
            true
        }
    }

    pub fn pin_digit(&mut self, w: &MainWindow, d: i32) -> Out {
        let t = w.global::<Tools>();
        let now = daily::now_ms();
        if !t.get_pin_open() || !(0..=9).contains(&d) {
            return Out::default();
        }
        self.show_lockout(w, now);
        if self.lockout_until > now || self.awaiting {
            return Out::default();
        }
        t.set_pin_info("".into());
        self.pin.push(char::from(b'0' + d as u8));
        t.set_pin_len(self.pin.len() as i32);
        if self.pin.len() < 4 {
            return Out::default();
        }
        // Send and forget: the digits leave this struct and the dots reset at once.
        let pin = std::mem::take(&mut self.pin);
        t.set_pin_len(0);
        self.awaiting = true;
        Out::cmd(Command::UnlockPin(pin.into()))
    }

    pub fn pin_back(&mut self, w: &MainWindow) -> Out {
        self.pin.pop();
        w.global::<Tools>().set_pin_len(self.pin.len() as i32);
        Out::default()
    }

    pub fn pin_cancel(&mut self, w: &MainWindow) -> Out {
        self.close_pin(w);
        self.pending = None;
        Out::default()
    }

    fn close_pin(&mut self, w: &MainWindow) {
        let t = w.global::<Tools>();
        self.pin.clear();
        self.awaiting = false;
        t.set_pin_len(0);
        t.set_pin_info("".into());
        t.set_pin_locked_out(false);
        self.lockout_shown = false;
        t.set_pin_open(false);
    }

    /// The lock service answers a wrong PIN with a toast ("Wrong PIN (3 tries left)"): show it on the pad instead.
    /// True = it was for the PIN pad and must not become a toast (keeps the pad's own wording).
    pub fn pin_feedback(&mut self, w: &MainWindow, msg: &str, now: u64) -> bool {
        let t = w.global::<Tools>();
        if !t.get_pin_open() || !self.awaiting {
            return false;
        }
        if let Some(rest) = msg.strip_prefix("Wrong PIN") {
            self.awaiting = false;
            let tries: String = rest.chars().filter(|c| c.is_ascii_digit()).collect();
            let info = match tries.parse::<u32>() {
                Ok(1) => "Wrong PIN, 1 try left".to_string(),
                Ok(n) => format!("Wrong PIN, {n} tries left"),
                Err(_) => "Wrong PIN".to_string(),
            };
            t.set_pin_info(ss(info));
            t.set_pin_shake(t.get_pin_shake() + 1);
            true
        } else if let Some(rest) = msg.strip_prefix("Too many tries") {
            self.awaiting = false;
            let secs: u64 = rest
                .chars()
                .filter(|c| c.is_ascii_digit())
                .collect::<String>()
                .parse()
                .unwrap_or(60);
            self.lockout_until = now + secs * 1000;
            self.show_lockout(w, now);
            t.set_pin_shake(t.get_pin_shake() + 1);
            true
        } else if msg.starts_with("A PIN is 4") {
            self.awaiting = false;
            true
        } else {
            false
        }
    }

    fn apply_lock_state(
        &mut self,
        w: &MainWindow,
        locked: bool,
        areas: Vec<String>,
        lockout_until: u64,
        guest: bool,
    ) -> Out {
        w.global::<Tools>().set_guest_mode(guest);
        let now = daily::now_ms();
        self.locked = locked;
        self.areas = areas;
        self.lockout_until = lockout_until;
        self.apply_lock_flags(w);
        let t = w.global::<Tools>();
        let mut out = Out::default();
        if !locked {
            let was_open = t.get_pin_open();
            self.close_pin(w);
            if was_open {
                if let Some(p) = self.pending.take() {
                    out.extend(self.run_pending(w, p));
                }
            }
            return out;
        }
        self.awaiting = false;
        self.show_lockout(w, now);
        // A protected tool that is open when the lock closes is closed with it.
        let tool = t.get_tool().to_string();
        if tool_area(&tool).is_some_and(|a| self.gated(a)) {
            out.extend(self.leave_tool(w));
        }
        out
    }

    fn run_pending(&mut self, w: &MainWindow, p: Pending) -> Out {
        match p {
            Pending::Tool(id) => self.open_tool(w, &id),
            Pending::DeckTap(tile_id) => Out::cmd(Command::DeckAction { tile_id }),
            Pending::MeetingOpen(id) => Out::cmd(Command::OpenMeetingSummary(id)),
            Pending::MeetingsTab => {
                w.set_settings_tab(5);
                Out::default()
            }
            Pending::Chat => {
                w.global::<Pack>().set_chat_open(true);
                Out::default()
            }
        }
    }

    /// Once per tick: the lockout countdown, and tools that must not outlive the screen.
    pub fn tick(&mut self, w: &MainWindow, now: u64) -> Out {
        let t = w.global::<Tools>();
        if t.get_pin_open() {
            self.show_lockout(w, now);
        }
        if w.get_screen_off() && matches!(t.get_tool().as_str(), "terminal" | "qr" | "db") {
            return self.leave_tool(w);
        }
        Out::default()
    }

    // ---------------------------------------------------------------- navigation

    /// The launcher is the Tools / Info slide of the carousel; `Tools.open` only covers it with a tool screen.
    pub fn show(&mut self, w: &MainWindow) -> Out {
        w.set_settings_open(false);
        let t = w.global::<Tools>();
        t.set_tool("".into());
        t.set_folder("".into());
        t.set_open(false);
        w.global::<Pack>().set_slide(super::slides::SLIDE_TOOLS);
        Out::default()
    }

    fn term_dims(&self, w: &MainWindow, kb: bool) -> (u16, u16) {
        let size = w.window().size();
        let scale = pack::ui_scale().max(0.5);
        let (lw, lh) = (size.width as f32 / scale, size.height as f32 / scale);
        let grid_h = lh - 40.0 - 24.0 - if kb { KB_H } else { 0.0 } - 6.0;
        let cols = (((lw - 12.0) / CELL_W).floor() as i32).clamp(20, 240) as u16;
        let rows = ((grid_h / CELL_H).floor() as i32).clamp(5, 100) as u16;
        (cols, rows)
    }

    pub fn open_tool(&mut self, w: &MainWindow, id: &str) -> Out {
        let t = w.global::<Tools>();
        if let Some(area) = tool_area(id) {
            if self.gated(area) {
                return self.ask_pin(
                    w,
                    area,
                    Some(Pending::Tool(id.to_string())),
                    daily::now_ms(),
                );
            }
        }
        let close_all = |t: &Tools| {
            t.set_open(false);
            t.set_tool("".into());
            t.set_folder("".into());
        };
        // A tool of the System folder keeps the folder (back returns to it); anything else is opened from the main grid.
        if !SYSTEM_TOOLS.contains(&id) {
            t.set_folder("".into());
        }
        // Every tool screen: the Tools view comes up over the slides.
        let reset = |t: &Tools| {
            t.set_kb_target("".into());
            t.set_desktop_confirm(false);
            t.set_open(true);
        };
        match id {
            // The System folder: a second grid on the tool screen, with a back button.
            "system" => {
                reset(&t);
                t.set_tool("".into());
                t.set_folder("system".into());
                Out::default()
            }
            // School & Learning suite: their views are drawn by `ui/school.rs` over the launcher.
            "carry" | "carry_panel" | "schoolcarry" | "cardash" | "studyhub" | "record"
            | "stemref" => {
                let s = w.global::<School>();
                let mode = s.get_carry_mode();
                match id {
                    // The Carry switch: off -> the default profile (Settings); any profile on -> off.
                    "carry" => Out::cmd(Command::SetCarryMode(
                        carry_switch_target(&mode, &w.global::<Pack>().get_carry_profile()).into(),
                    )),
                    // The rest of the Carry tile: the panel (profile picker, Travel Mode, Car Dashboard, trip card).
                    "carry_panel" => {
                        s.set_carry_open(true);
                        Out::default()
                    }
                    // Former tile ids, still accepted: School Carry on / off, and the Car Dashboard button.
                    "schoolcarry" => Out::cmd(Command::SetCarryMode(
                        if mode == "school" { "off" } else { "school" }.into(),
                    )),
                    // Only asks: the dashboard appears when the service answers with `Event::CarDashboard(true)`.
                    "cardash" => Out::cmd(Command::CarryAction {
                        action: "car_dashboard".into(),
                        value: String::new(),
                    }),
                    "studyhub" => {
                        super::school::show_hub_front(w);
                        Out::default()
                    }
                    "record" => Out::cmd(Command::LectureToggle {
                        subject: String::new(),
                    }),
                    _ => Out::cmd(Command::HubOpen {
                        tool: "reference".into(),
                        arg: String::new(),
                    }),
                }
            }
            "guest" => {
                close_all(&t);
                Out::cmd(Command::ShowGuestWifi)
            }
            "call" => {
                close_all(&t);
                Out::cmd(Command::SetInCall(!w.global::<Pack>().get_in_call()))
            }
            "travel" => Out::cmd(Command::SetTravelMode(
                !w.global::<Pack>().get_travel_mode(),
            )),
            "bedtime" => self.bedtime(w),
            "alarms" => {
                reset(&t);
                t.set_tool("alarms".into());
                t.set_al_confirm("".into());
                self.close_time_editor(w);
                self.fill_alarms(w);
                Out::default()
            }
            "desktop" => {
                t.set_desktop_note("".into());
                t.set_desktop_confirm(true);
                Out::default()
            }
            "terminal" => {
                reset(&t);
                t.set_tool("terminal".into());
                t.set_term_kb(false);
                t.set_term_ctrl(false);
                t.set_term_lines(model(Vec::new()));
                t.set_term_note("".into());
                t.set_term_open(false);
                t.set_term_scroll_offset(0);
                self.term_ctrl = false;
                let (cols, rows) = self.term_dims(w, false);
                self.term_cols = cols;
                self.term_rows = rows;
                Out::cmd(Command::TermOpen { cols, rows })
            }
            "tunnels" => {
                reset(&t);
                t.set_tool("tunnels".into());
                t.set_tn_form(false);
                t.set_tn_confirm("".into());
                Out::cmd(Command::TunnelsRefresh)
            }
            "qr" => {
                reset(&t);
                t.set_tool("qr".into());
                t.set_qr_state("idle".into());
                t.set_qr_message("".into());
                t.set_qr_result("".into());
                t.set_qr_kind("".into());
                t.set_qr_actions(model(Vec::new()));
                Out::default()
            }
            "cinema" => {
                reset(&t);
                t.set_tool("cinema".into());
                self.cin_show = None;
                self.cin_season = None;
                self.fill_cinema(w);
                Out::cmd(Command::CinemaScan)
            }
            "wiki" => {
                reset(&t);
                t.set_tool("wiki".into());
                t.set_wiki_view(0);
                Out::cmd(Command::WikiList)
            }
            "chars" => {
                reset(&t);
                t.set_tool("chars".into());
                Out::default()
            }
            "usb" => {
                reset(&t);
                t.set_tool("usb".into());
                t.set_usb_result("".into());
                Out::cmd(Command::UsbRefresh)
            }
            "selftest" => {
                reset(&t);
                t.set_tool("selftest".into());
                Out::cmd(Command::SelfTestOpen)
            }
            "health" => {
                reset(&t);
                t.set_tool("health".into());
                Out::cmd(Command::HealthRefresh)
            }
            "hotspot" => {
                reset(&t);
                t.set_tool("hotspot".into());
                Out::cmd(Command::HotspotRefresh)
            }
            "net" => {
                reset(&t);
                t.set_tool("net".into());
                Out::cmd(Command::NetTestRefresh)
            }
            "db" => {
                reset(&t);
                t.set_tool("db".into());
                t.set_db_has_reading(false);
                Out::cmd(Command::DbMeter { on: true })
            }
            "mixer" => {
                reset(&t);
                t.set_tool("mixer".into());
                Out::cmd(Command::MixerRefresh)
            }
            // Info tools (former carousel slides and the former home stats card).
            "cheats" => {
                reset(&t);
                t.set_tool("cheats".into());
                // Re-read the open sheet: it may have changed in the panel.
                let name = w.global::<Pack>().get_sheet_name().to_string();
                if name.is_empty() {
                    Out::default()
                } else {
                    Out::cmd(Command::OpenCheatsheet(name))
                }
            }
            "markets" => {
                reset(&t);
                t.set_tool("markets".into());
                // Quotes refresh only while the markets are looked at.
                Out::cmd(Command::SlideShown(crate::services::slides::SLIDE_MARKETS))
            }
            "stats" => {
                reset(&t);
                t.set_tool("stats".into());
                Out::default()
            }
            _ => Out::default(),
        }
    }

    /// Back to the launcher slide; the tool's close / off command goes out.
    pub fn leave_tool(&mut self, w: &MainWindow) -> Out {
        let t = w.global::<Tools>();
        let tool = t.get_tool().to_string();
        let mut out = Out::default();
        match tool.as_str() {
            "terminal" => {
                out.push(Command::TermClose);
                t.set_term_open(false);
                t.set_term_lines(model(Vec::new()));
                t.set_term_kb(false);
                self.term_ctrl = false;
                t.set_term_ctrl(false);
            }
            "qr" => {
                out.push(Command::QrScanCancel);
                t.set_qr_state("idle".into());
            }
            "db" => {
                out.push(Command::DbMeter { on: false });
            }
            "selftest" => {
                out.push(Command::SelfTestClose);
            }
            "cinema" => {
                if self.pb_state != "stopped" && !self.pb_state.is_empty() {
                    out.push(Command::CinemaCtl {
                        action: "stop".into(),
                        value: 0.0,
                    });
                }
            }
            "tunnels" => {
                t.set_tn_form(false);
                t.set_tn_confirm("".into());
            }
            "alarms" => {
                t.set_al_confirm("".into());
                self.close_time_editor(w);
            }
            "wiki" => {
                t.set_wiki_view(0);
                t.set_wiki_hits(model(Vec::new()));
            }
            _ => {}
        }
        t.set_kb_target("".into());
        t.set_tool("".into());
        // Opened from the System folder: back to the folder, else back to the Tools / Info slide.
        t.set_open(!t.get_folder().is_empty());
        out
    }

    pub fn back(&mut self, w: &MainWindow) -> Out {
        let t = w.global::<Tools>();
        if t.get_desktop_confirm() {
            return Out::default();
        }
        if !t.get_tool().is_empty() {
            return self.leave_tool(w);
        }
        t.set_folder("".into());
        t.set_open(false);
        Out::default()
    }

    // ---------------------------------------------------------------- Desktop Mode

    /// The confirm button: the service checks the privacy lock and the device, and answers with a toast either way.
    pub fn desktop_go(&mut self, w: &MainWindow) -> Out {
        let t = w.global::<Tools>();
        t.set_desktop_note("".into());
        t.set_desktop_confirm(false);
        Out::cmd(Command::EnterDesktopMode)
    }

    // ---------------------------------------------------------------- keyboard routing

    pub fn kb_focus(&mut self, w: &MainWindow, target: &str) -> Out {
        w.global::<Tools>().set_kb_target(ss(target));
        Out::default()
    }

    pub fn kb_key(&mut self, w: &MainWindow, key: &str) -> Out {
        let t = w.global::<Tools>();
        // The wiki search has one field; the tunnel form picks its field by `kb-target`.
        let target = if t.get_tool() == "wiki" {
            "wiki-query".to_string()
        } else {
            t.get_kb_target().to_string()
        };
        let cur: String = match target.as_str() {
            "tn-name" => t.get_tn_name().into(),
            "tn-host" => t.get_tn_host().into(),
            "tn-user" => t.get_tn_user().into(),
            "tn-port" => t.get_tn_port().into(),
            "tn-bind" => t.get_tn_bind().into(),
            "tn-dest" => t.get_tn_dest().into(),
            "wiki-query" => t.get_wiki_query().into(),
            _ => return Out::default(),
        };
        if key == "enter" {
            let next = match target.as_str() {
                "tn-name" => "tn-host",
                "tn-host" => "tn-user",
                "tn-user" => "tn-port",
                "tn-port" => "tn-bind",
                "tn-bind" => "tn-dest",
                "wiki-query" => return self.wiki_search(w),
                _ => "",
            };
            t.set_kb_target(ss(next));
            return Out::default();
        }
        let mut s = cur;
        if key == "back" {
            s.pop();
        } else if s.chars().count() < MAX_FIELD && key.chars().count() == 1 {
            if target == "tn-port" && !key.chars().all(|c| c.is_ascii_digit()) {
                return Out::default();
            }
            s.push_str(key);
        }
        let v = ss(&s);
        match target.as_str() {
            "tn-name" => t.set_tn_name(v),
            "tn-host" => t.set_tn_host(v),
            "tn-user" => t.set_tn_user(v),
            "tn-port" => t.set_tn_port(v),
            "tn-bind" => t.set_tn_bind(v),
            "tn-dest" => t.set_tn_dest(v),
            _ => t.set_wiki_query(v),
        }
        Out::default()
    }

    // ---------------------------------------------------------------- terminal

    pub fn term_resize(&mut self, w: &MainWindow, cols: i32, rows: i32) -> Out {
        let (cols, rows) = (cols.clamp(20, 240) as u16, rows.clamp(5, 100) as u16);
        if (cols, rows) == (self.term_cols, self.term_rows) {
            return Out::default();
        }
        self.term_cols = cols;
        self.term_rows = rows;
        if w.global::<Tools>().get_tool() == "terminal" {
            return Out::cmd(Command::TermResize { cols, rows });
        }
        Out::default()
    }

    pub fn term_scroll(&mut self, w: &MainWindow, lines: i32) -> Out {
        if lines == 0 || w.global::<Tools>().get_tool() != "terminal" {
            return Out::default();
        }
        Out::cmd(Command::TermScroll(lines))
    }

    /// A key of the USB keyboard.
    pub fn term_key(&mut self, w: &MainWindow, text: &str, ctrl: bool, alt: bool) -> Out {
        if w.global::<Tools>().get_tool() != "terminal" {
            return Out::default();
        }
        let bytes = key_bytes(text, ctrl, alt);
        if bytes.is_empty() {
            return Out::default();
        }
        Out::cmd(Command::TermInput(bytes))
    }

    /// A key of the key row or the on-screen keyboard.
    pub fn term_soft(&mut self, w: &MainWindow, key: &str) -> Out {
        let t = w.global::<Tools>();
        if t.get_tool() != "terminal" {
            return Out::default();
        }
        if key == "ctrl" {
            self.term_ctrl = !self.term_ctrl;
            t.set_term_ctrl(self.term_ctrl);
            return Out::default();
        }
        let bytes = soft_bytes(key, self.term_ctrl);
        if self.term_ctrl {
            self.term_ctrl = false;
            t.set_term_ctrl(false);
        }
        if bytes.is_empty() {
            return Out::default();
        }
        Out::cmd(Command::TermInput(bytes))
    }

    fn apply_term(&mut self, w: &MainWindow, s: &TermScreen) {
        let t = w.global::<Tools>();
        let lines: Vec<TermLineUi> = s.lines.iter().map(|l| term_line(l)).collect();
        t.set_term_lines(model(lines));
        t.set_term_open(s.open);
        t.set_term_note(ss(&s.note));
        t.set_term_title(ss(&s.title));
        t.set_term_cursor_row(s.cursor_row as i32);
        t.set_term_cursor_col(s.cursor_col as i32);
        t.set_term_cursor_visible(s.cursor_visible);
        t.set_term_scroll_offset(s.scroll_offset as i32);
        t.set_term_scrollback(s.scrollback_len as i32);
    }

    // ---------------------------------------------------------------- tunnels

    fn apply_tunnels(&mut self, w: &MainWindow, list: Vec<TunnelView>) {
        let t = w.global::<Tools>();
        let rows: Vec<TunnelRowUi> = list
            .iter()
            .map(|v| {
                let s = &v.spec;
                let who = if s.user.is_empty() {
                    s.host.clone()
                } else {
                    format!("{}@{}", s.user, s.host)
                };
                TunnelRowUi {
                    id: ss(s.id.to_string()),
                    name: ss(&s.name),
                    route: ss(format!("{who}:{}", if s.port == 0 { 22 } else { s.port })),
                    fwd: ss(s.forwards.first().map(forward_text).unwrap_or_default()),
                    running: v.running,
                    error: ss(&v.last_error),
                }
            })
            .collect();
        if !list
            .iter()
            .any(|v| v.spec.id.to_string() == t.get_tn_confirm().as_str())
        {
            t.set_tn_confirm("".into());
        }
        t.set_tunnels(model(rows));
        self.tunnels = list;
    }

    pub fn tn_new(&mut self, w: &MainWindow) -> Out {
        let t = w.global::<Tools>();
        self.editing = TunnelSpec::default();
        t.set_tn_name("".into());
        t.set_tn_host("".into());
        t.set_tn_user("".into());
        t.set_tn_port("22".into());
        t.set_tn_kind("local".into());
        t.set_tn_bind("".into());
        t.set_tn_dest("".into());
        t.set_tn_error("".into());
        t.set_kb_target("tn-name".into());
        t.set_tn_form(true);
        Out::default()
    }

    pub fn tn_edit(&mut self, w: &MainWindow, id: &str) -> Out {
        let Some(v) = self
            .tunnels
            .iter()
            .find(|v| v.spec.id.to_string() == id)
            .cloned()
        else {
            return Out::default();
        };
        let t = w.global::<Tools>();
        let s = &v.spec;
        let f = s.forwards.first().cloned().unwrap_or_default();
        t.set_tn_name(ss(&s.name));
        t.set_tn_host(ss(&s.host));
        t.set_tn_user(ss(&s.user));
        t.set_tn_port(ss(if s.port == 0 { 22 } else { s.port }.to_string()));
        t.set_tn_kind(ss(if f.kind.is_empty() {
            "local"
        } else {
            f.kind.as_str()
        }));
        t.set_tn_bind(ss(&f.bind));
        t.set_tn_dest(ss(&f.target));
        t.set_tn_error("".into());
        t.set_kb_target("tn-name".into());
        self.editing = v.spec;
        t.set_tn_form(true);
        Out::default()
    }

    pub fn tn_cycle_kind(&mut self, w: &MainWindow) -> Out {
        let t = w.global::<Tools>();
        let next = match t.get_tn_kind().as_str() {
            "local" => "remote",
            "remote" => "dynamic",
            _ => "local",
        };
        t.set_tn_kind(next.into());
        Out::default()
    }

    pub fn tn_save(&mut self, w: &MainWindow) -> Out {
        let t = w.global::<Tools>();
        match build_spec(
            &self.editing,
            &t.get_tn_name(),
            &t.get_tn_host(),
            &t.get_tn_user(),
            &t.get_tn_port(),
            &t.get_tn_kind(),
            &t.get_tn_bind(),
            &t.get_tn_dest(),
        ) {
            Ok(spec) => {
                t.set_tn_form(false);
                t.set_kb_target("".into());
                Out::cmd(Command::TunnelSave(spec))
            }
            Err(e) => {
                t.set_tn_error(ss(e));
                Out::default()
            }
        }
    }

    pub fn tn_cancel(&mut self, w: &MainWindow) -> Out {
        let t = w.global::<Tools>();
        t.set_tn_form(false);
        t.set_kb_target("".into());
        Out::default()
    }

    pub fn tn_toggle(&mut self, id: &str) -> Out {
        let Some(v) = self.tunnels.iter().find(|v| v.spec.id.to_string() == id) else {
            return Out::default();
        };
        let id = v.spec.id;
        Out::cmd(if v.running {
            Command::TunnelStop { id }
        } else {
            Command::TunnelStart { id }
        })
    }

    /// First call asks, the second call with the same id deletes; an empty id cancels the question.
    pub fn tn_delete(&mut self, w: &MainWindow, id: &str) -> Out {
        let t = w.global::<Tools>();
        if id.is_empty() {
            t.set_tn_confirm("".into());
            return Out::default();
        }
        if t.get_tn_confirm() != id {
            t.set_tn_confirm(ss(id));
            return Out::default();
        }
        t.set_tn_confirm("".into());
        match id.parse::<u64>() {
            Ok(id) => Out::cmd(Command::TunnelDelete { id }),
            Err(_) => Out::default(),
        }
    }

    // ---------------------------------------------------------------- QR scanner

    pub fn qr_scan(&mut self, w: &MainWindow) -> Out {
        let t = w.global::<Tools>();
        t.set_qr_state("scanning".into());
        t.set_qr_message("".into());
        t.set_qr_result("".into());
        t.set_qr_kind("".into());
        t.set_qr_actions(model(Vec::new()));
        Out::cmd(Command::QrScanStart)
    }

    pub fn qr_cancel(&mut self, w: &MainWindow) -> Out {
        w.global::<Tools>().set_qr_state("cancelled".into());
        Out::cmd(Command::QrScanCancel)
    }

    // ---------------------------------------------------------------- cinema

    fn fill_cinema(&mut self, w: &MainWindow) {
        let t = w.global::<Tools>();
        let lib = &self.cinema;
        t.set_cin_available(lib.available);
        let tab = t.get_cin_tab();
        let home = std::env::var("HOME").unwrap_or_default();
        t.set_cin_dir(ss(short_dir(
            if tab == 0 {
                &lib.movies_dir
            } else {
                &lib.series_dir
            },
            &home,
        )));
        let mut rows: Vec<CinemaRowUi> = Vec::new();
        let mut crumb = String::new();
        if tab == 0 {
            for m in &lib.movies {
                rows.push(CinemaRowUi {
                    id: ss(&m.id),
                    title: ss(&m.title),
                    sub: ss(item_sub(m)),
                    progress: item_progress(m),
                    watched: m.watched,
                    playable: true,
                });
            }
        } else if let Some(show) = self
            .cin_show
            .as_ref()
            .and_then(|n| lib.shows.iter().find(|s| &s.name == n))
        {
            crumb = show.name.clone();
            if let Some(season) = self
                .cin_season
                .and_then(|n| show.seasons.iter().find(|s| s.number == n))
            {
                crumb = format!("{} > Season {}", show.name, season.number);
                for e in &season.episodes {
                    let title = if e.title.is_empty() {
                        format!("Episode {}", e.episode)
                    } else {
                        format!("E{}  {}", e.episode, e.title)
                    };
                    rows.push(CinemaRowUi {
                        id: ss(&e.id),
                        title: ss(title),
                        sub: ss(item_sub(e)),
                        progress: item_progress(e),
                        watched: e.watched,
                        playable: true,
                    });
                }
            } else {
                for s in &show.seasons {
                    let watched = s.episodes.iter().filter(|e| e.watched).count();
                    rows.push(CinemaRowUi {
                        id: ss(s.number.to_string()),
                        title: ss(format!("Season {}", s.number)),
                        sub: ss(format!(
                            "{} episodes  ·  {} watched",
                            s.episodes.len(),
                            watched
                        )),
                        progress: 0.0,
                        watched: false,
                        playable: false,
                    });
                }
            }
        } else {
            for s in &lib.shows {
                let eps: usize = s.seasons.iter().map(|x| x.episodes.len()).sum();
                rows.push(CinemaRowUi {
                    id: ss(&s.name),
                    title: ss(&s.name),
                    sub: ss(format!("{} seasons  ·  {} episodes", s.seasons.len(), eps)),
                    progress: 0.0,
                    watched: false,
                    playable: false,
                });
            }
        }
        t.set_cin_crumb(ss(crumb));
        t.set_cin_rows(model(rows));
    }

    pub fn cin_tab_set(&mut self, w: &MainWindow, tab: i32) -> Out {
        w.global::<Tools>().set_cin_tab(tab.clamp(0, 1));
        self.cin_show = None;
        self.cin_season = None;
        self.fill_cinema(w);
        Out::default()
    }

    pub fn cin_tap(&mut self, w: &MainWindow, id: &str) -> Out {
        let tab = w.global::<Tools>().get_cin_tab();
        if tab == 1 && self.cin_show.is_none() {
            self.cin_show = Some(id.to_string());
            self.cin_season = None;
            self.fill_cinema(w);
            return Out::default();
        }
        if tab == 1 && self.cin_season.is_none() {
            self.cin_season = id.parse().ok();
            self.fill_cinema(w);
            return Out::default();
        }
        Out::cmd(Command::CinemaPlay { id: id.to_string() })
    }

    pub fn cin_up(&mut self, w: &MainWindow) -> Out {
        if self.cin_season.take().is_none() {
            self.cin_show = None;
        }
        self.fill_cinema(w);
        Out::default()
    }

    pub fn cin_ctl(&mut self, key: &str) -> Out {
        let (action, value) = match key.split_once(':') {
            Some((a, v)) => (a, v.parse::<f64>().unwrap_or(0.0)),
            None => (key, 0.0),
        };
        Out::cmd(Command::CinemaCtl {
            action: action.to_string(),
            value,
        })
    }

    pub fn cin_seek(&mut self, frac: f32) -> Out {
        if self.pb_dur <= 0.0 {
            return Out::default();
        }
        Out::cmd(Command::CinemaCtl {
            action: "seek_abs".into(),
            value: (frac.clamp(0.0, 1.0) as f64) * self.pb_dur,
        })
    }

    fn apply_playback(&mut self, w: &MainWindow, p: &CinemaPlayback) {
        let t = w.global::<Tools>();
        let state = if p.state.is_empty() {
            "stopped"
        } else {
            p.state.as_str()
        };
        self.pb_state = state.to_string();
        self.pb_dur = p.duration_s;
        t.set_pb_state(ss(state));
        let title = p
            .item
            .as_ref()
            .map(|i| {
                if i.kind == "episode" && !i.show.is_empty() {
                    format!("{}  S{}E{}  {}", i.show, i.season, i.episode, i.title)
                } else {
                    i.title.clone()
                }
            })
            .unwrap_or_default();
        t.set_pb_title(ss(title));
        t.set_pb_pos_text(ss(super::format_duration(p.position_s)));
        t.set_pb_dur_text(ss(super::format_duration(p.duration_s)));
        t.set_pb_frac(if p.duration_s > 0.0 {
            (p.position_s / p.duration_s).clamp(0.0, 1.0) as f32
        } else {
            0.0
        });
        let sel = |tracks: &[crate::services::tooltypes::CinemaTrack], none: &str| {
            tracks
                .iter()
                .find(|x| x.selected)
                .map(|x| {
                    if x.lang.is_empty() {
                        x.title.clone()
                    } else {
                        x.lang.clone()
                    }
                })
                .unwrap_or_else(|| none.to_string())
        };
        t.set_pb_sub(ss(if p.subtitle_tracks.is_empty() {
            String::new()
        } else {
            sel(&p.subtitle_tracks, "off")
        }));
        t.set_pb_audio(ss(if p.audio_tracks.len() < 2 {
            String::new()
        } else {
            sel(&p.audio_tracks, "")
        }));
        t.set_pb_error(ss(&p.error));
    }

    /// The video player takes the whole screen: plain black, UI animations stopped; restored when it gives it back.
    fn apply_handover(&mut self, w: &MainWindow, to_player: bool) {
        w.global::<Tools>().set_handover(to_player);
        if to_player {
            if self.prev_anim.is_none() {
                self.prev_anim = Some(w.get_animations_enabled());
            }
            w.set_animations_enabled(false);
        } else if let Some(prev) = self.prev_anim.take() {
            w.set_animations_enabled(prev);
        }
    }

    // ---------------------------------------------------------------- wiki

    fn apply_wiki_packs(&mut self, w: &MainWindow, packs: Vec<WikiPackView>) {
        let rows: Vec<WikiPackUi> = packs
            .iter()
            .map(|p| {
                let ready = matches!(p.state.as_str(), "ready" | "system");
                let busy = p.state == "downloading";
                WikiPackUi {
                    id: ss(&p.id),
                    name: ss(&p.name),
                    state: ss(&p.state),
                    size_text: ss(if p.size_text.is_empty() {
                        "size unknown"
                    } else {
                        p.size_text.as_str()
                    }),
                    progress: p.progress.clamp(0.0, 1.0),
                    note: ss(&p.note),
                    can_check: !p.size_exact && !ready && !busy,
                    can_download: matches!(p.state.as_str(), "remote" | "partial" | "error"),
                    busy,
                    ready,
                    unverified: p.unverified,
                }
            })
            .collect();
        let t = w.global::<Tools>();
        t.set_wiki_packs(model(rows));
        self.wiki_packs = packs;
    }

    pub fn wiki_open_pack(&mut self, w: &MainWindow, id: &str) -> Out {
        let Some(p) = self.wiki_packs.iter().find(|p| p.id == id) else {
            return Out::default();
        };
        let t = w.global::<Tools>();
        t.set_wiki_pack(ss(&p.id));
        t.set_wiki_pack_name(ss(&p.name));
        t.set_wiki_query("".into());
        t.set_wiki_hits(model(Vec::new()));
        t.set_wiki_searched(false);
        t.set_wiki_view(1);
        self.wiki_hits.clear();
        Out::default()
    }

    pub fn wiki_search(&mut self, w: &MainWindow) -> Out {
        let t = w.global::<Tools>();
        let query = t.get_wiki_query().trim().to_string();
        if query.is_empty() {
            return Out::default();
        }
        t.set_wiki_searched(false);
        Out::cmd(Command::WikiSearch {
            pack: t.get_wiki_pack().to_string(),
            query,
        })
    }

    pub fn wiki_open_hit(&mut self, w: &MainWindow, i: i32) -> Out {
        let Some(hit) = self.wiki_hits.get(i.max(0) as usize).cloned() else {
            return Out::default();
        };
        let t = w.global::<Tools>();
        let pack = t.get_wiki_pack().to_string();
        let man = self
            .wiki_packs
            .iter()
            .any(|p| p.id == pack && p.format == "man");
        t.set_wiki_title(ss(&hit.title));
        t.set_wiki_text("Loading...".into());
        t.set_wiki_rev(t.get_wiki_rev() + 1);
        t.set_wiki_view(2);
        Out::cmd(Command::WikiOpen {
            pack,
            key: if man { hit.title } else { hit.snippet },
        })
    }

    pub fn wiki_up(&mut self, w: &MainWindow) -> Out {
        let t = w.global::<Tools>();
        match t.get_wiki_view() {
            2 => t.set_wiki_view(1),
            1 => t.set_wiki_view(0),
            _ => return self.back(w),
        }
        Out::default()
    }

    // ---------------------------------------------------------------- characters, USB

    pub fn char_tap(&mut self, c: &str) -> Out {
        match c.chars().next() {
            Some(ch) => Out::cmd(Command::InsertChar(ch)),
            None => Out::default(),
        }
    }

    pub fn char_action(&mut self, action: &str) -> Out {
        if matches!(action, "backspace" | "clear" | "copy" | "pc") {
            Out::cmd(Command::CharsAction {
                action: action.to_string(),
            })
        } else {
            Out::default()
        }
    }

    /// Eject exactly the drive of the tapped row (its partition device), and only if it is listed.
    pub fn usb_eject(&mut self, w: &MainWindow, device: &str) -> Out {
        let t = w.global::<Tools>();
        if !t.get_usb_drives().iter().any(|d| d.device == device) {
            return Out::default();
        }
        t.set_usb_result("".into());
        Out::cmd(Command::UsbEject {
            device: device.to_string(),
        })
    }

    // ---------------------------------------------------------------- settings: library, AI, audio

    /// A key of the noise meter calibration pad: a digit, ".", or "<" for backspace.
    pub fn db_cal_key(&mut self, w: &MainWindow, key: &str) -> Out {
        let t = w.global::<Tools>();
        let mut text = t.get_db_cal_text().to_string();
        match key {
            "<" => {
                text.pop();
            }
            "." if !text.contains('.') && !text.is_empty() && text.len() < 5 => text.push('.'),
            k if k.len() == 1 && k.as_bytes()[0].is_ascii_digit() && text.len() < 5 => {
                text.push_str(k)
            }
            _ => {}
        }
        t.set_db_cal_text(ss(&text));
        t.set_db_cal_error("".into());
        Out::default()
    }

    /// "Calibrate": the typed reading of a reference meter, checked here so a typo is explained on the pad.
    pub fn db_cal_set(&mut self, w: &MainWindow) -> Out {
        let t = w.global::<Tools>();
        match parse_reference_db(t.get_db_cal_text().as_str()) {
            Ok(db) => {
                t.set_db_cal_open(false);
                Out::cmd(Command::DbCalibrate { reference_db: db })
            }
            Err(e) => {
                t.set_db_cal_error(ss(e));
                Out::default()
            }
        }
    }

    pub fn speed_step(&mut self, _w: &MainWindow, dir: i32) -> Out {
        // One tap = one 0.05 step, like the knob; the service clamps to 0.75..2.0.
        Out::cmd(Command::PlaybackSpeedDelta(dir.signum()))
    }

    // ---------------------------------------------------------------- events

    /// Apply one bus event of the Tools / media / lock families. Anything else is ignored.
    pub fn apply(&mut self, w: &MainWindow, ev: Event) -> Out {
        let t = w.global::<Tools>();
        match ev {
            Event::TermOutput(s) => self.apply_term(w, &s),
            Event::Tunnels(list) => self.apply_tunnels(w, list),
            Event::QrScanStatus { state, message } => {
                t.set_qr_state(ss(&state));
                t.set_qr_message(ss(&message));
            }
            Event::QrScanResult {
                text,
                kind,
                actions,
            } => {
                t.set_qr_state("done".into());
                t.set_qr_result(ss(&text));
                t.set_qr_kind(ss(&kind));
                t.set_qr_actions(model(
                    actions
                        .iter()
                        .map(|a| ActionUi {
                            id: ss(&a.id),
                            label: ss(&a.label),
                        })
                        .collect(),
                ));
            }
            Event::CinemaLibrary(lib) => {
                self.cinema = lib;
                self.fill_cinema(w);
            }
            Event::CinemaPlayback(p) => self.apply_playback(w, &p),
            Event::DisplayHandover { to_player } => self.apply_handover(w, to_player),
            Event::WikiPacks(p) => self.apply_wiki_packs(w, p),
            Event::WikiResults { pack, query, hits } => {
                if t.get_wiki_pack() == pack.as_str() && t.get_wiki_query().trim() == query.trim() {
                    t.set_wiki_hits(model(
                        hits.iter()
                            .map(|h| HitUi {
                                title: ss(&h.title),
                                snippet: ss(&h.snippet),
                            })
                            .collect(),
                    ));
                    t.set_wiki_searched(true);
                    self.wiki_hits = hits;
                }
            }
            Event::WikiArticle { pack, title, text } => {
                if t.get_wiki_pack() == pack.as_str() {
                    t.set_wiki_title(ss(&title));
                    t.set_wiki_text(ss(&text));
                    t.set_wiki_rev(t.get_wiki_rev() + 1);
                    t.set_wiki_view(2);
                }
            }
            Event::SpecialChars(groups) => {
                let rows: Vec<CharGroupUi> = groups
                    .iter()
                    .map(|g| CharGroupUi {
                        name: ss(&g.name),
                        chars: model(g.chars.iter().map(ss).collect()),
                    })
                    .collect();
                if t.get_char_group() as usize >= rows.len() {
                    t.set_char_group(0);
                }
                t.set_char_groups(model(rows));
            }
            Event::CharBuffer(s) => t.set_char_buffer(ss(&s)),
            Event::UsbDrives(drives) => {
                t.set_usb_drives(model(
                    drives
                        .iter()
                        .map(|d| UsbRowUi {
                            device: ss(&d.device),
                            label: ss(if d.label.is_empty() {
                                "USB drive"
                            } else {
                                d.label.as_str()
                            }),
                            detail: ss(format!("{}  ·  {}", d.device, d.size)),
                            mount: ss(&d.mountpoint),
                        })
                        .collect(),
                ));
            }
            Event::UsbEjectResult {
                device: _,
                ok,
                message,
            } => {
                t.set_usb_result(ss(&message));
                t.set_usb_result_ok(ok);
                return Out::toast(message);
            }
            Event::SelfTest(v) => apply_selftest(&t, &v),
            Event::HealthReport(v) => apply_health(&t, &v),
            Event::HotspotState(h) => self.apply_hotspot(w, &h),
            Event::NetTest(n) => self.apply_net(w, &n),
            Event::DbLevel(r) => self.apply_db(w, &r),
            Event::Mixer(m) => self.apply_mixer(w, &m),
            Event::LibraryState(info) => self.apply_library(w, &info),
            Event::AudioRoute {
                split,
                headphone,
                speaker,
            } => {
                t.set_split_routing(split);
                t.set_split_detail(ss(if headphone.is_empty() {
                    "No Bluetooth headphones connected".to_string()
                } else if split {
                    format!(
                        "Music: {headphone}  ·  Alarms: {}",
                        if speaker.is_empty() {
                            "speaker"
                        } else {
                            speaker.as_str()
                        }
                    )
                } else {
                    format!("Headphones: {headphone}")
                }));
            }
            Event::PlaybackSpeed(s) => t.set_play_speed(s),
            Event::SummaryLanguage { default } => t.set_summary_lang(ss(&default)),
            Event::OfflineAi(info) => {
                t.set_ai_mode(ss(&info.mode));
                t.set_ai_size(ss(if info.size_text.is_empty() && info.size_bytes > 0 {
                    fmt_bytes(info.size_bytes)
                } else {
                    info.size_text.clone()
                }));
                t.set_ai_downloaded(info.downloaded);
                t.set_ai_downloading(info.downloading);
                t.set_ai_progress(info.progress.clamp(0.0, 1.0));
                t.set_ai_error(ss(&info.error));
                t.set_ai_loaded(info.loaded);
                t.set_ai_ram(ss(if info.loaded && info.ram_mb > 0 {
                    format!("{} MB RAM", info.ram_mb)
                } else {
                    String::new()
                }));
                t.set_ai_llama(info.llama_server_found);
            }
            Event::OfflineAnswer { text, model: _ } => {
                self.offline_text = text.clone();
                t.set_answer_offline(true);
                w.set_voice_answer_text(ss(&text));
            }
            Event::LockState {
                locked,
                areas,
                lockout_until,
                guest,
            } => return self.apply_lock_state(w, locked, areas, lockout_until, guest),
            Event::Alarms(list) => {
                self.alarms = list;
                self.fill_alarms(w);
            }
            _ => {}
        }
        Out::default()
    }

    /// `Event::Answer`: a normal answer drops the "offline" tag unless it is the offline text itself.
    pub fn answer_seen(&mut self, w: &MainWindow, text: &str) {
        if text != self.offline_text {
            w.global::<Tools>().set_answer_offline(false);
        }
    }

    fn apply_library(&mut self, w: &MainWindow, i: &crate::services::musicsync::LibraryInfo) {
        let t = w.global::<Tools>();
        let known = i.server != "off";
        t.set_lib_known(known);
        let budget = if i.budget_bytes > 0 {
            format!("{} of {}", fmt_bytes(i.bytes), fmt_bytes(i.budget_bytes))
        } else {
            format!("{} (no limit)", fmt_bytes(i.bytes))
        };
        let kept = if i.pinned > 0 {
            format!("  ·  {} kept", i.pinned)
        } else {
            String::new()
        };
        t.set_lib_line(ss(format!("{} tracks  ·  {budget}{kept}", i.tracks)));
        t.set_lib_frac(if i.budget_bytes > 0 {
            (i.bytes as f64 / i.budget_bytes as f64).clamp(0.0, 1.0) as f32
        } else {
            0.0
        });
        let mut q = Vec::new();
        if i.queued > 0 {
            q.push(format!("{} queued", i.queued));
        }
        if !i.downloading.is_empty() {
            q.push(format!("Downloading {}", i.downloading));
        }
        if i.failed > 0 {
            q.push(format!("{} failed", i.failed));
        }
        t.set_lib_queue(ss(q.join("  ·  ")));
        t.set_lib_failed(i.failed as i32);
        t.set_lib_progress(i.progress.clamp(0.0, 1.0));
        let server = match i.server.as_str() {
            "idle" => format!(
                "Up to date{}",
                if i.last_sync.is_empty() {
                    String::new()
                } else {
                    format!("  ·  last sync {}", i.last_sync)
                }
            ),
            "syncing" => "Syncing...".to_string(),
            "not implemented" => "This music server type is not supported yet".to_string(),
            "off" => String::new(),
            other => other.to_string(),
        };
        t.set_lib_server(ss(server));
    }

    fn apply_hotspot(&mut self, w: &MainWindow, h: &HotspotView) {
        let t = w.global::<Tools>();
        t.set_hs_available(h.available);
        t.set_hs_on(h.on);
        t.set_hs_ssid(ss(&h.ssid));
        t.set_hs_clients(h.clients as i32);
        t.set_hs_client_list(model(
            h.client_list
                .iter()
                .map(|c| HsClientUi {
                    ip: ss(&c.ip),
                    mac: ss(&c.mac),
                    name: ss(&c.name),
                })
                .collect(),
        ));
        let tri = |o: Option<bool>| match o {
            Some(true) => 1,
            Some(false) => 0,
            None => -1,
        };
        t.set_hs_adblock(tri(h.adblock));
        t.set_hs_exit(tri(h.exit_node));
        t.set_hs_error(ss(&h.error));
    }

    fn apply_net(&mut self, w: &MainWindow, n: &NetTestView) {
        let t = w.global::<Tools>();
        t.set_net_eth_present(n.eth_present);
        t.set_net_eth_up(n.eth_present && n.eth_carrier);
        t.set_net_eth(ss(if !n.eth_present {
            "no Ethernet port".to_string()
        } else if !n.eth_carrier {
            "no cable".to_string()
        } else {
            let speed = if n.eth_speed_mbps >= 1000 {
                format!("{} Gbit/s", n.eth_speed_mbps as f32 / 1000.0)
            } else if n.eth_speed_mbps > 0 {
                format!("{} Mbit/s", n.eth_speed_mbps)
            } else {
                "link up".to_string()
            };
            if n.eth_duplex.is_empty() {
                speed
            } else {
                format!("{speed}, {} duplex", n.eth_duplex)
            }
        }));
        t.set_net_ip(ss(&n.ip));
        t.set_net_gateway(ss(&n.gateway));
        t.set_net_dns(ss(n.dns.join(", ")));
        t.set_net_wifi(n.wifi_signal_pct.map(|p| p as i32).unwrap_or(-1));
        t.set_net_wifi_ssid(ss(&n.wifi_ssid));
        t.set_net_speed_state(ss(if n.speed_state.is_empty() {
            "idle"
        } else {
            n.speed_state.as_str()
        }));
        let f = |v: Option<f64>, unit: &str| {
            v.map(|x| format!("{x:.1} {unit}"))
                .unwrap_or_else(|| "--".into())
        };
        t.set_net_speed_text(ss(format!(
            "Down {}   Up {}   Ping {}",
            f(n.speed.down_mbps, "Mbit/s"),
            f(n.speed.up_mbps, "Mbit/s"),
            f(n.speed.latency_ms, "ms")
        )));
        t.set_net_speed_error(ss(&n.speed.error));
        t.set_net_scan_state(ss(if n.scan_state.is_empty() {
            "idle"
        } else {
            n.scan_state.as_str()
        }));
        t.set_net_devices(model(
            n.devices
                .iter()
                .map(|d| LanRowUi {
                    ip: ss(&d.ip),
                    label: ss(if d.vendor.is_empty() {
                        d.mac.clone()
                    } else {
                        format!("{}  {}", d.vendor, d.mac)
                    }),
                })
                .collect(),
        ));
    }

    fn apply_db(&mut self, w: &MainWindow, r: &DbReading) {
        let t = w.global::<Tools>();
        t.set_db_has_reading(true);
        t.set_db_now(ss(format!("{:.0}", r.db_a_slow)));
        t.set_db_frac((r.db_a_fast / 110.0).clamp(0.0, 1.0));
        t.set_db_min(ss(format!("{:.0}", r.min)));
        t.set_db_max(ss(format!("{:.0}", r.max)));
        t.set_db_avg(ss(format!("{:.0}", r.avg)));
        t.set_db_calibrated(r.calibrated);
    }

    fn apply_mixer(&mut self, w: &MainWindow, m: &MixerView) {
        let t = w.global::<Tools>();
        t.set_mix_pipewire(m.pipewire_available);
        t.set_mix_streams(model(
            m.streams
                .iter()
                .map(|s| MixStreamUi {
                    id: s.id as i32,
                    name: ss(&s.name),
                    volume: s.volume_pct.min(150) as i32,
                    muted: s.muted,
                })
                .collect(),
        ));
        t.set_mix_monitor(m.monitor_available && m.monitor_brightness.is_some());
        t.set_mix_brightness(m.monitor_brightness.unwrap_or(0) as i32);
        t.set_mix_night_available(m.night_light_available);
        t.set_mix_night(m.night_light_on);
        t.set_mix_temp(m.night_light_temp as i32);
        t.set_mix_pc(m.pc_connected);
        t.set_mix_pc_outputs(model(
            m.pc_outputs
                .iter()
                .map(|o| PcOutUi {
                    name: ss(&o.name),
                    percent: o.percent as i32,
                })
                .collect(),
        ));
        t.set_mix_pc_night(m.pc_night_light_on);
        t.set_mix_pc_temp(m.pc_night_light_temp as i32);
    }
}

// ------------------------------------------------------------------------------------------------------------
// Wiring
// ------------------------------------------------------------------------------------------------------------

/// Runs a UI call against the tools state and does what it asks (the real UI sends the commands on the bus, the
/// simulator answers them with demo events).
pub type Runner = Rc<dyn Fn(&MainWindow, &mut dyn FnMut(&mut ToolsUi, &MainWindow) -> Out) -> Out>;

/// The runner of the real UI: the tools state lives in `UiState`.
pub(super) fn state_runner(state: &Rc<RefCell<UiState>>) -> Runner {
    let st = state.clone();
    Rc::new(move |w, f| {
        let Ok(mut st) = st.try_borrow_mut() else {
            return Out::default();
        };
        let out = f(&mut st.tools, w);
        let ok = out.ok;
        st.finish_tools(w, out);
        Out {
            ok,
            ..Out::default()
        }
    })
}

/// Connect every `Tools` callback to the tools state through `run`.
pub fn wire(win: &MainWindow, run: Runner) {
    let t = win.global::<Tools>();
    macro_rules! cb {
        ($on:ident ($($a:ident),*) => |$s:ident, $w:ident| $body:expr) => {{
            let run = run.clone();
            let weak = win.as_weak();
            t.$on(move |$($a),*| {
                if let Some(w0) = weak.upgrade() {
                    run(&w0, &mut |$s, $w| $body);
                }
            });
        }};
    }
    cb!(on_show() => |s, w| s.show(w));
    cb!(on_open_tool(id) => |s, w| s.open_tool(w, &id));
    cb!(on_back() => |s, w| s.back(w));
    {
        let run = run.clone();
        let weak = win.as_weak();
        t.on_guard(move |area| {
            let Some(w0) = weak.upgrade() else {
                return false;
            };
            run(&w0, &mut |s, w| s.guard(w, &area)).ok
        });
    }
    cb!(on_kb_key(k) => |s, w| s.kb_key(w, &k));
    cb!(on_kb_focus(k) => |s, w| s.kb_focus(w, &k));
    cb!(on_pin_digit(d) => |s, w| s.pin_digit(w, d));
    cb!(on_pin_back() => |s, w| s.pin_back(w));
    cb!(on_pin_cancel() => |s, w| s.pin_cancel(w));
    cb!(on_lock_now() => |s, w| { let _ = (&s, &w); Out::cmd(Command::LockNow) });
    cb!(on_set_guest(on) => |s, w| { let _ = (&s, &w); Out::cmd(Command::SetGuestMode(on)) });
    cb!(on_desktop_go() => |s, w| s.desktop_go(w));
    cb!(on_term_resize(c, r) => |s, w| s.term_resize(w, c, r));
    cb!(on_term_scroll(n) => |s, w| s.term_scroll(w, n));
    cb!(on_term_key(text, ctrl, alt) => |s, w| s.term_key(w, &text, ctrl, alt));
    cb!(on_term_soft(k) => |s, w| s.term_soft(w, &k));
    cb!(on_al_new() => |s, w| s.al_new(w));
    cb!(on_al_edit(id) => |s, w| s.al_edit(w, &id));
    cb!(on_al_step(d) => |s, w| s.al_step(w, d));
    cb!(on_al_save() => |s, w| s.al_save(w));
    cb!(on_al_cancel() => |s, w| { s.close_time_editor(w); Out::default() });
    cb!(on_al_toggle(id, on) => |s, w| { let _ = (&s, &w); alarm_id(&id).map(|id| Out::cmd(Command::AlarmEnable { id, on })).unwrap_or_default() });
    cb!(on_al_delete(id) => |s, w| s.al_delete(w, &id));
    cb!(on_bedtime() => |s, w| s.bedtime(w));
    cb!(on_tn_new() => |s, w| s.tn_new(w));
    cb!(on_tn_edit(id) => |s, w| s.tn_edit(w, &id));
    cb!(on_tn_save() => |s, w| s.tn_save(w));
    cb!(on_tn_cancel() => |s, w| s.tn_cancel(w));
    cb!(on_tn_cycle_kind() => |s, w| s.tn_cycle_kind(w));
    cb!(on_tn_toggle(id) => |s, w| { let _ = &w; s.tn_toggle(&id) });
    cb!(on_tn_delete(id) => |s, w| s.tn_delete(w, &id));
    cb!(on_qr_scan() => |s, w| s.qr_scan(w));
    cb!(on_qr_cancel() => |s, w| s.qr_cancel(w));
    cb!(on_qr_action(id) => |s, w| { let _ = (&s, &w); Out::cmd(Command::QrScanAction { action: id.to_string() }) });
    cb!(on_cin_tab_set(n) => |s, w| s.cin_tab_set(w, n));
    cb!(on_cin_tap(id) => |s, w| s.cin_tap(w, &id));
    cb!(on_cin_up() => |s, w| s.cin_up(w));
    cb!(on_cin_watched(id, on) => |s, w| { let _ = (&s, &w); Out::cmd(Command::CinemaWatched { id: id.to_string(), watched: on }) });
    cb!(on_cin_ctl(key, _v) => |s, w| { let _ = &w; s.cin_ctl(&key) });
    cb!(on_cin_seek(f) => |s, w| { let _ = &w; s.cin_seek(f) });
    cb!(on_cin_rescan() => |s, w| { let _ = (&s, &w); Out::cmd(Command::CinemaScan) });
    cb!(on_wiki_check(id) => |s, w| { let _ = (&s, &w); Out::cmd(Command::WikiCheckSize { pack: id.to_string() }) });
    cb!(on_wiki_download(id) => |s, w| { let _ = (&s, &w); Out::cmd(Command::WikiDownload { pack: id.to_string() }) });
    cb!(on_wiki_cancel(id) => |s, w| { let _ = (&s, &w); Out::cmd(Command::WikiCancel { pack: id.to_string() }) });
    cb!(on_wiki_open_pack(id) => |s, w| s.wiki_open_pack(w, &id));
    cb!(on_wiki_search() => |s, w| s.wiki_search(w));
    cb!(on_wiki_open_hit(i) => |s, w| s.wiki_open_hit(w, i));
    cb!(on_wiki_up() => |s, w| s.wiki_up(w));
    cb!(on_char_tap(c) => |s, w| { let _ = &w; s.char_tap(&c) });
    cb!(on_char_action(a) => |s, w| { let _ = &w; s.char_action(&a) });
    cb!(on_selftest_run() => |s, w| { let _ = (&s, &w); Out::cmd(Command::SelfTestOpen) });
    cb!(on_selftest_action(id) => |s, w| { let _ = (&s, &w); Out::cmd(Command::SelfTestAction { id: id.to_string() }) });
    cb!(on_health_refresh() => |s, w| { let _ = (&s, &w); Out::cmd(Command::HealthRefresh) });
    cb!(on_usb_refresh() => |s, w| { let _ = (&s, &w); Out::cmd(Command::UsbRefresh) });
    cb!(on_usb_eject(d) => |s, w| s.usb_eject(w, &d));
    cb!(on_hs_off() => |s, w| { let _ = (&s, &w); Out::cmd(Command::HotspotOff) });
    cb!(on_hs_refresh() => |s, w| { let _ = (&s, &w); Out::cmd(Command::HotspotRefresh) });
    cb!(on_net_refresh() => |s, w| { let _ = (&s, &w); Out::cmd(Command::NetTestRefresh) });
    cb!(on_net_speed() => |s, w| { let _ = (&s, &w); Out::cmd(Command::NetSpeedTest) });
    cb!(on_net_scan() => |s, w| { let _ = (&s, &w); Out::cmd(Command::NetLanScan) });
    cb!(on_mix_refresh() => |s, w| { let _ = (&s, &w); Out::cmd(Command::MixerRefresh) });
    cb!(on_mix_volume(id, p) => |s, w| { let _ = (&s, &w); Out::cmd(Command::MixerStreamVolume { id: id.max(0) as u32, percent: p.clamp(0, 150) as u8 }) });
    cb!(on_mix_mute(id, m) => |s, w| { let _ = (&s, &w); Out::cmd(Command::MixerStreamMute { id: id.max(0) as u32, muted: m }) });
    cb!(on_mix_brightness_set(p) => |s, w| { let _ = (&s, &w); Out::cmd(Command::MixerMonitorBrightness { percent: p.clamp(0, 100) as u8 }) });
    cb!(on_mix_night_set(on, temp) => |s, w| { let _ = (&s, &w); Out::cmd(Command::MixerNightLight { on, temperature: temp.clamp(1000, 10000) as u32 }) });
    cb!(on_mix_pc_brightness(o, p) => |s, w| { let _ = (&s, &w); Out::cmd(Command::MixerPcBrightness { output: o.to_string(), percent: p.clamp(0, 100) as u8 }) });
    cb!(on_mix_pc_night_set(on, temp) => |s, w| { let _ = (&s, &w); Out::cmd(Command::MixerPcNightLight { on, temperature: temp.clamp(1000, 10000) as u32 }) });
    cb!(on_lib_sync() => |s, w| { let _ = (&s, &w); Out::cmd(Command::MusicSync) });
    cb!(on_lib_retry() => |s, w| { let _ = (&s, &w); Out::cmd(Command::MusicRetryDownloads) });
    cb!(on_lib_pin() => |s, w| { let _ = (&s, &w); Out::cmd(Command::MusicPinCurrent) });
    cb!(on_ai_set(m) => |s, w| { let _ = (&s, &w); Out::cmd(Command::SetOfflineAi(m.to_string())) });
    cb!(on_ai_download() => |s, w| { let _ = (&s, &w); Out::cmd(Command::OfflineAiDownload) });
    cb!(on_ai_cancel() => |s, w| { let _ = (&s, &w); Out::cmd(Command::OfflineAiCancel) });
    cb!(on_split_set(on) => |s, w| { let _ = (&s, &w); Out::cmd(Command::SetSplitRouting(on)) });
    cb!(on_db_cal_key(k) => |s, w| s.db_cal_key(w, k.as_str()));
    cb!(on_db_cal_set() => |s, w| s.db_cal_set(w));
    cb!(on_speed_step(d) => |s, w| s.speed_step(w, d));
    cb!(on_summary_lang_set(l) => |s, w| { let _ = (&s, &w); Out::cmd(Command::SetSummaryLanguage(l.to_string())) });
}

// ---------------------------------------------------------------- alarms

fn alarm_id(id: &str) -> Option<u64> {
    id.trim().parse().ok()
}

/// `(time, am/pm)` of an alarm for the clock setting: `("07:05", "")` or `("7:05", "AM")`.
pub fn alarm_time_parts(hour: u8, minute: u8, use_24h: bool) -> (String, String) {
    if use_24h {
        (format!("{hour:02}:{minute:02}"), String::new())
    } else {
        let h12 = (hour + 11) % 12 + 1;
        (
            format!("{h12}:{minute:02}"),
            if hour < 12 { "AM" } else { "PM" }.into(),
        )
    }
}

/// The quiet clock indicator: the time of the next switched-on alarm ("" = none).
pub fn next_alarm_text(
    alarms: &[AlarmView],
    now: chrono::DateTime<chrono::Local>,
    use_24h: bool,
) -> String {
    match crate::services::timers::next_alarm_at(alarms, now) {
        Some((_, a)) => {
            let (t, ampm) = alarm_time_parts(a.hour, a.minute, use_24h);
            if ampm.is_empty() {
                t
            } else {
                format!("{t} {ampm}")
            }
        }
        None => String::new(),
    }
}

/// Minute of the day after a step of the time editor, wrapping around midnight. A ±5 touch step lands on a
/// multiple of five (07:03 + 5 = 07:05); the knob's ±1 and the ±60 hour steps keep the minutes as they are.
pub fn step_minute_of_day(current: i32, delta: i32) -> i32 {
    let day = 24 * 60;
    let cur = current.rem_euclid(day);
    let next = if delta.abs() == 5 && cur % 5 != 0 {
        if delta > 0 {
            (cur / 5 + 1) * 5
        } else {
            (cur / 5) * 5
        }
    } else {
        cur + delta
    };
    next.rem_euclid(day)
}

impl ToolsUi {
    /// The rows of the Alarms screen and the next-alarm indicator of the clock.
    pub fn fill_alarms(&mut self, w: &MainWindow) {
        let h24 = w.get_setting_24h();
        let t = w.global::<Tools>();
        t.set_al_24h(h24);
        let rows: Vec<AlarmRowUi> = self
            .alarms
            .iter()
            .map(|a| {
                let (time, ampm) = alarm_time_parts(a.hour, a.minute, h24);
                let repeat = if a.repeat_daily { "Every day" } else { "Once" };
                let sub = if a.label.trim().is_empty() {
                    repeat.to_string()
                } else {
                    format!("{repeat} · {}", a.label.trim())
                };
                AlarmRowUi {
                    id: ss(a.id.to_string()),
                    time: ss(time),
                    ampm: ss(ampm),
                    sub: ss(sub),
                    enabled: a.enabled,
                }
            })
            .collect();
        t.set_alarms(model(rows));
        self.refresh_next_alarm(w);
    }

    /// Called every minute too: which alarm is next changes as the clock passes them.
    pub fn refresh_next_alarm(&self, w: &MainWindow) {
        let text = next_alarm_text(&self.alarms, chrono::Local::now(), w.get_setting_24h());
        let pack = w.global::<Pack>();
        if pack.get_next_alarm() != text.as_str() {
            pack.set_next_alarm(ss(text));
        }
    }

    fn open_time_editor(&mut self, w: &MainWindow, id: &str, minute_of_day: i32) {
        let t = w.global::<Tools>();
        t.set_al_confirm("".into());
        t.set_al_24h(w.get_setting_24h());
        t.set_al_edit_id(ss(id));
        t.set_al_edit_min(minute_of_day.rem_euclid(24 * 60));
        t.set_al_edit_open(true);
        crate::knob::set_time_edit(true);
    }

    pub fn close_time_editor(&mut self, w: &MainWindow) {
        w.global::<Tools>().set_al_edit_open(false);
        crate::knob::set_time_edit(false);
    }

    /// The editor really is on screen (the knob capture heals itself if it is not).
    fn time_editor_shown(w: &MainWindow) -> bool {
        let t = w.global::<Tools>();
        t.get_open() && t.get_tool() == "alarms" && t.get_al_edit_open()
    }

    pub fn al_new(&mut self, w: &MainWindow) -> Out {
        self.open_time_editor(w, "", 7 * 60);
        Out::default()
    }

    pub fn al_edit(&mut self, w: &MainWindow, id: &str) -> Out {
        let Some(a) = alarm_id(id).and_then(|id| self.alarms.iter().find(|a| a.id == id)) else {
            return Out::default();
        };
        let m = i32::from(a.hour) * 60 + i32::from(a.minute);
        self.open_time_editor(w, id, m);
        Out::default()
    }

    pub fn al_step(&mut self, w: &MainWindow, delta: i32) -> Out {
        let t = w.global::<Tools>();
        t.set_al_edit_min(step_minute_of_day(t.get_al_edit_min(), delta));
        Out::default()
    }

    /// The knob turned while the editor is open: one minute per detent.
    pub fn al_dial(&mut self, w: &MainWindow, steps: i32) -> Out {
        if !Self::time_editor_shown(w) {
            crate::knob::set_time_edit(false);
            return Out::default();
        }
        self.al_step(w, steps)
    }

    /// The knob click while the editor is open.
    pub fn al_dial_press(&mut self, w: &MainWindow) -> Out {
        if !Self::time_editor_shown(w) {
            crate::knob::set_time_edit(false);
            return Out::default();
        }
        self.al_save(w)
    }

    pub fn al_save(&mut self, w: &MainWindow) -> Out {
        let t = w.global::<Tools>();
        let m = t.get_al_edit_min().rem_euclid(24 * 60);
        let (hour, minute) = ((m / 60) as u8, (m % 60) as u8);
        let id = t.get_al_edit_id().to_string();
        self.close_time_editor(w);
        let cmd = match alarm_id(&id) {
            Some(id) => Command::AlarmSetTime { id, hour, minute },
            None => Command::AlarmAdd { hour, minute },
        };
        let (time, ampm) = alarm_time_parts(hour, minute, w.get_setting_24h());
        let mut out = Out::toast(format!(
            "Alarm set for {time}{}",
            if ampm.is_empty() {
                String::new()
            } else {
                format!(" {ampm}")
            }
        ));
        out.push(cmd);
        out
    }

    /// First tap asks, the second deletes; "" = keep.
    pub fn al_delete(&mut self, w: &MainWindow, id: &str) -> Out {
        let t = w.global::<Tools>();
        if id.is_empty() {
            t.set_al_confirm("".into());
            return Out::default();
        }
        if t.get_al_confirm() != id {
            t.set_al_confirm(ss(id));
            return Out::default();
        }
        t.set_al_confirm("".into());
        alarm_id(id)
            .map(|id| Out::cmd(Command::AlarmDelete(id)))
            .unwrap_or_default()
    }

    /// The Bedtime button and tile: start the routine, or end it when it is on.
    pub fn bedtime(&mut self, w: &MainWindow) -> Out {
        Out::cmd(Command::Bedtime(!w.global::<Pack>().get_bedtime()))
    }
}

/// What the Carry switch asks for: with Carry off, the default profile ("school" unless Settings says "carry"); with
/// any profile on, "off".
pub fn carry_switch_target(mode: &str, default_profile: &str) -> &'static str {
    match mode {
        "school" | "carry" => "off",
        _ if default_profile == "carry" => "carry",
        _ => "school",
    }
}

/// The reference reading typed on the calibration pad: a number from 30 to 130 dB (what the service accepts).
pub fn parse_reference_db(text: &str) -> Result<f32, &'static str> {
    let v: f32 = text.trim().parse().map_err(|_| "Type a number first")?;
    if (30.0..=130.0).contains(&v) {
        Ok(v)
    } else {
        Err("Use a value from 30 to 130 dB")
    }
}

impl UiState {
    /// Send what a Tools call asked for and show its toast.
    pub(super) fn finish_tools(&mut self, w: &MainWindow, out: Out) {
        for c in out.cmds {
            self.emit_ui_cmd(w, c);
        }
        if let Some(t) = out.toast {
            self.show_toast(w, t);
        }
    }

    /// A bus event of the Tools / media / lock families.
    pub(super) fn tools_event(&mut self, w: &MainWindow, ev: Event) {
        let out = self.tools.apply(w, ev);
        // Commands from an event (the action behind a PIN pad) go straight on the bus, without waking the screen.
        for c in out.cmds {
            self.bus.send(c);
        }
        if let Some(t) = out.toast {
            self.show_toast(w, t);
        }
    }

    /// Once per tick.
    pub(super) fn tools_tick(&mut self, w: &MainWindow) {
        let out = self.tools.tick(w, daily::now_ms());
        for c in out.cmds {
            self.bus.send(c);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::tools_demo as demo;
    use super::*;

    #[test]
    fn alarm_times_follow_the_clock_setting_and_the_editor_steps_wrap() {
        assert_eq!(
            alarm_time_parts(7, 5, true),
            ("07:05".to_string(), String::new())
        );
        assert_eq!(
            alarm_time_parts(0, 30, false),
            ("12:30".to_string(), "AM".to_string())
        );
        assert_eq!(
            alarm_time_parts(12, 0, false),
            ("12:00".to_string(), "PM".to_string())
        );
        assert_eq!(
            alarm_time_parts(23, 59, false),
            ("11:59".to_string(), "PM".to_string())
        );
        assert_eq!(
            step_minute_of_day(7 * 60 + 3, 5),
            7 * 60 + 5,
            "a touch step lands on five"
        );
        assert_eq!(step_minute_of_day(7 * 60 + 3, -5), 7 * 60);
        assert_eq!(step_minute_of_day(7 * 60, 5), 7 * 60 + 5);
        assert_eq!(
            step_minute_of_day(23 * 60 + 59, 1),
            0,
            "the knob wraps past midnight"
        );
        assert_eq!(step_minute_of_day(0, -1), 23 * 60 + 59);
        assert_eq!(step_minute_of_day(23 * 60 + 10, 60), 10);
        assert_eq!(step_minute_of_day(30, -60), 23 * 60 + 30);
        let a = |id, hour, minute, enabled| AlarmView {
            id,
            hour,
            minute,
            label: String::new(),
            repeat_daily: true,
            enabled,
        };
        let now =
            chrono::TimeZone::with_ymd_and_hms(&chrono::Local, 2026, 12, 9, 23, 0, 0).unwrap();
        assert_eq!(
            next_alarm_text(&[a(1, 7, 0, true), a(2, 6, 0, false)], now, true),
            "07:00"
        );
        assert_eq!(next_alarm_text(&[a(1, 7, 0, true)], now, false), "7:00 AM");
        assert_eq!(next_alarm_text(&[a(2, 6, 0, false)], now, true), "");
    }
    use crate::bus::Bus;
    use crate::services::tooltypes::*;
    use std::time::Instant;
    use tokio::sync::broadcast::Receiver;

    fn drain(rx: &mut Receiver<Command>) -> Vec<Command> {
        let mut v = Vec::new();
        while let Ok(c) = rx.try_recv() {
            v.push(c);
        }
        v
    }

    /// One test body: the offscreen platform is process-global, so the cases share one window.
    /// Called from `ui::tests::ui_events_and_callbacks_wire_correctly`: Slint binds the platform to
    /// the thread that installed it, so every window test has to run on that one test thread.
    pub(crate) async fn tools_lock_and_settings_behave() {
        let _window = super::super::ensure_offscreen_platform(480, 320);
        let win = MainWindow::new().unwrap();
        let bus = Bus::new();
        let mut rx = bus.subscribe_commands();
        let (settings_tx, _rx) = tokio::sync::watch::channel(crate::bus::UiSettings::default());
        let state = Rc::new(RefCell::new(UiState {
            bus: bus.clone(),
            rt: tokio::runtime::Handle::current(),
            http: reqwest::Client::new(),
            settings: crate::bus::UiSettings::default(),
            settings_tx,
            night_mode: false,
            sunrise_progress: 0.0,
            backlight: super::super::backlight::BacklightController::with_sysfs(
                0.85,
                None,
                Instant::now(),
            ),
            track: None,
            cover_url: String::new(),
            cover_gen: 0,
            cover_palette: None,
            lyrics: Vec::new(),
            pos_s: 0.0,
            dur_s: 0.0,
            timers: Vec::new(),
            recipe: None,
            recipe_step: 0,
            recipe_image_url: String::new(),
            recipe_photo_gen: 0,
            toast_gen: 0,
            last_time_str: String::new(),
            last_ampm_str: String::new(),
            last_date_str: String::new(),
            pack: pack::PackState::new((480, 320)),
            slides: super::super::slides::SlidesUi::default(),
            daily: daily::DailyUi::default(),
            tools: ToolsUi::default(),
        }));
        pack::PackState::install(&state.borrow().pack, &win);
        super::super::wire_callbacks(&state, &win);
        let t = win.global::<Tools>();
        let ev = |e: Event| state.borrow_mut().handle_event(&win, e);
        let tap = |f: &dyn Fn()| {
            f();
            drain(&mut rx.resubscribe())
        };
        let _ = tap;

        // ---- each tool opens and closes with the right commands
        let cases: [(&str, Command, Option<Command>); 8] = [
            (
                "terminal",
                Command::TermOpen { cols: 0, rows: 0 },
                Some(Command::TermClose),
            ),
            ("qr", Command::QrScanCancel, Some(Command::QrScanCancel)),
            (
                "db",
                Command::DbMeter { on: true },
                Some(Command::DbMeter { on: false }),
            ),
            ("usb", Command::UsbRefresh, None),
            ("hotspot", Command::HotspotRefresh, None),
            ("mixer", Command::MixerRefresh, None),
            (
                "selftest",
                Command::SelfTestOpen,
                Some(Command::SelfTestClose),
            ),
            ("health", Command::HealthRefresh, None),
        ];
        // The launcher is the Tools / Info slide: `show` goes there, only a tool screen covers the slides.
        t.invoke_show();
        assert!(!t.get_open());
        assert_eq!(
            win.global::<Pack>().get_slide(),
            crate::ui::slides::SLIDE_TOOLS
        );
        drain(&mut rx);
        for (id, open_cmd, close_cmd) in cases {
            t.invoke_open_tool(id.into());
            let got = drain(&mut rx);
            assert_eq!(t.get_tool(), id);
            assert!(t.get_open(), "{id} covers the slides");
            match (&open_cmd, id) {
                (Command::TermOpen { .. }, _) => assert!(
                    matches!(got.first(), Some(Command::TermOpen { cols, rows }) if *cols >= 20 && *rows >= 5),
                    "{got:?}"
                ),
                (Command::QrScanCancel, _) => assert!(got.is_empty(), "{got:?}"),
                (c, _) => assert_eq!(got.first(), Some(c), "{id}"),
            }
            t.invoke_back();
            let got = drain(&mut rx);
            assert_eq!(t.get_tool(), "");
            assert!(
                !t.get_open(),
                "back from {id} lands on the Tools / Info slide"
            );
            assert_eq!(got.first(), close_cmd.as_ref(), "{id}");
        }
        // The former slides and the former stats card are tools now.
        win.global::<Pack>().set_sheet_name("pinout.md".into());
        for (id, open_cmd) in [
            ("cheats", Some(Command::OpenCheatsheet("pinout.md".into()))),
            (
                "markets",
                Some(Command::SlideShown(crate::services::slides::SLIDE_MARKETS)),
            ),
            ("stats", None),
        ] {
            t.invoke_open_tool(id.into());
            assert!(t.get_open() && t.get_tool() == id, "{id}");
            assert_eq!(drain(&mut rx).first(), open_cmd.as_ref(), "{id}");
            t.invoke_back();
            assert!(!t.get_open() && t.get_tool() == "", "{id}");
        }
        win.global::<Pack>().set_sheet_name("".into());
        drain(&mut rx);

        // ---- alarms: the list, the next-alarm indicator, the editor (touch and knob), on / off, delete, bedtime
        win.set_setting_24h(true);
        ev(Event::Alarms(demo::demo_alarms()));
        assert_eq!(t.get_alarms().row_count(), 2);
        let first = t.get_alarms().row_data(0).unwrap();
        assert_eq!(
            (first.time.as_str(), first.sub.as_str(), first.enabled),
            ("06:45", "Every day · Work", true)
        );
        assert_eq!(
            win.global::<Pack>().get_next_alarm(),
            "06:45",
            "the off alarm is never next"
        );
        t.invoke_open_tool("alarms".into());
        assert!(t.get_open() && t.get_tool() == "alarms");
        assert!(drain(&mut rx).is_empty());
        t.invoke_al_new();
        assert!(
            t.get_al_edit_open() && crate::knob::time_edit(),
            "the knob belongs to the editor"
        );
        t.invoke_al_step(60);
        t.invoke_al_step(5);
        state.borrow_mut().tools.al_dial(&win, -2);
        assert_eq!(t.get_al_edit_min(), 8 * 60 + 3);
        let out = state.borrow_mut().tools.al_dial_press(&win);
        assert_eq!(out.cmds, vec![Command::AlarmAdd { hour: 8, minute: 3 }]);
        assert!(
            !t.get_al_edit_open() && !crate::knob::time_edit(),
            "saved: the knob is free again"
        );
        t.invoke_al_edit("11".into());
        assert_eq!(t.get_al_edit_min(), 6 * 60 + 45);
        t.invoke_al_step(-60);
        t.invoke_al_save();
        assert_eq!(
            drain(&mut rx),
            vec![Command::AlarmSetTime {
                id: 11,
                hour: 5,
                minute: 45
            }]
        );
        t.invoke_al_toggle("12".into(), true);
        assert_eq!(
            drain(&mut rx),
            vec![Command::AlarmEnable { id: 12, on: true }]
        );
        t.invoke_al_delete("12".into());
        assert!(drain(&mut rx).is_empty(), "the first tap only asks");
        assert_eq!(t.get_al_confirm(), "12");
        t.invoke_al_delete("12".into());
        assert_eq!(drain(&mut rx), vec![Command::AlarmDelete(12)]);
        t.invoke_bedtime();
        assert_eq!(drain(&mut rx), vec![Command::Bedtime(true)]);
        win.global::<Pack>().set_bedtime(true);
        t.invoke_open_tool("bedtime".into());
        assert_eq!(
            drain(&mut rx),
            vec![Command::Bedtime(false)],
            "the tile switches a running routine off"
        );
        // A stale knob capture heals itself: the turn is dropped and the knob is free again.
        t.invoke_al_new();
        t.invoke_back();
        assert!(!crate::knob::time_edit(), "leaving the tool frees the knob");
        crate::knob::set_time_edit(true);
        assert!(state.borrow_mut().tools.al_dial(&win, 3).cmds.is_empty());
        assert!(!crate::knob::time_edit());
        win.global::<Pack>().set_bedtime(false);
        ev(Event::Alarms(Vec::new()));
        assert_eq!(win.global::<Pack>().get_next_alarm(), "");
        assert!(
            win.get_toast_visible() && win.get_toast_text().starts_with("Alarm set for"),
            "saving says so"
        );
        win.set_toast_visible(false);
        drain(&mut rx);

        // ---- terminal grid fills from a TermScreen, hardware keys become bytes
        t.invoke_show();
        t.invoke_open_tool("terminal".into());
        drain(&mut rx);
        ev(Event::TermOutput(demo::term_screen("ls", 12, 0)));
        assert_eq!(t.get_term_lines().row_count(), 12);
        let first = t.get_term_lines().row_data(0).unwrap();
        assert!(first.runs.row_count() >= 3);
        assert_eq!(first.runs.row_data(0).unwrap().col, 0);
        assert!(t.get_term_cursor_visible());
        t.invoke_term_key("a".into(), false, false);
        t.invoke_term_key("c".into(), true, false);
        t.invoke_term_soft("esc".into());
        t.invoke_term_soft("ctrl".into());
        assert!(t.get_term_ctrl());
        t.invoke_term_soft("d".into());
        assert!(!t.get_term_ctrl());
        t.invoke_term_scroll(3);
        assert_eq!(
            drain(&mut rx),
            vec![
                Command::TermInput(b"a".to_vec()),
                Command::TermInput(vec![3]),
                Command::TermInput(vec![0x1b]),
                Command::TermInput(vec![4]),
                Command::TermScroll(3)
            ]
        );
        t.invoke_back();
        drain(&mut rx);

        // ---- eject sends the chosen device only
        t.invoke_open_tool("usb".into());
        ev(Event::UsbDrives(demo::usb_drives()));
        drain(&mut rx);
        t.invoke_usb_eject("/dev/sdb1".into());
        t.invoke_usb_eject("/dev/nothing".into());
        assert_eq!(
            drain(&mut rx),
            vec![Command::UsbEject {
                device: "/dev/sdb1".into()
            }]
        );
        t.invoke_back();

        // ---- hotspot OFF
        t.invoke_open_tool("hotspot".into());
        ev(Event::HotspotState(demo::hotspot(true)));
        assert!(t.get_hs_on());
        assert_eq!(t.get_hs_clients(), 3);
        assert_eq!(t.get_hs_client_list().row_count(), 3);
        assert_eq!(
            t.get_hs_client_list().row_data(0).unwrap().name.as_str(),
            "pixel-7"
        );
        drain(&mut rx);
        t.invoke_hs_off();
        assert_eq!(drain(&mut rx), vec![Command::HotspotOff]);
        t.invoke_back();

        // ---- noise meter calibration pad: keys, validation, command
        t.invoke_open_tool("db".into());
        drain(&mut rx);
        for k in ["6", "2", ".", ".", "5", "<", "5"] {
            t.invoke_db_cal_key(k.into());
        }
        assert_eq!(t.get_db_cal_text().as_str(), "62.5");
        t.set_db_cal_text("12".into());
        t.invoke_db_cal_set();
        assert!(t.get_db_cal_error().as_str().contains("30 to 130") && drain(&mut rx).is_empty());
        t.set_db_cal_text("62.5".into());
        t.invoke_db_cal_set();
        assert!(!t.get_db_cal_open());
        assert_eq!(
            drain(&mut rx),
            vec![Command::DbCalibrate { reference_db: 62.5 }]
        );
        assert!(
            parse_reference_db("").is_err()
                && parse_reference_db("131").is_err()
                && parse_reference_db("30").is_ok()
        );
        t.invoke_back();

        // ---- display hand-over keeps animations off until it ends
        win.set_animations_enabled(true);
        ev(Event::DisplayHandover { to_player: true });
        assert!(t.get_handover());
        assert!(!win.get_animations_enabled());
        ev(Event::DisplayHandover { to_player: false });
        assert!(!t.get_handover());
        assert!(win.get_animations_enabled());

        // ---- offline AI buttons and the size text before the download
        ev(Event::OfflineAi(demo::offline_ai(
            "2b", false, false, false,
        )));
        assert_eq!(t.get_ai_size(), "about 1.6 GB");
        assert!(!t.get_ai_llama());
        drain(&mut rx);
        t.invoke_ai_set("3b".into());
        t.invoke_ai_download();
        t.invoke_ai_cancel();
        t.invoke_split_set(true);
        t.invoke_speed_step(1);
        t.invoke_summary_lang_set("DE".into());
        t.invoke_lib_sync();
        assert_eq!(
            drain(&mut rx),
            vec![
                Command::SetOfflineAi("3b".into()),
                Command::OfflineAiDownload,
                Command::OfflineAiCancel,
                Command::SetSplitRouting(true),
                Command::PlaybackSpeedDelta(1),
                Command::SetSummaryLanguage("DE".into()),
                Command::MusicSync,
            ]
        );
        ev(Event::OfflineAnswer {
            text: "Vienna.".into(),
            model: "x".into(),
        });
        assert!(t.get_answer_offline());
        ev(Event::Answer {
            text: "Something else".into(),
        });
        assert!(!t.get_answer_offline());

        // ---- PIN pad: protected areas ask while locked, open when unlocked, digits never stay
        ev(Event::LockState {
            locked: true,
            areas: demo::all_areas(),
            lockout_until: 0,
            guest: false,
        });
        assert!(t.get_locked() && t.get_lock_terminal());
        drain(&mut rx);
        t.invoke_open_tool("terminal".into());
        assert!(t.get_pin_open());
        assert_eq!(t.get_tool(), "");
        assert!(drain(&mut rx).is_empty());
        for d in [1, 2, 3] {
            t.invoke_pin_digit(d);
        }
        assert_eq!(t.get_pin_len(), 3);
        t.invoke_pin_digit(4);
        assert_eq!(t.get_pin_len(), 0, "dots reset at once");
        assert_eq!(drain(&mut rx), vec![Command::UnlockPin("1234".into())]);
        assert!(state.borrow().tools.pin.is_empty());
        // wrong PIN: shake, tries on the pad, no toast
        let shake = t.get_pin_shake();
        ev(Event::Toast("Wrong PIN (3 tries left)".into()));
        assert_eq!(t.get_pin_info(), "Wrong PIN, 3 tries left");
        assert_eq!(t.get_pin_shake(), shake + 1);
        assert!(!win.get_toast_visible());
        // lockout text
        for d in [9, 9, 9, 9] {
            t.invoke_pin_digit(d);
        }
        drain(&mut rx);
        ev(Event::Toast("Too many tries. Wait 42 s".into()));
        assert!(t.get_pin_locked_out());
        assert!(
            t.get_pin_info()
                .starts_with("Too many tries. Try again in 0:4"),
            "{}",
            t.get_pin_info()
        );
        for d in [1, 2, 3, 4] {
            t.invoke_pin_digit(d);
        }
        assert!(drain(&mut rx).is_empty(), "no PIN is sent during a lockout");
        // unlocked: the pad closes and the waiting tool opens
        ev(Event::LockState {
            locked: false,
            areas: demo::all_areas(),
            lockout_until: 0,
            guest: false,
        });
        assert!(!t.get_pin_open());
        assert_eq!(t.get_tool(), "terminal");
        assert!(matches!(
            drain(&mut rx).first(),
            Some(Command::TermOpen { .. })
        ));
        // closing the lock closes the protected tool
        ev(Event::LockState {
            locked: true,
            areas: demo::all_areas(),
            lockout_until: 0,
            guest: false,
        });
        assert_eq!(t.get_tool(), "");
        assert!(drain(&mut rx).contains(&Command::TermClose));
        // meetings tab and deck tiles are gated too
        assert!(!t.invoke_guard("meetings".into()));
        assert!(t.get_pin_open());
        t.invoke_pin_cancel();
        assert!(t.invoke_guard("something_else".into()));
        win.global::<Pack>().invoke_deck_tap("lock".into());
        assert!(t.get_pin_open());
        assert!(drain(&mut rx).is_empty());
        t.invoke_pin_cancel();
        ev(Event::LockState {
            locked: false,
            areas: demo::all_areas(),
            lockout_until: 0,
            guest: false,
        });
        t.invoke_lock_now();
        t.invoke_set_guest(true);
        assert_eq!(
            drain(&mut rx),
            vec![Command::LockNow, Command::SetGuestMode(true)]
        );
        // The switch shows what the lock service reports, not what was tapped.
        assert!(!t.get_guest_mode());
        ev(Event::LockState {
            locked: true,
            areas: demo::all_areas(),
            lockout_until: 0,
            guest: true,
        });
        assert!(t.get_guest_mode());
        ev(Event::LockState {
            locked: false,
            areas: demo::all_areas(),
            lockout_until: 0,
            guest: false,
        });
        assert!(!t.get_guest_mode());
        assert!(t.invoke_guard("meetings".into()));

        // ---- Desktop Mode: dialog, the confirm sends the command
        t.invoke_open_tool("desktop".into());
        assert!(t.get_desktop_confirm());
        t.invoke_desktop_go();
        assert!(!t.get_desktop_confirm());
        assert_eq!(drain(&mut rx), vec![Command::EnterDesktopMode]);

        // ---- the grid: switches, then launchers; the System folder holds the rest
        let ids = |m: slint::ModelRc<crate::ui::TileUi>| {
            (0..m.row_count())
                .map(|i| m.row_data(i).unwrap().id.to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(t.get_switch_tiles()), ["carry", "bedtime", "call"]);
        let main = ids(t.get_main_tiles());
        assert_eq!(
            main,
            [
                "alarms", "studyhub", "record", "stemref", "cheats", "markets", "cinema", "qr",
                "mixer", "stats", "guest", "system"
            ]
        );
        assert_eq!(ids(t.get_system_tiles()), SYSTEM_TOOLS);
        for gone in ["schoolcarry", "travel", "cardash"]
            .iter()
            .chain(SYSTEM_TOOLS.iter())
        {
            assert!(
                !main.contains(&gone.to_string()),
                "{gone} is not on the main grid"
            );
        }
        for tile in
            (0..t.get_main_tiles().row_count()).map(|i| t.get_main_tiles().row_data(i).unwrap())
        {
            assert!(
                tile.label.chars().count() <= 14,
                "{} fits a 480 x 320 tile",
                tile.label
            );
        }

        // ---- System folder: open, a tool, back to the folder, back to the Tools / Info slide
        t.invoke_show();
        drain(&mut rx);
        t.invoke_open_tool("system".into());
        assert!(
            t.get_open() && t.get_tool() == "" && t.get_folder() == "system",
            "the folder covers the slides"
        );
        assert!(drain(&mut rx).is_empty());
        t.invoke_open_tool("hotspot".into());
        assert_eq!(
            (t.get_tool().as_str(), t.get_folder().as_str()),
            ("hotspot", "system")
        );
        assert_eq!(drain(&mut rx), vec![Command::HotspotRefresh]);
        t.invoke_back();
        assert!(
            t.get_open() && t.get_tool() == "" && t.get_folder() == "system",
            "back from a folder tool: the folder"
        );
        t.invoke_open_tool("db".into());
        t.invoke_back();
        assert_eq!(
            drain(&mut rx),
            vec![
                Command::DbMeter { on: true },
                Command::DbMeter { on: false }
            ],
            "its close command still goes out"
        );
        assert!(t.get_open() && t.get_folder() == "system");
        t.invoke_back();
        assert!(
            !t.get_open() && t.get_folder() == "" && t.get_tool() == "",
            "back from the folder: the Tools / Info slide"
        );
        assert_eq!(
            win.global::<Pack>().get_slide(),
            crate::ui::slides::SLIDE_TOOLS
        );
        // A folder tool opened from anywhere else goes back to where it came from.
        t.invoke_open_tool("net".into());
        t.invoke_back();
        assert!(!t.get_open() && t.get_folder() == "");
        // A main-grid tool leaves the folder behind; `show` (Stream Deck, Settings) does too.
        t.invoke_open_tool("system".into());
        t.invoke_open_tool("cheats".into());
        assert_eq!(t.get_folder(), "");
        t.invoke_back();
        assert!(!t.get_open());
        t.invoke_open_tool("system".into());
        t.invoke_show();
        assert!(!t.get_open() && t.get_folder() == "");
        // The screen going off closes a folder tool that must not outlive it; the folder stays underneath.
        t.invoke_open_tool("system".into());
        t.invoke_open_tool("db".into());
        win.set_screen_off(true);
        state.borrow_mut().tools.tick(&win, 0);
        win.set_screen_off(false);
        assert!(t.get_open() && t.get_tool() == "" && t.get_folder() == "system");
        t.invoke_back();
        drain(&mut rx);

        // ---- PIN-locked tiles inside the folder: the pad asks, the tool opens, back is the folder
        ev(Event::LockState {
            locked: true,
            areas: demo::all_areas(),
            lockout_until: 0,
            guest: false,
        });
        assert!(
            t.get_lock_terminal() && t.get_lock_tunnels() && t.get_lock_desktop(),
            "the folder tiles show their lock"
        );
        t.invoke_open_tool("system".into());
        for id in ["terminal", "tunnels", "desktop"] {
            t.invoke_open_tool(id.into());
            assert!(t.get_pin_open(), "{id} asks for the PIN");
            assert!(
                t.get_tool() == "" && !t.get_desktop_confirm() && t.get_folder() == "system",
                "{id}: the folder stays"
            );
            assert!(drain(&mut rx).is_empty());
            t.invoke_pin_cancel();
        }
        // Mixer, QR scan, hotspot and USB are behind the lock too (areas appended after the first eight).
        ev(Event::LockState {
            locked: true,
            areas: [
                demo::all_areas(),
                ["mixer", "qr_scan", "hotspot", "usb"]
                    .iter()
                    .map(|s| s.to_string())
                    .collect(),
            ]
            .concat(),
            lockout_until: 0,
            guest: false,
        });
        for id in ["mixer", "qr", "hotspot", "usb"] {
            t.invoke_open_tool(id.into());
            assert!(t.get_pin_open(), "{id} asks for the PIN");
            assert!(t.get_tool() == "", "{id} stays closed while locked");
            assert!(
                drain(&mut rx).is_empty(),
                "{id}: no command leaves while locked"
            );
            t.invoke_pin_cancel();
        }
        t.invoke_open_tool("tunnels".into());
        ev(Event::LockState {
            locked: false,
            areas: demo::all_areas(),
            lockout_until: 0,
            guest: false,
        });
        assert!(!t.get_pin_open());
        assert_eq!(
            (t.get_tool().as_str(), t.get_folder().as_str()),
            ("tunnels", "system")
        );
        assert_eq!(drain(&mut rx), vec![Command::TunnelsRefresh]);
        t.invoke_back();
        assert!(t.get_open() && t.get_tool() == "" && t.get_folder() == "system");
        // Desktop from the folder: the dialog over the folder; cancelling it leaves the folder open.
        t.invoke_open_tool("desktop".into());
        assert!(t.get_desktop_confirm() && t.get_open());
        t.invoke_back();
        assert!(t.get_desktop_confirm(), "back waits for the dialog");
        t.set_desktop_confirm(false);
        assert!(t.get_open() && t.get_folder() == "system");
        t.invoke_back();
        assert!(!t.get_open());
        drain(&mut rx);

        // ---- tunnels: validation and save
        assert!(build_spec(
            &TunnelSpec::default(),
            "n",
            "h",
            "",
            "22",
            "local",
            "8080",
            ""
        )
        .is_err());
        assert!(build_spec(
            &TunnelSpec::default(),
            "n",
            "h",
            "",
            "99999",
            "dynamic",
            "1080",
            ""
        )
        .is_err());
        let ok = build_spec(
            &TunnelSpec::default(),
            "n",
            "h",
            "u",
            "",
            "dynamic",
            "1080",
            "",
        )
        .unwrap();
        assert_eq!((ok.port, ok.forwards[0].kind.as_str()), (22, "dynamic"));

        // ---- ScreenSleep: sleeps when eligible, ignored while ringing, a touch wakes it
        win.set_ringing_active(true);
        ev(Event::ScreenSleep);
        assert!(!win.get_screen_off());
        win.set_ringing_active(false);
        ev(Event::ScreenSleep);
        assert!(win.get_screen_off());
        ev(Event::WakeScreen);
        assert!(!win.get_screen_off());
    }

    #[test]
    fn the_carry_switch_starts_the_default_profile_and_ends_any() {
        assert_eq!(carry_switch_target("off", "school"), "school");
        assert_eq!(carry_switch_target("off", "carry"), "carry");
        assert_eq!(
            carry_switch_target("off", ""),
            "school",
            "no setting yet: School"
        );
        assert_eq!(carry_switch_target("off", "travel"), "school");
        for default in ["school", "carry"] {
            assert_eq!(carry_switch_target("school", default), "off");
            assert_eq!(carry_switch_target("carry", default), "off");
        }
    }

    #[test]
    fn short_dir_hides_the_full_path() {
        assert_eq!(short_dir("/home/pi/Movies", "/home/pi"), "~/Movies");
        assert_eq!(
            short_dir("/home/pi/media/Series/", "/home/pi"),
            "~/media/Series"
        );
        assert_eq!(short_dir("/var/lib/homepot/Movies", "/home/pi"), "Movies");
        assert_eq!(
            short_dir("/mnt/usb/media/Movies", "/home/pi"),
            "…/media/Movies"
        );
        assert_eq!(short_dir("/srv/Movies", ""), "/srv/Movies");
    }

    #[test]
    fn key_bytes_cover_arrows_ctrl_and_alt() {
        use slint::platform::Key;
        assert_eq!(
            key_bytes(&String::from(char::from(Key::UpArrow)), false, false),
            b"\x1b[A"
        );
        assert_eq!(key_bytes("c", true, false), vec![3]);
        assert_eq!(key_bytes("x", false, true), vec![0x1b, b'x']);
        assert_eq!(key_bytes("ä", false, false), "ä".as_bytes());
        assert!(key_bytes("", false, false).is_empty());
    }
}
