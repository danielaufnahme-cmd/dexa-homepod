//! Live battery & power analytics (#5).
//!
//! Reads the INA219 on `/dev/i2c-1` (3S Li-ion pack), and from bus voltage + shunt current works out
//! the power draw in watts, a smoothed time-remaining estimate and the charge cycle count.
//! One sample a minute is kept for 24 hours in `<data_dir>/state/power_history.json`.
//! Optionally drives the D4184 charge-cutoff MOSFET through a GPIO line (character device).
//!
//! On a desktop there is no sensor: `PowerInfo.available` stays false and nothing else happens.
//! `HOMEPOT_FAKE_POWER=1` feeds a made-up discharging battery for trying the chart and the UI.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::bus::{Bus, Event, PowerInfo};
use crate::config::Config;

const HISTORY_SAMPLES: usize = 24 * 60; // one a minute for 24 h
const READ_EVERY: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct PowerConfig {
    pub i2c_bus: String,
    pub address: u16,
    pub shunt_ohms: f32,
    /// Cells in series (3S = 12.6 V full).
    pub cells: u32,
    /// Capacity of one parallel group in mAh (Samsung 35E = 3500).
    pub capacity_mah: f32,
    /// Flip the sign if the shunt is wired the other way round (positive must mean discharging).
    pub invert_current: bool,
    /// BCM pin of the D4184 charge-cutoff gate; 0 = not fitted.
    pub charge_cutoff_gpio: u32,
    pub charge_cutoff_active_high: bool,
    /// BCM pin on the PAM8610 amplifier's SD / MUTE input; 0 = not wired (recommended: GPIO 13, pin 33).
    /// The amplifier is put into shutdown whenever the device is silent (school mode, School Carry Mode).
    pub amp_mute_gpio: u32,
    /// SD is active low on the usual PAM8610 boards (low = shutdown).
    pub amp_mute_active_low: bool,
    /// BCM pin that switches the LD2410C radar supply; 0 = not wired (recommended: GPIO 4, pin 7). High = powered.
    pub radar_power_gpio: u32,
}

impl Default for PowerConfig {
    fn default() -> Self {
        Self {
            i2c_bus: "/dev/i2c-1".into(),
            address: 0x40,
            shunt_ohms: 0.1,
            cells: 3,
            capacity_mah: 3500.0,
            invert_current: false,
            charge_cutoff_gpio: 0,
            charge_cutoff_active_high: true,
            amp_mute_gpio: 0,
            amp_mute_active_low: true,
            radar_power_gpio: 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PowerSample {
    /// Unix seconds.
    pub t: i64,
    pub v: f32,
    pub w: f32,
    pub pct: f32,
    pub charging: bool,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct PowerStore {
    discharged_ah: f64,
    history: VecDeque<PowerSample>,
}

/// Resting Li-ion cell voltage -> state of charge.
const CELL_CURVE: [(f32, f32); 12] = [
    (3.00, 0.0),
    (3.30, 3.0),
    (3.50, 10.0),
    (3.62, 20.0),
    (3.70, 30.0),
    (3.75, 40.0),
    (3.80, 50.0),
    (3.85, 60.0),
    (3.92, 70.0),
    (4.00, 80.0),
    (4.10, 90.0),
    (4.20, 100.0),
];

pub fn cell_percent(cell_v: f32) -> f32 {
    if cell_v <= CELL_CURVE[0].0 {
        return 0.0;
    }
    for pair in CELL_CURVE.windows(2) {
        let ((v0, p0), (v1, p1)) = (pair[0], pair[1]);
        if cell_v <= v1 {
            return p0 + (p1 - p0) * (cell_v - v0) / (v1 - v0);
        }
    }
    100.0
}

pub fn format_runtime(minutes: u32) -> String {
    format!("{}:{:02}", minutes / 60, minutes % 60)
}

/// Turns raw (volts, amps) readings into `PowerInfo`. No I/O, so it is tested directly.
pub struct PowerEstimator {
    cells: f32,
    capacity_ah: f32,
    ema_watts: Option<f32>,
    ema_pct: Option<f32>,
    pub discharged_ah: f64,
}

impl PowerEstimator {
    pub fn new(cfg: &PowerConfig, discharged_ah: f64) -> Self {
        Self {
            cells: cfg.cells.max(1) as f32,
            capacity_ah: (cfg.capacity_mah / 1000.0).max(0.1),
            ema_watts: None,
            ema_pct: None,
            discharged_ah,
        }
    }

    /// `amps` > 0 = discharging, < 0 = charging. `dt_s` = seconds since the last reading.
    pub fn update(&mut self, volts: f32, amps: f32, dt_s: f32) -> PowerInfo {
        let watts = volts * amps.abs();
        let charging = amps < -0.05;
        // Under load the pack sags (about 40 mΩ a cell): add it back before reading the curve.
        let rest_v = volts + amps * 0.04 * self.cells;
        let raw_pct = cell_percent(rest_v / self.cells);

        let a_w = (dt_s / 90.0).clamp(0.01, 1.0);
        let a_p = (dt_s / 180.0).clamp(0.01, 1.0);
        let ema_w = self.ema_watts.map_or(watts, |e| e + (watts - e) * a_w);
        let ema_p = self.ema_pct.map_or(raw_pct, |e| e + (raw_pct - e) * a_p);
        self.ema_watts = Some(ema_w);
        self.ema_pct = Some(ema_p);

        if amps > 0.0 {
            self.discharged_ah += (amps * dt_s / 3600.0) as f64;
        }
        let capacity_wh = self.capacity_ah * 3.6 * self.cells;
        let runtime_min = (!charging && ema_w > 0.2).then(|| {
            ((ema_p / 100.0) * capacity_wh / ema_w * 60.0)
                .round()
                .clamp(0.0, 99.0 * 60.0) as u32
        });

        PowerInfo {
            available: true,
            percent: ema_p.clamp(0.0, 100.0),
            voltage: volts,
            current_a: amps,
            watts,
            charging,
            runtime_min,
            cycles: (self.discharged_ah / self.capacity_ah as f64) as u32,
        }
    }
}

// ------------------------------------------------------------------ sensors

trait Sensor: Send {
    /// (bus volts, amps with positive = discharging)
    fn read(&mut self) -> Option<(f32, f32)>;
}

#[cfg(target_os = "linux")]
struct Ina219 {
    file: std::fs::File,
    shunt_ohms: f32,
    invert: bool,
}

#[cfg(target_os = "linux")]
impl Ina219 {
    const I2C_SLAVE: libc::c_ulong = 0x0703;

    fn open(cfg: &PowerConfig) -> Option<Self> {
        use std::os::fd::AsRawFd;
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&cfg.i2c_bus)
            .ok()?;
        // SAFETY: plain ioctl on a file descriptor we own; the argument is the 7-bit address.
        let rc = unsafe {
            libc::ioctl(
                file.as_raw_fd(),
                Self::I2C_SLAVE,
                cfg.address as libc::c_ulong,
            )
        };
        if rc < 0 {
            return None;
        }
        let mut dev = Self {
            file,
            shunt_ohms: cfg.shunt_ohms.max(0.001),
            invert: cfg.invert_current,
        };
        dev.reg(0x02)?; // is a chip answering at all?
        Some(dev)
    }

    fn reg(&mut self, reg: u8) -> Option<u16> {
        use std::io::{Read, Write};
        self.file.write_all(&[reg]).ok()?;
        let mut buf = [0u8; 2];
        self.file.read_exact(&mut buf).ok()?;
        Some(u16::from_be_bytes(buf))
    }
}

#[cfg(target_os = "linux")]
impl Sensor for Ina219 {
    fn read(&mut self) -> Option<(f32, f32)> {
        let volts = (self.reg(0x02)? >> 3) as f32 * 0.004;
        let shunt_v = self.reg(0x01)? as i16 as f32 * 0.000_01;
        let amps = shunt_v / self.shunt_ohms;
        Some((volts, if self.invert { -amps } else { amps }))
    }
}

/// A slowly emptying pretend battery for desktop development.
struct FakeSensor {
    started: std::time::Instant,
}

impl Sensor for FakeSensor {
    fn read(&mut self) -> Option<(f32, f32)> {
        let t = self.started.elapsed().as_secs_f32();
        let volts = 11.9 - (t / 3600.0) * 0.4 + (t / 7.0).sin() * 0.02;
        let amps = 0.55 + (t / 11.0).sin() * 0.12;
        Some((volts, amps))
    }
}

fn open_sensor(cfg: &PowerConfig) -> Option<Box<dyn Sensor>> {
    if std::env::var("HOMEPOT_FAKE_POWER").is_ok_and(|v| v == "1") {
        return Some(Box::new(FakeSensor {
            started: std::time::Instant::now(),
        }));
    }
    #[cfg(target_os = "linux")]
    if let Some(dev) = Ina219::open(cfg) {
        return Some(Box::new(dev));
    }
    let _ = cfg;
    None
}

/// Output pin through the GPIO character device. Missing chip / pin = no-op.
pub struct GpioOut {
    lines: crate::gpio::Lines,
}

impl GpioOut {
    pub fn open(pin: u32) -> Option<Self> {
        if pin == 0 {
            return None;
        }
        Some(Self {
            lines: crate::gpio::output(pin, false, "homepot-charge-cutoff")?,
        })
    }

    pub fn set(&self, high: bool) {
        let _ = self.lines.set(0, high);
    }
}

/// Decides when the charger is cut off: full and no longer taking current for a minute,
/// back on once the pack has dropped to 4.1 V a cell.
#[derive(Default)]
pub struct ChargeCutoff {
    full_for_s: f32,
    pub cut: bool,
}

/// Battery health limit in percent: charging stops there (100 = charge until full). Set by the carry service:
/// 80 at home, 100 for "Pre-Trip 100 % Charge".
static CHARGE_LIMIT_PCT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(100);

pub fn set_charge_limit(percent: u32) {
    CHARGE_LIMIT_PCT.store(percent.clamp(50, 100), std::sync::atomic::Ordering::Relaxed);
}

pub fn charge_limit() -> u32 {
    CHARGE_LIMIT_PCT.load(std::sync::atomic::Ordering::Relaxed)
}

impl ChargeCutoff {
    /// With a health limit below 100 %: cut at the limit, charge again 5 points below it. At 100 % the pack is
    /// charged until it is full ([`ChargeCutoff::update`]).
    pub fn update_limited(
        &mut self,
        volts: f32,
        amps: f32,
        cells: f32,
        dt_s: f32,
        percent: f32,
        limit_pct: u32,
    ) -> bool {
        if limit_pct >= 100 {
            return self.update(volts, amps, cells, dt_s);
        }
        self.full_for_s = 0.0;
        if self.cut {
            if percent < limit_pct as f32 - 5.0 {
                self.cut = false;
            }
        } else if percent >= limit_pct as f32 {
            self.cut = true;
        }
        self.cut
    }

    pub fn update(&mut self, volts: f32, amps: f32, cells: f32, dt_s: f32) -> bool {
        let cell = volts / cells.max(1.0);
        if self.cut {
            if cell < 4.10 {
                self.cut = false;
                self.full_for_s = 0.0;
            }
        } else if cell >= 4.18 && amps.abs() < 0.08 {
            self.full_for_s += dt_s;
            if self.full_for_s >= 60.0 {
                self.cut = true;
            }
        } else {
            self.full_for_s = 0.0;
        }
        self.cut
    }
}

// ------------------------------------------------------------------ service

pub struct PowerService {
    bus: Bus,
    cfg: PowerConfig,
    path: PathBuf,
    info: Mutex<PowerInfo>,
    store: Mutex<PowerStore>,
}

impl PowerService {
    pub fn new_in(bus: Bus, config: &Config, data_dir: PathBuf) -> Self {
        let path = data_dir.join("state").join("power_history.json");
        let store: PowerStore = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        Self {
            bus,
            cfg: config.section("power"),
            path,
            info: Mutex::new(PowerInfo::default()),
            store: Mutex::new(store),
        }
    }

    pub fn snapshot(&self) -> PowerInfo {
        self.info.lock().unwrap().clone()
    }

    pub fn history(&self) -> Vec<PowerSample> {
        self.store.lock().unwrap().history.iter().copied().collect()
    }

    pub fn emit(&self) {
        self.bus.emit(Event::Power(self.snapshot()));
    }

    fn record(&self, info: &PowerInfo, discharged_ah: f64, now_unix: i64) {
        let mut s = self.store.lock().unwrap();
        s.discharged_ah = discharged_ah;
        s.history.push_back(PowerSample {
            t: now_unix,
            v: info.voltage,
            w: info.watts,
            pct: info.percent,
            charging: info.charging,
        });
        let oldest = now_unix - 24 * 3600;
        while s.history.len() > HISTORY_SAMPLES || s.history.front().is_some_and(|p| p.t < oldest) {
            s.history.pop_front();
        }
    }

    fn persist(&self) {
        let json = match serde_json::to_string(&*self.store.lock().unwrap()) {
            Ok(j) => j,
            Err(_) => return,
        };
        if let Some(dir) = self.path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let tmp = self.path.with_extension("json.tmp");
        if std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(tmp, &self.path);
        }
    }
}

pub fn spawn(svc: Arc<PowerService>, rt: &tokio::runtime::Handle) {
    // The I2C reads are blocking, so the whole loop lives on its own small thread.
    let _ = rt;
    let _ = std::thread::Builder::new()
        .name("homepot-power".into())
        .spawn(move || {
            let Some(mut sensor) = open_sensor(&svc.cfg) else {
                tracing::info!(
                    "power: no INA219 on {} (battery analytics off)",
                    svc.cfg.i2c_bus
                );
                return;
            };
            let cutoff_pin = GpioOut::open(svc.cfg.charge_cutoff_gpio);
            if let Some(pin) = &cutoff_pin {
                pin.set(svc.cfg.charge_cutoff_active_high); // charging allowed
            }
            let mut cutoff = ChargeCutoff::default();
            let mut est = PowerEstimator::new(&svc.cfg, svc.store.lock().unwrap().discharged_ah);
            let dt = READ_EVERY.as_secs_f32();
            let (mut ticks, mut misses) = (0u64, 0u32);
            loop {
                std::thread::sleep(READ_EVERY);
                let Some((volts, amps)) = sensor.read() else {
                    misses += 1;
                    if misses == 5 {
                        *svc.info.lock().unwrap() = PowerInfo::default();
                        svc.emit();
                    }
                    continue;
                };
                misses = 0;
                ticks += 1;
                let info = est.update(volts, amps, dt);
                *svc.info.lock().unwrap() = info.clone();

                if let Some(pin) = &cutoff_pin {
                    let was = cutoff.cut;
                    let cut = cutoff.update_limited(
                        volts,
                        amps,
                        svc.cfg.cells as f32,
                        dt,
                        info.percent,
                        charge_limit(),
                    );
                    if cut != was {
                        pin.set(cut != svc.cfg.charge_cutoff_active_high);
                        tracing::info!(
                            "power: charging {}",
                            if cut {
                                "cut off (battery full)"
                            } else {
                                "enabled"
                            }
                        );
                    }
                }
                if ticks % 3 == 1 {
                    svc.bus.emit(Event::Power(info.clone())); // about every 6 s
                }
                if ticks % 30 == 1 {
                    svc.record(&info, est.discharged_ah, chrono::Utc::now().timestamp());
                }
                if ticks % 150 == 1 {
                    svc.persist();
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn charge_stops_at_the_health_limit_and_pre_trip_lifts_it_to_full() {
        let mut c = ChargeCutoff::default();
        // 80 % limit: cut at 80, charging again below 75.
        assert!(!c.update_limited(12.0, -1.0, 3.0, 2.0, 79.0, 80));
        assert!(c.update_limited(12.1, -1.0, 3.0, 2.0, 80.0, 80));
        assert!(c.update_limited(12.0, 0.2, 3.0, 2.0, 76.0, 80));
        assert!(!c.update_limited(11.9, 0.2, 3.0, 2.0, 74.9, 80));
        // Pre-trip 100 %: the same 80 % no longer cuts; only "full and no current for a minute" does.
        let mut c = ChargeCutoff::default();
        assert!(!c.update_limited(12.1, -1.0, 3.0, 2.0, 80.0, 100));
        assert!(!c.update_limited(12.3, -1.0, 3.0, 2.0, 95.0, 100));
        for _ in 0..31 {
            c.update_limited(12.6, 0.01, 3.0, 2.0, 100.0, 100);
        }
        assert!(c.cut);
        set_charge_limit(10);
        assert_eq!(charge_limit(), 50, "never below 50 %");
        set_charge_limit(100);
    }

    #[test]
    fn cell_curve_is_monotonic_and_bounded() {
        assert_eq!(cell_percent(2.5), 0.0);
        assert_eq!(cell_percent(4.3), 100.0);
        assert!((cell_percent(3.80) - 50.0).abs() < 0.01);
        let mut last = -1.0;
        for mv in (3000..=4200).step_by(10) {
            let p = cell_percent(mv as f32 / 1000.0);
            assert!(p >= last);
            last = p;
        }
    }

    #[test]
    fn watts_runtime_and_cycles() {
        let cfg = PowerConfig::default();
        let mut est = PowerEstimator::new(&cfg, 0.0);
        let info = est.update(11.4, 0.5, 2.0);
        assert!(info.available && !info.charging);
        assert!((info.watts - 5.7).abs() < 0.01);
        // 3S 3.5 Ah = 37.8 Wh; about half full at 5.7 W is roughly three hours.
        let mins = info.runtime_min.unwrap();
        assert!((120..=260).contains(&mins), "runtime {mins} min");
        assert_eq!(format_runtime(192), "3:12");

        // One hour at 3.5 A empties the pack once = one cycle.
        for _ in 0..1800 {
            est.update(11.0, 3.5, 2.0);
        }
        assert_eq!(est.update(11.0, 3.5, 2.0).cycles, 1);

        let charging = est.update(12.4, -1.0, 2.0);
        assert!(charging.charging);
        assert_eq!(charging.runtime_min, None);
    }

    #[test]
    fn charge_is_cut_when_full_and_returns_after_a_drop() {
        let mut c = ChargeCutoff::default();
        for _ in 0..29 {
            assert!(!c.update(12.6, -0.02, 3.0, 2.0));
        }
        assert!(
            c.update(12.6, -0.02, 3.0, 2.0),
            "cut after a minute at full"
        );
        assert!(
            c.update(12.45, 0.3, 3.0, 2.0),
            "stays cut above 4.1 V a cell"
        );
        assert!(!c.update(12.2, 0.3, 3.0, 2.0));
        // Still taking current = not full yet.
        let mut c = ChargeCutoff::default();
        for _ in 0..100 {
            assert!(!c.update(12.6, -0.6, 3.0, 2.0));
        }
    }

    #[test]
    fn history_keeps_24_hours_and_survives_a_restart() {
        let dir = std::env::temp_dir().join(format!("homepot-power-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let svc = PowerService::new_in(Bus::new(), &Config::default(), dir.clone());
        assert!(!svc.snapshot().available);
        let info = PowerInfo {
            available: true,
            voltage: 11.5,
            watts: 6.0,
            percent: 55.0,
            ..Default::default()
        };
        let now = 1_800_000_000;
        svc.record(&info, 1.25, now - 25 * 3600); // older than a day: dropped
        for i in 0..10 {
            svc.record(&info, 1.25, now - 600 + i * 60);
        }
        assert_eq!(svc.history().len(), 10);
        svc.persist();
        let again = PowerService::new_in(Bus::new(), &Config::default(), dir.clone());
        assert_eq!(again.history().len(), 10);
        assert!((again.store.lock().unwrap().discharged_ah - 1.25).abs() < 1e-9);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
