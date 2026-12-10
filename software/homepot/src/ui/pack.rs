//! UI side of the 24-feature pack: screen size / scale, on-device preferences, power and system
//! read-outs, home cards, photo-frame slideshow, mirror feed and
//! the touch test. Everything here talks to the Slint `Pack` global (see `ui/pack.slint`).
//!
//! `PackState` has no bus or tokio dependency, so the real UI, the simulator and the tests share it.

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use chrono::{DateTime, Local, Timelike};
use image::imageops::FilterType;
use serde::Deserialize;
use slint::{
    ComponentHandle, Image, Model, ModelRc, Rgb8Pixel, SharedPixelBuffer, SharedString, VecModel,
};

use crate::bus::{
    AgendaItem, AlarmChallenge, MeetingBrief, MeetingDetail, PackageItem, PackageStatus, PowerInfo,
    StudyCardView, SystemStats, TripItem, UiPrefs, WifiSetupInfo,
};
use crate::config::Config;

use super::{MainWindow, MeetingAction, MeetingRow, Pack, ParcelRow, TouchMark, TripRow, KV};

// ---------------------------------------------------------------------------------------------
// Screen size and scale
// ---------------------------------------------------------------------------------------------

/// The UI is laid out 320 logical px tall; the width follows the screen.
pub const LOGICAL_HEIGHT: f32 = 320.0;
/// Official 7" Touch Display 2 in landscape (scale 2.25: 569x320 logical).
pub const DEFAULT_SCREEN: (u32, u32) = (1280, 720);
/// Sizes rendered by `--render-screenshots` (the device first, then the older 5" and 3.5" panels).
pub const SCREENSHOT_SIZES: [(u32, u32); 3] = [(1280, 720), (800, 480), (480, 320)];

/// `[display]` section in config.toml (0 = not set).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct DisplayConfig {
    pub width: u32,
    pub height: u32,
}

fn sane_screen(w: u32, h: u32) -> Option<(u32, u32)> {
    ((320..=4096).contains(&w) && (240..=2160).contains(&h)).then_some((w, h))
}

/// Parse `"800x480"` (also `800X480`, `800*480`).
pub fn parse_screen(text: &str) -> Option<(u32, u32)> {
    let (w, h) = text.trim().split_once(['x', 'X', '*'])?;
    sane_screen(w.trim().parse().ok()?, h.trim().parse().ok()?)
}

/// Physical screen size: env `HOMEPOT_SCREEN=WxH`, else config `[display] width/height`, else 1280x720.
pub fn screen_size(config: Option<&Config>) -> (u32, u32) {
    if let Some(size) = std::env::var("HOMEPOT_SCREEN")
        .ok()
        .as_deref()
        .and_then(parse_screen)
    {
        return size;
    }
    if let Some(cfg) = config {
        let d: DisplayConfig = cfg.section("display");
        if let Some(size) = sane_screen(d.width, d.height) {
            return size;
        }
    }
    DEFAULT_SCREEN
}

/// Scale factor that makes a screen `height_px` tall exactly 320 logical px tall.
pub fn scale_for(height_px: u32) -> f32 {
    height_px as f32 / LOGICAL_HEIGHT
}

static UI_SCALE_MILLI: AtomicU32 = AtomicU32::new(1000);

/// Remember the scale so pictures are decoded at physical pixel sizes (sharp at 1.5x).
pub fn set_ui_scale(scale: f32) {
    UI_SCALE_MILLI.store(
        (scale.clamp(0.5, 4.0) * 1000.0).round() as u32,
        Ordering::Relaxed,
    );
}

pub fn ui_scale() -> f32 {
    UI_SCALE_MILLI.load(Ordering::Relaxed) as f32 / 1000.0
}

/// A logical pixel count in physical pixels at the current scale.
pub fn px(logical: u32) -> u32 {
    ((logical as f32 * ui_scale()).round() as u32).max(1)
}

/// Tell the Slint backends (winit on a PC, linuxkms on the Pi) which scale to use, unless the user
/// already set `SLINT_SCALE_FACTOR`. Must run before the first window is created.
pub fn prepare_display_env(screen: (u32, u32)) -> f32 {
    let scale = match std::env::var("SLINT_SCALE_FACTOR")
        .ok()
        .and_then(|s| s.parse::<f32>().ok())
    {
        Some(user) if user > 0.0 => user,
        _ => {
            let scale = scale_for(screen.1);
            std::env::set_var("SLINT_SCALE_FACTOR", format!("{scale}"));
            scale
        }
    };
    set_ui_scale(scale);
    scale
}

// ---------------------------------------------------------------------------------------------
// Preferences
// ---------------------------------------------------------------------------------------------

pub const CLOCK_FACES: [&str; 2] = crate::services::prefs::CLOCK_FACES;
pub const SLEEP_SOUNDS: [&str; 5] = ["rain", "brown_noise", "white_noise", "ocean", "forest"];
pub const TUTOR_LANGS: [&str; 3] = ["English", "German", "Czech"];

/// `prefs` with one field changed the way `Command::SetUiPref { key, value }` asks (None = unknown
/// key or a value that does not fit).
pub fn pref_with(prefs: &UiPrefs, key: &str, value: &str) -> Option<UiPrefs> {
    let mut p = prefs.clone();
    let flag = || match value {
        "true" | "on" | "1" => Some(true),
        "false" | "off" | "0" => Some(false),
        _ => None,
    };
    match key {
        "clock_face" if CLOCK_FACES.contains(&value) => p.clock_face = value.into(),
        "slideshow" => p.slideshow = flag()?,
        "slideshow_interval_s" => p.slideshow_interval_s = value.parse().ok()?,
        "health_coach" => p.health_coach = flag()?,
        "anti_oversleep" => p.anti_oversleep = flag()?,
        "auto_location" => p.auto_location = flag()?,
        "dnd" => p.dnd = flag()?,
        "bedtime" => p.bedtime = flag()?,
        "sleep_minutes" => {
            p.sleep_minutes = value
                .parse()
                .ok()
                .filter(|m| crate::services::prefs::SLEEP_TIMER_MINUTES.contains(m))?
        }
        "sleep_sound" if SLEEP_SOUNDS.contains(&value) => p.sleep_sound = value.into(),
        "carry_profile" if crate::services::prefs::CARRY_PROFILES.contains(&value) => {
            p.carry_profile = value.into()
        }
        _ => return None,
    }
    Some(p)
}

pub fn apply_prefs(w: &MainWindow, prefs: &UiPrefs) {
    let pack = w.global::<Pack>();
    let face = if CLOCK_FACES.contains(&prefs.clock_face.as_str()) {
        prefs.clock_face.as_str()
    } else {
        "modern"
    };
    pack.set_clock_face(face.into());
    pack.set_slideshow(prefs.slideshow);
    pack.set_health_coach(prefs.health_coach);
    pack.set_anti_oversleep(prefs.anti_oversleep);
    pack.set_auto_location(prefs.auto_location);
    pack.set_dnd(prefs.dnd);
    // Turning Do Not Disturb on also puts away a health nudge that is already up.
    if prefs.dnd {
        pack.set_nudge_text("".into());
    }
    pack.set_bedtime(prefs.bedtime);
    pack.set_sleep_minutes(prefs.sleep_minutes.min(i32::MAX as u32) as i32);
    let profile = if crate::services::prefs::CARRY_PROFILES.contains(&prefs.carry_profile.as_str())
    {
        prefs.carry_profile.as_str()
    } else {
        "school"
    };
    pack.set_carry_profile(profile.into());
}

// ---------------------------------------------------------------------------------------------
// Formatting
// ---------------------------------------------------------------------------------------------

/// `192` minutes -> `"3:12"`.
pub fn format_runtime(minutes: u32) -> String {
    format!("{}:{:02}", minutes / 60, minutes % 60)
}

/// Compact home read-out: `"7.4 W · 3:12 left"`, `"7.4 W · charging"` or just `"7.4 W"`.
pub fn power_text(p: &PowerInfo) -> String {
    let watts = format!("{:.1} W", p.watts.abs());
    if p.charging {
        format!("{watts} · charging")
    } else if let Some(min) = p.runtime_min {
        format!("{watts} · {} left", format_runtime(min))
    } else {
        watts
    }
}

/// `93784` s -> `"1d 2h"`, `7500` s -> `"2h 05m"`, `90` s -> `"1m"`.
pub fn format_uptime(secs: u64) -> String {
    let (d, h, m) = (secs / 86_400, (secs % 86_400) / 3600, (secs % 3600) / 60);
    if d > 0 {
        format!("{d}d {h}h")
    } else if h > 0 {
        format!("{h}h {m:02}m")
    } else {
        format!("{m}m")
    }
}

pub fn format_disk(free_mb: u64) -> String {
    if free_mb >= 1024 {
        format!("{:.1} GB", free_mb as f64 / 1024.0)
    } else {
        format!("{free_mb} MB")
    }
}

fn kv(label: &str, value: String) -> KV {
    KV {
        label: label.into(),
        value: value.into(),
    }
}

/// Rows of the Battery column (empty = "No battery sensor").
pub fn battery_rows(p: &PowerInfo) -> Vec<(&'static str, String)> {
    if !p.available {
        return Vec::new();
    }
    let runtime = if p.charging {
        "Charging".to_string()
    } else {
        p.runtime_min
            .map(|m| format!("{} left", format_runtime(m)))
            .unwrap_or_else(|| "—".into())
    };
    vec![
        ("Charge", format!("{:.0}%", p.percent.clamp(0.0, 100.0))),
        ("Voltage", format!("{:.2} V", p.voltage)),
        ("Current", format!("{:.2} A", p.current_a)),
        ("Power", format!("{:.1} W", p.watts)),
        ("Runtime", runtime),
        ("Cycles", p.cycles.to_string()),
    ]
}

/// "person 120 cm" for the System Info card; "" while nobody is there or there is no radar.
pub fn radar_text(present: bool, target: crate::bus::TargetKind, distance_cm: u32) -> String {
    if !present {
        return String::new();
    }
    let name = crate::services::radar::kind_name(target).replace('_', " ");
    if distance_cm > 0 {
        format!("{name} {distance_cm} cm")
    } else {
        name
    }
}

/// Rows of the System column.
pub fn system_rows(s: &SystemStats) -> Vec<(&'static str, String)> {
    vec![
        ("CPU temp", format!("{:.1} °C", s.cpu_temp_c)),
        ("Load", format!("{:.2}", s.load_1m)),
        ("Memory", format!("{:.0} MB", s.rss_mb)),
        ("Wi-Fi", format!("{}%", s.wifi_pct.min(100))),
        ("Disk free", format_disk(s.disk_free_mb)),
        ("Uptime", format_uptime(s.uptime_s)),
        (
            "IP",
            if s.ip.is_empty() {
                "—".into()
            } else {
                s.ip.clone()
            },
        ),
    ]
}

fn kv_model(rows: Vec<(&'static str, String)>) -> ModelRc<KV> {
    ModelRc::new(VecModel::from(
        rows.into_iter().map(|(l, v)| kv(l, v)).collect::<Vec<_>>(),
    ))
}

pub fn apply_power(w: &MainWindow, p: &PowerInfo) {
    let pack = w.global::<Pack>();
    pack.set_power_available(p.available);
    pack.set_power_percent(p.percent.clamp(0.0, 100.0).round() as i32);
    pack.set_power_charging(p.charging);
    pack.set_power_text(if p.available {
        power_text(p).into()
    } else {
        SharedString::new()
    });
    pack.set_stats_battery(kv_model(battery_rows(p)));
}

pub fn apply_system_stats(w: &MainWindow, s: &SystemStats) {
    w.global::<Pack>()
        .set_stats_system(kv_model(system_rows(s)));
}

/// Rows that fit the agenda card at 320 logical px with the mini player bar showing.
pub const AGENDA_ROWS: usize = 5;

pub fn apply_agenda(w: &MainWindow, events: &[AgendaItem], tasks: &[String]) {
    let pack = w.global::<Pack>();
    let ev: Vec<KV> = events
        .iter()
        .take(AGENDA_ROWS)
        .map(|e| kv(&e.time, e.title.clone()))
        .collect();
    let tk: Vec<SharedString> = tasks
        .iter()
        .take(AGENDA_ROWS)
        .map(SharedString::from)
        .collect();
    pack.set_agenda_events(ModelRc::new(VecModel::from(ev)));
    pack.set_agenda_tasks(ModelRc::new(VecModel::from(tk)));
}

/// Parcel rows that fit the Deliveries card under its headline line.
pub const PARCEL_ROWS: usize = 4;
/// Trips (two lines each) that fit the Travel Board card.
pub const TRIP_ROWS: usize = 3;

/// Deliveries card: headline, active count, up to `PARCEL_ROWS` rows (the list arrives sorted).
pub fn apply_packages(w: &MainWindow, items: &[PackageItem]) {
    let pack = w.global::<Pack>();
    let rows: Vec<ParcelRow> = items
        .iter()
        .take(PARCEL_ROWS)
        .map(|i| ParcelRow {
            label: if i.label.is_empty() {
                i.carrier.clone().into()
            } else {
                i.label.clone().into()
            },
            status: i.status.text().into(),
            tone: match i.status {
                PackageStatus::OutForDelivery => 1,
                PackageStatus::Delivered => 2,
                PackageStatus::Exception => 3,
                _ => 0,
            },
        })
        .collect();
    let active = items
        .iter()
        .filter(|i| i.status != PackageStatus::Delivered)
        .count();
    pack.set_parcels_headline(crate::services::packages::headline(items).into());
    pack.set_parcels_note(
        if items.is_empty() {
            String::new()
        } else {
            format!("{active} active")
        }
        .into(),
    );
    pack.set_parcels(ModelRc::new(VecModel::from(rows)));
}

/// "T2 · Gate B14" / "Platform 7": whatever of terminal, gate and platform is set.
fn trip_detail(t: &TripItem) -> String {
    let mut parts = Vec::new();
    if !t.terminal.is_empty() {
        parts.push(if t.terminal.to_lowercase().starts_with("terminal") {
            t.terminal.clone()
        } else {
            format!("T{}", t.terminal.trim_start_matches(['T', 't']))
        });
    }
    if !t.gate.is_empty() {
        parts.push(format!("Gate {}", t.gate));
    }
    if !t.platform.is_empty() {
        parts.push(format!("Platform {}", t.platform));
    }
    parts.join(" · ")
}

/// Travel Board card: up to `TRIP_ROWS` trips, soonest first.
pub fn apply_trips(w: &MainWindow, trips: &[TripItem], now: DateTime<Local>) {
    let pack = w.global::<Pack>();
    let rows: Vec<TripRow> = trips
        .iter()
        .take(TRIP_ROWS)
        .map(|t| {
            let title = if !t.code.is_empty() {
                t.code.clone()
            } else {
                t.title.clone()
            };
            let route = match (t.origin.is_empty(), t.destination.is_empty()) {
                (false, false) => format!("{} \u{2192} {}", t.origin, t.destination),
                (true, false) => t.destination.clone(),
                (false, true) => t.origin.clone(),
                _ => {
                    if t.code.is_empty() {
                        String::new()
                    } else {
                        t.title.clone()
                    }
                }
            };
            let time = if t.depart.date_naive() == now.date_naive() {
                t.depart.format("%H:%M").to_string()
            } else {
                t.depart.format("%a %H:%M").to_string()
            };
            let done = t.status == "Cancelled" || t.status == "Departed";
            TripRow {
                title: title.into(),
                route: route.into(),
                time: time.into(),
                detail: trip_detail(t).into(),
                status: t.status.clone().into(),
                late: t.status == "Cancelled" || t.delay_min > 0 || t.status.starts_with("Delayed"),
                countdown: if done {
                    String::new()
                } else {
                    crate::services::travel::countdown_text(t.leave_by, now)
                }
                .into(),
            }
        })
        .collect();
    pack.set_trips(ModelRc::new(VecModel::from(rows)));
}

/// Flashcard quiz overlay: `None` closes it.
pub fn apply_study(w: &MainWindow, card: Option<&StudyCardView>) {
    let pack = w.global::<Pack>();
    match card {
        Some(c) => {
            pack.set_study_deck(c.deck.clone().into());
            pack.set_study_question(c.question.clone().into());
            pack.set_study_answer(c.answer.clone().into());
            pack.set_study_revealed(c.revealed);
            pack.set_study_feedback(c.feedback.clone().into());
            pack.set_study_grade(c.grade.clone().into());
            pack.set_study_position(
                if c.total > 0 {
                    format!("{} / {}", c.position, c.total)
                } else {
                    String::new()
                }
                .into(),
            );
            pack.set_study_open(true);
        }
        None => {
            pack.set_study_open(false);
            pack.set_study_deck("".into());
            pack.set_study_question("".into());
            pack.set_study_answer("".into());
            pack.set_study_revealed(false);
            pack.set_study_feedback("".into());
            pack.set_study_grade("".into());
            pack.set_study_position("".into());
        }
    }
}

/// Load a small picture file (the Wi-Fi QR code) as it is. None if missing or not a picture.
pub fn load_image_file(path: &str) -> Option<Image> {
    if path.is_empty() {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let img = image::load_from_memory(&bytes).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    Some(Image::from_rgba8(SharedPixelBuffer::clone_from_slice(
        img.as_raw(),
        w,
        h,
    )))
}

pub fn apply_wifi(w: &MainWindow, info: &WifiSetupInfo) {
    let pack = w.global::<Pack>();
    pack.set_wifi_ssid(info.ssid.clone().into());
    pack.set_wifi_password(info.password.clone().into());
    pack.set_wifi_url(info.url.clone().into());
    if info.active {
        match load_image_file(&info.qr_path) {
            Some(img) => {
                pack.set_wifi_qr(img);
                pack.set_wifi_has_qr(true);
            }
            None => {
                if !info.qr_path.is_empty() {
                    tracing::warn!("Wi-Fi QR picture {} could not be loaded", info.qr_path);
                }
                pack.set_wifi_has_qr(false);
            }
        }
    }
    pack.set_wifi_active(info.active);
}

pub fn apply_challenge(w: &MainWindow, challenge: Option<&AlarmChallenge>) {
    let pack = w.global::<Pack>();
    match challenge {
        Some(c) => {
            pack.set_challenge_question(c.question.clone().into());
            let choices: Vec<SharedString> =
                c.choices.iter().take(4).map(SharedString::from).collect();
            // The face progress arrives often: keep the buttons (and a finger on them) untouched.
            let same = pack
                .get_challenge_choices()
                .iter()
                .eq(choices.iter().cloned());
            if !same {
                pack.set_challenge_choices(ModelRc::new(VecModel::from(choices)));
            }
            pack.set_challenge_face(c.face_progress.clamp(0.0, 1.0));
            pack.set_challenge_active(true);
        }
        None => {
            pack.set_challenge_active(false);
            pack.set_challenge_face(0.0);
        }
    }
}

/// Feed the analog hands.
pub fn apply_clock_parts(w: &MainWindow, now: DateTime<Local>) {
    let pack = w.global::<Pack>();
    pack.set_clock_h(now.hour() as i32);
    pack.set_clock_m(now.minute() as i32);
    pack.set_clock_s(now.second() as i32);
}

/// Decode a picture, cover-crop it to `w`x`h` and (for the mirror) flip it left-right.
pub fn decode_cover_crop(
    bytes: &[u8],
    w: u32,
    h: u32,
    mirror: bool,
) -> Option<SharedPixelBuffer<Rgb8Pixel>> {
    let img = image::load_from_memory(bytes).ok()?;
    let mut fitted = img.resize_to_fill(w, h, FilterType::Triangle).to_rgb8();
    if mirror {
        image::imageops::flip_horizontal_in_place(&mut fitted);
    }
    Some(SharedPixelBuffer::clone_from_slice(fitted.as_raw(), w, h))
}

// ---------------------------------------------------------------------------------------------
// Touch test
// ---------------------------------------------------------------------------------------------

// ---------------------------------------------------------------------------------------------
// Meeting recorder + summarizer
// ---------------------------------------------------------------------------------------------

/// How long the "Summary Ready" banner stays before it hides itself.
pub const MEETING_BANNER_TIME: Duration = Duration::from_secs(15);
const UNTITLED_MEETING: &str = "Untitled meeting";

/// Length of a meeting for the list and the summary header: "45 s", "42 min", "1 h 05 min".
pub fn format_meeting_duration(secs: u64) -> String {
    let (h, m) = (secs / 3600, (secs % 3600) / 60);
    if h > 0 {
        format!("{h} h {m:02} min")
    } else if m > 0 {
        format!("{m} min")
    } else {
        format!("{secs} s")
    }
}

/// Status pill: `REC 04:12` while recording (`01:02:03` past an hour), "Summarizing…" after it.
pub fn apply_meeting_state(w: &MainWindow, recording: bool, summarizing: bool, elapsed_s: u64) {
    let pack = w.global::<Pack>();
    pack.set_meeting_elapsed(super::format_countdown(elapsed_s).into());
    pack.set_meeting_elapsed_long(elapsed_s >= 3600);
    pack.set_meeting_recording(recording);
    pack.set_meeting_summarizing(summarizing);
}

fn meeting_title(title: &str) -> SharedString {
    let title = title.trim();
    if title.is_empty() {
        UNTITLED_MEETING.into()
    } else {
        title.into()
    }
}

/// The "Summarized" history (newest first, as sent).
pub fn apply_meeting_list(w: &MainWindow, meetings: &[MeetingBrief]) {
    let rows: Vec<MeetingRow> = meetings
        .iter()
        .map(|m| MeetingRow {
            id: m.id.as_str().into(),
            title: meeting_title(&m.title),
            date: m.date.as_str().into(),
            duration: format_meeting_duration(m.duration_s).into(),
        })
        .collect();
    w.global::<Pack>()
        .set_meetings(ModelRc::new(VecModel::from(rows)));
}

fn string_model(items: &[String]) -> ModelRc<SharedString> {
    let rows: Vec<SharedString> = items
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(SharedString::from)
        .collect();
    ModelRc::new(VecModel::from(rows))
}

/// Fill the summary overlay (Summary tab first) and show it. `actions` already carries the
/// "Added" marks. Action items keep their positions: their index is what `MeetingAddReminder` sends.
pub fn apply_meeting_detail(w: &MainWindow, d: &MeetingDetail, actions: ModelRc<MeetingAction>) {
    let pack = w.global::<Pack>();
    pack.set_meeting_title(meeting_title(&d.title));
    pack.set_meeting_date(d.date.as_str().into());
    pack.set_meeting_duration(format_meeting_duration(d.duration_s).into());
    pack.set_meeting_key_points(string_model(&d.key_points));
    pack.set_meeting_decisions(string_model(&d.decisions));
    pack.set_meeting_actions(actions);
    // One paragraph per speaker line, with air between them.
    let transcript: Vec<&str> = d
        .transcript
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    pack.set_meeting_transcript(transcript.join("\n\n").into());
    pack.set_meeting_tab(0);
    pack.set_meeting_rev(pack.get_meeting_rev().wrapping_add(1));
    pack.set_meeting_open(true);
}

/// Action item rows; `added(index)` marks the ones whose reminder was already created.
pub fn meeting_actions(d: &MeetingDetail, added: impl Fn(usize) -> bool) -> Vec<MeetingAction> {
    d.action_items
        .iter()
        .enumerate()
        .map(|(i, text)| MeetingAction {
            text: text.trim().into(),
            added: added(i),
        })
        .collect()
}

/// Target centres (normalized), in tap order: the four corners, then the centre.
/// Keep in step with `TouchTestOverlay` in `ui/extras.slint`.
pub const TOUCH_TARGETS: [(f32, f32); 5] = [
    (0.08, 0.12),
    (0.92, 0.12),
    (0.92, 0.88),
    (0.08, 0.88),
    (0.5, 0.5),
];
/// A tap this close to the target centre (logical px) counts as a hit.
pub const TOUCH_HIT_RADIUS: f32 = 34.0;
const TOUCH_MAX_MARKS: usize = 60;

/// Distance in logical px between a tap and target `step` on a screen `lw`x`lh` logical px.
pub fn touch_offset(step: usize, x: f32, y: f32, lw: f32, lh: f32) -> Option<(f32, f32)> {
    let (tx, ty) = *TOUCH_TARGETS.get(step)?;
    Some(((x - tx) * lw, (y - ty) * lh))
}

// ---------------------------------------------------------------------------------------------
// State shared by the real UI and the simulator
// ---------------------------------------------------------------------------------------------

const MIRROR_POLL: Duration = Duration::from_millis(100);
/// No touch for this long on the plain home screen starts the photo frame.
pub const SLIDESHOW_IDLE: Duration = Duration::from_secs(60);

thread_local! {
    static PACK_REF: RefCell<Option<Rc<RefCell<PackState>>>> = const { RefCell::new(None) };
}

fn with_pack(f: impl FnOnce(&mut PackState)) {
    PACK_REF.with(|cell| {
        if let Some(rc) = cell.borrow().as_ref() {
            if let Ok(mut st) = rc.try_borrow_mut() {
                f(&mut st);
            }
        }
    });
}

pub struct PackState {
    pub prefs: UiPrefs,
    /// Physical screen size: slideshow photos and mirror frames are decoded to exactly this.
    pub screen_px: (u32, u32),
    pub idle_after: Duration,

    photos: Vec<String>,
    last_activity: Instant,
    slide_idx: usize,
    slide_gen: u64,
    slide_loading: bool,
    slide_changed: Instant,

    mirror_on: bool,
    mirror_path: String,
    mirror_stamp: Option<(Option<SystemTime>, u64)>,
    mirror_busy: Arc<AtomicBool>,
    mirror_gen: u64,
    mirror_timer: slint::Timer,

    touch_marks: Rc<VecModel<TouchMark>>,
    touch_step: usize,

    /// How long the "Summary Ready" banner stays (shortened by the tests).
    pub meeting_banner_time: Duration,
    meeting_banner_id: String,
    meeting_banner_timer: slint::Timer,
    /// The meeting shown in the summary overlay, and its action item rows.
    meeting_id: String,
    meeting_actions: Rc<VecModel<MeetingAction>>,
    /// (meeting id, action index) of every reminder added since start, so a reopened summary
    /// still shows "Added".
    meeting_added: HashSet<(String, usize)>,
}

impl PackState {
    pub fn new(screen_px: (u32, u32)) -> Rc<RefCell<Self>> {
        let now = Instant::now();
        Rc::new(RefCell::new(Self {
            prefs: UiPrefs::default(),
            screen_px,
            idle_after: SLIDESHOW_IDLE,
            photos: Vec::new(),
            last_activity: now,
            slide_idx: 0,
            slide_gen: 0,
            slide_loading: false,
            slide_changed: now,
            mirror_on: false,
            mirror_path: String::new(),
            mirror_stamp: None,
            mirror_busy: Arc::new(AtomicBool::new(false)),
            mirror_gen: 0,
            mirror_timer: slint::Timer::default(),
            touch_marks: Rc::new(VecModel::default()),
            touch_step: 0,
            meeting_banner_time: MEETING_BANNER_TIME,
            meeting_banner_id: String::new(),
            meeting_banner_timer: slint::Timer::default(),
            meeting_id: String::new(),
            meeting_actions: Rc::new(VecModel::default()),
            meeting_added: HashSet::new(),
        }))
    }

    /// Make this state reachable from timers and decoder threads of the current (UI) thread, and
    /// hand its models to the window.
    pub fn install(rc: &Rc<RefCell<Self>>, w: &MainWindow) {
        PACK_REF.with(|cell| *cell.borrow_mut() = Some(rc.clone()));
        let st = rc.borrow();
        let pack = w.global::<Pack>();
        pack.set_touch_marks(ModelRc::from(st.touch_marks.clone()));
        apply_prefs(w, &st.prefs);
    }

    pub fn uninstall() {
        PACK_REF.with(|cell| *cell.borrow_mut() = None);
    }

    // ---- preferences ----

    pub fn set_prefs(&mut self, w: &MainWindow, prefs: UiPrefs) {
        apply_prefs(w, &prefs);
        self.prefs = prefs;
    }

    /// Apply one preference right away (the service confirms it with `Event::UiPrefs`).
    pub fn set_pref_local(&mut self, w: &MainWindow, key: &str, value: &str) -> bool {
        match pref_with(&self.prefs, key, value) {
            Some(p) => {
                self.set_prefs(w, p);
                true
            }
            None => false,
        }
    }

    // ---- #8 photo frame slideshow ----

    pub fn set_photos(&mut self, w: &MainWindow, photos: Vec<String>) {
        if photos == self.photos {
            return;
        }
        self.photos = photos;
        self.slide_idx = 0;
        if self.photos.is_empty() {
            self.stop_slideshow(w);
        }
    }

    /// A touch on the home screen: the photo frame waits a full idle period again.
    pub fn note_activity(&mut self, now: Instant) {
        self.last_activity = now;
    }

    fn stop_slideshow(&mut self, w: &MainWindow) {
        self.slide_gen = self.slide_gen.wrapping_add(1);
        self.slide_loading = false;
        let pack = w.global::<Pack>();
        if pack.get_slideshow_active() {
            pack.set_slideshow_active(false);
        }
    }

    /// Call about twice a second: starts the slideshow after the idle time on the plain home
    /// screen, advances it every `slideshow_interval_s`, and stops it when anything else shows.
    pub fn tick_slideshow(&mut self, w: &MainWindow, now: Instant) {
        let pack = w.global::<Pack>();
        let active = pack.get_slideshow_active();
        if !w.get_home_clean() {
            self.last_activity = now;
            if active || self.slide_loading {
                self.stop_slideshow(w);
            }
            return;
        }
        if !self.prefs.slideshow || self.photos.is_empty() {
            if active || self.slide_loading {
                self.stop_slideshow(w);
            }
            return;
        }
        if self.slide_loading {
            return;
        }
        if !active {
            if now.duration_since(self.last_activity) >= self.idle_after {
                self.load_slide(w);
            }
        } else {
            let every = Duration::from_secs(self.prefs.slideshow_interval_s.clamp(3, 3600) as u64);
            if now.duration_since(self.slide_changed) >= every && self.photos.len() > 1 {
                self.load_slide(w);
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn slide_gen(&self) -> u64 {
        self.slide_gen
    }

    /// Start the photo frame now instead of waiting for the idle time (simulator demo button).
    pub fn start_slideshow_now(&mut self, w: &MainWindow) {
        if !self.photos.is_empty()
            && !self.slide_loading
            && !w.global::<Pack>().get_slideshow_active()
        {
            self.load_slide(w);
        }
    }

    /// Decode the next photo off the UI thread; `slide_loaded` shows it.
    fn load_slide(&mut self, w: &MainWindow) {
        let Some(path) = self
            .photos
            .get(self.slide_idx % self.photos.len().max(1))
            .cloned()
        else {
            return;
        };
        self.slide_gen = self.slide_gen.wrapping_add(1);
        self.slide_loading = true;
        let gen_id = self.slide_gen;
        let (pw, ph) = self.screen_px;
        let weak = w.as_weak();
        std::thread::spawn(move || {
            let buf = std::fs::read(&path)
                .ok()
                .and_then(|b| decode_cover_crop(&b, pw, ph, false));
            let _ = slint::invoke_from_event_loop(move || {
                let Some(win) = weak.upgrade() else { return };
                with_pack(|st| st.slide_loaded(&win, gen_id, &path, buf));
            });
        });
    }

    pub(crate) fn slide_loaded(
        &mut self,
        w: &MainWindow,
        gen_id: u64,
        path: &str,
        buf: Option<SharedPixelBuffer<Rgb8Pixel>>,
    ) {
        if gen_id != self.slide_gen {
            return;
        }
        self.slide_loading = false;
        let Some(buf) = buf else {
            // Missing or broken file: drop it so the frame never stalls on it.
            tracing::warn!("photo frame: {path} could not be loaded");
            self.photos.retain(|p| p != path);
            return;
        };
        let pack = w.global::<Pack>();
        let img = Image::from_rgb8(buf);
        if !pack.get_slideshow_active() {
            if !w.get_home_clean() {
                return;
            }
            pack.set_slide_a(img);
            pack.set_slide_front_b(false);
            pack.set_slideshow_active(true);
        } else if pack.get_slide_front_b() {
            pack.set_slide_a(img);
            pack.set_slide_front_b(false);
        } else {
            pack.set_slide_b(img);
            pack.set_slide_front_b(true);
        }
        self.slide_changed = Instant::now();
        self.slide_idx = (self.slide_idx + 1) % self.photos.len().max(1);
    }

    // ---- #12 smart mirror ----

    pub fn set_mirror(&mut self, w: &MainWindow, on: bool, frame_path: String) {
        let pack = w.global::<Pack>();
        self.mirror_gen = self.mirror_gen.wrapping_add(1);
        self.mirror_on = on;
        if on {
            self.mirror_path = frame_path;
            self.mirror_stamp = None;
            pack.set_mirror_has_frame(false);
            pack.set_mirror_on(true);
            let weak = w.as_weak();
            self.mirror_timer
                .start(slint::TimerMode::Repeated, MIRROR_POLL, move || {
                    let Some(win) = weak.upgrade() else { return };
                    with_pack(|st| st.mirror_poll(&win));
                });
            self.mirror_poll(w);
        } else {
            self.mirror_timer.stop();
            pack.set_mirror_on(false);
            pack.set_mirror_has_frame(false);
            pack.set_mirror_frame(Image::default());
        }
    }

    /// Reload the frame file when it changed (skipped while the previous frame is still decoding).
    fn mirror_poll(&mut self, w: &MainWindow) {
        if !self.mirror_on
            || self.mirror_path.is_empty()
            || self.mirror_busy.load(Ordering::Acquire)
        {
            return;
        }
        let Ok(meta) = std::fs::metadata(&self.mirror_path) else {
            return;
        };
        let stamp = (meta.modified().ok(), meta.len());
        if self.mirror_stamp == Some(stamp) {
            return;
        }
        self.mirror_stamp = Some(stamp);
        self.mirror_busy.store(true, Ordering::Release);
        let busy = self.mirror_busy.clone();
        let path = self.mirror_path.clone();
        let gen_id = self.mirror_gen;
        let (pw, ph) = self.screen_px;
        let weak = w.as_weak();
        std::thread::spawn(move || {
            // A frame caught half-written does not decode: keep the last good one.
            let buf = std::fs::read(&path)
                .ok()
                .and_then(|b| decode_cover_crop(&b, pw, ph, true));
            busy.store(false, Ordering::Release);
            let Some(buf) = buf else { return };
            let _ = slint::invoke_from_event_loop(move || {
                let Some(win) = weak.upgrade() else { return };
                with_pack(|st| {
                    if st.mirror_on && st.mirror_gen == gen_id {
                        let pack = win.global::<Pack>();
                        pack.set_mirror_frame(Image::from_rgb8(buf));
                        pack.set_mirror_has_frame(true);
                    }
                });
            });
        });
    }

    // ---- #25 touch test ----

    pub fn set_touch_test(&mut self, w: &MainWindow, on: bool) {
        self.touch_step = 0;
        self.touch_marks.set_vec(Vec::new());
        let pack = w.global::<Pack>();
        pack.set_touch_step(0);
        pack.set_touch_last("".into());
        pack.set_touch_test(on);
    }

    /// Draw the tap and move on to the next target when it was close enough.
    pub fn touch_tap(&mut self, w: &MainWindow, x: f32, y: f32) {
        let (x, y) = (x.clamp(0.0, 1.0), y.clamp(0.0, 1.0));
        if self.touch_marks.row_count() >= TOUCH_MAX_MARKS {
            self.touch_marks.remove(0);
        }
        self.touch_marks.push(TouchMark { x, y });
        let size = w.window().size().to_logical(w.window().scale_factor());
        let pack = w.global::<Pack>();
        let mut last = format!("Last tap  x {x:.3}  ·  y {y:.3}");
        if let Some((dx, dy)) = touch_offset(self.touch_step, x, y, size.width, size.height) {
            if dx.hypot(dy) <= TOUCH_HIT_RADIUS {
                self.touch_step += 1;
                pack.set_touch_step(self.touch_step as i32);
                last.push_str(&format!("  ·  off by {dx:+.0}, {dy:+.0} px"));
            } else {
                last.push_str("  ·  missed the target");
            }
        }
        pack.set_touch_last(last.into());
    }

    // ---- meeting recorder ----

    /// Show "Summary Ready: <title> — Tap to View"; it hides itself after `meeting_banner_time`.
    pub fn show_meeting_banner(&mut self, w: &MainWindow, id: String, title: &str) {
        self.meeting_banner_id = id;
        let pack = w.global::<Pack>();
        pack.set_meeting_banner_title(meeting_title(title));
        pack.set_meeting_banner(true);
        let weak = w.as_weak();
        // Restarting the timer drops the previous banner's deadline.
        self.meeting_banner_timer.start(
            slint::TimerMode::SingleShot,
            self.meeting_banner_time,
            move || {
                if let Some(win) = weak.upgrade() {
                    win.global::<Pack>().set_meeting_banner(false);
                }
            },
        );
    }

    /// Hide the banner. Returns the id of the meeting it announced ("" when none was showing).
    pub fn hide_meeting_banner(&mut self, w: &MainWindow) -> String {
        self.meeting_banner_timer.stop();
        let pack = w.global::<Pack>();
        let was_shown = pack.get_meeting_banner();
        pack.set_meeting_banner(false);
        let id = std::mem::take(&mut self.meeting_banner_id);
        if was_shown {
            id
        } else {
            String::new()
        }
    }

    /// Show a meeting in the summary overlay.
    pub fn open_meeting(&mut self, w: &MainWindow, d: &MeetingDetail) {
        if self.meeting_banner_id == d.id {
            self.hide_meeting_banner(w);
        }
        self.meeting_id = d.id.clone();
        let added = &self.meeting_added;
        self.meeting_actions
            .set_vec(meeting_actions(d, |i| added.contains(&(d.id.clone(), i))));
        apply_meeting_detail(w, d, ModelRc::from(self.meeting_actions.clone()));
    }

    /// "+ Reminder" on action item `index` of the open summary: the row turns into "Added".
    /// Returns what to send (`None` for a row that does not exist or was added before).
    pub fn add_meeting_reminder(&mut self, index: i32) -> Option<(String, usize)> {
        let index = usize::try_from(index).ok()?;
        let mut row = self.meeting_actions.row_data(index)?;
        if row.added || self.meeting_id.is_empty() {
            return None;
        }
        row.added = true;
        self.meeting_actions.set_row_data(index, row);
        self.meeting_added.insert((self.meeting_id.clone(), index));
        Some((self.meeting_id.clone(), index))
    }
}

/// Paths of the pictures in `dir` (jpg / jpeg / png / webp), sorted. Empty if the folder is missing.
pub fn list_photos(dir: &Path) -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .map(|e| {
                        matches!(
                            e.to_ascii_lowercase().as_str(),
                            "jpg" | "jpeg" | "png" | "webp"
                        )
                    })
                    .unwrap_or(false)
        })
        .filter_map(|p| p.to_str().map(str::to_owned))
        .collect();
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screen_text_parses_and_rejects_nonsense() {
        assert_eq!(parse_screen("800x480"), Some((800, 480)));
        assert_eq!(parse_screen(" 480X320 "), Some((480, 320)));
        assert_eq!(parse_screen("800"), None);
        assert_eq!(parse_screen("0x0"), None);
        assert_eq!(parse_screen("axb"), None);
        assert!((scale_for(480) - 1.5).abs() < 1e-6);
        assert!((scale_for(320) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn prefs_change_one_field_and_reject_bad_values() {
        let d = UiPrefs::default();
        assert_eq!(
            pref_with(&d, "clock_face", "analog").unwrap().clock_face,
            "analog"
        );
        assert!(
            pref_with(&d, "clock_face", "neon").is_none(),
            "removed face"
        );
        assert!(pref_with(&d, "clock_face", "sundial").is_none());
        assert!(pref_with(&d, "slideshow", "true").unwrap().slideshow);
        assert!(pref_with(&d, "slideshow", "maybe").is_none());
        assert_eq!(
            pref_with(&d, "slideshow_interval_s", "20")
                .unwrap()
                .slideshow_interval_s,
            20
        );
        assert!(
            pref_with(&d, "anti_oversleep", "true")
                .unwrap()
                .anti_oversleep
        );
        assert!(pref_with(&d, "health_coach", "true").unwrap().health_coach);
        assert!(
            pref_with(&d, "auto_location", "true")
                .unwrap()
                .auto_location
        );
        assert_eq!(
            d.carry_profile, "school",
            "School Carry is the default Carry profile"
        );
        assert_eq!(
            pref_with(&d, "carry_profile", "carry")
                .unwrap()
                .carry_profile,
            "carry"
        );
        assert!(
            pref_with(&d, "carry_profile", "travel").is_none(),
            "Travel Mode is a switch, not a profile"
        );
        assert!(pref_with(&d, "carry_profile", "").is_none());
        assert!(pref_with(&d, "nope", "true").is_none());
    }

    #[test]
    fn power_and_system_text() {
        let mut p = PowerInfo {
            available: true,
            percent: 82.4,
            voltage: 7.92,
            current_a: 0.934,
            watts: 7.4,
            charging: false,
            runtime_min: Some(192),
            cycles: 41,
        };
        assert_eq!(power_text(&p), "7.4 W · 3:12 left");
        assert_eq!(battery_rows(&p)[4], ("Runtime", "3:12 left".to_string()));
        p.charging = true;
        p.runtime_min = None;
        assert_eq!(power_text(&p), "7.4 W · charging");
        p.charging = false;
        assert_eq!(power_text(&p), "7.4 W");
        p.available = false;
        assert!(battery_rows(&p).is_empty());

        assert_eq!(format_uptime(93_784), "1d 2h");
        assert_eq!(format_uptime(7_500), "2h 05m");
        assert_eq!(format_uptime(90), "1m");
        assert_eq!(format_disk(11_469), "11.2 GB");
        assert_eq!(format_disk(512), "512 MB");
        let rows = system_rows(&SystemStats {
            ip: String::new(),
            ..SystemStats::default()
        });
        assert_eq!(rows.len(), 7);
        assert_eq!(rows[6].1, "—");
    }

    #[test]
    fn radar_text_for_the_stats_card() {
        use crate::bus::TargetKind;
        assert_eq!(radar_text(false, TargetKind::Empty, 0), "");
        assert_eq!(radar_text(true, TargetKind::Person, 120), "person 120 cm");
        assert_eq!(radar_text(true, TargetKind::UnknownDark, 0), "unknown dark");
    }

    #[test]
    fn meeting_durations_and_action_rows() {
        assert_eq!(format_meeting_duration(0), "0 s");
        assert_eq!(format_meeting_duration(45), "45 s");
        assert_eq!(format_meeting_duration(60), "1 min");
        assert_eq!(format_meeting_duration(42 * 60 + 59), "42 min");
        assert_eq!(format_meeting_duration(3600 + 5 * 60), "1 h 05 min");
        let d = MeetingDetail {
            action_items: vec![" Call Marta ".into(), "".into(), "Book room".into()],
            ..Default::default()
        };
        let rows = meeting_actions(&d, |i| i == 2);
        // Empty items keep their slot: the index is what the reminder command carries.
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].text, "Call Marta");
        assert!(!rows[0].added && rows[2].added);
    }

    #[test]
    fn touch_targets_hit_and_miss() {
        let (dx, dy) = touch_offset(0, 0.08, 0.12, 533.0, 320.0).unwrap();
        assert!(dx.hypot(dy) < 0.01);
        let (dx, dy) = touch_offset(4, 0.6, 0.5, 480.0, 320.0).unwrap();
        assert!((dx - 48.0).abs() < 0.01 && dy.abs() < 0.01);
        assert!(dx.hypot(dy) > TOUCH_HIT_RADIUS);
        assert!(touch_offset(5, 0.5, 0.5, 480.0, 320.0).is_none());
    }

    #[test]
    fn photos_are_cover_cropped_and_mirrored() {
        // Left half red, right half blue.
        let mut src = image::RgbImage::new(200, 100);
        for (x, _, p) in src.enumerate_pixels_mut() {
            *p = if x < 100 {
                image::Rgb([200, 0, 0])
            } else {
                image::Rgb([0, 0, 200])
            };
        }
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(src)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();

        let plain = decode_cover_crop(png.get_ref(), 80, 48, false).unwrap();
        assert_eq!((plain.width(), plain.height()), (80, 48));
        assert!(plain.as_slice()[0].r > 150 && plain.as_slice()[79].b > 150);
        let flipped = decode_cover_crop(png.get_ref(), 80, 48, true).unwrap();
        assert!(flipped.as_slice()[0].b > 150 && flipped.as_slice()[79].r > 150);
        assert!(decode_cover_crop(b"not a picture", 80, 48, false).is_none());
        assert!(load_image_file("/nonexistent/qr.png").is_none());
        assert!(list_photos(Path::new("/nonexistent/photos")).is_empty());
    }
}
