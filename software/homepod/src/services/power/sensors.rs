//! Sensors and the charge cutoff: INA219 over I2C, the fake sensor, the GPIO line and the charge limit.

use super::PowerConfig;

pub(super) trait Sensor: Send {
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

pub(super) fn open_sensor(cfg: &PowerConfig) -> Option<Box<dyn Sensor>> {
    if std::env::var("HOMEPOD_FAKE_POWER").is_ok_and(|v| v == "1") {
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
            lines: crate::gpio::output(pin, false, "homepod-charge-cutoff")?,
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
