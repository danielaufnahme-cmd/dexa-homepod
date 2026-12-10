//! School Carry Mode and Carry Mode: two one-tap tiles in the Tools tab.
//!
//! * **School Carry Mode** — alive in the school bag, doing nothing: screen off at once, speaker and amplifier off, mic,
//!   camera, radar and LEDs off, radios blocked (or low-power Wi-Fi with `keep_wifi_powersave`), ports off, background
//!   jobs frozen, CPU capped at 1.0 GHz. One knob click wakes the screen at 30 % (60 Hz, as always) for the Study Hub;
//!   it sleeps again after 15–20 s. A zipped bag gets hot: at 68 °C the device syncs and powers off; it also powers off
//!   after `carry_auto_off_hours`. A double click of the knob does nothing here: "❓ Confused Here" exists only while a
//!   class recording runs.
//! * **Carry Mode** — travel (car, train, hotel): speaker and media stay ready. Bag-lock when the screen sleeps, live
//!   battery countdown, pre-trip 100 % charge, power-bank widget with the 20 % cut, hot-car guard (warn 62 °C, power off
//!   68 °C), deep off, the Car Dashboard (ONLY when its button in Tools is pressed), screen-off audio, sunlight boost,
//!   offline-first, travel cinema, iPhone USB tethering, hotel Ethernet → private Wi-Fi, captive-portal helper, desk-only
//!   services paused, external monitor picker, privacy lock, offline trip card, and "Welcome Home" auto-exit.
//!   Bluetooth is never reconnected automatically: the user connects it by hand.
//!
//! What the machine does in each mode is decided by `power_save::plan`; this module owns the mode itself, its switches,
//! the guards (thermal, auto-off, USB cut, welcome home) and the view for the tiles. All decisions are pure functions.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::school::{self, CarryKind};
use super::schooltypes::{CarryView, Phrase, TripCard};
use super::ServiceState;
use crate::bus::{Bus, Command, Event, PowerInfo};
use crate::config::Config;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct CarryConfig {
    /// School carry: keep low-power Wi-Fi instead of blocking every radio (typed questions and Matrix still arrive).
    pub keep_wifi_powersave: bool,
    /// School carry: take CPU cores 2–3 offline (they are back in well under 50 ms on wake).
    pub offline_cores: bool,
    /// School carry: power off after this many hours (0 = never).
    pub carry_auto_off_hours: u32,
    /// School carry: leave the mode when wall power is back (at home).
    pub school_auto_exit_on_wall_power: bool,
    /// Brightness of the knob wake-up in percent, and how long the screen stays awake.
    pub wake_brightness_pct: u8,
    pub wake_idle_secs: u32,
    /// Side buttons need this long a hold while the screen is off.
    pub button_hold_ms: u64,
    pub thermal_warn_c: f32,
    pub thermal_off_c: f32,
    /// Phone charging stops at this battery level.
    pub usb_cut_percent: f32,
    /// Battery health limit at home, percent.
    pub charge_limit_pct: u32,
    /// Sunlight boost brightness, percent (90–100).
    pub sun_boost_pct: u8,
    /// Wi-Fi names that mean "home".
    pub home_ssids: Vec<String>,
    /// Default gateway on Ethernet that means "home" ("" = Ethernet never counts).
    pub home_gateway: String,
    /// Hotel router: also route through the Tailscale exit node.
    pub hotel_exit_node: bool,
    pub trip: TripConfig,
}

impl Default for CarryConfig {
    fn default() -> Self {
        Self {
            keep_wifi_powersave: false,
            offline_cores: false,
            carry_auto_off_hours: 4,
            school_auto_exit_on_wall_power: true,
            wake_brightness_pct: 30,
            wake_idle_secs: 18,
            button_hold_ms: 1500,
            thermal_warn_c: 62.0,
            thermal_off_c: 68.0,
            usb_cut_percent: 20.0,
            charge_limit_pct: 80,
            sun_boost_pct: 95,
            home_ssids: Vec::new(),
            home_gateway: String::new(),
            hotel_exit_node: false,
            trip: TripConfig::default(),
        }
    }
}

/// `[carry.trip]`: the offline trip card.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct TripConfig {
    pub hotel_name: String,
    pub hotel_address: String,
    /// Flight / train lines, e.g. `"FR1234 PRG → AGP 14 Dec 06:40, seat 12A"`.
    pub bookings: Vec<String>,
    /// Extra numbers as `"Label: number"`.
    pub emergency: Vec<String>,
}

// ---- pure rules --------------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Thermal {
    Ok,
    /// 62 °C: tell the user.
    Warn,
    /// 68 °C: `sync && poweroff`.
    Shutdown,
}

/// Enclosed-bag and hot-car guard.
pub fn thermal_action(temp_c: Option<f32>, warn_c: f32, off_c: f32) -> Thermal {
    match temp_c {
        Some(t) if t >= off_c => Thermal::Shutdown,
        Some(t) if t >= warn_c => Thermal::Warn,
        _ => Thermal::Ok,
    }
}

/// School carry auto power-off: `hours` after the mode was switched on (0 = never).
pub fn auto_off_due(since_unix: i64, now_unix: i64, hours: u32) -> bool {
    hours > 0 && since_unix > 0 && now_unix - since_unix >= hours as i64 * 3600
}

/// Phone charging is allowed: always on wall power, on battery only above the cut level.
pub fn usb_allowed(on_battery: bool, percent: f32, cut_percent: f32) -> bool {
    !on_battery || percent > cut_percent
}

/// What says "home" right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HomeSignals {
    pub wall_power: bool,
    pub home_wifi: bool,
    pub home_ethernet: bool,
}

impl HomeSignals {
    pub fn any(&self) -> bool {
        self.wall_power || self.home_wifi || self.home_ethernet
    }
}

/// "Welcome Home": the mode ends when a home signal shows up AFTER the device has been away. Without that memory the
/// mode would end the second it is switched on at the desk, still plugged in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AwayTracker {
    pub been_away: bool,
}

impl AwayTracker {
    /// Feed the signals; true = leave the mode now.
    pub fn update(
        &mut self,
        mode: CarryKind,
        home: HomeSignals,
        school_exit_on_wall: bool,
    ) -> bool {
        let at_home = match mode {
            CarryKind::Off => return false,
            // The school bag: radios are blocked, so only wall power can say "home".
            CarryKind::School => school_exit_on_wall && home.wall_power,
            CarryKind::General => home.any(),
        };
        if !at_home {
            // "Away" for the school bag = off wall power; for travel = no home signal at all.
            self.been_away = true;
            return false;
        }
        self.been_away
    }
}

/// Minutes left at the present draw: what is in the pack divided by what is going out.
pub fn runtime_minutes(percent: f32, capacity_wh: f32, draw_w: f32) -> u32 {
    if draw_w < 0.2 || percent <= 0.0 {
        return 0;
    }
    ((percent.clamp(0.0, 100.0) / 100.0 * capacity_wh) / draw_w * 60.0).round() as u32
}

/// What the device is doing, for the countdown label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activity {
    Movie,
    ScreenOffAudio,
    Music,
    Idle,
}

pub fn activity(cinema_playing: bool, music_playing: bool, screen_off: bool) -> Activity {
    match (cinema_playing, music_playing, screen_off) {
        (true, _, _) => Activity::Movie,
        (false, true, true) => Activity::ScreenOffAudio,
        (false, true, false) => Activity::Music,
        _ => Activity::Idle,
    }
}

/// "5 h 20 min (screen-off audio)".
pub fn runtime_label(minutes: u32, what: Activity) -> String {
    if minutes == 0 {
        return String::new();
    }
    let what = match what {
        Activity::Movie => "movie",
        Activity::ScreenOffAudio => "screen-off audio",
        Activity::Music => "music",
        Activity::Idle => "idle",
    };
    let (h, m) = (minutes / 60, minutes % 60);
    if h == 0 {
        format!("{m} min ({what})")
    } else {
        format!("{h} h {m:02} min ({what})")
    }
}

/// Watts going out of the USB-A ports. There is one current sensor for the whole pack, so this is the draw now minus
/// the draw remembered with the ports off: an estimate, and shown as one.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct UsbEstimator {
    baseline_w: Option<f32>,
}

impl UsbEstimator {
    pub fn update(&mut self, usb_on: bool, draw_w: f32) -> f32 {
        if !usb_on {
            // Slow average of the draw without the ports.
            self.baseline_w = Some(self.baseline_w.map_or(draw_w, |b| b * 0.8 + draw_w * 0.2));
            return 0.0;
        }
        match self.baseline_w {
            Some(b) => (draw_w - b).max(0.0),
            None => 0.0,
        }
    }
}

/// The captive-portal probe: `http://connectivitycheck.gstatic.com/generate_204` answers 204 on an open network.
/// A redirect or a page instead means a sign-in page: its address is returned.
pub fn captive_from_response(
    status: u16,
    location: Option<&str>,
    probe_url: &str,
) -> Option<String> {
    match status {
        204 => None,
        300..=399 => Some(
            location
                .filter(|l| l.starts_with("http"))
                .unwrap_or(probe_url)
                .to_owned(),
        ),
        // A 200 with a page: the portal rewrote the answer. Opening the probe address shows it.
        200 => Some(probe_url.to_owned()),
        _ => None,
    }
}

/// Is this network driver an iPhone sharing its connection over USB?
pub fn is_iphone_tether(driver: &str) -> bool {
    driver.trim() == "ipheth"
}

/// The driver names of the network interfaces below `root` (`/sys/class/net`).
pub fn net_drivers(root: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(root).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if let Ok(link) = std::fs::read_link(e.path().join("device/driver")) {
            if let Some(driver) = link.file_name() {
                out.push((name, driver.to_string_lossy().into_owned()));
            }
        }
    }
    out.sort();
    out
}

/// Is an external screen plugged into Micro-HDMI? (`/sys/class/drm/card*-HDMI-A-*/status` says `connected`.)
pub fn hdmi_connected_in(root: &Path) -> bool {
    std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .any(|e| {
            e.file_name().to_string_lossy().contains("HDMI-A")
                && std::fs::read_to_string(e.path().join("status"))
                    .is_ok_and(|s| s.trim() == "connected")
        })
}

/// The built-in phrasebook (EN / ES / DE / CS), available with no network at all.
pub fn phrasebook() -> Vec<Phrase> {
    const P: &[[&str; 4]] = &[
        ["Hello", "Hola", "Hallo", "Dobrý den"],
        ["Thank you", "Gracias", "Danke", "Děkuji"],
        ["Please", "Por favor", "Bitte", "Prosím"],
        ["Excuse me", "Perdone", "Entschuldigung", "Promiňte"],
        [
            "I need help",
            "Necesito ayuda",
            "Ich brauche Hilfe",
            "Potřebuji pomoc",
        ],
        [
            "Call an ambulance",
            "Llame a una ambulancia",
            "Rufen Sie einen Krankenwagen",
            "Zavolejte sanitku",
        ],
        [
            "Call the police",
            "Llame a la policía",
            "Rufen Sie die Polizei",
            "Zavolejte policii",
        ],
        [
            "Where is the hospital?",
            "¿Dónde está el hospital?",
            "Wo ist das Krankenhaus?",
            "Kde je nemocnice?",
        ],
        [
            "Where is the pharmacy?",
            "¿Dónde está la farmacia?",
            "Wo ist die Apotheke?",
            "Kde je lékárna?",
        ],
        [
            "I am lost",
            "Estoy perdido",
            "Ich habe mich verlaufen",
            "Ztratil jsem se",
        ],
        [
            "Where is the train station?",
            "¿Dónde está la estación de tren?",
            "Wo ist der Bahnhof?",
            "Kde je nádraží?",
        ],
        [
            "Where is the airport?",
            "¿Dónde está el aeropuerto?",
            "Wo ist der Flughafen?",
            "Kde je letiště?",
        ],
        [
            "How much is it?",
            "¿Cuánto cuesta?",
            "Wie viel kostet das?",
            "Kolik to stojí?",
        ],
        [
            "I have a reservation",
            "Tengo una reserva",
            "Ich habe eine Reservierung",
            "Mám rezervaci",
        ],
        [
            "Where is the toilet?",
            "¿Dónde está el baño?",
            "Wo ist die Toilette?",
            "Kde je toaleta?",
        ],
        [
            "I do not understand",
            "No entiendo",
            "Ich verstehe nicht",
            "Nerozumím",
        ],
        [
            "Do you speak English?",
            "¿Habla inglés?",
            "Sprechen Sie Englisch?",
            "Mluvíte anglicky?",
        ],
        [
            "I am allergic to…",
            "Soy alérgico a…",
            "Ich bin allergisch gegen…",
            "Jsem alergický na…",
        ],
        [
            "A ticket to…, please",
            "Un billete a…, por favor",
            "Eine Fahrkarte nach…, bitte",
            "Jízdenku do…, prosím",
        ],
        [
            "The bill, please",
            "La cuenta, por favor",
            "Die Rechnung, bitte",
            "Účet, prosím",
        ],
        [
            "Water, please",
            "Agua, por favor",
            "Wasser, bitte",
            "Vodu, prosím",
        ],
        [
            "My phone was stolen",
            "Me han robado el móvil",
            "Mein Handy wurde gestohlen",
            "Ukradli mi telefon",
        ],
    ];
    P.iter()
        .map(|p| Phrase {
            en: p[0].into(),
            es: p[1].into(),
            de: p[2].into(),
            cs: p[3].into(),
        })
        .collect()
}

/// The offline trip card: config, the built-in numbers and the phrasebook.
pub fn trip_card(cfg: &TripConfig) -> TripCard {
    let mut emergency = vec![
        ("Emergency (EU, any phone)".to_owned(), "112".to_owned()),
        ("Spain: police / medical".to_owned(), "091 / 061".to_owned()),
        (
            "Germany: police / fire & ambulance".to_owned(),
            "110 / 112".to_owned(),
        ),
        (
            "Czechia: police / ambulance / fire".to_owned(),
            "158 / 155 / 150".to_owned(),
        ),
    ];
    for line in &cfg.emergency {
        if let Some((label, number)) = line.split_once(':') {
            emergency.push((label.trim().to_owned(), number.trim().to_owned()));
        }
    }
    TripCard {
        hotel_name: cfg.hotel_name.clone(),
        hotel_address: cfg.hotel_address.clone(),
        bookings: cfg.bookings.clone(),
        emergency,
        phrases: phrasebook(),
    }
}

// ---- state ---------------------------------------------------------------------------------------------------------------

/// The switches of the modes (kept across restarts in `state/carry.json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CarryFlags {
    pub mode: CarryKind,
    pub since_unix: i64,
    pub away: AwayTracker,
    pub keep_wifi: bool,
    pub offline_cores: bool,
    pub pretrip_charge: bool,
    /// Power-bank switch.
    pub usb_on: bool,
    /// Latched by the 20 % rule until wall power is back.
    pub usb_cut: bool,
    pub sun_boost: bool,
    pub offline_first: bool,
    /// Offline-first was switched on by the connection dropping (it goes off again by itself).
    pub offline_auto: bool,
    pub screen_off_audio: bool,
    pub hotel_router: bool,
    pub privacy_lock: bool,
    pub monitor_choice: String,
    pub car_dashboard: bool,
}

impl Default for CarryFlags {
    fn default() -> Self {
        Self {
            mode: CarryKind::Off,
            since_unix: 0,
            away: AwayTracker::default(),
            keep_wifi: false,
            offline_cores: false,
            pretrip_charge: false,
            usb_on: true,
            usb_cut: false,
            sun_boost: false,
            offline_first: false,
            offline_auto: false,
            screen_off_audio: false,
            hotel_router: false,
            privacy_lock: false,
            monitor_choice: String::new(),
            car_dashboard: false,
        }
    }
}

/// What the loop measures (not saved).
#[derive(Debug, Clone, Default)]
struct Live {
    power: PowerInfo,
    temp_c: Option<f32>,
    usb_watts: f32,
    usb_est: UsbEstimator,
    tethered: bool,
    captive_url: String,
    hdmi: bool,
    music_playing: bool,
    cinema_playing: bool,
    thermal_warned: bool,
}

static OFFLINE_FIRST: AtomicBool = AtomicBool::new(false);

/// Carry Mode "zero-lag offline first": skip the cloud, use what is on the NVMe.
pub fn offline_first() -> bool {
    OFFLINE_FIRST.load(Ordering::Relaxed)
}

/// What changing the mode or a switch asks the caller to do (the service loop runs these; tests read them).
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    Emit(Event),
    Send(Command),
    /// Sync and power off.
    Shutdown(&'static str),
    HotelRouter(bool),
    ProbeCaptive,
    PrivacyLock,
    ChargeLimit(u32),
}

pub struct CarryService {
    bus: Bus,
    pub cfg: CarryConfig,
    path: PathBuf,
    capacity_wh: f32,
    flags: Mutex<CarryFlags>,
    live: Mutex<Live>,
}

impl CarryService {
    pub fn new_in(bus: Bus, config: &Config, data_dir: &Path) -> Self {
        let cfg: CarryConfig = config.section("carry");
        let pcfg: super::power::PowerConfig = config.section("power");
        let path = data_dir.join("state").join("carry.json");
        let mut flags: CarryFlags = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        // The Car Dashboard is never opened by anything but its button: not by a restart either.
        flags.car_dashboard = false;
        let svc = Self {
            bus,
            capacity_wh: pcfg.capacity_mah / 1000.0 * pcfg.cells as f32 * 3.6,
            cfg,
            path,
            flags: Mutex::new(flags),
            live: Mutex::new(Live::default()),
        };
        svc.publish();
        svc
    }

    pub fn flags(&self) -> CarryFlags {
        self.flags.lock().unwrap().clone()
    }

    pub fn mode(&self) -> CarryKind {
        self.flags.lock().unwrap().mode
    }

    pub fn hdmi_connected(&self) -> bool {
        self.live.lock().unwrap().hdmi
    }

    fn persist(&self) {
        if let Some(dir) = self.path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(json) = serde_json::to_string(&*self.flags.lock().unwrap()) {
            let _ = std::fs::write(&self.path, json);
        }
    }

    /// Push the mode into the lock rules and the screen guard.
    fn publish(&self) {
        let f = self.flags.lock().unwrap();
        school::set_carry(f.mode, f.screen_off_audio);
        let pct = if f.mode == CarryKind::General && f.sun_boost {
            self.cfg.sun_boost_pct.clamp(90, 100)
        } else {
            self.cfg.wake_brightness_pct.clamp(5, 100)
        };
        let idle = match f.mode {
            CarryKind::School => self.cfg.wake_idle_secs.clamp(15, 20),
            _ => 25,
        };
        school::set_carry_guard(pct, idle);
        OFFLINE_FIRST.store(
            f.mode == CarryKind::General && f.offline_first,
            Ordering::Relaxed,
        );
    }

    pub fn view(&self) -> CarryView {
        let f = self.flags.lock().unwrap().clone();
        let l = self.live.lock().unwrap().clone();
        let on_battery = super::guards::on_battery(&l.power);
        let minutes = if on_battery {
            runtime_minutes(l.power.percent, self.capacity_wh, l.power.watts)
        } else {
            0
        };
        let what = activity(l.cinema_playing, l.music_playing, school::screen_off());
        let temp = l.temp_c.unwrap_or(0.0);
        let warn = f.mode != CarryKind::Off
            && thermal_action(l.temp_c, self.cfg.thermal_warn_c, self.cfg.thermal_off_c)
                != Thermal::Ok;
        let note = if warn {
            format!(
                "Hot: {temp:.0} °C. Powers off at {:.0} °C.",
                self.cfg.thermal_off_c
            )
        } else if f.usb_cut {
            format!(
                "Phone charging stopped at {:.0} %.",
                self.cfg.usb_cut_percent
            )
        } else if f.pretrip_charge {
            "Charging to 100 % for the trip.".to_owned()
        } else {
            String::new()
        };
        CarryView {
            mode: f.mode.as_str().into(),
            on_battery,
            battery_pct: l.power.percent,
            draw_w: l.power.watts,
            runtime_min: minutes,
            runtime_label: runtime_label(minutes, what),
            temp_c: temp,
            thermal_warn: warn,
            pretrip_charge: f.pretrip_charge,
            charge_limit_pct: if f.pretrip_charge {
                100
            } else {
                self.cfg.charge_limit_pct.clamp(50, 100)
            },
            usb_on: f.usb_on && !f.usb_cut,
            usb_watts: l.usb_watts,
            usb_cut: f.usb_cut,
            sun_boost: f.sun_boost,
            offline_first: f.offline_first,
            screen_off_audio: f.screen_off_audio,
            tethered: l.tethered,
            hotel_router: f.hotel_router,
            captive_url: l.captive_url,
            privacy_lock: f.privacy_lock,
            hdmi_connected: l.hdmi,
            monitor_choice: f.monitor_choice,
            keep_wifi: f.keep_wifi,
            note,
        }
    }

    pub fn emit(&self) {
        self.bus.emit(Event::Carry(self.view()));
    }

    /// Switch the mode. Returns what else must happen.
    pub fn set_mode(&self, mode: CarryKind, now_unix: i64) -> Vec<Effect> {
        let mut out = Vec::new();
        let old = {
            let mut f = self.flags.lock().unwrap();
            let old = f.mode;
            if old == mode {
                return out;
            }
            f.mode = mode;
            f.since_unix = if mode == CarryKind::Off { 0 } else { now_unix };
            f.away = AwayTracker::default();
            f.screen_off_audio = false;
            f.sun_boost = false;
            f.offline_first = false;
            f.offline_auto = false;
            f.monitor_choice.clear();
            if mode == CarryKind::School {
                f.keep_wifi = self.cfg.keep_wifi_powersave || f.keep_wifi;
                f.offline_cores = self.cfg.offline_cores;
            }
            if f.car_dashboard {
                // Leaving (or changing) the mode closes the dashboard; nothing ever opens it but its button.
                f.car_dashboard = false;
                out.push(Effect::Emit(Event::CarDashboard(false)));
            }
            if mode == CarryKind::Off {
                f.usb_cut = false;
                if f.hotel_router {
                    f.hotel_router = false;
                    out.push(Effect::HotelRouter(false));
                }
                if f.pretrip_charge {
                    // Back home: the battery health limit is back.
                    f.pretrip_charge = false;
                    out.push(Effect::ChargeLimit(self.cfg.charge_limit_pct));
                }
            }
            old
        };
        self.publish();
        self.persist();
        match mode {
            CarryKind::School => {
                // Screen off now; the plan does the rest (mute, amp, mic, camera, radar, radios, ports, CPU).
                school::request_sleep();
                out.push(Effect::Emit(Event::Toast(
                    "School Carry Mode: silent, screen off. One knob click wakes it.".into(),
                )));
            }
            CarryKind::General => out.push(Effect::Emit(Event::Toast("Carry Mode on".into()))),
            CarryKind::Off => out.push(Effect::Emit(Event::Toast(if old == CarryKind::General {
                "Welcome home: everything is back on".into()
            } else {
                "School Carry Mode off".into()
            }))),
        }
        out.push(Effect::Emit(Event::Carry(self.view())));
        out
    }

    /// One of the Carry Mode controls. `value`: "on" / "off" / "" (toggle), or the choice for "monitor".
    pub fn action(&self, action: &str, value: &str) -> Vec<Effect> {
        let mut out = Vec::new();
        let pick = |cur: bool| match value {
            "on" | "true" | "1" => true,
            "off" | "false" | "0" => false,
            _ => !cur,
        };
        {
            let mut f = self.flags.lock().unwrap();
            let general = f.mode == CarryKind::General;
            match action {
                // Before leaving home: lift the battery health limit; it comes back with "Welcome Home".
                "pretrip" => {
                    f.pretrip_charge = pick(f.pretrip_charge);
                    out.push(Effect::ChargeLimit(if f.pretrip_charge {
                        100
                    } else {
                        self.cfg.charge_limit_pct
                    }));
                }
                "usb" => {
                    let want = pick(f.usb_on);
                    if want && f.usb_cut {
                        out.push(Effect::Emit(Event::Toast(format!(
                            "Battery at {:.0} % or less: phone charging stays off",
                            self.cfg.usb_cut_percent
                        ))));
                    } else {
                        f.usb_on = want;
                    }
                }
                "deep_off" => out.push(Effect::Shutdown("Deep Off")),
                "keep_wifi" => f.keep_wifi = pick(f.keep_wifi),
                "trip_card" => out.push(Effect::Emit(Event::TripCard(trip_card(&self.cfg.trip)))),
                "car_dashboard_close" => {
                    f.car_dashboard = false;
                    out.push(Effect::Emit(Event::CarDashboard(false)));
                }
                _ if !general => out.push(Effect::Emit(Event::Toast(
                    "Switch Carry Mode on first".into(),
                ))),
                // The one and only way the Car Dashboard opens: its button in Tools.
                "car_dashboard" => {
                    f.car_dashboard = true;
                    out.push(Effect::Emit(Event::CarDashboard(true)));
                }
                "sun_boost" => f.sun_boost = pick(f.sun_boost),
                "offline_first" => {
                    f.offline_first = pick(f.offline_first);
                    f.offline_auto = false;
                }
                "screen_off_audio" => {
                    f.screen_off_audio = pick(f.screen_off_audio);
                    if f.screen_off_audio {
                        school::request_sleep();
                    }
                }
                "cinema" => {
                    f.monitor_choice = "cinema".into();
                    out.push(Effect::Send(Command::CinemaScan));
                }
                "monitor" => match value {
                    "cinema" => {
                        f.monitor_choice = "cinema".into();
                        out.push(Effect::Emit(Event::MonitorPicker(false)));
                        out.push(Effect::Send(Command::CinemaScan));
                    }
                    "desktop" => {
                        f.monitor_choice = "desktop".into();
                        out.push(Effect::Emit(Event::MonitorPicker(false)));
                        out.push(Effect::Send(Command::EnterDesktopMode));
                    }
                    _ => out.push(Effect::Emit(Event::MonitorPicker(false))),
                },
                "hotel_router" => {
                    f.hotel_router = pick(f.hotel_router);
                    out.push(Effect::HotelRouter(f.hotel_router));
                }
                "captive" => out.push(Effect::ProbeCaptive),
                "privacy_lock" => {
                    f.privacy_lock = pick(f.privacy_lock);
                    if f.privacy_lock {
                        out.push(Effect::PrivacyLock);
                    }
                }
                other => tracing::debug!("carry: unknown action {other}"),
            }
        }
        self.publish();
        self.persist();
        out.push(Effect::Emit(Event::Carry(self.view())));
        out
    }

    /// New battery numbers: the power-bank cut, the watts estimate.
    pub fn on_power(&self, p: &PowerInfo) -> Vec<Effect> {
        let mut out = Vec::new();
        let on_battery = super::guards::on_battery(p);
        let mut f = self.flags.lock().unwrap();
        let mut l = self.live.lock().unwrap();
        l.power = p.clone();
        let usb_live = f.usb_on && !f.usb_cut;
        l.usb_watts = l.usb_est.update(usb_live, p.watts);
        if p.available && f.mode != CarryKind::Off {
            if !usb_allowed(on_battery, p.percent, self.cfg.usb_cut_percent) && !f.usb_cut {
                f.usb_cut = true;
                out.push(Effect::Emit(Event::UrgentAlert {
                    title: "Battery low".into(),
                    body: format!(
                        "{:.0} % left: phone charging is off so the HomePod stays alive.",
                        p.percent
                    ),
                }));
            } else if !on_battery && f.usb_cut {
                f.usb_cut = false;
            }
        }
        out
    }

    /// The periodic check: thermal guard, auto power-off, welcome home, tethering, the external screen.
    pub fn tick(
        &self,
        now_unix: i64,
        temp_c: Option<f32>,
        home: HomeSignals,
        tethered: bool,
        hdmi: bool,
    ) -> Vec<Effect> {
        let mut out = Vec::new();
        let (mode, since, leave, hdmi_new, tether_new) = {
            let mut f = self.flags.lock().unwrap();
            let mut l = self.live.lock().unwrap();
            l.temp_c = temp_c;
            let hdmi_new = hdmi && !l.hdmi;
            let tether_new = tethered && !l.tethered;
            l.hdmi = hdmi;
            l.tethered = tethered;
            let mode_now = f.mode;
            let leave = f
                .away
                .update(mode_now, home, self.cfg.school_auto_exit_on_wall_power);
            (f.mode, f.since_unix, leave, hdmi_new, tether_new)
        };
        if mode == CarryKind::Off {
            return out;
        }
        match thermal_action(temp_c, self.cfg.thermal_warn_c, self.cfg.thermal_off_c) {
            Thermal::Shutdown => {
                out.push(Effect::Shutdown("68 °C inside the case"));
                return out;
            }
            Thermal::Warn => {
                let mut l = self.live.lock().unwrap();
                if !l.thermal_warned && mode == CarryKind::General {
                    l.thermal_warned = true;
                    out.push(Effect::Emit(Event::UrgentAlert { title: "Getting hot".into(), body: format!("{:.0} °C. Take the HomePod out of the bag or the sun; it powers off at {:.0} °C.", temp_c.unwrap_or(0.0), self.cfg.thermal_off_c) }));
                }
            }
            Thermal::Ok => {
                if temp_c.is_some_and(|t| t < self.cfg.thermal_warn_c - 4.0) {
                    self.live.lock().unwrap().thermal_warned = false;
                }
            }
        }
        if mode == CarryKind::School && auto_off_due(since, now_unix, self.cfg.carry_auto_off_hours)
        {
            out.push(Effect::Shutdown("School Carry Mode time limit"));
            return out;
        }
        if leave {
            return self.set_mode(CarryKind::Off, now_unix);
        }
        if mode == CarryKind::General {
            if hdmi_new {
                // An external screen in Carry Mode: ask what it is for.
                out.push(Effect::Emit(Event::MonitorPicker(true)));
            }
            if tether_new {
                out.push(Effect::Emit(Event::Toast(
                    "iPhone hotspot over USB connected".into(),
                )));
            }
        }
        out
    }

    /// The connection came or went: offline-first follows it by itself in Carry Mode.
    pub fn on_offline(&self, offline: bool) -> bool {
        let mut f = self.flags.lock().unwrap();
        if f.mode != CarryKind::General {
            return false;
        }
        let changed = if offline && !f.offline_first {
            f.offline_first = true;
            f.offline_auto = true;
            true
        } else if !offline && f.offline_first && f.offline_auto {
            f.offline_first = false;
            f.offline_auto = false;
            true
        } else {
            false
        };
        drop(f);
        if changed {
            self.publish();
        }
        changed
    }

    fn set_captive(&self, url: String) {
        self.live.lock().unwrap().captive_url = url;
    }
}

// ---- service -------------------------------------------------------------------------------------------------------------

const CAPTIVE_PROBE: &str = "http://connectivitycheck.gstatic.com/generate_204";

async fn probe_captive() -> Option<String> {
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(6))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .ok()?;
    let resp = http.get(CAPTIVE_PROBE).send().await.ok()?;
    let location = resp
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    captive_from_response(resp.status().as_u16(), location.as_deref(), CAPTIVE_PROBE)
}

async fn current_ssid() -> Option<String> {
    let out = tokio::process::Command::new("iwgetid")
        .arg("-r")
        .output()
        .await
        .ok()?;
    let s = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (!s.is_empty()).then_some(s)
}

async fn home_signals(st: &ServiceState, power: &PowerInfo) -> HomeSignals {
    let cfg = &st.carry.cfg;
    let wall_power = power.available && !super::guards::on_battery(power);
    let mut home = HomeSignals {
        wall_power,
        ..Default::default()
    };
    // Radios are blocked in the school bag: nothing to ask.
    if st.carry.mode() != CarryKind::General {
        return home;
    }
    if !cfg.home_ssids.is_empty() {
        if let Some(ssid) = current_ssid().await {
            home.home_wifi = cfg.home_ssids.iter().any(|h| h == &ssid);
        }
    }
    if !cfg.home_gateway.trim().is_empty() {
        home.home_ethernet = super::netsetup::default_gateway()
            .await
            .is_some_and(|g| g == cfg.home_gateway.trim());
    }
    home
}

async fn run_effects(st: &Arc<ServiceState>, effects: Vec<Effect>) {
    for e in effects {
        match e {
            Effect::Emit(ev) => st.bus.emit(ev),
            Effect::Send(c) => st.bus.send(c),
            Effect::Shutdown(why) => super::power_save::shutdown_now(&st.bus, why),
            Effect::ChargeLimit(pct) => super::power::set_charge_limit(pct),
            Effect::HotelRouter(on) => {
                let result = async {
                    let msg =
                        super::netsetup::hotspot_toggle(&st.net, &st.config, &st.data_dir, on)
                            .await?;
                    if on {
                        let _ = super::netsetup::adblock("on").await;
                        if st.carry.cfg.hotel_exit_node {
                            let _ = super::netsetup::exit_node(true).await;
                        }
                    }
                    anyhow::Ok(msg)
                }
                .await;
                match result {
                    Ok(msg) if on => st.bus.emit(Event::Toast(format!("{msg} Ad-block on."))),
                    Ok(msg) => st.bus.emit(Event::Toast(msg)),
                    Err(e) => st.bus.emit(Event::Toast(format!("Hotel Wi-Fi: {e}"))),
                }
            }
            Effect::ProbeCaptive => {
                let found = probe_captive().await;
                st.carry.set_captive(found.clone().unwrap_or_default());
                st.bus.emit(Event::Toast(match found {
                    Some(_) => {
                        "This network wants a sign-in: open the page shown on the Carry tile".into()
                    }
                    None => "No sign-in page found".into(),
                }));
                st.carry.emit();
            }
            Effect::PrivacyLock => match super::lock::global() {
                Some(lock) if lock.has_pin() => {
                    use super::lock::Area;
                    let mut areas: Vec<Area> = lock
                        .info()
                        .areas
                        .iter()
                        .filter_map(|a| Area::parse(a))
                        .collect();
                    for a in [
                        Area::Meetings,
                        Area::Receipts,
                        Area::Emails,
                        Area::Tunnels,
                        Area::Desktop,
                    ] {
                        if !areas.contains(&a) {
                            areas.push(a);
                        }
                    }
                    lock.set_options(Some(areas), None, None, None, None);
                    st.bus.send(Command::LockNow);
                }
                _ => st
                    .bus
                    .emit(Event::Toast("Set a 4-digit PIN in Settings first".into())),
            },
        }
    }
}

pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    let mut events = st.bus.subscribe();
    let mut commands = st.bus.subscribe_commands();
    rt.spawn(async move {
        use tokio::sync::broadcast::error::RecvError;
        // A mode that was on before a restart stays on; the pre-trip limit too.
        let f = st.carry.flags();
        if f.pretrip_charge {
            super::power::set_charge_limit(100);
        } else {
            super::power::set_charge_limit(st.carry.cfg.charge_limit_pct);
        }
        if f.mode != CarryKind::Off {
            tracing::info!("carry: {} mode was on: staying in it", f.mode.as_str());
            if f.mode == CarryKind::School {
                school::request_sleep();
            }
            st.carry.emit();
        }
        let mut tick = tokio::time::interval(Duration::from_secs(5));
        let mut power = PowerInfo::default();
        loop {
            tokio::select! {
                _ = tick.tick() => {
                    let temp = super::guards::read_cpu_temp(Path::new("/sys/class/thermal"));
                    let home = home_signals(&st, &power).await;
                    let tethered = net_drivers(Path::new("/sys/class/net")).iter().any(|(_, d)| is_iphone_tether(d));
                    let hdmi = hdmi_connected_in(Path::new("/sys/class/drm"));
                    let effects = st.carry.tick(chrono::Utc::now().timestamp(), temp, home, tethered, hdmi);
                    let quiet = effects.is_empty();
                    run_effects(&st, effects).await;
                    if quiet && st.carry.mode() != CarryKind::Off && !school::screen_off() {
                        st.carry.emit(); // the countdown on the tile
                    }
                }
                ev = events.recv() => match ev {
                    Ok(Event::Power(p)) => {
                        power = p.clone();
                        let effects = st.carry.on_power(&p);
                        if !effects.is_empty() {
                            run_effects(&st, effects).await;
                            st.carry.emit();
                        }
                    }
                    Ok(Event::Offline(off)) => {
                        if st.carry.on_offline(off) {
                            st.bus.emit(Event::Toast(if off { "No connection: using what is on the device".into() } else { "Back online".into() }));
                            st.carry.emit();
                        }
                    }
                    Ok(Event::Playing(p)) => st.carry.live.lock().unwrap().music_playing = p,
                    Ok(Event::CinemaPlayback(p)) => st.carry.live.lock().unwrap().cinema_playing = p.state == "playing",
                    Ok(_) | Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => break,
                },
                cmd = commands.recv() => match cmd {
                    Ok(Command::SetCarryMode(mode)) => match CarryKind::parse(&mode) {
                        Some(kind) => {
                            let effects = st.carry.set_mode(kind, chrono::Utc::now().timestamp());
                            run_effects(&st, effects).await;
                        }
                        None => tracing::warn!("carry: unknown mode {mode}"),
                    },
                    Ok(Command::CarryAction { action, value }) => {
                        let effects = st.carry.action(&action, &value);
                        run_effects(&st, effects).await;
                    }
                    Ok(Command::UiReady) => st.carry.emit(),
                    Ok(Command::Quit) => break,
                    Ok(_) | Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => break,
                },
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("homepot-carry-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn svc(tag: &str) -> (CarryService, Bus) {
        let bus = Bus::new();
        let s = CarryService::new_in(bus.clone(), &Config::default(), &temp(tag));
        (s, bus)
    }

    fn battery(pct: f32, watts: f32) -> PowerInfo {
        PowerInfo {
            available: true,
            percent: pct,
            voltage: 11.4,
            current_a: watts / 11.4,
            watts,
            charging: false,
            runtime_min: Some(100),
            cycles: 0,
        }
    }

    fn wall() -> PowerInfo {
        PowerInfo {
            available: true,
            percent: 80.0,
            voltage: 12.4,
            current_a: -0.5,
            watts: 6.0,
            charging: true,
            runtime_min: None,
            cycles: 0,
        }
    }

    fn has_car_dashboard_open(effects: &[Effect]) -> bool {
        effects
            .iter()
            .any(|e| matches!(e, Effect::Emit(Event::CarDashboard(true))))
    }

    #[test]
    fn thermal_guard_warns_at_62_and_powers_off_at_68() {
        assert_eq!(thermal_action(Some(61.9), 62.0, 68.0), Thermal::Ok);
        assert_eq!(thermal_action(Some(62.0), 62.0, 68.0), Thermal::Warn);
        assert_eq!(thermal_action(Some(67.9), 62.0, 68.0), Thermal::Warn);
        assert_eq!(thermal_action(Some(68.0), 62.0, 68.0), Thermal::Shutdown);
        assert_eq!(thermal_action(Some(80.0), 62.0, 68.0), Thermal::Shutdown);
        assert_eq!(thermal_action(None, 62.0, 68.0), Thermal::Ok);
    }

    #[test]
    fn both_modes_power_off_cleanly_at_68_degrees() {
        let _g = school::TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        for mode in [CarryKind::General, CarryKind::School] {
            let (s, _bus) = svc(&format!("hot-{}", mode.as_str()));
            s.set_mode(mode, 1000);
            let away = HomeSignals::default();
            assert!(!s
                .tick(1010, Some(55.0), away, false, false)
                .iter()
                .any(|e| matches!(e, Effect::Shutdown(_))));
            let warm = s.tick(1020, Some(63.0), away, false, false);
            assert!(!warm.iter().any(|e| matches!(e, Effect::Shutdown(_))));
            if mode == CarryKind::General {
                assert!(
                    warm.iter()
                        .any(|e| matches!(e, Effect::Emit(Event::UrgentAlert { .. }))),
                    "warning at 62 °C"
                );
                assert!(
                    s.tick(1025, Some(63.0), away, false, false).is_empty(),
                    "warned once"
                );
                assert!(s.view().thermal_warn);
            }
            let hot = s.tick(1030, Some(68.0), away, false, false);
            assert!(
                matches!(hot.as_slice(), [Effect::Shutdown(_)]),
                "{mode:?}: sync && poweroff at 68 °C"
            );
            s.set_mode(CarryKind::Off, 1040);
        }
        // With no carry mode the guard is not this module's business.
        let (s, _bus) = svc("hot-off");
        assert!(s
            .tick(10, Some(90.0), HomeSignals::default(), false, false)
            .is_empty());
    }

    #[test]
    fn school_carry_powers_off_after_the_time_limit() {
        assert!(!auto_off_due(1000, 1000 + 4 * 3600 - 1, 4));
        assert!(auto_off_due(1000, 1000 + 4 * 3600, 4));
        assert!(!auto_off_due(1000, 1000 + 99 * 3600, 0), "0 = never");
        let _g = school::TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let (s, _bus) = svc("autooff");
        s.set_mode(CarryKind::School, 1000);
        assert!(s
            .tick(
                1000 + 3600,
                Some(40.0),
                HomeSignals::default(),
                false,
                false
            )
            .is_empty());
        assert!(matches!(
            s.tick(
                1000 + 4 * 3600,
                Some(40.0),
                HomeSignals::default(),
                false,
                false
            )
            .as_slice(),
            [Effect::Shutdown(_)]
        ));
        s.set_mode(CarryKind::Off, 0);
    }

    #[test]
    fn school_carry_goes_dark_and_silent_at_once() {
        let _g = school::TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        school::test_set(false, true, CarryKind::Off, false);
        let (s, _bus) = svc("school");
        let _ = school::take_sleep_request();
        let effects = s.set_mode(CarryKind::School, 1000);
        assert!(
            school::take_sleep_request(),
            "the screen goes off immediately"
        );
        assert_eq!(school::carry_kind(), CarryKind::School);
        assert!(
            !school::audio_allowed(),
            "muted even with allow_sound_at_school = true"
        );
        assert!(!school::wake_word_allowed() && !school::camera_allowed());
        let guard = school::current_guard().unwrap();
        assert_eq!(guard.brightness, Some(0.30));
        assert!((15..=20).contains(&guard.idle.as_secs()));
        assert!(!has_car_dashboard_open(&effects));
        assert_eq!(s.view().mode, "school");
        // A double click of the knob is not a marker here (screen off or on).
        for screen_off in [true, false] {
            school::set_screen_off(screen_off);
            assert_eq!(
                school::knob_override(crate::knob::KnobPress::Double, &school::inputs()),
                school::KnobOverride::Ignore
            );
        }
        s.set_mode(CarryKind::Off, 2000);
        assert!(school::current_guard().is_none());
        school::test_set(false, false, CarryKind::Off, false);
    }

    #[test]
    fn the_car_dashboard_opens_only_from_its_button() {
        let _g = school::TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let (s, _bus) = svc("dash");
        // Entering the mode, ticks, power events, a monitor, every other control: never.
        assert!(!has_car_dashboard_open(
            &s.set_mode(CarryKind::General, 1000)
        ));
        assert!(!has_car_dashboard_open(&s.tick(
            1005,
            Some(40.0),
            HomeSignals::default(),
            true,
            true
        )));
        assert!(!has_car_dashboard_open(&s.on_power(&battery(60.0, 6.0))));
        for a in [
            "pretrip",
            "usb",
            "sun_boost",
            "offline_first",
            "screen_off_audio",
            "cinema",
            "captive",
            "privacy_lock",
            "trip_card",
            "keep_wifi",
            "hotel_router",
        ] {
            assert!(
                !has_car_dashboard_open(&s.action(a, "")),
                "{a} opened the dashboard"
            );
        }
        assert!(!has_car_dashboard_open(&s.action("monitor", "cinema")));
        // Its button: yes.
        assert!(has_car_dashboard_open(&s.action("car_dashboard", "")));
        assert!(s
            .action("car_dashboard_close", "")
            .contains(&Effect::Emit(Event::CarDashboard(false))));
        // Not in School Carry Mode, not at home, and never after a restart.
        s.action("car_dashboard", "");
        let off = s.set_mode(CarryKind::Off, 1100);
        assert!(
            off.contains(&Effect::Emit(Event::CarDashboard(false))),
            "leaving the mode closes it"
        );
        assert!(
            !has_car_dashboard_open(&s.action("car_dashboard", "")),
            "no Carry Mode, no dashboard"
        );
        s.set_mode(CarryKind::School, 1200);
        assert!(!has_car_dashboard_open(&s.action("car_dashboard", "")));
        s.set_mode(CarryKind::Off, 1300);
    }

    #[test]
    fn the_power_bank_stops_at_20_percent_and_comes_back_on_wall_power() {
        assert!(usb_allowed(true, 20.1, 20.0));
        assert!(!usb_allowed(true, 20.0, 20.0));
        assert!(!usb_allowed(true, 5.0, 20.0));
        assert!(usb_allowed(false, 5.0, 20.0));
        let _g = school::TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let (s, _bus) = svc("usb");
        s.set_mode(CarryKind::General, 1000);
        assert!(s.on_power(&battery(45.0, 9.0)).is_empty());
        assert!(s.view().usb_on && !s.view().usb_cut);
        let cut = s.on_power(&battery(20.0, 9.0));
        assert!(cut
            .iter()
            .any(|e| matches!(e, Effect::Emit(Event::UrgentAlert { .. }))));
        assert!(s.view().usb_cut && !s.view().usb_on && s.flags().usb_cut);
        // Asking for it again at 18 % is refused.
        s.action("usb", "on");
        assert!(!s.view().usb_on);
        assert!(s.on_power(&battery(18.0, 5.0)).is_empty(), "one alert only");
        // Wall power lifts the cut.
        s.on_power(&wall());
        assert!(!s.view().usb_cut && s.view().usb_on);
        // The switch itself.
        s.action("usb", "off");
        assert!(!s.view().usb_on);
        s.set_mode(CarryKind::Off, 1100);
    }

    #[test]
    fn usb_watts_are_the_draw_above_the_ports_off_baseline() {
        let mut e = UsbEstimator::default();
        assert_eq!(e.update(true, 9.0), 0.0, "no baseline yet: no guess");
        assert_eq!(e.update(false, 4.0), 0.0);
        assert!((e.update(true, 11.5) - 7.5).abs() < 0.01);
        assert_eq!(e.update(true, 3.0), 0.0, "never negative");
    }

    #[test]
    fn welcome_home_needs_a_trip_first() {
        let mut t = AwayTracker::default();
        let at_desk = HomeSignals {
            wall_power: true,
            home_wifi: true,
            home_ethernet: false,
        };
        // Switched on at the desk, still plugged in: stays on.
        assert!(!t.update(CarryKind::General, at_desk, true));
        assert!(!t.update(CarryKind::General, at_desk, true));
        // On the road.
        assert!(!t.update(CarryKind::General, HomeSignals::default(), true));
        // Each home signal alone ends it.
        for home in [
            HomeSignals {
                wall_power: true,
                ..Default::default()
            },
            HomeSignals {
                home_wifi: true,
                ..Default::default()
            },
            HomeSignals {
                home_ethernet: true,
                ..Default::default()
            },
        ] {
            let mut t2 = t;
            assert!(t2.update(CarryKind::General, home, true), "{home:?}");
        }
        // The school bag: only wall power, and only when the option is on.
        let mut s = AwayTracker { been_away: true };
        assert!(!s.update(
            CarryKind::School,
            HomeSignals {
                home_wifi: true,
                ..Default::default()
            },
            true
        ));
        assert!(s.update(
            CarryKind::School,
            HomeSignals {
                wall_power: true,
                ..Default::default()
            },
            true
        ));
        assert!(!s.update(
            CarryKind::School,
            HomeSignals {
                wall_power: true,
                ..Default::default()
            },
            false
        ));
        assert!(!s.update(CarryKind::Off, at_desk, true));
    }

    #[test]
    fn carry_mode_auto_exits_at_home_and_restores_the_80_percent_limit() {
        let _g = school::TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let (s, _bus) = svc("home");
        // At the desk before the trip: 100 % charge armed, then the mode.
        assert!(s
            .action("pretrip", "on")
            .contains(&Effect::ChargeLimit(100)));
        assert_eq!(s.view().charge_limit_pct, 100);
        s.set_mode(CarryKind::General, 1000);
        let desk = HomeSignals {
            wall_power: true,
            ..Default::default()
        };
        assert!(
            s.tick(1005, Some(40.0), desk, false, false).is_empty(),
            "still at the desk: the mode stays"
        );
        assert_eq!(s.mode(), CarryKind::General);
        assert_eq!(school::carry_kind(), CarryKind::General);
        s.action("sun_boost", "on");
        s.action("offline_first", "on");
        assert!(offline_first());
        // Away, then home Wi-Fi.
        assert!(s
            .tick(2000, Some(40.0), HomeSignals::default(), false, false)
            .is_empty());
        let back = s.tick(
            3000,
            Some(40.0),
            HomeSignals {
                home_wifi: true,
                ..Default::default()
            },
            false,
            false,
        );
        assert_eq!(s.mode(), CarryKind::Off);
        assert!(
            back.contains(&Effect::ChargeLimit(80)),
            "80 % battery health limit is back"
        );
        assert!(back
            .iter()
            .any(|e| matches!(e, Effect::Emit(Event::Toast(t)) if t.contains("Welcome home"))));
        assert!(back.iter().any(|e| matches!(e, Effect::Emit(Event::Carry(v)) if v.mode == "off" && !v.pretrip_charge && v.charge_limit_pct == 80)));
        // Everything is handed back: no carry lock, no guard, cloud allowed again.
        assert_eq!(school::carry_kind(), CarryKind::Off);
        assert!(school::current_guard().is_none());
        assert!(!offline_first());
        let v = s.view();
        assert!(!v.sun_boost && !v.offline_first && !v.screen_off_audio);
    }

    #[test]
    fn carry_mode_switches() {
        let _g = school::TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let (s, _bus) = svc("switches");
        // Outside Carry Mode the travel switches say so.
        assert!(s
            .action("sun_boost", "on")
            .iter()
            .any(|e| matches!(e, Effect::Emit(Event::Toast(_)))));
        assert!(!s.view().sun_boost);
        s.set_mode(CarryKind::General, 1000);
        s.action("sun_boost", "on");
        assert_eq!(
            school::current_guard().unwrap().brightness,
            Some(0.95),
            "90–100 % in the sun"
        );
        s.action("sun_boost", "off");
        assert_eq!(
            school::current_guard().unwrap().brightness,
            Some(0.30),
            "back to 30 % indoors"
        );
        // Screen-off audio: screen off now, the knob keeps its music job.
        let _ = school::take_sleep_request();
        s.action("screen_off_audio", "on");
        assert!(school::take_sleep_request());
        assert!(school::inputs().screen_off_audio);
        // Offline first follows the connection by itself, and a hand switch is not undone by it.
        assert!(s.on_offline(true) && offline_first());
        assert!(s.on_offline(false) && !offline_first());
        s.action("offline_first", "on");
        assert!(!s.on_offline(false) && offline_first());
        // External screen: asked once per plug-in; the choice starts the right thing.
        assert!(s
            .tick(1010, Some(40.0), HomeSignals::default(), false, true)
            .contains(&Effect::Emit(Event::MonitorPicker(true))));
        assert!(s
            .tick(1015, Some(40.0), HomeSignals::default(), false, true)
            .is_empty());
        assert!(s
            .action("monitor", "desktop")
            .contains(&Effect::Send(Command::EnterDesktopMode)));
        assert!(s
            .action("monitor", "cinema")
            .contains(&Effect::Send(Command::CinemaScan)));
        // iPhone tethering is noticed.
        assert!(s
            .tick(1020, Some(40.0), HomeSignals::default(), true, true)
            .iter()
            .any(|e| matches!(e, Effect::Emit(Event::Toast(t)) if t.contains("iPhone"))));
        assert!(s.view().tethered);
        assert!(s
            .action("deep_off", "")
            .contains(&Effect::Shutdown("Deep Off")));
        assert!(s
            .action("privacy_lock", "on")
            .contains(&Effect::PrivacyLock));
        assert!(s
            .action("hotel_router", "on")
            .contains(&Effect::HotelRouter(true)));
        assert!(s.action("captive", "").contains(&Effect::ProbeCaptive));
        // Leaving switches the hotel router off again.
        assert!(s
            .set_mode(CarryKind::Off, 1100)
            .contains(&Effect::HotelRouter(false)));
    }

    #[test]
    fn battery_countdown_at_the_present_draw() {
        // 3S 3500 mAh = 37.8 Wh. Half full at 9 W (movie) is 2 h 06; at 3.5 W (screen-off audio) 5 h 24.
        let wh = 3.5 * 3.0 * 3.6;
        assert_eq!(runtime_minutes(50.0, wh, 9.0), 126);
        assert_eq!(runtime_minutes(50.0, wh, 3.5), 324);
        assert_eq!(runtime_minutes(50.0, wh, 0.0), 0);
        assert_eq!(runtime_label(126, Activity::Movie), "2 h 06 min (movie)");
        assert_eq!(
            runtime_label(324, Activity::ScreenOffAudio),
            "5 h 24 min (screen-off audio)"
        );
        assert_eq!(runtime_label(45, Activity::Idle), "45 min (idle)");
        assert_eq!(runtime_label(0, Activity::Idle), "");
        assert_eq!(activity(true, true, false), Activity::Movie);
        assert_eq!(activity(false, true, true), Activity::ScreenOffAudio);
        assert_eq!(activity(false, true, false), Activity::Music);
        assert_eq!(activity(false, false, true), Activity::Idle);
        // A 5000 mAh pack (3× 21700) lasts longer at the same draw.
        assert!(runtime_minutes(50.0, 5.0 * 3.0 * 3.6, 9.0) > 126);
        let _g = school::TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let (s, _bus) = svc("countdown");
        s.set_mode(CarryKind::General, 1000);
        s.on_power(&battery(50.0, 9.0));
        let v = s.view();
        assert!(v.on_battery && v.runtime_min == 126 && v.runtime_label.starts_with("2 h 06 min"));
        s.set_mode(CarryKind::Off, 1100);
    }

    #[test]
    fn captive_portal_probe() {
        let probe = "http://connectivitycheck.gstatic.com/generate_204";
        assert_eq!(captive_from_response(204, None, probe), None);
        assert_eq!(
            captive_from_response(302, Some("https://hotel.example/login?x=1"), probe).as_deref(),
            Some("https://hotel.example/login?x=1")
        );
        assert_eq!(
            captive_from_response(302, Some("/relative"), probe).as_deref(),
            Some(probe)
        );
        assert_eq!(
            captive_from_response(200, None, probe).as_deref(),
            Some(probe)
        );
        assert_eq!(captive_from_response(503, None, probe), None);
    }

    #[test]
    fn iphone_tethering_and_the_external_screen_are_found_in_sysfs() {
        assert!(is_iphone_tether("ipheth\n") && !is_iphone_tether("r8152"));
        let root = temp("sysfs");
        std::fs::create_dir_all(root.join("drm/card1-HDMI-A-1")).unwrap();
        std::fs::create_dir_all(root.join("drm/card1-DSI-1")).unwrap();
        std::fs::write(root.join("drm/card1-DSI-1/status"), "connected\n").unwrap();
        std::fs::write(root.join("drm/card1-HDMI-A-1/status"), "disconnected\n").unwrap();
        assert!(
            !hdmi_connected_in(&root.join("drm")),
            "the built-in DSI panel is not an external screen"
        );
        std::fs::write(root.join("drm/card1-HDMI-A-1/status"), "connected\n").unwrap();
        assert!(hdmi_connected_in(&root.join("drm")));
        assert!(net_drivers(&root.join("missing")).is_empty());
    }

    #[test]
    fn the_trip_card_works_offline() {
        let cfg = TripConfig {
            hotel_name: "Hotel Sol".into(),
            hotel_address: "Calle Mayor 1, Málaga".into(),
            bookings: vec!["FR1234 PRG → AGP".into()],
            emergency: vec!["Mum: +420 600 000 000".into(), "bad line".into()],
        };
        let card = trip_card(&cfg);
        assert_eq!(card.hotel_address, "Calle Mayor 1, Málaga");
        assert_eq!(card.bookings.len(), 1);
        assert!(card.emergency.iter().any(|(_, n)| n == "112"));
        assert!(card
            .emergency
            .iter()
            .any(|(l, n)| l == "Mum" && n == "+420 600 000 000"));
        assert!(card.phrases.len() >= 20);
        assert!(card
            .phrases
            .iter()
            .all(|p| !p.en.is_empty() && !p.es.is_empty() && !p.de.is_empty() && !p.cs.is_empty()));
        let _g = school::TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let (s, _bus) = svc("trip");
        assert!(s
            .action("trip_card", "")
            .iter()
            .any(|e| matches!(e, Effect::Emit(Event::TripCard(_)))));
    }

    #[test]
    fn the_mode_survives_a_restart_but_the_dashboard_does_not() {
        let _g = school::TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let dir = temp("restart");
        let bus = Bus::new();
        let s = CarryService::new_in(bus.clone(), &Config::default(), &dir);
        s.set_mode(CarryKind::General, 1000);
        s.action("car_dashboard", "");
        drop(s);
        let s = CarryService::new_in(bus, &Config::default(), &dir);
        assert_eq!(s.mode(), CarryKind::General);
        assert!(!s.flags().car_dashboard);
        s.set_mode(CarryKind::Off, 1100);
    }
}
