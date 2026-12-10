//! Demo data for the Tools screens: the simulator answers the tool commands with these events, and the offscreen
//! screenshots (`render_tools`) show every screen with them. Nothing here talks to a service.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use anyhow::Result;
use slint::platform::software_renderer::MinimalSoftwareWindow;
use slint::ComponentHandle;

use super::tools::{Out, Runner, ToolsUi};
use super::{daily, render_to_png, MainWindow, Pack, Tools};
use crate::bus::{AlarmView, Command, Event};
use crate::services::musicsync::LibraryInfo;
use crate::services::offline_ai::OfflineAiInfo;
use crate::services::schooltypes::{
    CalendarProposal, CarryView, ExamBundle, HubBlock, HubChip, HubScreen, LectureView, NoteBrief,
    Phrase, SchoolView, StudyOverview, TripCard,
};
use crate::services::tooltypes::*;

fn run(text: &str, fg: u16) -> TermRun {
    TermRun {
        text: text.into(),
        fg,
        bg: DEFAULT_COLOR,
        bold: false,
        underline: false,
        inverse: false,
    }
}

fn bold(text: &str, fg: u16) -> TermRun {
    TermRun {
        bold: true,
        ..run(text, fg)
    }
}

fn prompt() -> Vec<TermRun> {
    vec![
        bold("daniel@homepod", 10),
        run(":", 256),
        bold("~/projects", 12),
        run("$ ", 256),
    ]
}

/// A shell screen with colours, an inverse bar and the cursor after the prompt.
pub fn term_screen(typed: &str, rows: u16, scroll: u32) -> TermScreen {
    let mut lines: Vec<Vec<TermRun>> = Vec::new();
    let mut p = prompt();
    p.push(run("ls --color", 256));
    lines.push(p);
    lines.push(vec![
        bold("Documents", 12),
        run("  ", 256),
        bold("Music", 12),
        run("  ", 256),
        bold("Pictures", 12),
        run("  ", 256),
        run("notes.txt", 256),
        run("  ", 256),
        bold("homepod-start", 10),
    ]);
    let mut p = prompt();
    p.push(run("systemctl --user status homepod | head -4", 256));
    lines.push(p);
    lines.push(vec![
        bold("●", 10),
        run(" homepod.service - Dexa HomePod", 256),
    ]);
    lines.push(vec![
        run(
            "     Loaded: loaded (/home/daniel/.config/systemd/user/homepod.service; ",
            256,
        ),
        run("enabled", 10),
        run(")", 256),
    ]);
    lines.push(vec![
        run("     Active: ", 256),
        bold("active (running)", 10),
        run(" since Tue 2026-12-08 07:31:02 CET; 14h ago", 256),
    ]);
    lines.push(vec![run("   Main PID: 1184 (homepot)", 256)]);
    let mut p = prompt();
    p.push(run("tail -n 3 /var/log/homepod.log", 256));
    lines.push(p);
    lines.push(vec![
        run("[07:31:04] ", 8),
        run("INFO", 14),
        run(" screen 1280x720 at scale 2.25", 256),
    ]);
    lines.push(vec![
        run("[07:31:05] ", 8),
        run("WARN", 11),
        run(" bluetooth: no adapter yet, retrying", 256),
    ]);
    lines.push(vec![
        run("[07:31:09] ", 8),
        run("ERROR", 9),
        run(" weather: request timed out", 256),
    ]);
    lines.push(vec![
        TermRun {
            text: " 1 ".into(),
            fg: 0,
            bg: 12,
            bold: false,
            underline: false,
            inverse: false,
        },
        TermRun {
            text: " bash ".into(),
            fg: DEFAULT_COLOR,
            bg: DEFAULT_COLOR,
            bold: false,
            underline: false,
            inverse: true,
        },
    ]);
    let mut p = prompt();
    let col = 12 + 8 + 4 + 2 + typed.chars().count();
    p.push(run(typed, 256));
    lines.push(p);
    let cursor_row = (lines.len() - 1) as u16;
    while lines.len() < rows as usize {
        lines.push(Vec::new());
    }
    lines.truncate(rows as usize);
    TermScreen {
        open: true,
        cols: 80,
        rows,
        cursor_row,
        cursor_col: (col as u16).min(79),
        cursor_visible: true,
        title: "daniel@homepod: ~/projects".into(),
        lines,
        scrollback_len: 342,
        scroll_offset: scroll,
        note: String::new(),
    }
}

pub fn tunnels() -> Vec<TunnelView> {
    let spec =
        |id: u64, name: &str, host: &str, user: &str, kind: &str, bind: &str, target: &str| {
            TunnelSpec {
                id,
                name: name.into(),
                host: host.into(),
                user: user.into(),
                port: 22,
                forwards: vec![ForwardSpec {
                    kind: kind.into(),
                    bind: bind.into(),
                    target: target.into(),
                }],
                key_path: String::new(),
                expose: false,
            }
        };
    vec![
        TunnelView {
            spec: spec(
                1,
                "Home database",
                "nas.lan",
                "daniel",
                "local",
                "5433",
                "db.internal:5432",
            ),
            running: true,
            pid: Some(2211),
            last_error: String::new(),
        },
        TunnelView {
            spec: spec(
                2,
                "Dev web server",
                "dev.example.org",
                "deploy",
                "local",
                "8080",
                "localhost:3000",
            ),
            running: false,
            pid: None,
            last_error: "Connection refused (port 22)".into(),
        },
        TunnelView {
            spec: spec(
                3,
                "SOCKS via office",
                "gateway.example.org",
                "",
                "dynamic",
                "1080",
                "",
            ),
            running: false,
            pid: None,
            last_error: String::new(),
        },
    ]
}

pub fn cinema_library() -> CinemaLibrary {
    let item = |id: &str, title: &str, pos: f64, dur: f64, watched: bool| CinemaItem {
        id: id.into(),
        kind: "movie".into(),
        title: title.into(),
        path: format!("/media/{id}"),
        position_s: pos,
        duration_s: dur,
        watched,
        ..CinemaItem::default()
    };
    let ep =
        |show: &str, season: u32, episode: u32, title: &str, pos: f64, watched: bool| CinemaItem {
            id: format!("{show}/S{season}E{episode}.mkv"),
            kind: "episode".into(),
            title: title.into(),
            show: show.into(),
            season,
            episode,
            path: String::new(),
            position_s: pos,
            duration_s: 2700.0,
            watched,
        };
    CinemaLibrary {
        available: true,
        movies_dir: "/home/daniel/Videos/Movies".into(),
        series_dir: "/home/daniel/Videos/Series".into(),
        movies: vec![
            item("arrival.mkv", "Arrival (2016)", 2410.0, 6960.0, false),
            item("moon.mkv", "Moon (2009)", 0.0, 5820.0, true),
            item("solaris.mkv", "Solaris (1972)", 0.0, 10260.0, false),
            item("stalker.mkv", "Stalker (1979)", 0.0, 9720.0, false),
        ],
        shows: vec![
            CinemaShow {
                name: "The Expanse".into(),
                seasons: vec![
                    CinemaSeason {
                        number: 1,
                        episodes: vec![
                            ep("The Expanse", 1, 1, "Dulcinea", 0.0, true),
                            ep("The Expanse", 1, 2, "The Big Empty", 0.0, true),
                            ep("The Expanse", 1, 3, "Remember the Cant", 1500.0, false),
                            ep("The Expanse", 1, 4, "CQB", 0.0, false),
                        ],
                    },
                    CinemaSeason {
                        number: 2,
                        episodes: vec![
                            ep("The Expanse", 2, 1, "Safe", 0.0, false),
                            ep("The Expanse", 2, 2, "Doors & Corners", 0.0, false),
                        ],
                    },
                ],
            },
            CinemaShow {
                name: "Slow Horses".into(),
                seasons: vec![CinemaSeason {
                    number: 1,
                    episodes: vec![ep("Slow Horses", 1, 1, "Failure's Contagious", 0.0, false)],
                }],
            },
        ],
    }
}

pub fn playback(state: &str, pos: f64) -> CinemaPlayback {
    let item = cinema_library().movies[0].clone();
    CinemaPlayback {
        state: state.into(),
        item: Some(item),
        position_s: pos,
        duration_s: 6960.0,
        volume: 80.0,
        subtitle_tracks: vec![
            CinemaTrack {
                id: 1,
                title: "English".into(),
                lang: "en".into(),
                selected: true,
            },
            CinemaTrack {
                id: 2,
                title: "Deutsch".into(),
                lang: "de".into(),
                selected: false,
            },
        ],
        audio_tracks: vec![
            CinemaTrack {
                id: 1,
                title: "English 5.1".into(),
                lang: "en".into(),
                selected: true,
            },
            CinemaTrack {
                id: 2,
                title: "Czech".into(),
                lang: "cs".into(),
                selected: false,
            },
        ],
        error: String::new(),
    }
}

pub fn wiki_packs() -> Vec<WikiPackView> {
    let p = |id: &str,
             name: &str,
             format: &str,
             state: &str,
             size: &str,
             exact: bool,
             progress: f32,
             note: &str| WikiPackView {
        id: id.into(),
        name: name.into(),
        format: format.into(),
        size_text: size.into(),
        size_exact: exact,
        state: state.into(),
        progress,
        note: note.into(),
        ..WikiPackView::default()
    };
    vec![
        p(
            "wikipedia_en",
            "Wikipedia (English)",
            "zim",
            "remote",
            "about 3.1 GB",
            false,
            0.0,
            "Text and small images",
        ),
        p(
            "archwiki",
            "Arch Wiki",
            "zim",
            "ready",
            "34.2 MB",
            true,
            1.0,
            "",
        ),
        p(
            "wikivoyage",
            "Wikivoyage",
            "zim",
            "downloading",
            "812.4 MB",
            true,
            0.42,
            "",
        ),
        p(
            "manpages",
            "Man pages",
            "man",
            "system",
            "this machine",
            true,
            1.0,
            "Read from /usr/share/man",
        ),
        p(
            "simple",
            "Simple English Wikipedia",
            "zim",
            "error",
            "about 900 MB",
            false,
            0.0,
            "The download stopped: no space left",
        ),
    ]
}

pub fn special_chars() -> Vec<CharGroup> {
    let g = |name: &str, s: &str| CharGroup {
        name: name.into(),
        chars: s.chars().map(|c| c.to_string()).collect(),
    };
    vec![
        g(
            "Accents",
            "áàâäãåæçéèêëíìîïñóòôöõøœúùûüýÿšžčřěůňťďĺľŕßÁÀÂÄÃÅÆÇÉÈÊËÍÌÎÏÑÓÒÔÖÕØŒÚÙÛÜÝŠŽČŘĚŮŇŤĎ",
        ),
        g("Symbols", "©®™°±×÷≠≈≤≥∞√∑∏∫∂∆π€£¥¢§¶†‡•…‰"),
        g("Arrows", "←→↑↓↔↕⇐⇒⇑⇓⇔↩↪↶↷"),
        g("Math", "½⅓⅔¼¾⅛²³¹⁰⁴ⁿ₀₁₂₃αβγδεθλμσφωΩΔ"),
        g("Quotes", "„“”‚‘’«»‹›"),
    ]
}

pub fn usb_drives() -> Vec<UsbDriveView> {
    vec![
        UsbDriveView {
            device: "/dev/sda1".into(),
            label: "BACKUP_2026".into(),
            size: "238 GB".into(),
            mountpoint: "/run/media/daniel/BACKUP_2026".into(),
            disk: "/dev/sda".into(),
        },
        UsbDriveView {
            device: "/dev/sdb1".into(),
            label: "".into(),
            size: "14.9 GB".into(),
            mountpoint: "/run/media/daniel/6A3F-91C2".into(),
            disk: "/dev/sdb".into(),
        },
    ]
}

pub fn hotspot(on: bool) -> HotspotView {
    HotspotView {
        available: true,
        on,
        ssid: if on {
            "HomePod-Hotspot".into()
        } else {
            String::new()
        },
        clients: if on { 3 } else { 0 },
        client_list: if on {
            vec![
                HotspotClient {
                    ip: "192.168.4.12".into(),
                    mac: "aa:bb:cc:00:11:22".into(),
                    name: "pixel-7".into(),
                },
                HotspotClient {
                    ip: "192.168.4.20".into(),
                    mac: "de:ad:be:ef:00:01".into(),
                    name: String::new(),
                },
                HotspotClient {
                    ip: "192.168.4.31".into(),
                    mac: "00:11:22:33:44:55".into(),
                    name: "laptop".into(),
                },
            ]
        } else {
            Vec::new()
        },
        adblock: if on { Some(true) } else { None },
        exit_node: if on { Some(false) } else { None },
        error: String::new(),
    }
}

pub fn net_test(speed_done: bool, scanned: bool) -> NetTestView {
    NetTestView {
        eth_present: true,
        eth_carrier: true,
        eth_speed_mbps: 1000,
        eth_duplex: "full".into(),
        ip: "192.168.1.42".into(),
        gateway: "192.168.1.1".into(),
        dns: vec!["192.168.1.1".into(), "1.1.1.1".into()],
        wifi_signal_pct: Some(72),
        wifi_ssid: "Homenet 5G".into(),
        speed_state: if speed_done {
            "done".into()
        } else {
            "idle".into()
        },
        speed: if speed_done {
            SpeedResult {
                down_mbps: Some(412.6),
                up_mbps: Some(38.2),
                latency_ms: Some(11.4),
                error: String::new(),
            }
        } else {
            SpeedResult::default()
        },
        scan_state: if scanned {
            "done".into()
        } else {
            "idle".into()
        },
        devices: if scanned {
            vec![
                LanDevice {
                    ip: "192.168.1.1".into(),
                    mac: "a4:2b:b0:11:22:33".into(),
                    vendor: "Router".into(),
                    state: "up".into(),
                },
                LanDevice {
                    ip: "192.168.1.20".into(),
                    mac: "3c:22:fb:aa:bb:cc".into(),
                    vendor: "Apple".into(),
                    state: "up".into(),
                },
                LanDevice {
                    ip: "192.168.1.31".into(),
                    mac: "b8:27:eb:01:02:03".into(),
                    vendor: "Raspberry Pi".into(),
                    state: "up".into(),
                },
                LanDevice {
                    ip: "192.168.1.57".into(),
                    mac: "00:11:32:5a:6b:7c".into(),
                    vendor: "Synology".into(),
                    state: "up".into(),
                },
            ]
        } else {
            Vec::new()
        },
    }
}

pub fn db_reading(db: f32) -> DbReading {
    DbReading {
        db_a_fast: db,
        db_a_slow: db,
        min: 31.0,
        max: 74.0,
        avg: 46.0,
        calibrated: false,
        label: "estimate".into(),
    }
}

pub fn mixer(pc: bool) -> MixerView {
    MixerView {
        streams: vec![
            MixerStream {
                id: 41,
                name: "Music (HomePod)".into(),
                volume_pct: 64,
                muted: false,
            },
            MixerStream {
                id: 52,
                name: "Firefox".into(),
                volume_pct: 35,
                muted: false,
            },
            MixerStream {
                id: 58,
                name: "Voice assistant".into(),
                volume_pct: 80,
                muted: true,
            },
        ],
        pipewire_available: true,
        monitor_brightness: Some(60),
        monitor_available: true,
        night_light_available: true,
        night_light_on: true,
        night_light_temp: 4500,
        pc_connected: pc,
        pc_outputs: if pc {
            vec![
                MixerOutput {
                    name: "DELL U2723QE".into(),
                    percent: 55,
                },
                MixerOutput {
                    name: "LG 27GL850".into(),
                    percent: 80,
                },
            ]
        } else {
            Vec::new()
        },
        pc_night_light_on: false,
        pc_night_light_temp: 5200,
    }
}

pub fn library() -> LibraryInfo {
    LibraryInfo {
        tracks: 128,
        pinned: 12,
        bytes: 3_435_973_836,
        budget_bytes: 8_589_934_592,
        free_bytes: 90_000_000_000,
        queued: 4,
        downloading: "Midnight City".into(),
        failed: 2,
        progress: 0.55,
        server: "idle".into(),
        server_kind: "navidrome".into(),
        last_sync: "09:12".into(),
        dir: String::new(),
    }
}

pub fn offline_ai(mode: &str, downloaded: bool, downloading: bool, llama: bool) -> OfflineAiInfo {
    OfflineAiInfo {
        mode: mode.into(),
        model: if mode == "3b" {
            "gemma-3b-q4".into()
        } else {
            "gemma-2b-q4".into()
        },
        downloaded,
        size_bytes: if mode == "3b" {
            2_100_000_000
        } else {
            1_600_000_000
        },
        size_exact: downloaded,
        size_text: if mode == "3b" {
            "about 2.1 GB".into()
        } else {
            "about 1.6 GB".into()
        },
        downloading,
        progress: if downloading { 0.37 } else { 0.0 },
        error: String::new(),
        loaded: downloaded && llama,
        ram_mb: if downloaded && llama { 2300 } else { 0 },
        free_bytes: 40_000_000_000,
        llama_server_found: llama,
    }
}

pub fn all_areas() -> Vec<String> {
    [
        "meetings",
        "receipts",
        "emails",
        "desktop",
        "tunnels",
        "macros",
        "terminal",
        "pc_screenshots",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

/// The state every Tools screen starts from.
/// Two saved alarms: a daily one that is on and a one-shot one that already rang (off).
pub fn demo_alarms() -> Vec<AlarmView> {
    vec![
        AlarmView {
            id: 11,
            hour: 6,
            minute: 45,
            label: "Work".into(),
            repeat_daily: true,
            enabled: true,
        },
        AlarmView {
            id: 12,
            hour: 9,
            minute: 30,
            label: String::new(),
            repeat_daily: false,
            enabled: false,
        },
    ]
}

pub fn base_events() -> Vec<Event> {
    vec![
        Event::Alarms(demo_alarms()),
        Event::Tunnels(tunnels()),
        Event::CinemaLibrary(cinema_library()),
        Event::WikiPacks(wiki_packs()),
        Event::SpecialChars(special_chars()),
        Event::CharBuffer("Žluťoučký kůň ©".into()),
        Event::UsbDrives(usb_drives()),
        Event::HotspotState(hotspot(true)),
        Event::NetTest(net_test(true, true)),
        Event::DbLevel(db_reading(52.0)),
        Event::Mixer(mixer(true)),
        Event::LibraryState(library()),
        Event::AudioRoute {
            split: true,
            headphone: "Sony WH-1000XM4".into(),
            speaker: "HomePod speaker".into(),
        },
        Event::PlaybackSpeed(1.25),
        Event::SummaryLanguage {
            default: "EN".into(),
        },
        Event::OfflineAi(offline_ai("2b", false, false, true)),
    ]
}

/// A tiny pretend backend for the simulator: one reply (or none) per command.
pub struct DemoBackend {
    tunnels: Vec<TunnelView>,
    drives: Vec<UsbDriveView>,
    packs: Vec<WikiPackView>,
    hotspot_on: bool,
    typed: String,
    scroll: u32,
    chars: String,
    split: bool,
    speed: f32,
    ai_mode: String,
    ai_downloading: bool,
    locked: bool,
    tries: u32,
    alarms: Vec<AlarmView>,
}

impl DemoBackend {
    pub fn new() -> Self {
        Self {
            tunnels: tunnels(),
            drives: usb_drives(),
            packs: wiki_packs(),
            hotspot_on: true,
            typed: String::new(),
            scroll: 0,
            chars: String::new(),
            split: true,
            speed: 1.0,
            ai_mode: "off".into(),
            ai_downloading: false,
            locked: false,
            tries: 5,
            alarms: demo_alarms(),
        }
    }

    fn alarms_event(&mut self) -> Vec<Event> {
        self.alarms.sort_by_key(|a| (a.hour, a.minute, a.id));
        vec![Event::Alarms(self.alarms.clone())]
    }

    pub fn reply(&mut self, cmd: &Command) -> Vec<Event> {
        match cmd {
            Command::TermOpen { rows, .. } => {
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
            Command::QrScanStart => vec![
                Event::QrScanStatus {
                    state: "done".into(),
                    message: String::new(),
                },
                Event::QrScanResult {
                    text: "https://example.org/recipes/lemon-tart?ref=qr".into(),
                    kind: "URL".into(),
                    actions: vec![
                        QrAction {
                            id: "open_url".into(),
                            label: "Open on PC".into(),
                        },
                        QrAction {
                            id: "copy".into(),
                            label: "Copy".into(),
                        },
                    ],
                },
            ],
            Command::CinemaScan => vec![Event::CinemaLibrary(cinema_library())],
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
            Command::WikiList => vec![Event::WikiPacks(self.packs.clone())],
            Command::WikiCheckSize { pack } => {
                if let Some(p) = self.packs.iter_mut().find(|p| &p.id == pack) {
                    p.size_text = "3.14 GB".into();
                    p.size_exact = true;
                }
                vec![Event::WikiPacks(self.packs.clone())]
            }
            Command::WikiDownload { pack } => {
                if let Some(p) = self.packs.iter_mut().find(|p| &p.id == pack) {
                    p.state = "downloading".into();
                    p.progress = 0.05;
                }
                vec![Event::WikiPacks(self.packs.clone())]
            }
            Command::WikiCancel { pack } => {
                if let Some(p) = self.packs.iter_mut().find(|p| &p.id == pack) {
                    p.state = "partial".into();
                }
                vec![Event::WikiPacks(self.packs.clone())]
            }
            Command::WikiSearch { pack, query } => vec![Event::WikiResults {
                pack: pack.clone(),
                query: query.clone(),
                hits: vec![
                    WikiHit {
                        title: "Install Arch Linux".into(),
                        snippet: "A/Installation_guide".into(),
                    },
                    WikiHit {
                        title: "Systemd".into(),
                        snippet: "A/Systemd".into(),
                    },
                    WikiHit {
                        title: "PipeWire".into(),
                        snippet: "A/PipeWire".into(),
                    },
                ],
            }],
            Command::WikiOpen { pack, key } => vec![Event::WikiArticle {
                pack: pack.clone(),
                title: key.trim_start_matches("A/").replace('_', " "),
                text: ARTICLE.to_string(),
            }],
            Command::InsertChar(c) => {
                self.chars.push(*c);
                vec![Event::CharBuffer(self.chars.clone())]
            }
            Command::CharsAction { action } => {
                match action.as_str() {
                    "backspace" => {
                        self.chars.pop();
                    }
                    "clear" => self.chars.clear(),
                    _ => {}
                }
                vec![Event::CharBuffer(self.chars.clone())]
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
            Command::NetTestRefresh => vec![Event::NetTest(net_test(false, false))],
            Command::NetSpeedTest => vec![Event::NetTest(net_test(true, false))],
            Command::NetLanScan => vec![Event::NetTest(net_test(true, true))],
            Command::DbMeter { on: true } => vec![Event::DbLevel(db_reading(48.0))],
            Command::MixerRefresh => vec![Event::Mixer(mixer(true))],
            Command::SetSplitRouting(on) => {
                self.split = *on;
                vec![Event::AudioRoute {
                    split: *on,
                    headphone: "Sony WH-1000XM4".into(),
                    speaker: "HomePod speaker".into(),
                }]
            }
            Command::PlaybackSpeedDelta(d) => {
                self.speed = (self.speed + *d as f32 * 0.05).clamp(0.75, 2.0);
                vec![Event::PlaybackSpeed(self.speed)]
            }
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

const ARTICLE: &str = "A package manager tracks what is installed and keeps it current.\n\nInstallation\n\nBoot the live image, connect to the network and run the installer. Partition the disk first; a small EFI system partition and one root partition are enough for a single-user machine.\n\nAfter the first boot\n\nCreate a normal user, enable the network service and update the system once before installing anything else. Keep a note of the packages you add so the setup can be repeated.\n\nSee also\n\nSystemd, PipeWire, Network configuration.";

/// The runner of the simulator: its own tools state, answered by the demo backend.
pub fn demo_runner(win: &MainWindow) -> Runner {
    let tools = Rc::new(RefCell::new(ToolsUi::default()));
    let backend = Rc::new(RefCell::new(DemoBackend::new()));
    for ev in base_events() {
        tools.borrow_mut().apply(win, ev);
    }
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
            // The School & Learning tiles (School Carry Mode, Record Class, …) are answered by their own demo.
            for ev in school_reply(c) {
                super::school::apply(w, ev);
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
fn sim_bedtime(w: &MainWindow, on: bool) {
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

// ------------------------------------------------------------------------------------------------------------
// Screenshots
// ------------------------------------------------------------------------------------------------------------

fn reset(w: &MainWindow) {
    let t = w.global::<Tools>();
    t.set_open(false);
    t.set_tool("".into());
    t.set_folder("".into());
    t.set_desktop_confirm(false);
    t.set_handover(false);
    t.set_pin_open(false);
    t.set_pin_info("".into());
    t.set_pin_len(0);
    t.set_locked(false);
    t.set_tn_form(false);
    t.set_tn_confirm("".into());
    t.set_term_kb(false);
    t.set_kb_target("".into());
    t.set_usb_result("".into());
    t.set_cin_tab(0);
    t.set_wiki_view(0);
    w.set_settings_open(false);
    w.set_settings_tab(0);
    w.set_voice_state(0);
    let p = w.global::<Pack>();
    p.set_slide(0);
    p.set_in_call(false);
    p.set_travel_mode(false);
    p.set_carry_profile("school".into());
}

/// A fresh tools state with the demo events applied and the launcher open.
fn fresh(w: &MainWindow) -> ToolsUi {
    reset(w);
    let mut t = ToolsUi::default();
    for ev in base_events() {
        t.apply(w, ev);
    }
    t
}

/// Open `id` through the real code path and apply the events the backend would answer with.
fn open(t: &mut ToolsUi, w: &MainWindow, id: &str, replies: Vec<Event>) {
    t.show(w);
    t.open_tool(w, id);
    for ev in replies {
        t.apply(w, ev);
    }
}

pub fn render_tools(window: &MinimalSoftwareWindow, w: &MainWindow, out_dir: &Path) -> Result<()> {
    let shot = |name: &str| render_to_png(window, &out_dir.join(name));
    let tl = w.global::<Tools>();
    let p = w.global::<Pack>();

    // Launcher: switches first, then the launchers; plain and with the lock closed (the PIN-locked tools are in the
    // System folder, so the main grid only says "Locked")
    let mut t = fresh(w);
    t.show(w);
    shot("60_tools_launcher.png")?;
    t.apply(
        w,
        Event::LockState {
            locked: true,
            areas: all_areas(),
            lockout_until: 0,
            guest: false,
        },
    );
    shot("60b_tools_launcher_locked.png")?;
    // The switches on: Bedtime, a call, Carry (the Carry profile, Travel Mode too); then at night
    let mut t = fresh(w);
    t.apply(
        w,
        Event::LockState {
            locked: false,
            areas: all_areas(),
            lockout_until: 0,
            guest: false,
        },
    );
    t.show(w);
    p.set_bedtime(true);
    shot("60c_tools_launcher_bedtime_on.png")?;
    // (a running call puts the full-screen call sign up, so the On a Call switch is shown off here)
    super::school::apply(w, Event::Carry(carry_view("carry")));
    shot("60d_tools_launcher_switches_on.png")?;
    p.set_travel_mode(true);
    w.set_night_mode(true);
    shot("60e_tools_launcher_switches_on_night.png")?;
    w.set_night_mode(false);
    p.set_travel_mode(false);
    p.set_bedtime(false);
    super::school::apply(w, Event::Carry(carry_view("off")));
    // The default profile is Carry (Settings): the switch says so while off
    p.set_carry_profile("carry".into());
    shot("60f_tools_launcher_default_carry.png")?;
    p.set_carry_profile("school".into());

    // The System folder: plain, locked (Terminal, SSH Tunnels and Desktop ask for the PIN), at night
    let mut t = fresh(w);
    t.show(w);
    t.open_tool(w, "system");
    shot("60g_tools_system_folder.png")?;
    t.apply(
        w,
        Event::LockState {
            locked: true,
            areas: all_areas(),
            lockout_until: 0,
            guest: false,
        },
    );
    shot("60h_tools_system_folder_locked.png")?;
    w.set_night_mode(true);
    shot("60i_tools_system_folder_locked_night.png")?;
    w.set_night_mode(false);
    t.apply(
        w,
        Event::LockState {
            locked: false,
            areas: all_areas(),
            lockout_until: 0,
            guest: false,
        },
    );
    // A tool from the folder; its back button returns to the folder
    t.open_tool(w, "hotspot");
    t.apply(w, Event::HotspotState(hotspot(true)));
    t.back(w);
    shot("60j_tools_system_folder_after_back.png")?;

    // Alarms: the list, a delete question, the empty list, the time editor (24 h, 12 h), night mode
    let mut t = fresh(w);
    open(&mut t, w, "alarms", vec![]);
    shot("80_tool_alarms.png")?;
    t.al_delete(w, "12");
    shot("80b_tool_alarms_delete_confirm.png")?;
    t.al_delete(w, "");
    t.apply(w, Event::Alarms(Vec::new()));
    shot("80c_tool_alarms_empty.png")?;
    t.apply(w, Event::Alarms(demo_alarms()));
    t.al_edit(w, "11");
    shot("80d_tool_alarms_time_editor.png")?;
    w.set_setting_24h(false);
    t.al_new(w);
    t.al_step(w, 5);
    shot("80e_tool_alarms_new_12h.png")?;
    t.close_time_editor(w);
    t.fill_alarms(w);
    p.set_bedtime(true);
    w.set_night_mode(true);
    shot("80f_tool_alarms_night_12h_bedtime.png")?;
    t.al_edit(w, "11");
    shot("80g_tool_alarms_editor_night.png")?;
    t.close_time_editor(w);
    w.set_night_mode(false);
    w.set_setting_24h(true);
    p.set_bedtime(false);

    // Terminal
    let mut t = fresh(w);
    open(
        &mut t,
        w,
        "terminal",
        vec![Event::TermOutput(term_screen("git sta", 20, 0))],
    );
    shot("61_tool_terminal.png")?;
    tl.set_term_kb(true);
    t.apply(w, Event::TermOutput(term_screen("git sta", 10, 0)));
    tl.set_term_ctrl(true);
    shot("61b_tool_terminal_keyboard.png")?;
    tl.set_term_kb(false);
    tl.set_term_ctrl(false);
    t.apply(w, Event::TermOutput(term_screen("", 20, 24)));
    shot("61c_tool_terminal_scrolled_back.png")?;
    t.apply(
        w,
        Event::TermOutput(TermScreen {
            open: false,
            note: "Locked. Unlock with Face ID or your PIN to use the terminal.".into(),
            ..TermScreen::default()
        }),
    );
    shot("61d_tool_terminal_locked_note.png")?;

    // Tunnels
    let mut t = fresh(w);
    open(&mut t, w, "tunnels", vec![Event::Tunnels(tunnels())]);
    shot("62_tool_tunnels.png")?;
    t.tn_delete(w, "2");
    shot("62b_tool_tunnels_delete_confirm.png")?;
    t.tn_delete(w, "");
    t.tn_edit(w, "1");
    tl.set_kb_target("tn-bind".into());
    shot("62c_tool_tunnel_form.png")?;
    t.tn_cancel(w);
    t.apply(w, Event::Tunnels(Vec::new()));
    shot("62d_tool_tunnels_empty.png")?;

    // QR
    let mut t = fresh(w);
    open(&mut t, w, "qr", vec![]);
    shot("63_tool_qr_idle.png")?;
    t.qr_scan(w);
    shot("63b_tool_qr_scanning.png")?;
    for ev in DemoBackend::new().reply(&Command::QrScanStart) {
        t.apply(w, ev);
    }
    shot("63c_tool_qr_result.png")?;
    t.apply(
        w,
        Event::QrScanStatus {
            state: "timeout".into(),
            message: "No code found in 10 seconds.".into(),
        },
    );
    t.apply(
        w,
        Event::QrScanResult {
            text: String::new(),
            kind: String::new(),
            actions: Vec::new(),
        },
    );
    tl.set_qr_state("timeout".into());
    shot("63d_tool_qr_timeout.png")?;

    // Movies & TV
    let mut t = fresh(w);
    open(
        &mut t,
        w,
        "cinema",
        vec![Event::CinemaLibrary(cinema_library())],
    );
    shot("64_tool_cinema_movies.png")?;
    t.cin_tab_set(w, 1);
    shot("64b_tool_cinema_series.png")?;
    t.cin_tap(w, "The Expanse");
    t.cin_tap(w, "1");
    shot("64c_tool_cinema_episodes.png")?;
    t.cin_tab_set(w, 0);
    t.apply(w, Event::CinemaPlayback(playback("playing", 2410.0)));
    shot("64d_tool_cinema_playing.png")?;
    t.apply(w, Event::DisplayHandover { to_player: true });
    shot("64e_tool_cinema_handover.png")?;
    t.apply(w, Event::DisplayHandover { to_player: false });
    t.apply(
        w,
        Event::CinemaPlayback(CinemaPlayback {
            state: "stopped".into(),
            ..CinemaPlayback::default()
        }),
    );
    t.apply(
        w,
        Event::CinemaLibrary(CinemaLibrary {
            available: false,
            ..CinemaLibrary::default()
        }),
    );
    shot("64f_tool_cinema_no_player.png")?;

    // Wiki
    let mut t = fresh(w);
    open(&mut t, w, "wiki", vec![Event::WikiPacks(wiki_packs())]);
    shot("65_tool_wiki_packs.png")?;
    t.wiki_open_pack(w, "archwiki");
    tl.set_wiki_query("systemd".into());
    let mut be = DemoBackend::new();
    for ev in be.reply(&Command::WikiSearch {
        pack: "archwiki".into(),
        query: "systemd".into(),
    }) {
        t.apply(w, ev);
    }
    shot("65b_tool_wiki_results.png")?;
    t.wiki_open_hit(w, 0);
    for ev in be.reply(&Command::WikiOpen {
        pack: "archwiki".into(),
        key: "A/Installation_guide".into(),
    }) {
        t.apply(w, ev);
    }
    shot("65c_tool_wiki_article.png")?;

    // Special characters
    let mut t = fresh(w);
    open(&mut t, w, "chars", vec![]);
    shot("66_tool_chars.png")?;
    tl.set_char_group(1);
    shot("66b_tool_chars_symbols.png")?;
    tl.set_char_group(0);

    // USB
    let mut t = fresh(w);
    open(&mut t, w, "usb", vec![Event::UsbDrives(usb_drives())]);
    shot("67_tool_usb.png")?;
    t.apply(
        w,
        Event::UsbEjectResult {
            device: "/dev/sda1".into(),
            ok: true,
            message: "BACKUP_2026 can be removed".into(),
        },
    );
    t.apply(w, Event::UsbDrives(usb_drives()[1..].to_vec()));
    shot("67b_tool_usb_after_eject.png")?;
    t.apply(w, Event::UsbDrives(Vec::new()));
    tl.set_usb_result("".into());
    shot("67c_tool_usb_empty.png")?;

    // Self-test: a mix of every state, then the desktop case (nothing to test here), then Health
    let mut t = fresh(w);
    open(
        &mut t,
        w,
        "selftest",
        vec![Event::SelfTest(crate::services::selftest::demo_view())],
    );
    shot("67d_tool_selftest.png")?;
    let none = {
        let mut v = crate::services::selftest::demo_view();
        for i in v
            .items
            .iter_mut()
            .filter(|i| i.kind != "auto" || i.id != "network")
        {
            i.status = crate::services::selftest::Status::Unavailable;
            i.detail = "not available on this machine".into();
        }
        v.summary = crate::services::selftest::summary(&v.items);
        v.mic_db = None;
        v
    };
    t.apply(w, Event::SelfTest(none));
    shot("67e_tool_selftest_desktop.png")?;
    let mut t = fresh(w);
    open(
        &mut t,
        w,
        "health",
        vec![Event::HealthReport(crate::services::health::demo_view())],
    );
    shot("67f_tool_health.png")?;
    t.apply(
        w,
        Event::HealthReport(crate::services::health::HealthView {
            problems: Vec::new(),
            summary: "No problems recorded".into(),
            ..crate::services::health::demo_view()
        }),
    );
    shot("67g_tool_health_empty.png")?;

    // Hotspot
    let mut t = fresh(w);
    open(
        &mut t,
        w,
        "hotspot",
        vec![Event::HotspotState(hotspot(true))],
    );
    shot("68_tool_hotspot_on.png")?;
    t.apply(w, Event::HotspotState(hotspot(false)));
    shot("68b_tool_hotspot_off.png")?;
    t.apply(
        w,
        Event::HotspotState(HotspotView {
            available: false,
            ..HotspotView::default()
        }),
    );
    shot("68c_tool_hotspot_unavailable.png")?;

    // Network test
    let mut t = fresh(w);
    open(&mut t, w, "net", vec![Event::NetTest(net_test(true, true))]);
    shot("69_tool_net.png")?;
    t.apply(
        w,
        Event::NetTest(NetTestView {
            eth_present: true,
            eth_carrier: false,
            wifi_signal_pct: None,
            ..NetTestView::default()
        }),
    );
    shot("69b_tool_net_no_link.png")?;

    // Noise meter
    let mut t = fresh(w);
    open(&mut t, w, "db", vec![Event::DbLevel(db_reading(52.0))]);
    shot("70_tool_noise.png")?;
    t.apply(w, Event::DbLevel(db_reading(84.0)));
    shot("70b_tool_noise_loud.png")?;
    let tl = w.global::<Tools>();
    tl.set_db_cal_text("62.5".into());
    tl.set_db_cal_open(true);
    shot("70c_tool_noise_calibrate_pad.png")?;
    tl.set_db_cal_open(false);
    t.apply(
        w,
        Event::DbLevel(DbReading {
            calibrated: true,
            label: "dB(A)".into(),
            ..db_reading(62.0)
        }),
    );
    shot("70d_tool_noise_calibrated.png")?;

    // Mixer
    let mut t = fresh(w);
    open(&mut t, w, "mixer", vec![Event::Mixer(mixer(true))]);
    shot("71_tool_mixer.png")?;
    t.apply(
        w,
        Event::Mixer(MixerView {
            monitor_available: false,
            night_light_available: false,
            ..mixer(false)
        }),
    );
    shot("71b_tool_mixer_minimal.png")?;

    // Desktop Mode dialog, asked from the System folder (it shows over the folder)
    let mut t = fresh(w);
    open(&mut t, w, "system", vec![]);
    t.open_tool(w, "desktop");
    shot("72_tool_desktop_confirm.png")?;
    t.desktop_go(w);
    shot("72b_tool_desktop_after_confirm.png")?;

    // PIN pad
    let mut t = fresh(w);
    t.apply(
        w,
        Event::LockState {
            locked: true,
            areas: all_areas(),
            lockout_until: 0,
            guest: false,
        },
    );
    t.show(w);
    let out = t.open_tool(w, "terminal");
    debug_assert!(out.cmds.is_empty());
    t.pin_digit(w, 4);
    t.pin_digit(w, 2);
    shot("73_pin_pad.png")?;
    t.pin_cancel(w);
    t.open_tool(w, "terminal");
    t.pin_digit(w, 1);
    t.pin_digit(w, 1);
    t.pin_digit(w, 1);
    t.pin_digit(w, 1);
    t.pin_feedback(w, "Wrong PIN (3 tries left)", daily::now_ms());
    shot("73b_pin_pad_wrong.png")?;
    t.pin_feedback(w, "Too many tries. Wait 60 s", daily::now_ms());
    t.apply(
        w,
        Event::LockState {
            locked: true,
            areas: all_areas(),
            lockout_until: daily::now_ms() + 42_000,
            guest: false,
        },
    );
    t.pin_cancel(w);
    t.open_tool(w, "terminal");
    shot("73c_pin_pad_lockout.png")?;
    t.pin_cancel(w);
    t.apply(
        w,
        Event::LockState {
            locked: true,
            areas: all_areas(),
            lockout_until: 0,
            guest: false,
        },
    );
    reset(w);
    t.apply(
        w,
        Event::LockState {
            locked: true,
            areas: all_areas(),
            lockout_until: 0,
            guest: false,
        },
    );
    shot("73d_home_lock_badge.png")?;
    reset(w);

    // Settings: library, AI, lock
    let mut t = fresh(w);
    w.set_settings_open(true);
    w.set_settings_tab(6);
    w.set_has_track(true);
    shot("74_settings_library.png")?;
    w.set_settings_tab(7);
    shot("74b_settings_ai_lock.png")?;
    t.apply(w, Event::OfflineAi(offline_ai("3b", false, true, true)));
    shot("74c_settings_ai_downloading.png")?;
    t.apply(w, Event::OfflineAi(offline_ai("3b", true, false, false)));
    shot("74d_settings_ai_no_llama.png")?;
    t.apply(
        w,
        Event::LockState {
            locked: true,
            areas: all_areas(),
            lockout_until: 0,
            guest: false,
        },
    );
    shot("74e_settings_locked.png")?;
    t.apply(
        w,
        Event::LockState {
            locked: true,
            areas: all_areas(),
            lockout_until: 0,
            guest: true,
        },
    );
    shot("74f_settings_guest_on.png")?;
    reset(w);
    w.set_has_track(false);

    // Offline answer tag on the voice answer
    let mut t = fresh(w);
    w.set_voice_state(3);
    w.set_voice_heard_text("What is the capital of Austria?".into());
    t.apply(
        w,
        Event::OfflineAnswer {
            text: "The capital of Austria is Vienna.".into(),
            model: "gemma-2b-q4".into(),
        },
    );
    shot("75_voice_offline_answer.png")?;
    reset(w);
    w.set_voice_answer_text("".into());
    tl.set_answer_offline(false);

    // Stream Deck (Tools / Info is the next slide, so the deck has no Tools button any more)
    p.set_slide(super::slides::SLIDE_DECK);
    shot("76_deck.png")?;
    reset(w);
    Ok(())
}

// ------------------------------------------------------------------------------------------------------------
// School & Learning suite: demo data, a pretend backend for the simulator, screenshots
// ------------------------------------------------------------------------------------------------------------

pub fn study_overview() -> StudyOverview {
    let bundle =
        |uid: &str, subject: &str, title: &str, date: &str, days: i64, lectures: u32, stage: u8| {
            ExamBundle {
                uid: uid.into(),
                title: title.into(),
                subject: subject.into(),
                date: date.into(),
                days_left: days,
                lectures,
                prep_stage: stage,
                label: format!("{subject} Exam in {days} days · {lectures} classes linked"),
            }
        };
    let note = |path: &str, subject: &str, date: &str, topic: &str, hints: u32| NoteBrief {
        path: path.into(),
        subject: subject.into(),
        date: date.into(),
        topic: topic.into(),
        exam_hints: hints,
    };
    StudyOverview {
        bundles: vec![
            bundle(
                "exam-physics-1214",
                "Physics",
                "Circuits test",
                "2026-12-14",
                3,
                4,
                3,
            ),
            bundle(
                "exam-math-1218",
                "Math",
                "Integrals quiz",
                "2026-12-18",
                9,
                2,
                0,
            ),
        ],
        notes: vec![
            note(
                "Physics/2026-12-09_kirchhoff.md",
                "Physics",
                "2026-12-09",
                "Kirchhoff's laws",
                2,
            ),
            note(
                "Math/2026-12-08_substitution.md",
                "Math",
                "2026-12-08",
                "Integration by substitution",
                1,
            ),
            note(
                "German/2026-12-07_konjunktiv.md",
                "German",
                "2026-12-07",
                "Konjunktiv II",
                0,
            ),
        ],
        proposals: vec![CalendarProposal {
            id: "p1".into(),
            title: "RC circuits quiz".into(),
            date: "2026-12-16".into(),
            kind: "quiz".into(),
            subject: "Physics".into(),
        }],
        subjects: vec![
            "Physics".into(),
            "Math".into(),
            "German".into(),
            "CS".into(),
        ],
        balance: vec![
            ("Physics".into(), 185),
            ("Math".into(), 140),
            ("CS".into(), 95),
            ("Languages".into(), 40),
        ],
    }
}

pub fn carry_view(mode: &str) -> CarryView {
    CarryView {
        mode: mode.into(),
        on_battery: true,
        battery_pct: 78.0,
        draw_w: 6.4,
        runtime_min: 320,
        runtime_label: "5 h 20 min (screen on, music)".into(),
        temp_c: 41.0,
        charge_limit_pct: 80,
        usb_on: true,
        usb_watts: 4.2,
        offline_first: mode != "off",
        tethered: true,
        note: if mode == "school" {
            "Knob click wakes the screen".into()
        } else {
            String::new()
        },
        ..Default::default()
    }
}

pub fn trip_card() -> TripCard {
    let p = |en: &str, es: &str, de: &str, cs: &str| Phrase {
        en: en.into(),
        es: es.into(),
        de: de.into(),
        cs: cs.into(),
    };
    TripCard {
        hotel_name: "Hotel Lindenhof".into(),
        hotel_address: "Lindenstraße 14, 10969 Berlin".into(),
        bookings: vec![
            "FR 1234  PRG 07:40 → BER 08:45  ·  ref K7QX2M".into(),
            "ICE 592  Berlin Hbf 18:02 → München Hbf 22:01".into(),
        ],
        emergency: vec![
            ("Emergency (EU)".into(), "112".into()),
            ("Police (DE)".into(), "110".into()),
            ("Hotel desk".into(), "+49 30 5550 142".into()),
        ],
        phrases: vec![
            p(
                "Where is the station?",
                "¿Dónde está la estación?",
                "Wo ist der Bahnhof?",
                "Kde je nádraží?",
            ),
            p(
                "I need a doctor.",
                "Necesito un médico.",
                "Ich brauche einen Arzt.",
                "Potřebuji lékaře.",
            ),
            p(
                "How much is it?",
                "¿Cuánto cuesta?",
                "Wie viel kostet das?",
                "Kolik to stojí?",
            ),
            p(
                "Thank you very much.",
                "Muchas gracias.",
                "Vielen Dank.",
                "Děkuji mnohokrát.",
            ),
            p(
                "I do not understand.",
                "No entiendo.",
                "Ich verstehe nicht.",
                "Nerozumím.",
            ),
        ],
    }
}

/// An answer screen of Ask Dexa.
pub fn ask_answer(question: &str) -> HubScreen {
    HubScreen {
        open: true,
        tool: "ask".into(),
        title: "Ask Dexa".into(),
        subtitle: question.into(),
        blocks: vec![
            HubBlock::new("text", "The sign flips because the loop is walked against the current through $R_2$: a voltage drop taken backwards counts as a rise."),
            HubBlock::new("formula", r"\sum_{k} U_k = 0 \Rightarrow U_0 - I_1 R_1 + I_2 R_2 = 0"),
            HubBlock::new("exam", "Your teacher said: fix the loop direction first, then keep it for every element."),
            HubBlock::new("confused", "Marked at 12:04. In plain words: walking with the current you lose voltage, against it you gain it."),
            HubBlock::new("formula", r"I_2 = \frac{I_1 R_1 - U_0}{R_2}, \quad P = I^2 \cdot R \leq 0.25\,\text{W}"),
        ],
        chips: vec![HubChip::new("example", "Show an example"), HubChip::new("simpler", "Explain it simpler"), HubChip::new("quiz", "Quiz me on this")],
        input: true,
        input_hint: "Ask a follow-up".into(),
        progress: -1.0,
        ..Default::default()
    }
}

/// A tool screen for the simulator and the screenshots.
pub fn hub_screen(tool: &str) -> HubScreen {
    let base = HubScreen {
        open: true,
        tool: tool.into(),
        progress: -1.0,
        ..Default::default()
    };
    match tool {
        "ask" => HubScreen { title: "Ask Dexa".into(), subtitle: "Type a question about your class".into(), input: true, input_hint: "Why did the sign flip here?".into(), ..base },
        "rsvp" => HubScreen { title: "Speed Reader".into(), subtitle: "Kirchhoff's laws".into(), big_text: "conservation".into(), score: "320 WPM".into(), knob: "wpm".into(), progress: 0.35, chips: vec![HubChip::new("pause", "Pause"), HubChip::new("restart", "Restart")], ..base },
        "drill" | "mock" => HubScreen {
            title: if tool == "drill" { "Formula Drill".into() } else { "Mock Exam".into() },
            subtitle: "Physics · question 4 of 10".into(),
            blocks: vec![
                HubBlock::new("question", "Which unit does the capacitance $C = \\frac{Q}{U}$ have?"),
                HubBlock::new("option", "Farad (F)"),
                HubBlock::new("option", "Henry (H)"),
                HubBlock::new("option", "Ohm (Ω)"),
                HubBlock::new("good", "Question 3: correct, $P = U \\cdot I$"),
                HubBlock::new("bad", "Question 2: sign error in the loop equation"),
            ],
            score: "2 / 3".into(),
            timer_s: 105,
            progress: 0.3,
            knob: "pick".into(),
            chips: vec![HubChip::new("skip", "Skip"), HubChip::new("stop", "End drill")],
            ..base
        },
        "reference" => HubScreen {
            title: "STEM Reference".into(),
            subtitle: "Offline".into(),
            blocks: vec![
                HubBlock::new("heading", "Physical constants"),
                HubBlock::new("row", "c\tspeed of light\t299 792 458 m/s"),
                HubBlock::new("row", "G\tgravitation\t$6.674 \\cdot 10^{-11}$ N m²/kg²"),
                HubBlock::new("row", "h\tPlanck\t$6.626 \\cdot 10^{-34}$ J s"),
                HubBlock::new("row", "k_B\tBoltzmann\t$1.381 \\cdot 10^{-23}$ J/K"),
                HubBlock::new("heading", "Trig identities"),
                HubBlock::new("formula", r"\sin^2\alpha + \cos^2\alpha = 1"),
                HubBlock::new("formula", r"\sin(\alpha \pm \beta) = \sin\alpha \cos\beta \pm \cos\alpha \sin\beta"),
                HubBlock::new("callout", "Turn the knob to scroll. Everything on this page works without a network."),
            ],
            chips: vec![HubChip::new("periodic", "Periodic table"), HubChip::new("constants", "Constants"), HubChip::new("trig", "Trig"), HubChip::new("units", "SI units")],
            ..base
        },
        "note" | "prep" => HubScreen {
            title: if tool == "note" { "Kirchhoff's laws".into() } else { "Prep pack: Circuits test".into() },
            subtitle: "Physics · 2026-12-09".into(),
            blocks: vec![
                HubBlock::new("heading", "Key ideas"),
                HubBlock::new("text", "The currents into a node add up to zero. Around any closed loop the voltages add up to zero."),
                HubBlock::new("formula", r"\sum_{k} I_k = 0, \quad \sum_{k} U_k = 0"),
                HubBlock::new("exam", "Loop rule with two sources: choose the direction first, then keep the signs."),
                HubBlock::new("confused", "Why the drop across $R_2$ is positive here: the loop runs against the current."),
                HubBlock::new("callout", "Homework: exercises 4 to 7, due Monday."),
            ],
            chips: vec![HubChip::new("quiz", "Quiz me"), HubChip::new("cheatsheet", "Cheat sheet"), HubChip::new("mock", "Mock exam")],
            ..base
        },
        other => HubScreen {
            title: super::school::fallback_tiles().into_iter().find(|t| t.id == other).map(|t| t.label).unwrap_or_else(|| "Study Hub".into()),
            subtitle: "Simulator".into(),
            blocks: vec![HubBlock::new("text", "This tool is answered by the service on the device. Type something to see the screen react.")],
            input: true,
            input_hint: "Type here".into(),
            camera: matches!(other, "mistakes" | "notebook" | "diagram" | "socratic" | "cite"),
            ..base
        },
    }
}

/// The pretend backend of the suite: what the services would answer to one command.
#[derive(Default)]
pub struct SchoolDemo {
    school: SchoolView,
    carry: Option<CarryView>,
    lecture: LectureView,
    overview: Option<StudyOverview>,
    tool: String,
}

impl SchoolDemo {
    fn muted(&self) -> bool {
        (self.school.school_mode || self.lecture.recording) && !self.school.allow_sound
    }

    fn school_event(&mut self) -> Event {
        self.school.audio_muted = self.muted();
        Event::School(self.school.clone())
    }

    pub fn reply(&mut self, cmd: &Command) -> Vec<Event> {
        match cmd {
            Command::SetSchoolMode(on) => {
                self.school.school_mode = *on;
                self.school.manual = *on;
                vec![self.school_event()]
            }
            Command::SetAllowSchoolSound(on) => {
                self.school.allow_sound = *on;
                vec![self.school_event()]
            }
            Command::SetCarryMode(mode) => {
                let view = carry_view(mode);
                self.carry = Some(view.clone());
                let mut out = vec![Event::Carry(view)];
                if mode == "off" {
                    out.push(Event::CarDashboard(false));
                }
                out
            }
            Command::CarryAction { action, value } => {
                let c = self.carry.get_or_insert_with(|| carry_view("off"));
                let flip = |b: &mut bool| *b = if value.is_empty() { !*b } else { value == "on" };
                match action.as_str() {
                    "pretrip" => {
                        flip(&mut c.pretrip_charge);
                        c.charge_limit_pct = if c.pretrip_charge { 100 } else { 80 };
                    }
                    "usb" => flip(&mut c.usb_on),
                    "sun_boost" => flip(&mut c.sun_boost),
                    "offline_first" => flip(&mut c.offline_first),
                    "screen_off_audio" => flip(&mut c.screen_off_audio),
                    "hotel_router" => flip(&mut c.hotel_router),
                    "privacy_lock" => flip(&mut c.privacy_lock),
                    "keep_wifi" => flip(&mut c.keep_wifi),
                    "captive" => {
                        c.captive_url = if c.captive_url.is_empty() {
                            "http://login.hotel.example/".into()
                        } else {
                            String::new()
                        }
                    }
                    "monitor" => {
                        c.monitor_choice = value.clone();
                        c.hdmi_connected = true;
                        return vec![Event::MonitorPicker(false), Event::Carry(c.clone())];
                    }
                    "trip_card" => return vec![Event::TripCard(trip_card())],
                    // The real service only answers in Carry Mode; the simulator shows it either way.
                    "car_dashboard" => return vec![Event::CarDashboard(true)],
                    "car_dashboard_close" => return vec![Event::CarDashboard(false)],
                    _ => return Vec::new(),
                }
                vec![Event::Carry(c.clone())]
            }
            Command::LectureToggle { subject } => {
                let on = !self.lecture.recording;
                self.lecture = LectureView {
                    recording: on,
                    subject: if subject.is_empty() {
                        "Physics".into()
                    } else {
                        subject.clone()
                    },
                    elapsed_s: if on { 754 } else { 0 },
                    ..Default::default()
                };
                let mut out = vec![Event::Lecture(self.lecture.clone()), self.school_event()];
                if !on {
                    out.push(Event::StudyOverview(
                        self.overview.get_or_insert_with(study_overview).clone(),
                    ));
                }
                out
            }
            Command::LectureConfused => {
                if !self.lecture.recording {
                    return Vec::new();
                }
                self.lecture.markers += 1;
                vec![Event::Lecture(self.lecture.clone())]
            }
            Command::LectureCalendar { id, .. } => {
                let o = self.overview.get_or_insert_with(study_overview);
                o.proposals.retain(|p| &p.id != id);
                vec![Event::StudyOverview(o.clone())]
            }
            Command::HubOpen { tool, .. } => {
                self.tool = tool.clone();
                vec![Event::StudyHub(hub_screen(tool))]
            }
            Command::AskDexa(q) => {
                self.tool = "ask".into();
                vec![Event::StudyHub(ask_answer(q))]
            }
            Command::HubInput(text) => {
                if self.tool == "ask" {
                    return vec![Event::StudyHub(ask_answer(text))];
                }
                let mut screen = hub_screen(&self.tool);
                screen
                    .blocks
                    .push(HubBlock::new("good", format!("You typed: {text}")));
                vec![Event::StudyHub(screen)]
            }
            Command::HubChip(id) => {
                let mut screen = hub_screen(&self.tool);
                screen
                    .blocks
                    .push(HubBlock::new("callout", format!("Chip: {id}")));
                vec![Event::StudyHub(screen)]
            }
            Command::HubClose => vec![Event::StudyHub(HubScreen::default())],
            _ => Vec::new(),
        }
    }
}

thread_local! {
    static SCHOOL_DEMO: RefCell<SchoolDemo> = RefCell::new(SchoolDemo::default());
}

/// One command for the simulator's suite backend.
pub fn school_reply(cmd: &Command) -> Vec<Event> {
    SCHOOL_DEMO.with(|d| d.borrow_mut().reply(cmd))
}

/// The simulator's sender of `school::wire`: every command is answered at once.
pub fn school_sender() -> super::school::Sender {
    Rc::new(|w, cmd| {
        for ev in school_reply(&cmd) {
            super::school::apply(w, ev);
        }
    })
}

/// What the services send when the UI starts.
pub fn school_start(w: &MainWindow) {
    for ev in [
        Event::School(SchoolView::default()),
        Event::Carry(carry_view("off")),
        Event::StudyOverview(study_overview()),
    ] {
        super::school::apply(w, ev);
    }
}

fn school_reset(w: &MainWindow) {
    reset(w);
    let s = w.global::<super::School>();
    s.set_hub_open(false);
    s.set_screen_open(false);
    s.set_ask_open(false);
    s.set_kb_open(false);
    s.set_entry_text("".into());
    s.set_carry_open(false);
    s.set_trip_open(false);
    s.set_car_open(false);
    s.set_monitor_picker(false);
    s.set_deep_off_confirm(false);
    s.set_rec_panel(false);
    for ev in [
        Event::School(SchoolView::default()),
        Event::Carry(carry_view("off")),
        Event::Lecture(LectureView::default()),
        Event::PowerCountdown(None),
        Event::StudyOverview(study_overview()),
    ] {
        super::school::apply(w, ev);
    }
}

/// Screens of the School & Learning suite (70..79).
pub fn render_school(window: &MinimalSoftwareWindow, w: &MainWindow, out_dir: &Path) -> Result<()> {
    use super::school::{apply, show_hub_front};
    let shot = |name: &str| render_to_png(window, &out_dir.join(name));
    let s = w.global::<super::School>();
    let recording = || {
        Event::Lecture(LectureView {
            recording: true,
            elapsed_s: 754,
            subject: "Physics".into(),
            markers: 2,
            ..Default::default()
        })
    };
    let school_on = || {
        Event::School(SchoolView {
            school_mode: true,
            manual: true,
            audio_muted: true,
            ..Default::default()
        })
    };

    // Home: school chip + Ask Dexa bar (shown only with school mode on); then a class being recorded
    school_reset(w);
    apply(w, school_on());
    shot("70_home_school_row.png")?;
    apply(w, recording());
    s.set_rec_panel(true);
    shot("70b_home_school_recording.png")?;

    // Tools launcher with the suite tiles
    school_reset(w);
    apply(w, Event::Carry(carry_view("carry")));
    let mut t = fresh(w);
    t.show(w);
    shot("71_tools_launcher_school_tiles.png")?;

    // Study Hub front page
    school_reset(w);
    apply(w, school_on());
    show_hub_front(w);
    shot("72_study_hub.png")?;
    apply(w, recording());
    shot("72b_study_hub_recording.png")?;

    // Tool screens
    school_reset(w);
    apply(
        w,
        Event::StudyHub(ask_answer("Why did the sign flip here?")),
    );
    shot("73_hub_ask_answer_formulas.png")?;
    s.set_kb_open(true);
    s.set_entry_text("and for R₃?".into());
    shot("73b_hub_input_keyboard.png")?;
    school_reset(w);
    apply(w, Event::StudyHub(hub_screen("drill")));
    shot("73c_hub_drill_options.png")?;
    apply(w, Event::StudyHub(hub_screen("reference")));
    shot("73d_hub_reference_table.png")?;
    apply(w, Event::StudyHub(hub_screen("rsvp")));
    shot("73e_hub_speed_reader.png")?;
    apply(
        w,
        Event::StudyHub(HubScreen {
            open: true,
            tool: "ask".into(),
            title: "Ask Dexa".into(),
            subtitle: "Why did the sign flip here?".into(),
            busy: true,
            progress: -1.0,
            ..Default::default()
        }),
    );
    shot("73f_hub_busy.png")?;

    // Ask Dexa modal
    school_reset(w);
    s.set_ask_open(true);
    s.set_entry_text("Why is ∫ x² dx = x³/3?".into());
    shot("74_ask_dexa_modal.png")?;

    // Carry panel, Deep Off, School Carry, trip card, monitor picker
    school_reset(w);
    apply(
        w,
        Event::Carry(CarryView {
            captive_url: "http://login.hotel.example/".into(),
            hdmi_connected: true,
            monitor_choice: "cinema".into(),
            ..carry_view("carry")
        }),
    );
    s.set_carry_open(true);
    shot("75_carry_panel.png")?;
    s.set_deep_off_confirm(true);
    shot("75b_carry_deep_off_confirm.png")?;
    s.set_deep_off_confirm(false);
    apply(
        w,
        Event::Carry(CarryView {
            battery_pct: 19.0,
            usb_on: false,
            usb_cut: true,
            thermal_warn: true,
            temp_c: 63.0,
            keep_wifi: true,
            runtime_label: "1 h 05 min (screen off)".into(),
            ..carry_view("school")
        }),
    );
    shot("75c_school_carry_panel_low_hot.png")?;
    w.set_night_mode(true);
    shot("75d_school_carry_panel_night.png")?;
    w.set_night_mode(false);
    // Carry off: the picker marks the default profile (Settings); Travel Mode switched on by itself
    apply(w, Event::Carry(carry_view("off")));
    shot("75e_carry_panel_off_default_school.png")?;
    w.global::<super::Pack>().set_carry_profile("carry".into());
    w.global::<super::Pack>().set_travel_mode(true);
    shot("75f_carry_panel_off_default_carry_travel_on.png")?;
    apply(w, Event::Carry(carry_view("carry")));
    w.set_night_mode(true);
    shot("75g_carry_panel_carry_travel_night.png")?;
    w.set_night_mode(false);
    w.global::<super::Pack>().set_travel_mode(false);
    w.global::<super::Pack>().set_carry_profile("school".into());
    apply(
        w,
        Event::Carry(CarryView {
            battery_pct: 19.0,
            usb_on: false,
            usb_cut: true,
            thermal_warn: true,
            temp_c: 63.0,
            keep_wifi: true,
            runtime_label: "1 h 05 min (screen off)".into(),
            ..carry_view("school")
        }),
    );
    apply(w, Event::TripCard(trip_card()));
    shot("76_trip_card.png")?;
    s.set_trip_open(false);
    apply(w, Event::Carry(carry_view("carry")));
    apply(w, Event::MonitorPicker(true));
    shot("77_monitor_picker.png")?;

    // Car Dashboard
    school_reset(w);
    apply(w, Event::Carry(carry_view("carry")));
    w.set_has_track(true);
    w.set_playing(true);
    w.set_track_title("Midnight City".into());
    w.set_track_artist("M83".into());
    apply(w, Event::CarDashboard(true));
    shot("78_car_dashboard.png")?;
    w.set_has_track(false);

    // POWER countdown
    school_reset(w);
    apply(w, Event::PowerCountdown(Some(3)));
    shot("79_power_countdown_3.png")?;
    apply(w, Event::PowerCountdown(Some(0)));
    shot("79b_power_countdown_0.png")?;
    school_reset(w);
    Ok(())
}
