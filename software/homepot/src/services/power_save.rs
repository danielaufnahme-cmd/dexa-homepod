//! Adaptive battery saver and the POWER button.
//!
//! One pure function, [`plan`], turns "what is going on" ([`Inputs`]: wall power or battery, a carry mode, a class
//! recording, the mute) into "what every part should be doing" ([`Plan`]). [`diff`] turns two plans into the few
//! [`Action`]s that change the machine; the service runs them. Nothing here ever lowers the display refresh rate:
//! the screen is 60 Hz in every plan ([`REFRESH_HZ`]); battery is saved with brightness, a short screen sleep, the CPU cap
//! and by switching unused parts off.
//!
//! Root-only switches (CPU governor, radios, ports, LEDs, power off) go through `/usr/local/bin/homepod-power`
//! (`deploy/power.sh`), which the service may run through `sudo -n` with a closed list of arguments. On a development PC
//! (no `pi` feature) the actions are only logged.
//!
//! POWER (`GPIO 17`): one click = standby (screen off; POWER or the knob wakes it). Hold = a big 3 → 2 → 1 → 0 on the
//! screen; let go early and nothing happens, hold to 0 and the device syncs and powers off ([`PowerButton`]).

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Deserialize;

use super::school::{self, CarryKind};
use super::ServiceState;
use crate::bus::{Bus, Command, Event, PowerInfo};

/// The display refresh rate. Never anything else.
pub const REFRESH_HZ: u32 = 60;
pub const HELPER_BIN: &str = "/usr/local/bin/homepod-power";

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct PowerSaveConfig {
    pub enabled: bool,
    /// Indoor brightness on battery, percent (the user's brightness is kept inside this range).
    pub battery_brightness_min: u8,
    pub battery_brightness_max: u8,
    /// Screen auto-sleep on battery, seconds (20–30).
    pub screen_sleep_secs: u32,
    /// Fan PWM stays at 0 below this on battery (60–65 °C).
    pub fan_off_below_c: f32,
    /// Unload the local 2B / 3B model after this long idle on battery.
    pub llm_unload_secs: u64,
    /// Mail, weather, stocks and watchdog polling on battery (300–600 s).
    pub poll_secs: u64,
    /// Switch idle USB-A ports off on battery.
    pub usb_idle_off: bool,
    pub leds_off_on_battery: bool,
    pub wifi_iface: String,
}

impl Default for PowerSaveConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            battery_brightness_min: 25,
            battery_brightness_max: 40,
            screen_sleep_secs: 25,
            fan_off_below_c: 62.0,
            llm_unload_secs: 120,
            poll_secs: 480,
            usb_idle_off: true,
            leds_off_on_battery: true,
            wifi_iface: "wlan0".into(),
        }
    }
}

// ---- the plan ----------------------------------------------------------------------------------------------------------

/// CPU profile; the helper turns it into a governor and a frequency cap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cpu {
    /// Wall power: full 2.4 GHz.
    Full,
    /// Battery: `powersave`, 1.2–1.5 GHz cap.
    Battery,
    /// School Carry Mode: `powersave`, 1.0 GHz cap.
    School,
}

impl Cpu {
    pub fn helper_word(self) -> &'static str {
        match self {
            Cpu::Full => "full",
            Cpu::Battery => "battery",
            Cpu::School => "school",
        }
    }
    /// The cap the helper applies by default (kHz); `/etc/homepot/power.env` may change the battery value within 1.2–1.5 GHz.
    pub fn default_max_khz(self) -> u32 {
        match self {
            Cpu::Full => 2_400_000,
            Cpu::Battery => 1_500_000,
            Cpu::School => 1_000_000,
        }
    }
    pub fn governor(self) -> &'static str {
        match self {
            Cpu::Full => "ondemand",
            Cpu::Battery | Cpu::School => "powersave",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Camera {
    /// Normal: the radar gates it as before.
    Normal,
    /// Asleep unless the radar asks for a short look.
    Gated,
    /// The camera process is not running.
    Off,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wifi {
    On,
    /// `iw … set power_save on`.
    PowerSave,
    /// `rfkill block wifi`.
    Blocked,
}

/// What the state of the device asks for.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Inputs {
    pub on_battery: bool,
    pub carry: CarryKind,
    pub recording: bool,
    /// The school mute is on (school mode, recording or School Carry Mode without allowed sound).
    pub audio_muted: bool,
    pub standby: bool,
    /// School carry: keep low-power Wi-Fi.
    pub keep_wifi: bool,
    /// School carry: take cores 2–3 offline.
    pub offline_cores: bool,
    pub hdmi_connected: bool,
    /// A Bluetooth device is connected (never blocked then, outside School Carry Mode).
    pub bluetooth_in_use: bool,
    /// Something is plugged into USB-A or the power-bank switch is on.
    pub usb_wanted: bool,
    /// The 20 % rule cut phone charging.
    pub usb_cut: bool,
    /// Carry Mode sunlight boost.
    pub sun_boost: bool,
}

/// What every part should be doing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Plan {
    /// Always [`REFRESH_HZ`].
    pub refresh_hz: u32,
    pub cpu: Cpu,
    /// CPU cores kept online (4, or 2 in School Carry Mode with `offline_cores`).
    pub cores: u8,
    /// Allowed brightness range in percent (`None` = the user's setting as it is).
    pub brightness: Option<(u8, u8)>,
    /// Screen auto-sleep in seconds (`None` = the display mode's own rule).
    pub screen_sleep_s: Option<u32>,
    pub camera: Camera,
    /// PAM8610 amplifier in hardware shutdown.
    pub amp_shutdown: bool,
    /// LD2410C radar powered.
    pub radar_power: bool,
    pub usb_power: bool,
    pub wifi: Wifi,
    pub bluetooth_blocked: bool,
    pub ethernet_up: bool,
    pub tailscale_up: bool,
    pub hotspot_allowed: bool,
    /// USB-C gadget network.
    pub gadget_up: bool,
    /// Micro-HDMI transmitter on.
    pub hdmi_on: bool,
    /// ReSpeaker APA102 and the Pi's PWR / ACT LEDs on.
    pub leds_on: bool,
    /// NVMe link in its deepest ASPM policy.
    pub aspm_powersave: bool,
    /// The fan stays at 0 RPM below this temperature (`None` = the normal curve).
    pub fan_zero_below_c: Option<f32>,
    /// Idle seconds until the local model is unloaded (0 = unload now and keep it out).
    pub llm_unload_s: u64,
    /// Slowest polling of mail, weather, stocks, watchdog (`None` = their own pace).
    pub poll_s: Option<u64>,
    /// Background jobs (IMAP, weather, stocks, price watch, server watchdog, calendar sync) do not run at all.
    pub background_frozen: bool,
    /// Desk-only services (radar automations, PC git sync, watchdog, price checks) are paused.
    pub desk_services: bool,
    /// The UI does no work while the screen is off.
    pub render_suspended: bool,
    pub music_allowed: bool,
    pub wake_word: bool,
    /// Bluetooth devices are reconnected automatically. Never in a carry mode: the user connects by hand.
    pub bluetooth_auto_reconnect: bool,
}

/// The whole battery-saver policy.
pub fn plan(cfg: &PowerSaveConfig, i: &Inputs) -> Plan {
    let lock = school::LockInputs {
        recording: i.recording,
        carry: i.carry,
        ..Default::default()
    };
    let wall = Plan {
        refresh_hz: REFRESH_HZ,
        cpu: Cpu::Full,
        cores: 4,
        brightness: None,
        screen_sleep_s: None,
        camera: Camera::Normal,
        amp_shutdown: i.audio_muted,
        radar_power: true,
        usb_power: true,
        wifi: Wifi::On,
        bluetooth_blocked: false,
        ethernet_up: true,
        tailscale_up: true,
        hotspot_allowed: true,
        gadget_up: true,
        hdmi_on: true,
        leds_on: true,
        aspm_powersave: false,
        fan_zero_below_c: None,
        llm_unload_s: u64::MAX,
        poll_s: None,
        background_frozen: false,
        desk_services: true,
        render_suspended: false,
        music_allowed: !i.audio_muted,
        wake_word: school::wake_word_allowed_for(&lock),
        bluetooth_auto_reconnect: true,
    };
    let mut p = wall;
    // A class recording: camera off and the fan silent below 75 °C, on wall power too.
    if i.recording {
        p.camera = Camera::Off;
        p.fan_zero_below_c = Some(75.0);
    }
    if i.standby {
        p.render_suspended = true;
    }
    if !cfg.enabled {
        return match i.carry {
            CarryKind::Off => p,
            _ => carry_plan(cfg, i, p),
        };
    }
    if i.on_battery {
        p.cpu = Cpu::Battery;
        p.brightness = Some((
            cfg.battery_brightness_min.clamp(5, 100),
            cfg.battery_brightness_max
                .clamp(cfg.battery_brightness_min.clamp(5, 100), 100),
        ));
        p.screen_sleep_s = Some(cfg.screen_sleep_secs.clamp(20, 30));
        if p.camera == Camera::Normal {
            p.camera = Camera::Gated;
        }
        p.usb_power = !i.usb_cut && (i.usb_wanted || !cfg.usb_idle_off);
        p.wifi = Wifi::PowerSave;
        p.bluetooth_blocked = !i.bluetooth_in_use;
        p.hdmi_on = i.hdmi_connected;
        p.leds_on = !cfg.leds_off_on_battery;
        p.aspm_powersave = true;
        if p.fan_zero_below_c.is_none() {
            p.fan_zero_below_c = Some(cfg.fan_off_below_c.clamp(60.0, 65.0));
        }
        p.llm_unload_s = cfg.llm_unload_secs;
        p.poll_s = Some(cfg.poll_secs.clamp(300, 600));
    }
    carry_plan(cfg, i, p)
}

fn carry_plan(_cfg: &PowerSaveConfig, i: &Inputs, mut p: Plan) -> Plan {
    match i.carry {
        CarryKind::Off => {}
        CarryKind::School => {
            p.cpu = Cpu::School;
            p.cores = if i.offline_cores { 2 } else { 4 };
            p.brightness = Some((30, 30));
            p.screen_sleep_s = Some(18);
            p.camera = Camera::Off;
            p.amp_shutdown = true;
            p.radar_power = false;
            p.usb_power = false;
            p.wifi = if i.keep_wifi {
                Wifi::PowerSave
            } else {
                Wifi::Blocked
            };
            p.bluetooth_blocked = true;
            p.ethernet_up = false;
            p.tailscale_up = false;
            p.hotspot_allowed = false;
            p.gadget_up = false;
            p.hdmi_on = false;
            p.leds_on = false;
            p.aspm_powersave = true;
            p.fan_zero_below_c = Some(if i.recording { 75.0 } else { 65.0 });
            p.llm_unload_s = 0;
            p.poll_s = None;
            p.background_frozen = true;
            p.desk_services = false;
            p.render_suspended = true;
            p.music_allowed = false;
            p.wake_word = false;
            p.bluetooth_auto_reconnect = false;
        }
        CarryKind::General => {
            // Travel: speaker and media stay ready; the desk-only parts sleep.
            p.camera = Camera::Off;
            p.radar_power = false;
            p.desk_services = false;
            p.bluetooth_auto_reconnect = false;
            // Bluetooth is the user's to switch: never blocked behind their back, never reconnected either.
            p.bluetooth_blocked = false;
            p.usb_power = i.usb_wanted && !i.usb_cut;
            p.hdmi_on = i.hdmi_connected;
            p.leds_on = false;
            if i.sun_boost {
                p.brightness = Some((90, 100));
            } else if p.brightness.is_none() {
                p.brightness = Some((30, 30));
            }
            if i.on_battery {
                p.screen_sleep_s = Some(p.screen_sleep_s.unwrap_or(25));
            }
        }
    }
    p
}

/// Keep the user's brightness inside the plan's range.
pub fn clamp_brightness(user: f32, range: Option<(u8, u8)>) -> f32 {
    match range {
        Some((lo, hi)) => user.clamp(lo as f32 / 100.0, hi as f32 / 100.0),
        None => user,
    }
}

// ---- actions -----------------------------------------------------------------------------------------------------------

/// One change to the machine.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Action {
    Cpu(Cpu),
    Cores(u8),
    Wifi(Wifi),
    Bluetooth {
        blocked: bool,
    },
    Ethernet {
        up: bool,
    },
    Tailscale {
        up: bool,
    },
    Gadget {
        up: bool,
    },
    Hdmi {
        on: bool,
    },
    Leds {
        on: bool,
    },
    Aspm {
        powersave: bool,
    },
    Usb {
        on: bool,
    },
    /// PAM8610 SD / MUTE pin (`[power] amp_mute_gpio`).
    Amp {
        shutdown: bool,
    },
    /// LD2410C supply (`[power] radar_power_gpio`).
    Radar {
        powered: bool,
    },
    HotspotOff,
    UnloadLlm,
}

/// What must change to get from `old` to `new` (`old` = `None`: everything is unknown, apply it all).
pub fn diff(old: Option<&Plan>, new: &Plan) -> Vec<Action> {
    let mut out = Vec::new();
    macro_rules! on_change {
        ($field:ident, $action:expr) => {
            if old.map_or(true, |o| o.$field != new.$field) {
                out.push($action);
            }
        };
    }
    // Waking up first: cores and clock before anything that needs them.
    on_change!(cores, Action::Cores(new.cores));
    on_change!(cpu, Action::Cpu(new.cpu));
    on_change!(wifi, Action::Wifi(new.wifi));
    on_change!(
        bluetooth_blocked,
        Action::Bluetooth {
            blocked: new.bluetooth_blocked
        }
    );
    on_change!(
        ethernet_up,
        Action::Ethernet {
            up: new.ethernet_up
        }
    );
    on_change!(
        tailscale_up,
        Action::Tailscale {
            up: new.tailscale_up
        }
    );
    on_change!(gadget_up, Action::Gadget { up: new.gadget_up });
    on_change!(hdmi_on, Action::Hdmi { on: new.hdmi_on });
    on_change!(leds_on, Action::Leds { on: new.leds_on });
    on_change!(
        aspm_powersave,
        Action::Aspm {
            powersave: new.aspm_powersave
        }
    );
    on_change!(usb_power, Action::Usb { on: new.usb_power });
    on_change!(
        amp_shutdown,
        Action::Amp {
            shutdown: new.amp_shutdown
        }
    );
    on_change!(
        radar_power,
        Action::Radar {
            powered: new.radar_power
        }
    );
    if !new.hotspot_allowed && old.map_or(true, |o| o.hotspot_allowed) {
        out.push(Action::HotspotOff);
    }
    if new.llm_unload_s == 0 && old.map_or(true, |o| o.llm_unload_s != 0) {
        out.push(Action::UnloadLlm);
    }
    out
}

/// The `homepod-power` arguments of an action (`None` = not a helper action: a GPIO, `uhubctl`, a bus command).
pub fn helper_args(a: &Action) -> Option<[&'static str; 2]> {
    let onoff = |b: bool| if b { "on" } else { "off" };
    let updown = |b: bool| if b { "up" } else { "down" };
    Some(match *a {
        Action::Cpu(c) => ["cpu", c.helper_word()],
        Action::Cores(n) => ["cores", if n >= 4 { "4" } else { "2" }],
        Action::Wifi(Wifi::On) => ["wifi", "on"],
        Action::Wifi(Wifi::PowerSave) => ["wifi", "powersave"],
        Action::Wifi(Wifi::Blocked) => ["wifi", "block"],
        Action::Bluetooth { blocked } => ["bluetooth", if blocked { "block" } else { "unblock" }],
        Action::Ethernet { up } => ["ethernet", updown(up)],
        Action::Tailscale { up } => ["tailscale", updown(up)],
        Action::Gadget { up } => ["gadget", updown(up)],
        Action::Hdmi { on } => ["hdmi", onoff(on)],
        Action::Leds { on } => ["leds", onoff(on)],
        Action::Aspm { powersave } => ["aspm", if powersave { "powersave" } else { "default" }],
        Action::Usb { .. }
        | Action::Amp { .. }
        | Action::Radar { .. }
        | Action::HotspotOff
        | Action::UnloadLlm => return None,
    })
}

/// The exact helper commands the sudoers rule must allow (also what `deploy/lib.sh` writes; a test keeps them equal).
pub fn helper_commands() -> Vec<String> {
    let mut v = Vec::new();
    for c in [Cpu::Full, Cpu::Battery, Cpu::School] {
        v.push(format!("cpu {}", c.helper_word()));
    }
    for pair in [
        ["cores", "2"],
        ["cores", "4"],
        ["wifi", "on"],
        ["wifi", "powersave"],
        ["wifi", "block"],
        ["bluetooth", "block"],
        ["bluetooth", "unblock"],
        ["ethernet", "up"],
        ["ethernet", "down"],
        ["tailscale", "up"],
        ["tailscale", "down"],
        ["gadget", "up"],
        ["gadget", "down"],
        ["hdmi", "on"],
        ["hdmi", "off"],
        ["leds", "on"],
        ["leds", "off"],
        ["aspm", "powersave"],
        ["aspm", "default"],
    ] {
        v.push(pair.join(" "));
    }
    v.push("poweroff".into());
    v
}

// ---- what the other services ask ---------------------------------------------------------------------------------------

static FROZEN: AtomicBool = AtomicBool::new(false);
static DESK_SERVICES: AtomicBool = AtomicBool::new(true);
static POLL_S: AtomicU64 = AtomicU64::new(0);
static LLM_UNLOAD_S: AtomicU64 = AtomicU64::new(u64::MAX);
static LEDS_ON: AtomicBool = AtomicBool::new(true);
static RENDER_SUSPENDED: AtomicBool = AtomicBool::new(false);
static CAMERA_GATED: AtomicBool = AtomicBool::new(false);
/// Fan held at 0 RPM below this many tenths of a degree (0 = normal curve).
static FAN_ZERO_BELOW_DC: AtomicU32 = AtomicU32::new(0);
static BT_AUTO_RECONNECT: AtomicBool = AtomicBool::new(true);
/// Brightness range in percent packed as `lo << 8 | hi` (0 = none).
static BRIGHTNESS_RANGE: AtomicU32 = AtomicU32::new(0);
static SCREEN_SLEEP_S: AtomicU32 = AtomicU32::new(0);

fn publish(p: &Plan) {
    FROZEN.store(p.background_frozen, Ordering::Relaxed);
    DESK_SERVICES.store(p.desk_services, Ordering::Relaxed);
    POLL_S.store(p.poll_s.unwrap_or(0), Ordering::Relaxed);
    LLM_UNLOAD_S.store(p.llm_unload_s, Ordering::Relaxed);
    LEDS_ON.store(p.leds_on, Ordering::Relaxed);
    RENDER_SUSPENDED.store(p.render_suspended, Ordering::Relaxed);
    CAMERA_GATED.store(p.camera == Camera::Gated, Ordering::Relaxed);
    FAN_ZERO_BELOW_DC.store(
        p.fan_zero_below_c.map_or(0, |t| (t * 10.0) as u32),
        Ordering::Relaxed,
    );
    BT_AUTO_RECONNECT.store(p.bluetooth_auto_reconnect, Ordering::Relaxed);
    BRIGHTNESS_RANGE.store(
        p.brightness
            .map_or(0, |(lo, hi)| (lo as u32) << 8 | hi as u32),
        Ordering::Relaxed,
    );
    SCREEN_SLEEP_S.store(p.screen_sleep_s.unwrap_or(0), Ordering::Relaxed);
}

/// Background jobs (mail, weather, stocks, price watch, watchdog, calendar sync) must not run now.
pub fn frozen() -> bool {
    FROZEN.load(Ordering::Relaxed)
}

/// Desk-only services may run (false in the carry modes).
pub fn desk_services() -> bool {
    DESK_SERVICES.load(Ordering::Relaxed)
}

/// How long a polling loop should wait: its own pace on wall power, never faster than the battery pace on battery.
pub fn poll_delay(normal: Duration) -> Duration {
    normal.max(Duration::from_secs(POLL_S.load(Ordering::Relaxed)))
}

/// Sleep one polling period: the loop's own pace on wall power, the slower battery pace on battery, and for as long
/// as background jobs are frozen (School Carry Mode).
pub async fn poll_sleep(normal: Duration) {
    tokio::time::sleep(poll_delay(normal)).await;
    while frozen() {
        tokio::time::sleep(Duration::from_secs(20)).await;
    }
}

/// The same for desk-only jobs (server watchdog, price checks): they also wait while a carry mode is on.
pub async fn desk_sleep(normal: Duration) {
    tokio::time::sleep(normal).await;
    while frozen() || !desk_services() {
        tokio::time::sleep(Duration::from_secs(20)).await;
    }
}

/// Idle seconds after which the local model is unloaded (`u64::MAX` = its own setting).
pub fn llm_unload_secs() -> u64 {
    LLM_UNLOAD_S.load(Ordering::Relaxed)
}

pub fn leds_on() -> bool {
    LEDS_ON.load(Ordering::Relaxed)
}

/// The UI skips its periodic work while this is on and the screen is off.
pub fn render_suspended() -> bool {
    RENDER_SUSPENDED.load(Ordering::Relaxed)
}

/// On battery the camera sleeps unless the radar asks for a short look.
pub fn camera_gated() -> bool {
    CAMERA_GATED.load(Ordering::Relaxed)
}

/// The fan must stay at 0 RPM below this temperature right now (`None` = normal rules).
pub fn fan_zero_below() -> Option<f32> {
    match FAN_ZERO_BELOW_DC.load(Ordering::Relaxed) {
        0 => None,
        dc => Some(dc as f32 / 10.0),
    }
}

/// May Bluetooth devices be reconnected automatically? Never in a carry mode.
pub fn bluetooth_auto_reconnect() -> bool {
    BT_AUTO_RECONNECT.load(Ordering::Relaxed)
}

/// The brightness range of the present plan.
pub fn brightness_range() -> Option<(u8, u8)> {
    match BRIGHTNESS_RANGE.load(Ordering::Relaxed) {
        0 => None,
        v => Some(((v >> 8) as u8, (v & 0xff) as u8)),
    }
}

/// Screen auto-sleep of the present plan in seconds (0 = the display mode's own rule).
pub fn screen_sleep_secs() -> u32 {
    SCREEN_SLEEP_S.load(Ordering::Relaxed)
}

// ---- POWER button --------------------------------------------------------------------------------------------------------

/// A press shorter than this is a click.
pub const HOLD_START: Duration = Duration::from_millis(600);
const STEP: Duration = Duration::from_secs(1);
const DEBOUNCE: Duration = Duration::from_millis(40);
/// The "0" stays on screen this long before the power goes.
const ZERO_SHOWN: Duration = Duration::from_millis(400);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerEvt {
    /// Short press released: standby.
    Click,
    /// Show this number (3, 2, 1, 0).
    Countdown(u8),
    /// Released before 0: nothing happens.
    Cancelled,
    /// Held to 0: sync and power off.
    Shutdown,
}

/// POWER click / hold-to-shutdown. Time is passed in; feed it the button level often (every few 10 ms).
#[derive(Debug, Default)]
pub struct PowerButton {
    down_at: Option<Instant>,
    shown: Option<u8>,
    fired: bool,
}

impl PowerButton {
    pub fn update(&mut self, pressed: bool, now: Instant) -> Option<PowerEvt> {
        match (pressed, self.down_at) {
            (true, None) => {
                self.down_at = Some(now);
                self.shown = None;
                self.fired = false;
                None
            }
            (true, Some(t0)) => {
                if self.fired {
                    return None;
                }
                let held = now.duration_since(t0);
                if held < HOLD_START {
                    return None;
                }
                let steps = ((held - HOLD_START).as_millis() / STEP.as_millis()) as u8;
                if steps >= 3 {
                    if self.shown != Some(0) {
                        self.shown = Some(0);
                        return Some(PowerEvt::Countdown(0));
                    }
                    if held >= HOLD_START + STEP * 3 + ZERO_SHOWN {
                        self.fired = true;
                        return Some(PowerEvt::Shutdown);
                    }
                    return None;
                }
                let n = 3 - steps;
                if self.shown != Some(n) {
                    self.shown = Some(n);
                    return Some(PowerEvt::Countdown(n));
                }
                None
            }
            (false, Some(t0)) => {
                let held = now.duration_since(t0);
                let (shown, fired) = (self.shown, self.fired);
                *self = Self::default();
                if fired {
                    None
                } else if shown.is_some() {
                    Some(PowerEvt::Cancelled)
                } else if held >= DEBOUNCE {
                    Some(PowerEvt::Click)
                } else {
                    None
                }
            }
            (false, None) => None,
        }
    }

    /// The button is down and the countdown has not finished (the service ticks fast while this is true).
    pub fn active(&self) -> bool {
        self.down_at.is_some() && !self.fired
    }
}

// ---- service -------------------------------------------------------------------------------------------------------------

/// Hardware lines the service itself holds.
struct Pins {
    amp: Option<crate::gpio::Lines>,
    amp_active_low: bool,
    radar: Option<crate::gpio::Lines>,
}

pub struct PowerSave {
    pub cfg: PowerSaveConfig,
    plan: Mutex<Option<Plan>>,
}

impl PowerSave {
    pub fn new_in(config: &crate::config::Config) -> Self {
        Self {
            cfg: config.section("power_save"),
            plan: Mutex::new(None),
        }
    }

    pub fn plan(&self) -> Option<Plan> {
        *self.plan.lock().unwrap()
    }
}

/// Is this the device (the `pi` build with its GPIO chip)? Only then is the machine really changed.
fn on_device() -> bool {
    cfg!(feature = "pi") && crate::gpio::available()
}

/// Run `homepod-power <args>` as root through `sudo -n`. False when the helper or the sudoers rule is missing.
pub async fn run_helper(args: &[&str]) -> bool {
    if !on_device() {
        tracing::debug!("power: would run homepod-power {}", args.join(" "));
        return true;
    }
    let out = tokio::process::Command::new("sudo")
        .arg("-n")
        .arg(HELPER_BIN)
        .args(args)
        .output()
        .await;
    match out {
        Ok(o) if o.status.success() => true,
        Ok(o) => {
            tracing::warn!(
                "power: homepod-power {} failed: {}",
                args.join(" "),
                String::from_utf8_lossy(&o.stderr).trim()
            );
            false
        }
        Err(e) => {
            tracing::info!("power: homepod-power not available ({e})");
            false
        }
    }
}

async fn run_action(st: &Arc<ServiceState>, pins: &Pins, a: Action) {
    if let Some(args) = helper_args(&a) {
        run_helper(&args).await;
        return;
    }
    match a {
        Action::Usb { on } => {
            let cfg: super::guards::UsbGuardConfig = st.config.section("usb_guard");
            if on_device() {
                let _ = tokio::process::Command::new("uhubctl")
                    .args(super::guards::uhubctl_args(&cfg, on))
                    .output()
                    .await;
            }
        }
        Action::Amp { shutdown } => {
            if let Some(l) = &pins.amp {
                // SD is active low on the PAM8610 board: low = shutdown.
                let _ = l.set(0, shutdown != pins.amp_active_low);
            }
        }
        Action::Radar { powered } => {
            if let Some(l) = &pins.radar {
                let _ = l.set(0, powered);
            }
            st.radar
                .set_suspended(!powered || super::guards::travel_mode());
        }
        Action::HotspotOff => st.net.stop_hotspot().await,
        Action::UnloadLlm => {
            if let Some(ai) = super::offline_ai::global() {
                ai.unload().await;
            }
        }
        _ => {}
    }
}

/// `sync`, then power off through the helper (`systemctl poweroff`; with `POWER_OFF_ON_HALT=1` the board draws ~0.01 W).
/// On a PC it only says so.
pub fn shutdown_now(bus: &Bus, why: &str) {
    if !super::guards::power_off_allowed() {
        tracing::info!("power: would power off here ({why}); ignored: not the device");
        bus.emit(Event::Toast("Power off (ignored on this machine)".into()));
        return;
    }
    tracing::warn!("power: powering off ({why})");
    bus.emit(Event::Toast("Powering off…".into()));
    let _ = std::thread::Builder::new()
        .name("homepot-poweroff".into())
        .spawn(|| {
            let _ = std::process::Command::new("sync").status();
            let ok = std::process::Command::new("sudo")
                .args(["-n", HELPER_BIN, "poweroff"])
                .status()
                .is_ok_and(|s| s.success());
            if !ok {
                let _ = std::process::Command::new("systemctl")
                    .arg("poweroff")
                    .status();
            }
        });
}

/// What the countdown does with one button event. Pure but for the bus: tested with a `Bus`.
pub fn handle_power_evt(bus: &Bus, evt: PowerEvt, ringing: bool) {
    match evt {
        PowerEvt::Click if ringing => bus.send(Command::DismissRinging),
        // In the bag a bump on POWER does nothing; a deliberate hold still shows the countdown.
        PowerEvt::Click if school::buttons_need_hold() => {}
        PowerEvt::Click => bus.send(Command::Standby(!school::standby())),
        PowerEvt::Countdown(n) => bus.emit(Event::PowerCountdown(Some(n))),
        PowerEvt::Cancelled => bus.emit(Event::PowerCountdown(None)),
        PowerEvt::Shutdown => shutdown_now(bus, "POWER held to 0"),
    }
}

fn inputs_now(st: &ServiceState, power: &PowerInfo, hdmi: bool, bt: bool) -> Inputs {
    let lock = school::inputs();
    let c = st.carry.flags();
    Inputs {
        on_battery: super::guards::on_battery(power),
        carry: lock.carry,
        recording: lock.recording,
        audio_muted: !school::audio_allowed_for(&lock),
        standby: lock.standby,
        keep_wifi: c.keep_wifi,
        offline_cores: c.offline_cores,
        hdmi_connected: hdmi,
        bluetooth_in_use: bt,
        usb_wanted: c.usb_on,
        usb_cut: c.usb_cut,
        sun_boost: c.sun_boost,
    }
}

pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    let pcfg: super::power::PowerConfig = st.config.section("power");
    let mut events = st.bus.subscribe();
    let mut commands = st.bus.subscribe_commands();
    rt.spawn(async move {
        use tokio::sync::broadcast::error::RecvError;
        let pins = Pins {
            amp: (pcfg.amp_mute_gpio != 0).then(|| crate::gpio::output(pcfg.amp_mute_gpio, pcfg.amp_mute_active_low, "homepot-amp")).flatten(),
            amp_active_low: pcfg.amp_mute_active_low,
            radar: (pcfg.radar_power_gpio != 0).then(|| crate::gpio::output(pcfg.radar_power_gpio, true, "homepot-radar-power")).flatten(),
        };
        let mut power = PowerInfo::default();
        let mut bt = false;
        let mut ringing = false;
        let mut button = PowerButton::default();
        let mut level = false;
        let mut slow = tokio::time::interval(Duration::from_secs(5));
        let mut fast = tokio::time::interval(Duration::from_millis(50));
        loop {
            let mut replan = false;
            tokio::select! {
                _ = slow.tick() => replan = true,
                _ = fast.tick(), if button.active() => {
                    if let Some(evt) = button.update(level, Instant::now()) {
                        handle_power_evt(&st.bus, evt, ringing);
                    }
                }
                ev = events.recv() => match ev {
                    Ok(Event::Power(p)) => { power = p; replan = true; }
                    Ok(Event::Bluetooth { connected }) => { bt = connected.is_some(); replan = true; }
                    Ok(Event::Ringing(r)) => ringing = r.is_some(),
                    Ok(Event::Lecture(_)) | Ok(Event::Carry(_)) | Ok(Event::School(_)) | Ok(Event::Standby(_)) => replan = true,
                    Ok(_) | Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => break,
                },
                cmd = commands.recv() => match cmd {
                    Ok(Command::PowerButton(down)) => {
                        level = down;
                        if let Some(evt) = button.update(level, Instant::now()) {
                            handle_power_evt(&st.bus, evt, ringing);
                        }
                    }
                    Ok(Command::Standby(on)) => {
                        school::set_standby(on);
                        if on {
                            school::request_sleep();
                            st.music.pause_for_mute();
                        }
                        st.bus.emit(Event::Standby(on));
                        replan = true;
                    }
                    Ok(Command::Quit) => break,
                    Ok(_) | Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => break,
                },
            }
            if !replan {
                continue;
            }
            let next = plan(&st.power_save.cfg, &inputs_now(&st, &power, st.carry.hdmi_connected(), bt));
            let old = st.power_save.plan();
            if old.as_ref() == Some(&next) {
                continue;
            }
            publish(&next);
            *st.power_save.plan.lock().unwrap() = Some(next);
            for a in diff(old.as_ref(), &next) {
                run_action(&st, &pins, a).await;
            }
            // The radar's camera gate: asleep on battery, awake again on wall power.
            if old.map(|o| o.camera) != Some(next.camera) {
                match next.camera {
                    Camera::Gated => st.vision.set_gate(true),
                    Camera::Normal => st.vision.set_gate(false),
                    Camera::Off => {}
                }
            }
            if !next.music_allowed {
                st.music.pause_for_mute();
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> PowerSaveConfig {
        PowerSaveConfig::default()
    }

    fn every_input() -> Vec<Inputs> {
        let mut v = Vec::new();
        for on_battery in [false, true] {
            for carry in [CarryKind::Off, CarryKind::School, CarryKind::General] {
                for recording in [false, true] {
                    for flag in [false, true] {
                        v.push(Inputs {
                            on_battery,
                            carry,
                            recording,
                            audio_muted: flag,
                            standby: flag,
                            keep_wifi: flag,
                            offline_cores: flag,
                            hdmi_connected: flag,
                            bluetooth_in_use: flag,
                            usb_wanted: flag,
                            usb_cut: !flag,
                            sun_boost: flag,
                        });
                    }
                }
            }
        }
        v
    }

    #[test]
    fn the_display_is_60_hz_in_every_plan() {
        assert_eq!(REFRESH_HZ, 60);
        for i in every_input() {
            assert_eq!(plan(&cfg(), &i).refresh_hz, 60, "{i:?}");
            let off = PowerSaveConfig {
                enabled: false,
                ..cfg()
            };
            assert_eq!(plan(&off, &i).refresh_hz, 60, "{i:?}");
        }
        // Both carry modes, on battery.
        for carry in [CarryKind::School, CarryKind::General] {
            assert_eq!(
                plan(
                    &cfg(),
                    &Inputs {
                        on_battery: true,
                        carry,
                        ..Default::default()
                    }
                )
                .refresh_hz,
                60
            );
        }
    }

    #[test]
    fn wall_power_is_full_speed() {
        let p = plan(&cfg(), &Inputs::default());
        assert_eq!(p.cpu, Cpu::Full);
        assert_eq!(Cpu::Full.default_max_khz(), 2_400_000);
        assert_eq!(
            (p.cores, p.brightness, p.screen_sleep_s, p.poll_s),
            (4, None, None, None)
        );
        assert!(
            p.radar_power
                && p.usb_power
                && p.leds_on
                && p.hdmi_on
                && !p.bluetooth_blocked
                && !p.background_frozen
        );
        assert_eq!(p.wifi, Wifi::On);
        assert_eq!(p.camera, Camera::Normal);
        assert_eq!(p.fan_zero_below_c, None);
    }

    #[test]
    fn battery_saves_with_brightness_sleep_and_the_cpu_cap() {
        let p = plan(
            &cfg(),
            &Inputs {
                on_battery: true,
                ..Default::default()
            },
        );
        assert_eq!(p.cpu, Cpu::Battery);
        assert_eq!(p.cpu.governor(), "powersave");
        assert!((1_200_000..=1_500_000).contains(&p.cpu.default_max_khz()));
        let (lo, hi) = p.brightness.unwrap();
        assert!(lo >= 25 && hi <= 40 && lo <= hi);
        assert!((20..=30).contains(&p.screen_sleep_s.unwrap()));
        assert_eq!(
            p.camera,
            Camera::Gated,
            "camera asleep unless the radar asks"
        );
        assert_eq!(p.wifi, Wifi::PowerSave);
        assert!(p.bluetooth_blocked, "unused Bluetooth is blocked");
        assert!(!p.hdmi_on && !p.leds_on && p.aspm_powersave && !p.usb_power);
        assert!((60.0..=65.0).contains(&p.fan_zero_below_c.unwrap()));
        assert_eq!(p.llm_unload_s, 120);
        assert!((300..=600).contains(&p.poll_s.unwrap()));
        // Things in use stay on.
        let used = plan(
            &cfg(),
            &Inputs {
                on_battery: true,
                bluetooth_in_use: true,
                hdmi_connected: true,
                usb_wanted: true,
                ..Default::default()
            },
        );
        assert!(!used.bluetooth_blocked && used.hdmi_on && used.usb_power);
        // The 20 % rule wins over "wanted".
        assert!(
            !plan(
                &cfg(),
                &Inputs {
                    on_battery: true,
                    usb_wanted: true,
                    usb_cut: true,
                    ..Default::default()
                }
            )
            .usb_power
        );
        assert_eq!(clamp_brightness(0.9, p.brightness), 0.40);
        assert_eq!(clamp_brightness(0.1, p.brightness), 0.25);
        assert_eq!(clamp_brightness(0.9, None), 0.9);
    }

    #[test]
    fn a_class_recording_turns_the_camera_off_and_the_fan_silent() {
        for on_battery in [false, true] {
            let p = plan(
                &cfg(),
                &Inputs {
                    recording: true,
                    audio_muted: true,
                    on_battery,
                    ..Default::default()
                },
            );
            assert_eq!(p.camera, Camera::Off);
            assert_eq!(p.fan_zero_below_c, Some(75.0));
            assert!(!p.wake_word && p.amp_shutdown && !p.music_allowed);
        }
    }

    #[test]
    fn school_carry_mode_does_nothing_until_needed() {
        let p = plan(
            &cfg(),
            &Inputs {
                on_battery: true,
                carry: CarryKind::School,
                audio_muted: true,
                ..Default::default()
            },
        );
        assert_eq!(p.cpu, Cpu::School);
        assert_eq!(Cpu::School.default_max_khz(), 1_000_000);
        assert_eq!(p.brightness, Some((30, 30)));
        assert!((15..=20).contains(&p.screen_sleep_s.unwrap()));
        assert_eq!(p.camera, Camera::Off);
        assert!(
            p.amp_shutdown
                && !p.radar_power
                && !p.leds_on
                && !p.usb_power
                && !p.hdmi_on
                && !p.gadget_up
        );
        assert_eq!(p.wifi, Wifi::Blocked);
        assert!(p.bluetooth_blocked && !p.ethernet_up && !p.tailscale_up && !p.hotspot_allowed);
        assert!(
            p.background_frozen
                && p.render_suspended
                && !p.music_allowed
                && !p.wake_word
                && !p.desk_services
        );
        assert_eq!(p.llm_unload_s, 0);
        assert_eq!(p.fan_zero_below_c, Some(65.0));
        assert_eq!(p.cores, 4);
        // The two options.
        let opt = plan(
            &cfg(),
            &Inputs {
                carry: CarryKind::School,
                keep_wifi: true,
                offline_cores: true,
                ..Default::default()
            },
        );
        assert_eq!(opt.wifi, Wifi::PowerSave);
        assert_eq!(opt.cores, 2);
        // Even with a device connected, Bluetooth is blocked in the silent mode.
        assert!(
            plan(
                &cfg(),
                &Inputs {
                    carry: CarryKind::School,
                    bluetooth_in_use: true,
                    ..Default::default()
                }
            )
            .bluetooth_blocked
        );
    }

    #[test]
    fn carry_mode_is_media_ready_and_bluetooth_is_manual_only() {
        let p = plan(
            &cfg(),
            &Inputs {
                on_battery: true,
                carry: CarryKind::General,
                ..Default::default()
            },
        );
        assert!(
            p.music_allowed && p.wake_word && !p.amp_shutdown,
            "speaker and hands-free Dexa stay ready"
        );
        assert!(
            !p.bluetooth_auto_reconnect,
            "#7 is excluded: no automatic Bluetooth reconnect"
        );
        assert!(!p.bluetooth_blocked, "the user may still connect by hand");
        assert_eq!(p.camera, Camera::Off);
        assert!(!p.radar_power && !p.desk_services);
        assert!(
            !p.background_frozen,
            "mail and weather still work on the road"
        );
        assert_eq!(p.brightness, Some((25, 40)));
        // Sunlight boost: 90–100 %, back to the battery range when it is off.
        assert_eq!(
            plan(
                &cfg(),
                &Inputs {
                    on_battery: true,
                    carry: CarryKind::General,
                    sun_boost: true,
                    ..Default::default()
                }
            )
            .brightness,
            Some((90, 100))
        );
        // The power bank: on when wanted, off at the 20 % cut.
        assert!(
            plan(
                &cfg(),
                &Inputs {
                    on_battery: true,
                    carry: CarryKind::General,
                    usb_wanted: true,
                    ..Default::default()
                }
            )
            .usb_power
        );
        assert!(
            !plan(
                &cfg(),
                &Inputs {
                    on_battery: true,
                    carry: CarryKind::General,
                    usb_wanted: true,
                    usb_cut: true,
                    ..Default::default()
                }
            )
            .usb_power
        );
        // School carry has no automatic reconnect either; at home it is allowed.
        assert!(
            !plan(
                &cfg(),
                &Inputs {
                    carry: CarryKind::School,
                    ..Default::default()
                }
            )
            .bluetooth_auto_reconnect
        );
        assert!(plan(&cfg(), &Inputs::default()).bluetooth_auto_reconnect);
    }

    #[test]
    fn only_what_changed_is_applied_and_leaving_restores_everything() {
        let home = plan(&cfg(), &Inputs::default());
        let carry = plan(
            &cfg(),
            &Inputs {
                on_battery: true,
                carry: CarryKind::School,
                audio_muted: true,
                offline_cores: true,
                ..Default::default()
            },
        );
        assert!(diff(Some(&home), &home).is_empty());
        let into = diff(Some(&home), &carry);
        for a in [
            Action::Cpu(Cpu::School),
            Action::Cores(2),
            Action::Wifi(Wifi::Blocked),
            Action::Bluetooth { blocked: true },
            Action::Ethernet { up: false },
            Action::Tailscale { up: false },
            Action::Gadget { up: false },
            Action::Hdmi { on: false },
            Action::Leds { on: false },
            Action::Usb { on: false },
            Action::Amp { shutdown: true },
            Action::Radar { powered: false },
            Action::HotspotOff,
            Action::UnloadLlm,
        ] {
            assert!(into.contains(&a), "missing {a:?}");
        }
        let back = diff(Some(&carry), &home);
        for a in [
            Action::Cpu(Cpu::Full),
            Action::Cores(4),
            Action::Wifi(Wifi::On),
            Action::Bluetooth { blocked: false },
            Action::Ethernet { up: true },
            Action::Tailscale { up: true },
            Action::Leds { on: true },
            Action::Usb { on: true },
            Action::Amp { shutdown: false },
            Action::Radar { powered: true },
        ] {
            assert!(back.contains(&a), "missing {a:?}");
        }
        // Cores come back before the clock is raised (wake-up order).
        assert_eq!(back[0], Action::Cores(4));
        assert_eq!(back[1], Action::Cpu(Cpu::Full));
        // First plan after start: everything is applied.
        assert!(diff(None, &home).len() >= 12);
    }

    #[test]
    fn every_helper_action_is_in_the_allowed_command_list_and_in_the_installer() {
        let allowed = helper_commands();
        let both = [true, false];
        let mut actions = vec![
            Action::Cpu(Cpu::Full),
            Action::Cpu(Cpu::Battery),
            Action::Cpu(Cpu::School),
            Action::Cores(2),
            Action::Cores(4),
            Action::Wifi(Wifi::On),
            Action::Wifi(Wifi::PowerSave),
            Action::Wifi(Wifi::Blocked),
        ];
        for b in both {
            actions.extend([
                Action::Bluetooth { blocked: b },
                Action::Ethernet { up: b },
                Action::Tailscale { up: b },
                Action::Gadget { up: b },
                Action::Hdmi { on: b },
                Action::Leds { on: b },
                Action::Aspm { powersave: b },
            ]);
        }
        for a in &actions {
            let args = helper_args(a).unwrap().join(" ");
            assert!(allowed.contains(&args), "{args} is not allowed");
        }
        assert_eq!(helper_args(&Action::Usb { on: true }), None);
        // The helper script and the sudoers rule know every command.
        let script = include_str!("../../../deploy/power.sh");
        let lib = include_str!("../../../deploy/lib.sh");
        for c in &allowed {
            let (verb, arg) = c.split_once(' ').unwrap_or((c, ""));
            assert!(
                script.contains(&format!("{verb})")),
                "power.sh has no `{verb}`"
            );
            assert!(
                arg.is_empty() || script.contains(arg),
                "power.sh has no `{c}`"
            );
            assert!(lib.contains(c), "lib.sh sudoers rule has no `{c}`");
        }
    }

    fn drive(timeline: &[(u64, bool)], end_ms: u64) -> Vec<(u64, PowerEvt)> {
        let t0 = Instant::now();
        let mut b = PowerButton::default();
        let mut out = Vec::new();
        let mut level = false;
        let mut idx = 0;
        for ms in (0..=end_ms).step_by(10) {
            while idx < timeline.len() && timeline[idx].0 <= ms {
                level = timeline[idx].1;
                idx += 1;
            }
            if let Some(e) = b.update(level, t0 + Duration::from_millis(ms)) {
                out.push((ms, e));
            }
        }
        out
    }

    #[test]
    fn power_single_click_is_standby() {
        assert_eq!(
            drive(&[(0, true), (150, false)], 1000),
            vec![(150, PowerEvt::Click)]
        );
        // A 10 ms glitch is nothing.
        assert_eq!(drive(&[(0, true), (10, false)], 1000), vec![]);
        let bus = Bus::new();
        let mut cmds = bus.subscribe_commands();
        let _g = school::TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        school::test_set(false, false, CarryKind::Off, false);
        handle_power_evt(&bus, PowerEvt::Click, false);
        assert_eq!(cmds.try_recv().unwrap(), Command::Standby(true));
        school::set_standby(true);
        handle_power_evt(&bus, PowerEvt::Click, false);
        assert_eq!(
            cmds.try_recv().unwrap(),
            Command::Standby(false),
            "POWER wakes it again"
        );
        school::set_standby(false);
        // While something rings, the click silences it instead.
        handle_power_evt(&bus, PowerEvt::Click, true);
        assert_eq!(cmds.try_recv().unwrap(), Command::DismissRinging);
        // In the bag (carry mode, screen off) a bump does nothing.
        school::test_set(false, false, CarryKind::General, true);
        handle_power_evt(&bus, PowerEvt::Click, false);
        assert!(cmds.try_recv().is_err());
        school::test_set(false, false, CarryKind::Off, false);
    }

    #[test]
    fn power_hold_counts_3_2_1_0_then_shuts_down() {
        let got = drive(&[(0, true)], 5000);
        assert_eq!(
            got,
            vec![
                (600, PowerEvt::Countdown(3)),
                (1600, PowerEvt::Countdown(2)),
                (2600, PowerEvt::Countdown(1)),
                (3600, PowerEvt::Countdown(0)),
                (4000, PowerEvt::Shutdown)
            ]
        );
        // Still held afterwards: nothing more, and the release is not a click.
        assert_eq!(drive(&[(0, true), (4500, false)], 5000).len(), 5);
    }

    #[test]
    fn power_released_early_cancels_cleanly() {
        for release in [700, 1700, 2700, 3500] {
            let got = drive(&[(0, true), (release, false)], 6000);
            assert_eq!(
                got.last(),
                Some(&(release, PowerEvt::Cancelled)),
                "released at {release} ms"
            );
            assert!(
                !got.iter().any(|(_, e)| *e == PowerEvt::Shutdown),
                "released at {release} ms"
            );
            assert!(!got.iter().any(|(_, e)| *e == PowerEvt::Click));
        }
        // A new hold after a cancel starts again at 3.
        let got = drive(&[(0, true), (1700, false), (2000, true)], 3000);
        assert_eq!(got.last(), Some(&(2600, PowerEvt::Countdown(3))));
    }

    #[test]
    fn the_countdown_goes_to_the_screen_and_a_cancel_clears_it() {
        let bus = Bus::new();
        let mut ev = bus.subscribe();
        for n in [3, 2, 1, 0] {
            handle_power_evt(&bus, PowerEvt::Countdown(n), false);
            assert_eq!(ev.try_recv().unwrap(), Event::PowerCountdown(Some(n)));
        }
        handle_power_evt(&bus, PowerEvt::Cancelled, false);
        assert_eq!(ev.try_recv().unwrap(), Event::PowerCountdown(None));
        // At 0 the shutdown runs; on a development PC it is refused and says so.
        handle_power_evt(&bus, PowerEvt::Shutdown, false);
        assert!(matches!(ev.try_recv().unwrap(), Event::Toast(t) if t.contains("Power")));
    }

    #[test]
    fn the_plan_is_published_for_the_other_services() {
        let p = plan(
            &cfg(),
            &Inputs {
                on_battery: true,
                ..Default::default()
            },
        );
        let _g = school::TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        publish(&p);
        assert_eq!(
            poll_delay(Duration::from_secs(60)),
            Duration::from_secs(480)
        );
        assert_eq!(
            poll_delay(Duration::from_secs(900)),
            Duration::from_secs(900)
        );
        assert_eq!(llm_unload_secs(), 120);
        assert!(!leds_on() && camera_gated() && !frozen());
        assert_eq!(brightness_range(), Some((25, 40)));
        assert_eq!(screen_sleep_secs(), 25);
        assert_eq!(fan_zero_below(), Some(62.0));
        publish(&plan(&cfg(), &Inputs::default()));
        assert_eq!(poll_delay(Duration::from_secs(60)), Duration::from_secs(60));
        assert!(leds_on() && !camera_gated() && bluetooth_auto_reconnect());
        assert_eq!(
            (brightness_range(), screen_sleep_secs(), fan_zero_below()),
            (None, 0, None)
        );
    }
}
