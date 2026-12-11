//! Live battery & power analytics (#5).
//!
//! Reads the INA219 on `/dev/i2c-1` (3S Li-ion pack), and from bus voltage + shunt current works out
//! the power draw in watts, a smoothed time-remaining estimate and the charge cycle count.
//! One sample a minute is kept for 24 hours in `<data_dir>/state/power_history.json`.
//! Optionally drives the D4184 charge-cutoff MOSFET through a GPIO line (character device).
//!
//! On a desktop there is no sensor: `PowerInfo.available` stays false and nothing else happens.
//! `HOMEPOD_FAKE_POWER=1` feeds a made-up discharging battery for trying the chart and the UI.

mod sensors;

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::bus::{Bus, Event, PowerInfo};
use crate::config::Config;

#[allow(unused_imports)]
pub use sensors::{charge_limit, set_charge_limit, GpioOut};
use sensors::{open_sensor, ChargeCutoff};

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
        .name("homepod-power".into())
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
mod tests;
