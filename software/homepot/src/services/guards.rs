//! Power and thermal guards for the Pi 5. Each one is a no-op when its sysfs path or tool is missing
//! (a desktop PC has none of them), and each decision is a pure function so it is tested without hardware.
//!
//! * fan pause     the cooler PWM goes to 0 while the mic is listening, in a call or recording a meeting,
//!                 only while the CPU is below 75 °C; automatic control always comes back
//! * USB cut-off   on a power bank with 20 % or less left, `uhubctl` switches the USB-A ports off (`cut`)
//!                 or only warns (`warn`); they come back when wall power returns
//! * travel mode   one tap: camera, radar, hotspot, LEDs off, screen dimmed, CPU capped; reversible
//! * outage alert  wall power lost unexpectedly: `Event::UrgentAlert` and a toast
//! * power hold    POWER held 4 s: `sync`, then `poweroff` (the device only, never a development PC)
//!
//! Config sections: `[fan_guard]`, `[usb_guard]`, `[travel_mode]`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::bus::{Bus, Command, Event, PowerInfo, VoiceState};
use crate::services::ServiceState;

// ------------------------------------------------------------------ config

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct FanGuardConfig {
    pub enabled: bool,
    /// The fan always runs on its own at and above this temperature.
    pub max_temp_c: f32,
}

impl Default for FanGuardConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            max_temp_c: 75.0,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct UsbGuardConfig {
    pub enabled: bool,
    /// "cut" switches the USB-A ports off; "warn" only raises an alert.
    pub mode: String,
    /// Cut or warn at this charge or lower, on battery only.
    pub percent: f32,
    /// `uhubctl -l`: hub location (empty = uhubctl default).
    pub location: String,
    /// `uhubctl -p`: ports (empty = all ports of the hub).
    pub ports: String,
}

impl Default for UsbGuardConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            mode: "cut".into(),
            percent: 20.0,
            location: String::new(),
            ports: String::new(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct TravelModeConfig {
    pub governor: String,
    /// CPU frequency cap in kHz.
    pub max_khz: u64,
    /// Screen brightness while on (0.05..=1.0).
    pub brightness: f32,
}

impl Default for TravelModeConfig {
    fn default() -> Self {
        Self {
            governor: "powersave".into(),
            max_khz: 1_000_000,
            brightness: 0.15,
        }
    }
}

// ------------------------------------------------------------------ shared flags

static TRAVEL_ON: AtomicBool = AtomicBool::new(false);
static IN_CALL: AtomicBool = AtomicBool::new(false);

/// Travel / Flight battery saver is on (the LED thread and the radar read this).
pub fn travel_mode() -> bool {
    TRAVEL_ON.load(Ordering::Relaxed)
}

/// A call (a Matrix voice call) is running: the fan stays quiet.
pub fn set_in_call(on: bool) {
    IN_CALL.store(on, Ordering::Relaxed);
}

// ------------------------------------------------------------------ (a) fan pause

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FanAction {
    Keep,
    Pause,
    Restore,
}

/// A paused fan only starts again from 5 degrees below the limit, so it does not flap at the edge.
const FAN_HYSTERESIS_C: f32 = 5.0;

/// The battery saver's fan hold on top of the normal "quiet" rule: with a hold the fan is paused below the hold's
/// temperature whatever else is going on.
pub fn fan_hold(quiet: bool, max_temp_c: f32, hold_below_c: Option<f32>) -> (bool, f32) {
    match hold_below_c {
        Some(t) => (true, t),
        None => (quiet, max_temp_c),
    }
}

/// `quiet` = the mic is listening, a call runs or a meeting records. Unknown temperature never pauses.
pub fn fan_decision(quiet: bool, temp_c: Option<f32>, paused: bool, max_temp_c: f32) -> FanAction {
    let Some(t) = temp_c else {
        return if paused {
            FanAction::Restore
        } else {
            FanAction::Keep
        };
    };
    if t >= max_temp_c || !quiet {
        return if paused {
            FanAction::Restore
        } else {
            FanAction::Keep
        };
    }
    if !paused && t < max_temp_c - FAN_HYSTERESIS_C {
        FanAction::Pause
    } else {
        FanAction::Keep
    }
}

/// The Pi 5 cooler's hwmon files. `root` is `/sys/class/hwmon` (a temp dir in tests).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FanPaths {
    pub pwm: PathBuf,
    pub enable: PathBuf,
}

pub fn find_fan(root: &Path) -> Option<FanPaths> {
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(root)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .collect();
    dirs.sort();
    dirs.into_iter().find_map(|d| {
        let (pwm, enable) = (d.join("pwm1"), d.join("pwm1_enable"));
        (pwm.is_file() && enable.is_file()).then_some(FanPaths { pwm, enable })
    })
}

/// Holds the fan paused; puts it back to automatic control on drop (exit, panic unwinding, shutdown).
pub struct FanGuard {
    paths: FanPaths,
    paused: bool,
}

impl FanGuard {
    pub fn new(paths: FanPaths) -> Self {
        Self {
            paths,
            paused: false,
        }
    }

    pub fn paused(&self) -> bool {
        self.paused
    }

    pub fn pause(&mut self) {
        // 1 = manual, then speed 0.
        if std::fs::write(&self.paths.enable, "1").is_ok()
            && std::fs::write(&self.paths.pwm, "0").is_ok()
        {
            self.paused = true;
        } else {
            self.restore();
        }
    }

    pub fn restore(&mut self) {
        // 2 = automatic (the kernel's thermal control).
        let _ = std::fs::write(&self.paths.enable, "2");
        self.paused = false;
    }
}

impl Drop for FanGuard {
    fn drop(&mut self) {
        if self.paused {
            self.restore();
        }
    }
}

pub fn read_cpu_temp(zone_root: &Path) -> Option<f32> {
    let raw = std::fs::read_to_string(zone_root.join("thermal_zone0/temp")).ok()?;
    Some(raw.trim().parse::<f32>().ok()? / 1000.0)
}

// ------------------------------------------------------------------ (b) USB power-bank cut-off

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsbMode {
    Cut,
    Warn,
}

impl UsbMode {
    pub fn parse(text: &str) -> Self {
        if text.trim().eq_ignore_ascii_case("warn") {
            Self::Warn
        } else {
            Self::Cut
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsbAction {
    Keep,
    /// Switch the ports off.
    Cut,
    /// Wall power is back: switch them on / allow a new warning.
    Restore,
    Warn,
}

/// On battery at or below the threshold: cut (or warn once). Wall power again: restore.
/// `done` = the ports are already cut / the warning was already given.
pub fn usb_decision(
    mode: UsbMode,
    on_battery: bool,
    percent: f32,
    threshold: f32,
    done: bool,
) -> UsbAction {
    if !on_battery {
        return if done {
            UsbAction::Restore
        } else {
            UsbAction::Keep
        };
    }
    if percent <= threshold && !done {
        return match mode {
            UsbMode::Cut => UsbAction::Cut,
            UsbMode::Warn => UsbAction::Warn,
        };
    }
    UsbAction::Keep
}

/// The pack is really discharging (not charging, not idle on a wall adapter).
pub fn on_battery(p: &PowerInfo) -> bool {
    p.available && !p.charging && p.current_a > 0.05
}

/// `uhubctl` arguments to switch the hub ports on or off.
pub fn uhubctl_args(cfg: &UsbGuardConfig, on: bool) -> Vec<String> {
    let mut args = vec!["-a".to_owned(), if on { "on" } else { "off" }.to_owned()];
    if !cfg.location.trim().is_empty() {
        args.extend(["-l".to_owned(), cfg.location.trim().to_owned()]);
    }
    if !cfg.ports.trim().is_empty() {
        args.extend(["-p".to_owned(), cfg.ports.trim().to_owned()]);
    }
    args
}

// ------------------------------------------------------------------ (c) travel mode

/// What travel mode changed, so it can be put back (also after a restart).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TravelSaved {
    pub on: bool,
    pub brightness: Option<f32>,
    pub vision_enabled: Option<bool>,
    pub governor: Option<String>,
    pub max_khz: Option<String>,
}

fn cpu_dirs(root: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                n.starts_with("cpu") && n[3..].chars().all(|c| c.is_ascii_digit()) && n.len() > 3
            })
        })
        .map(|p| p.join("cpufreq"))
        .filter(|p| p.is_dir())
        .collect();
    v.sort();
    v
}

/// Cap the CPU: governor and `scaling_max_freq` of every core. `root` is `/sys/devices/system/cpu`.
/// Remembers the old values in `saved`. Returns false when there is no cpufreq (desktop VM, no permission).
pub fn cpu_cap(root: &Path, cfg: &TravelModeConfig, saved: &mut TravelSaved) -> bool {
    let dirs = cpu_dirs(root);
    let Some(first) = dirs.first() else {
        return false;
    };
    if saved.governor.is_none() {
        saved.governor = std::fs::read_to_string(first.join("scaling_governor"))
            .ok()
            .map(|s| s.trim().to_owned());
        saved.max_khz = std::fs::read_to_string(first.join("scaling_max_freq"))
            .ok()
            .map(|s| s.trim().to_owned());
    }
    let mut ok = false;
    for d in &dirs {
        ok |= std::fs::write(d.join("scaling_governor"), &cfg.governor).is_ok();
        ok |= std::fs::write(d.join("scaling_max_freq"), cfg.max_khz.to_string()).is_ok();
    }
    ok
}

/// Undo [`cpu_cap`].
pub fn cpu_uncap(root: &Path, saved: &TravelSaved) {
    for d in cpu_dirs(root) {
        if let Some(g) = &saved.governor {
            let _ = std::fs::write(d.join("scaling_governor"), g);
        }
        if let Some(f) = &saved.max_khz {
            let _ = std::fs::write(d.join("scaling_max_freq"), f);
        }
    }
}

fn travel_path(data_dir: &Path) -> PathBuf {
    data_dir.join("state").join("travel_mode.json")
}

pub fn load_travel(data_dir: &Path) -> TravelSaved {
    std::fs::read_to_string(travel_path(data_dir))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_travel(data_dir: &Path, saved: &TravelSaved) {
    let path = travel_path(data_dir);
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(json) = serde_json::to_string(saved) {
        let _ = std::fs::write(path, json);
    }
}

/// Switch travel mode. `cpu_root` is `/sys/devices/system/cpu` (a temp dir in tests).
pub async fn set_travel_mode(st: &Arc<ServiceState>, on: bool, cpu_root: &Path) {
    let cfg: TravelModeConfig = st.config.section("travel_mode");
    let mut saved = load_travel(&st.data_dir);
    if on == saved.on && on == travel_mode() {
        return;
    }
    if on {
        saved.on = true;
        saved.brightness = Some(st.settings.snapshot().ui.brightness);
        saved.vision_enabled = Some(st.vision.snapshot().enabled);
        cpu_cap(cpu_root, &cfg, &mut saved);
        save_travel(&st.data_dir, &saved);
        TRAVEL_ON.store(true, Ordering::Relaxed);
        let _ = st.vision.apply_patch(crate::services::vision::VisionPatch {
            enabled: Some(false),
            ..Default::default()
        });
        st.vision.set_gate(true);
        st.radar.set_suspended(true);
        st.net.stop_hotspot().await;
        st.bus
            .send(Command::SetBrightness(cfg.brightness.clamp(0.05, 1.0)));
        st.bus.emit(Event::Toast("Travel mode on".into()));
    } else {
        TRAVEL_ON.store(false, Ordering::Relaxed);
        cpu_uncap(cpu_root, &saved);
        if saved.vision_enabled == Some(true) {
            let _ = st.vision.apply_patch(crate::services::vision::VisionPatch {
                enabled: Some(true),
                ..Default::default()
            });
        }
        st.vision.set_gate(false);
        st.radar.set_suspended(false);
        if let Some(b) = saved.brightness {
            st.bus.send(Command::SetBrightness(b));
        }
        save_travel(&st.data_dir, &TravelSaved::default());
        st.bus.emit(Event::Toast("Travel mode off".into()));
    }
    st.bus.emit(Event::TravelMode(on));
}

// ------------------------------------------------------------------ (d) outage alert and power hold

/// Wall power lost: on battery for two readings in a row after at least 20 s of wall power.
#[derive(Debug, Default)]
pub struct OutageDetector {
    plugged_since: Option<Instant>,
    /// Was there steady wall power right before the current run of battery readings?
    had_wall_power: bool,
    battery_readings: u32,
    alerted: bool,
}

impl OutageDetector {
    /// Feed each power reading. Returns true once per outage.
    pub fn update(&mut self, p: &PowerInfo, now: Instant) -> bool {
        if !p.available {
            *self = Self::default();
            return false;
        }
        if on_battery(p) {
            if self.battery_readings == 0 {
                self.had_wall_power = self
                    .plugged_since
                    .is_some_and(|t| now.duration_since(t) >= Duration::from_secs(20));
                self.plugged_since = None;
            }
            self.battery_readings += 1;
            if self.battery_readings >= 2 && self.had_wall_power && !self.alerted {
                self.alerted = true;
                return true;
            }
        } else {
            self.battery_readings = 0;
            self.alerted = false;
            self.plugged_since.get_or_insert(now);
        }
        false
    }
}

/// POWER held for 4 seconds.
#[derive(Debug, Default)]
pub struct PowerHold {
    since: Option<Instant>,
    fired: bool,
}

pub const POWER_HOLD: Duration = Duration::from_secs(4);

impl PowerHold {
    /// Feed the button state every poll. True exactly once per hold, at the 4 s mark.
    pub fn update(&mut self, pressed: bool, now: Instant) -> bool {
        if !pressed {
            *self = Self::default();
            return false;
        }
        let since = *self.since.get_or_insert(now);
        if !self.fired && now.duration_since(since) >= POWER_HOLD {
            self.fired = true;
            return true;
        }
        false
    }
}

/// Powering off is only ever allowed on the device itself: the `pi` build with a GPIO chip present.
pub fn power_off_allowed() -> bool {
    cfg!(feature = "pi") && crate::gpio::available()
}

/// `sync`, then `poweroff`. On a PC (or the simulator) it only logs.
pub fn power_off_now(bus: &Bus) {
    if !power_off_allowed() {
        tracing::info!("power hold: would power off here (ignored: not the device)");
        bus.emit(Event::Toast("Power off (ignored on this machine)".into()));
        return;
    }
    crate::services::power_save::shutdown_now(bus, "power hold");
}

// ------------------------------------------------------------------ service

pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    let fan_cfg: FanGuardConfig = st.config.section("fan_guard");
    let usb_cfg: UsbGuardConfig = st.config.section("usb_guard");
    let mut events = st.bus.subscribe();
    let mut commands = st.bus.subscribe_commands();

    // Travel mode survives a restart.
    let resumed = load_travel(&st.data_dir).on;

    rt.spawn(async move {
        use tokio::sync::broadcast::error::RecvError;
        let cpu_root = PathBuf::from("/sys/devices/system/cpu");
        if resumed {
            tracing::info!("travel mode was on: staying in travel mode");
            TRAVEL_ON.store(false, Ordering::Relaxed); // let set_travel_mode apply everything again
            set_travel_mode(&st, true, &cpu_root).await;
        }
        let mut fan = if fan_cfg.enabled { find_fan(Path::new("/sys/class/hwmon")).map(FanGuard::new) } else { None };
        let usb_mode = UsbMode::parse(&usb_cfg.mode);
        let mut listening = false;
        let mut power = PowerInfo::default();
        let mut usb_done = false;
        let mut usb_tool_missing = false;
        let mut outage = OutageDetector::default();
        let mut tick = tokio::time::interval(Duration::from_secs(5));
        loop {
            tokio::select! {
                ev = events.recv() => match ev {
                    Ok(Event::Voice(v)) => listening = v == VoiceState::Listening,
                    Ok(Event::Power(p)) => {
                        if outage.update(&p, Instant::now()) {
                            let body = format!("Wall power was lost. Running on battery ({:.0}%).", p.percent);
                            st.bus.emit(Event::UrgentAlert { title: "Power outage".into(), body });
                            st.bus.emit(Event::WakeScreen);
                            st.bus.emit(Event::Toast("Power outage: on battery".into()));
                        }
                        if usb_cfg.enabled {
                            let on_bat = on_battery(&p);
                            match usb_decision(usb_mode, on_bat, p.percent, usb_cfg.percent, usb_done) {
                                UsbAction::Cut => {
                                    usb_done = true;
                                    st.bus.emit(Event::UrgentAlert { title: "Battery low".into(), body: format!("{:.0}% left: USB ports switched off to save power.", p.percent) });
                                    if !usb_tool_missing && !run_uhubctl(&usb_cfg, false).await { usb_tool_missing = true; }
                                }
                                UsbAction::Warn => {
                                    usb_done = true;
                                    st.bus.emit(Event::UrgentAlert { title: "Battery low".into(), body: format!("{:.0}% left. Plug in soon.", p.percent) });
                                }
                                UsbAction::Restore => {
                                    usb_done = false;
                                    if usb_mode == UsbMode::Cut && !usb_tool_missing && !run_uhubctl(&usb_cfg, true).await { usb_tool_missing = true; }
                                }
                                UsbAction::Keep => {}
                            }
                        }
                        power = p;
                    }
                    Ok(_) | Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => break,
                },
                cmd = commands.recv() => match cmd {
                    Ok(Command::SetTravelMode(on)) => set_travel_mode(&st, on, &cpu_root).await,
                    Ok(Command::Quit) => break,
                    Ok(_) | Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => break,
                },
                _ = tick.tick() => {
                    if let Some(f) = fan.as_mut() {
                        let quiet = listening || IN_CALL.load(Ordering::Relaxed) || crate::services::meetings::recording();
                        let temp = read_cpu_temp(Path::new("/sys/class/thermal"));
                        // Battery saver: 0 RPM below its limit (75 °C while a class records, 60–65 °C on battery and in the bag).
                        let (quiet, max_temp_c) = fan_hold(quiet, fan_cfg.max_temp_c, crate::services::power_save::fan_zero_below());
                        match fan_decision(quiet, temp, f.paused(), max_temp_c) {
                            FanAction::Pause => f.pause(),
                            FanAction::Restore => {
                                if let Some(t) = temp.filter(|t| *t >= max_temp_c) {
                                    crate::services::health::report("guard", "guards", &format!("Too hot ({t:.0} \u{b0}C): the quiet fan mode was ended"));
                                }
                                f.restore();
                            }
                            FanAction::Keep => {}
                        }
                    }
                }
            }
        }
        let _ = power;
        // `fan` drops here and puts the cooler back to automatic control.
    });
}

/// Run `uhubctl`; false when the tool is missing (then it is not tried again).
async fn run_uhubctl(cfg: &UsbGuardConfig, on: bool) -> bool {
    match tokio::process::Command::new("uhubctl")
        .args(uhubctl_args(cfg, on))
        .output()
        .await
    {
        Ok(out) => {
            if !out.status.success() {
                tracing::warn!("uhubctl exited with {}", out.status);
                crate::services::health::report(
                    "guard",
                    "guards",
                    &format!("USB power switch (uhubctl) failed: {}", out.status),
                );
            }
            true
        }
        Err(e) => {
            tracing::info!("uhubctl not available ({e}); USB power cut-off is off");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("homepot-guards-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn fan_pauses_only_when_quiet_and_cool() {
        use FanAction::*;
        assert_eq!(fan_decision(true, Some(60.0), false, 75.0), Pause);
        assert_eq!(fan_decision(false, Some(60.0), false, 75.0), Keep);
        // Hot: never pause, and restore a paused fan.
        assert_eq!(fan_decision(true, Some(75.0), false, 75.0), Keep);
        assert_eq!(fan_decision(true, Some(75.0), true, 75.0), Restore);
        assert_eq!(fan_decision(true, Some(90.0), true, 75.0), Restore);
        // Quiet time over: restore.
        assert_eq!(fan_decision(false, Some(50.0), true, 75.0), Restore);
        // Staying paused while quiet and cool; no flapping near the limit.
        assert_eq!(fan_decision(true, Some(72.0), true, 75.0), Keep);
        assert_eq!(fan_decision(true, Some(72.0), false, 75.0), Keep);
        // Unknown temperature is never a reason to pause.
        assert_eq!(fan_decision(true, None, false, 75.0), Keep);
        assert_eq!(fan_decision(true, None, true, 75.0), Restore);
    }

    #[test]
    fn fan_files_are_found_paused_and_restored() {
        let root = temp("fan");
        assert_eq!(find_fan(&root), None);
        assert_eq!(find_fan(&root.join("nope")), None);
        let hw = root.join("hwmon2");
        std::fs::create_dir_all(root.join("hwmon0")).unwrap();
        std::fs::create_dir_all(&hw).unwrap();
        std::fs::write(hw.join("pwm1"), "120").unwrap();
        std::fs::write(hw.join("pwm1_enable"), "2").unwrap();
        let paths = find_fan(&root).expect("fan found");
        let mut g = FanGuard::new(paths);
        g.pause();
        assert!(g.paused());
        assert_eq!(std::fs::read_to_string(hw.join("pwm1")).unwrap(), "0");
        assert_eq!(
            std::fs::read_to_string(hw.join("pwm1_enable")).unwrap(),
            "1"
        );
        g.restore();
        assert_eq!(
            std::fs::read_to_string(hw.join("pwm1_enable")).unwrap(),
            "2"
        );
        // Dropping a paused guard puts the fan back too.
        g.pause();
        drop(g);
        assert_eq!(
            std::fs::read_to_string(hw.join("pwm1_enable")).unwrap(),
            "2"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn cpu_temperature_is_read_in_degrees() {
        let root = temp("temp");
        assert_eq!(read_cpu_temp(&root), None);
        std::fs::create_dir_all(root.join("thermal_zone0")).unwrap();
        std::fs::write(root.join("thermal_zone0/temp"), "61250\n").unwrap();
        assert_eq!(read_cpu_temp(&root), Some(61.25));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn usb_cut_only_on_battery_and_low() {
        use UsbAction::*;
        let cut = |bat, pct, done| usb_decision(UsbMode::Cut, bat, pct, 20.0, done);
        assert_eq!(cut(true, 50.0, false), Keep);
        assert_eq!(cut(true, 20.0, false), Cut);
        assert_eq!(cut(true, 12.0, true), Keep, "already cut");
        // Plugged in: nothing to do while nothing was cut; restore after a cut.
        assert_eq!(cut(false, 10.0, false), Keep);
        assert_eq!(cut(false, 10.0, true), Restore);
        // Warn mode warns once, and warns again after a charge.
        assert_eq!(usb_decision(UsbMode::Warn, true, 15.0, 20.0, false), Warn);
        assert_eq!(usb_decision(UsbMode::Warn, true, 15.0, 20.0, true), Keep);
        assert_eq!(
            usb_decision(UsbMode::Warn, false, 15.0, 20.0, true),
            Restore
        );
        assert_eq!(UsbMode::parse("warn"), UsbMode::Warn);
        assert_eq!(UsbMode::parse("cut"), UsbMode::Cut);
        assert_eq!(UsbMode::parse("anything"), UsbMode::Cut);
    }

    #[test]
    fn battery_detection_and_uhubctl_arguments() {
        let p = |charging: bool, a: f32| PowerInfo {
            available: true,
            charging,
            current_a: a,
            ..Default::default()
        };
        assert!(on_battery(&p(false, 0.6)));
        assert!(!on_battery(&p(true, -1.0)));
        assert!(!on_battery(&p(false, 0.0)), "idle on a wall adapter");
        assert!(
            !on_battery(&PowerInfo {
                current_a: 1.0,
                ..Default::default()
            }),
            "no sensor"
        );
        let cfg = UsbGuardConfig {
            location: "2".into(),
            ports: "1-4".into(),
            ..Default::default()
        };
        assert_eq!(
            uhubctl_args(&cfg, false),
            ["-a", "off", "-l", "2", "-p", "1-4"]
        );
        assert_eq!(uhubctl_args(&UsbGuardConfig::default(), true), ["-a", "on"]);
    }

    #[test]
    fn travel_mode_caps_and_restores_the_cpu() {
        let root = temp("cpu");
        for i in 0..2 {
            let d = root.join(format!("cpu{i}/cpufreq"));
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("scaling_governor"), "ondemand\n").unwrap();
            std::fs::write(d.join("scaling_max_freq"), "2400000\n").unwrap();
        }
        std::fs::create_dir_all(root.join("cpuidle")).unwrap(); // not a core
        let cfg = TravelModeConfig::default();
        let mut saved = TravelSaved::default();
        assert!(cpu_cap(&root, &cfg, &mut saved));
        for i in 0..2 {
            let d = root.join(format!("cpu{i}/cpufreq"));
            assert_eq!(
                std::fs::read_to_string(d.join("scaling_governor")).unwrap(),
                "powersave"
            );
            assert_eq!(
                std::fs::read_to_string(d.join("scaling_max_freq")).unwrap(),
                "1000000"
            );
        }
        assert_eq!(saved.governor.as_deref(), Some("ondemand"));
        // A second cap keeps the first saved values.
        assert!(cpu_cap(&root, &cfg, &mut saved));
        assert_eq!(saved.max_khz.as_deref(), Some("2400000"));
        cpu_uncap(&root, &saved);
        let d = root.join("cpu1/cpufreq");
        assert_eq!(
            std::fs::read_to_string(d.join("scaling_governor")).unwrap(),
            "ondemand"
        );
        assert_eq!(
            std::fs::read_to_string(d.join("scaling_max_freq")).unwrap(),
            "2400000"
        );
        // No cpufreq at all (a desktop VM): nothing happens.
        let empty = temp("cpu-none");
        assert!(!cpu_cap(&empty, &cfg, &mut TravelSaved::default()));
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&empty);
    }

    #[test]
    fn travel_state_survives_a_restart() {
        let dir = temp("travel");
        assert_eq!(load_travel(&dir), TravelSaved::default());
        let s = TravelSaved {
            on: true,
            brightness: Some(0.8),
            vision_enabled: Some(true),
            governor: Some("ondemand".into()),
            max_khz: None,
        };
        save_travel(&dir, &s);
        assert_eq!(load_travel(&dir), s);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn outage_needs_wall_power_first_then_two_battery_readings() {
        let t0 = Instant::now();
        let wall = PowerInfo {
            available: true,
            charging: true,
            current_a: -0.8,
            percent: 80.0,
            ..Default::default()
        };
        let bat = PowerInfo {
            available: true,
            charging: false,
            current_a: 0.6,
            percent: 79.0,
            ..Default::default()
        };
        let s = |n: u64| t0 + Duration::from_secs(n);
        // Started on battery: that is not an outage.
        let mut d = OutageDetector::default();
        assert!(!d.update(&bat, s(0)) && !d.update(&bat, s(6)) && !d.update(&bat, s(12)));
        // Plugged in for a while, then lost: alert on the second battery reading, only once.
        let mut d = OutageDetector::default();
        assert!(!d.update(&wall, s(0)));
        assert!(!d.update(&wall, s(30)));
        assert!(!d.update(&bat, s(36)), "one reading could be a glitch");
        assert!(d.update(&bat, s(42)));
        assert!(!d.update(&bat, s(48)));
        // Power back, then lost again: a new alert.
        assert!(!d.update(&wall, s(60)));
        assert!(!d.update(&wall, s(90)));
        assert!(!d.update(&bat, s(96)));
        assert!(d.update(&bat, s(102)));
        // Plugged in only 6 s ago does not count (a loose plug).
        let mut d = OutageDetector::default();
        assert!(!d.update(&wall, s(0)));
        assert!(!d.update(&bat, s(6)));
        assert!(!d.update(&bat, s(12)));
        // No sensor resets everything.
        assert!(!d.update(&PowerInfo::default(), s(20)));
    }

    #[test]
    fn power_hold_fires_once_after_four_seconds() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut h = PowerHold::default();
        assert!(!h.update(true, at(0)));
        assert!(!h.update(true, at(3900)));
        assert!(h.update(true, at(4000)));
        assert!(!h.update(true, at(6000)), "only once per hold");
        assert!(!h.update(false, at(6100)));
        // Released early: nothing, and a new hold starts from zero.
        assert!(!h.update(true, at(7000)));
        assert!(!h.update(false, at(9000)));
        assert!(!h.update(true, at(10000)));
        assert!(h.update(true, at(14000)));
    }

    #[test]
    fn power_off_is_never_allowed_on_a_pc_build() {
        // Development builds do not have the `pi` feature, and a PC has no header chip.
        if !cfg!(feature = "pi") {
            assert!(!power_off_allowed());
        }
        power_off_now(&Bus::new()); // logs only here
    }
}
