//! UI side of the Tools area (`ui/tools.slint` and friends), the privacy lock PIN pad and the settings cards for the
//! music library and offline AI. Fills the `Tools` global from the bus events, turns the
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
    daily, pack, AlarmRowUi, CinemaRowUi, HealthRowUi, HealthStatUi, HsClientUi, ImportRowUi,
    MainWindow, MixStreamUi, Pack, PcOutUi, QuickCmdUi, School, SelfRowUi, TermLineUi, TermRunUi,
    Tools, TunnelRowUi, UiState, UsbRowUi,
};
use crate::bus::{AlarmView, Command, Event};
mod alarms;
mod cinema;
mod events;
mod health;
mod import;
mod lock;
mod navigation;
mod quick;
mod system_tools;
mod terminal;
mod tunnels;
mod wire;
pub(super) use self::wire::state_runner;
pub use self::wire::{wire, Runner};
use self::{alarms::*, health::*, system_tools::carry_switch_target};

use crate::services::tooltypes::{
    CinemaLibrary, CinemaPlayback, ForwardSpec, HotspotView, MixerView, QuickResult, SavedCommand,
    TermScreen, TunnelSpec, TunnelView, UsbImportList, UsbImportProgress, DEFAULT_COLOR,
};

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
    /// SSH to a saved server (its id) once the Terminal is unlocked.
    Ssh(String),
    DeckTap(String),
    MeetingOpen(String),
    Chat,
}

pub fn area_label(area: &str) -> &'static str {
    match area {
        "terminal" => "Terminal",
        "tunnels" => "SSH",
        "desktop" => "Desktop Mode",
        "meetings" => "Meetings",
        "macros" => "Stream Deck",
        "pc_screenshots" => "PC chat",
        "mixer" => "Mixer",
        "hotspot" => "Hotspot",
        "usb" => "USB drives",
        "packages" => "Parcels",
        _ => "",
    }
}

/// The tools of the System folder (`Tools.system-tiles`); back from one of them, opened from the folder, returns there.
pub const SYSTEM_TOOLS: [&str; 5] = ["hotspot", "usb", "desktop", "selftest", "health"];

fn tool_area(tool: &str) -> Option<&'static str> {
    match tool {
        "terminal" => Some("terminal"),
        "tunnels" => Some("tunnels"),
        "desktop" => Some("desktop"),
        "mixer" => Some("mixer"),
        "hotspot" => Some("hotspot"),
        "usb" | "usbimport" => Some("usb"),
        "meetings" => Some("meetings"),
        _ => None,
    }
}

/// Everything the Tools screens remember between events.
#[derive(Default)]
pub struct ToolsUi {
    term_cols: u16,
    term_rows: u16,
    term_ctrl: bool,
    /// The terminal was opened from the SSH list: back returns there.
    term_from_ssh: bool,
    tunnels: Vec<TunnelView>,
    editing: TunnelSpec,
    /// SSH quick commands: whether docker works per server (from `Event::SshDocker`).
    qc_docker: std::collections::HashMap<u64, bool>,
    cinema: CinemaLibrary,
    cin_show: Option<String>,
    cin_season: Option<u32>,
    pb_dur: f64,
    pb_state: String,
    // USB movie import: the list, the ticked entry ids, the device of the notice
    imp: UsbImportList,
    imp_sel: std::collections::BTreeSet<String>,
    imp_running: bool,
    notice_device: String,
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

/// A library folder for a header note: `~/Movies` under the home folder, `Movies` under the HomePod data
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
    if let Some(rest) = p.strip_prefix("/var/lib/homepod/") {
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
pub(crate) mod tests;
