//! `DemoBackend`: answers tool commands with demo events so the simulator behaves like the device.

use super::*;

/// A tiny pretend backend for the simulator: one reply (or none) per command.
pub struct DemoBackend {
    tunnels: Vec<TunnelView>,
    drives: Vec<UsbDriveView>,
    hotspot_on: bool,
    typed: String,
    scroll: u32,
    ai_mode: String,
    ai_downloading: bool,
    locked: bool,
    tries: u32,
    alarms: Vec<AlarmView>,
    cinema: CinemaLibrary,
}

impl DemoBackend {
    pub fn new() -> Self {
        Self {
            tunnels: tunnels(),
            drives: usb_drives(),
            hotspot_on: true,
            typed: String::new(),
            scroll: 0,
            ai_mode: "off".into(),
            ai_downloading: false,
            locked: false,
            tries: 5,
            alarms: demo_alarms(),
            cinema: cinema_library(),
        }
    }

    fn alarms_event(&mut self) -> Vec<Event> {
        self.alarms.sort_by_key(|a| (a.hour, a.minute, a.id));
        vec![Event::Alarms(self.alarms.clone())]
    }

    pub fn reply(&mut self, cmd: &Command) -> Vec<Event> {
        match cmd {
            Command::TermOpen { rows, .. } | Command::SshConnect { rows, .. } => {
                vec![Event::TermOutput(term_screen(&self.typed, *rows, 0))]
            }
            Command::TermInput(bytes) => {
                for b in bytes {
                    match b {
                        0x7f => {
                            self.typed.pop();
                        }
                        b'\r' => self.typed.clear(),
                        0x20..=0x7e => self.typed.push(*b as char),
                        _ => {}
                    }
                }
                vec![Event::TermOutput(term_screen(&self.typed, 20, self.scroll))]
            }
            Command::TermScroll(n) => {
                self.scroll = (self.scroll as i64 + *n as i64).clamp(0, 342) as u32;
                vec![Event::TermOutput(term_screen(&self.typed, 20, self.scroll))]
            }
            Command::TunnelsRefresh => vec![Event::Tunnels(self.tunnels.clone())],
            Command::TunnelStart { id } | Command::TunnelStop { id } => {
                let on = matches!(cmd, Command::TunnelStart { .. });
                if let Some(t) = self.tunnels.iter_mut().find(|t| t.spec.id == *id) {
                    t.running = on;
                    t.last_error.clear();
                }
                vec![Event::Tunnels(self.tunnels.clone())]
            }
            Command::TunnelDelete { id } => {
                self.tunnels.retain(|t| t.spec.id != *id);
                vec![Event::Tunnels(self.tunnels.clone())]
            }
            Command::TunnelSave(spec) => {
                let mut spec = spec.clone();
                if spec.id == 0 {
                    spec.id = self.tunnels.iter().map(|t| t.spec.id).max().unwrap_or(0) + 1;
                    self.tunnels.push(TunnelView {
                        spec,
                        running: false,
                        pid: None,
                        last_error: String::new(),
                    });
                } else if let Some(t) = self.tunnels.iter_mut().find(|t| t.spec.id == spec.id) {
                    t.spec = spec;
                }
                vec![Event::Tunnels(self.tunnels.clone())]
            }
            // Quick commands: canned outputs; docker "works" on the home server and the Pi.
            Command::SshQuickRun { id, cmd } => {
                let Some(t) = self.tunnels.iter().find(|t| t.spec.id == *id) else {
                    return Vec::new();
                };
                let title = crate::services::tunnels::quick::resolve(&t.spec, cmd)
                    .map(|(name, _)| name)
                    .unwrap_or_default();
                let (output, code) = quick_output(cmd);
                vec![Event::SshQuick(QuickResult {
                    server: *id,
                    cmd: cmd.clone(),
                    title,
                    output,
                    exit_code: Some(code),
                    duration_ms: 420 + 37 * output_len_hint(cmd),
                    ..QuickResult::default()
                })]
            }
            Command::SshQuickProbe { id } => vec![Event::SshDocker {
                id: *id,
                ok: *id == 1 || *id == 4,
            }],
            Command::SshCommandSave { id, command } => {
                if let Some(t) = self.tunnels.iter_mut().find(|t| t.spec.id == *id) {
                    let mut c = command.clone();
                    if c.id == 0 {
                        c.id = t.spec.commands.iter().map(|x| x.id).max().unwrap_or(0) + 1;
                        t.spec.commands.push(c);
                    } else if let Some(slot) = t.spec.commands.iter_mut().find(|x| x.id == c.id) {
                        *slot = c;
                    }
                }
                vec![Event::Tunnels(self.tunnels.clone())]
            }
            Command::SshCommandDelete { id, cmd } => {
                if let Some(t) = self.tunnels.iter_mut().find(|t| t.spec.id == *id) {
                    t.spec.commands.retain(|c| c.id != *cmd);
                }
                vec![Event::Tunnels(self.tunnels.clone())]
            }
            Command::CinemaScan => vec![Event::CinemaLibrary(self.cinema.clone())],
            // Delete takes the title out of the demo library (nothing on disk).
            Command::CinemaDelete { id } => {
                let lib = &mut self.cinema;
                if let Some(show) = id.strip_prefix("show:") {
                    lib.shows.retain(|s| s.name != show);
                } else {
                    lib.movies.retain(|m| &m.id != id);
                    for s in &mut lib.shows {
                        for se in &mut s.seasons {
                            se.episodes.retain(|e| &e.id != id);
                        }
                        s.seasons.retain(|se| !se.episodes.is_empty());
                    }
                    lib.shows.retain(|s| !s.seasons.is_empty());
                }
                vec![
                    Event::CinemaLibrary(self.cinema.clone()),
                    Event::CinemaPlayback(CinemaPlayback {
                        state: "stopped".into(),
                        ..CinemaPlayback::default()
                    }),
                ]
            }
            // USB movie import: the demo stick's videos; Start shows a copy in progress, Cancel stops it.
            Command::UsbImportScan => vec![Event::UsbImportList(usb_import_list(48.0))],
            Command::UsbImportStart { ids } => vec![Event::UsbImportProgress(UsbImportProgress {
                count: ids.len() as u32,
                index: 1,
                ..usb_import_running()
            })],
            Command::UsbImportCancel => vec![Event::UsbImportProgress(UsbImportProgress {
                message: "Import cancelled: 1 of 3 copied".into(),
                ..UsbImportProgress::default()
            })],
            Command::CinemaPlay { .. } => vec![Event::CinemaPlayback(playback("playing", 2410.0))],
            Command::CinemaCtl { action, .. } if action == "stop" => {
                vec![Event::CinemaPlayback(CinemaPlayback {
                    state: "stopped".into(),
                    ..CinemaPlayback::default()
                })]
            }
            Command::CinemaCtl { action, .. } if action == "toggle" => {
                vec![Event::CinemaPlayback(playback("paused", 2410.0))]
            }
            Command::UsbRefresh => vec![Event::UsbDrives(self.drives.clone())],
            Command::UsbEject { device } => {
                let label = self
                    .drives
                    .iter()
                    .find(|d| &d.device == device)
                    .map(|d| d.label.clone())
                    .unwrap_or_default();
                self.drives.retain(|d| &d.device != device);
                vec![
                    Event::UsbEjectResult {
                        device: device.clone(),
                        ok: true,
                        message: format!(
                            "{} can be removed",
                            if label.is_empty() {
                                device.as_str()
                            } else {
                                label.as_str()
                            }
                        ),
                    },
                    Event::UsbDrives(self.drives.clone()),
                ]
            }
            Command::HotspotRefresh => vec![Event::HotspotState(hotspot(self.hotspot_on))],
            Command::HotspotOff => {
                self.hotspot_on = false;
                vec![Event::HotspotState(hotspot(false))]
            }
            Command::MixerRefresh => vec![Event::Mixer(mixer(true))],
            Command::SetSummaryLanguage(l) => vec![Event::SummaryLanguage { default: l.clone() }],
            Command::SetOfflineAi(m) => {
                self.ai_mode = m.clone();
                vec![Event::OfflineAi(offline_ai(m, false, false, true))]
            }
            Command::OfflineAiDownload => {
                self.ai_downloading = true;
                vec![Event::OfflineAi(offline_ai(
                    &self.ai_mode,
                    false,
                    true,
                    true,
                ))]
            }
            Command::OfflineAiCancel => {
                self.ai_downloading = false;
                vec![Event::OfflineAi(offline_ai(
                    &self.ai_mode,
                    false,
                    false,
                    true,
                ))]
            }
            Command::MusicSync | Command::MusicRetryDownloads => {
                vec![Event::LibraryState(library())]
            }
            Command::LockNow => {
                self.locked = true;
                vec![Event::LockState {
                    locked: true,
                    areas: all_areas(),
                    lockout_until: 0,
                    guest: false,
                }]
            }
            Command::SetGuestMode(on) => {
                self.locked = *on || self.locked;
                vec![Event::LockState {
                    locked: self.locked,
                    areas: all_areas(),
                    lockout_until: 0,
                    guest: *on,
                }]
            }
            Command::UnlockPin(pin) => {
                // The simulator's PIN is 1234; the real one lives hashed in the lock service.
                if pin.as_str() == "1234" {
                    self.locked = false;
                    self.tries = 5;
                    vec![Event::LockState {
                        locked: false,
                        areas: all_areas(),
                        lockout_until: 0,
                        guest: false,
                    }]
                } else {
                    self.tries = self.tries.saturating_sub(1).max(1);
                    vec![Event::Toast(format!(
                        "Wrong PIN ({} tries left)",
                        self.tries
                    ))]
                }
            }
            // Alarms: the same answers as the timer service (an Alarms list after every change).
            Command::AlarmAdd { hour, minute } => {
                let id = self.alarms.iter().map(|a| a.id).max().unwrap_or(10) + 1;
                self.alarms.push(AlarmView {
                    id,
                    hour: *hour,
                    minute: *minute,
                    label: String::new(),
                    repeat_daily: false,
                    enabled: true,
                });
                self.alarms_event()
            }
            Command::AlarmSetTime { id, hour, minute } => {
                if let Some(a) = self.alarms.iter_mut().find(|a| a.id == *id) {
                    (a.hour, a.minute, a.enabled) = (*hour, *minute, true);
                }
                self.alarms_event()
            }
            Command::AlarmEnable { id, on } => {
                if let Some(a) = self.alarms.iter_mut().find(|a| a.id == *id) {
                    a.enabled = *on;
                }
                self.alarms_event()
            }
            Command::AlarmDelete(id) => {
                self.alarms.retain(|a| a.id != *id);
                self.alarms_event()
            }
            _ => Vec::new(),
        }
    }
}

/// The runner of the simulator: its own tools state, answered by the demo backend.
pub fn demo_runner(win: &MainWindow) -> Runner {
    let tools = Rc::new(RefCell::new(ToolsUi::default()));
    let backend = Rc::new(RefCell::new(DemoBackend::new()));
    for ev in base_events() {
        tools.borrow_mut().apply(win, ev);
    }
    // The demo stick has videos on it: the "USB drive found" notice is up at the start.
    tools.borrow_mut().apply(win, usb_notice_event());
    Rc::new(move |w, f| {
        let Ok(mut t) = tools.try_borrow_mut() else {
            return Out::default();
        };
        let out = f(&mut t, w);
        let ok = out.ok;
        let mut backend = backend.borrow_mut();
        for c in &out.cmds {
            if let Command::Bedtime(on) = c {
                sim_bedtime(w, *on);
            }
            // The On a Call switch: the call-sign service would answer with `Event::InCall`.
            if let Command::SetInCall(on) = c {
                crate::ui::daily::show_in_call(w, *on);
            }
            // The School & Learning tiles (School Carry Mode, Record Class, …) are answered by their own demo.
            for ev in school_reply(c) {
                crate::ui::school::apply(w, ev);
            }
            for ev in backend.reply(c) {
                // The lock service's wrong-PIN toast belongs to the PIN pad.
                if let Event::Toast(msg) = &ev {
                    t.pin_feedback(w, msg, daily::now_ms());
                    continue;
                }
                t.apply(w, ev);
            }
        }
        Out {
            ok,
            ..Out::default()
        }
    })
}

/// The bedtime routine in the simulator: the same steps as `services::bedtime`, through the simulator's own
/// stand-ins (Settings prefs, the night toggle, the sleep sound picker).
pub(super) fn sim_bedtime(w: &MainWindow, on: bool) {
    let p = w.global::<Pack>();
    let flag = if on { "true" } else { "false" };
    p.invoke_set_pref("dnd".into(), flag.into());
    p.invoke_set_pref("bedtime".into(), flag.into());
    if w.get_night_mode() != on {
        w.invoke_toggle_night_mode();
    }
    if on {
        let kind = if p.get_sleep_sound().is_empty() {
            "rain".into()
        } else {
            p.get_sleep_sound()
        };
        p.invoke_sleep_sound_pick(kind);
    } else if !p.get_sleep_sound().is_empty() {
        p.invoke_sleep_sound_pick("".into());
    }
    let msg = if !on {
        "Bedtime off".to_string()
    } else if p.get_next_alarm().is_empty() {
        "Bedtime · no alarm is set".to_string()
    } else {
        format!("Bedtime · alarm at {}", p.get_next_alarm())
    };
    w.set_toast_text(msg.into());
    w.set_toast_visible(true);
    let weak = w.as_weak();
    slint::Timer::single_shot(std::time::Duration::from_millis(2200), move || {
        if let Some(w) = weak.upgrade() {
            w.set_toast_visible(false);
        }
    });
}

/// A stable pretend duration per command (milliseconds above the base).
fn output_len_hint(cmd: &str) -> u64 {
    cmd.bytes().map(u64::from).sum::<u64>() % 23
}
