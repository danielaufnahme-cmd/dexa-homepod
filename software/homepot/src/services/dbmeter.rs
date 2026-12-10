//! Room noise / dB meter (Tools tab).
//!
//! Live level from the microphone stream (16 kHz mono i16 frames of the single mic owner; the meter only listens, it
//! never opens a second capture). Chain: A-weighting filter -> mean square -> fast (125 ms) and slow (1 s) time weighting
//! -> dBFS -> `+ calibration_db` = estimated dB(A).
//!
//! The A-weighting filter is the IEC 61672 analogue response (poles 20.6, 107.7, 737.9 and 12194 Hz, four zeros at 0 Hz)
//! turned into three biquads with the bilinear transform pre-warped at 1 kHz and scaled to exactly 0 dB at 1 kHz.
//! At a 16 kHz sample rate the 12.2 kHz pole lies above Nyquist, so the response above about 4 kHz deviates by a dB or two
//! from the standard curve.
//!
//! CALIBRATION: a phone-grade microphone is not a measuring microphone. The default offset (120 dB, a typical MEMS microphone
//! with -26 dBFS at 94 dB SPL) only makes the number plausible; the reading is labelled "estimate" until `[dbmeter]
//! calibration_db` is set or `Command::DbCalibrate { reference_db }` was given a reading of a known level (a phone sound meter app).
//!
//! `Command::DbMeter { on }` starts and stops it (nothing runs while the tool is closed); `Event::DbLevel(DbReading)` ~10 times a second.

use std::f64::consts::PI;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::bus::{Bus, Command, Event};
use crate::services::tooltypes::DbReading;
use crate::services::ServiceState;

pub const DEFAULT_OFFSET_DB: f32 = 120.0;
const FLOOR_DB: f32 = -120.0;

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct DbConfig {
    pub calibration_db: Option<f32>,
}

/// 20 log10 of a normalised RMS (1.0 = full scale), floored at -120 dBFS.
pub fn dbfs(rms: f64) -> f32 {
    if rms <= 1e-6 {
        FLOOR_DB
    } else {
        (20.0 * rms.log10()) as f32
    }
}

pub fn mean_square_to_db(ms: f64) -> f32 {
    dbfs(ms.max(0.0).sqrt())
}

#[derive(Debug, Clone, Copy)]
struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}

impl Biquad {
    /// Bilinear transform of `(n2 s^2 + n1 s + n0) / (s^2 + d1 s + d0)` with `s = k (1-z^-1)/(1+z^-1)`.
    fn from_analog(n: [f64; 3], d: [f64; 2], k: f64) -> Self {
        let (n2, n1, n0) = (n[0], n[1], n[2]);
        let a0 = k * k + d[0] * k + d[1];
        Self {
            b0: (n2 * k * k + n1 * k + n0) / a0,
            b1: (-2.0 * n2 * k * k + 2.0 * n0) / a0,
            b2: (n2 * k * k - n1 * k + n0) / a0,
            a1: (-2.0 * k * k + 2.0 * d[1]) / a0,
            a2: (k * k - d[0] * k + d[1]) / a0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    fn process(&mut self, x: f64) -> f64 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }

    fn gain_at(&self, f: f64, fs: f64) -> f64 {
        let w = 2.0 * PI * f / fs;
        let (c1, s1, c2, s2) = (w.cos(), w.sin(), (2.0 * w).cos(), (2.0 * w).sin());
        let num = ((self.b0 + self.b1 * c1 + self.b2 * c2).powi(2)
            + (self.b1 * s1 + self.b2 * s2).powi(2))
        .sqrt();
        let den = ((1.0 + self.a1 * c1 + self.a2 * c2).powi(2)
            + (self.a1 * s1 + self.a2 * s2).powi(2))
        .sqrt();
        num / den
    }
}

/// A-weighting filter for sample rate `fs` (needs fs > 2 kHz).
#[derive(Debug, Clone)]
pub struct AWeighting {
    sections: [Biquad; 3],
    scale: f64,
}

impl AWeighting {
    pub fn new(fs: f64) -> Self {
        let w = |f: f64| 2.0 * PI * f;
        let (w1, w2, w3, w4) = (w(20.598997), w(107.65265), w(737.86223), w(12194.217));
        let w0 = w(1000.0);
        let k = w0 / (w0 / (2.0 * fs)).tan(); // pre-warped at 1 kHz
        let sections = [
            Biquad::from_analog([1.0, 0.0, 0.0], [2.0 * w1, w1 * w1], k),
            Biquad::from_analog([1.0, 0.0, 0.0], [w2 + w3, w2 * w3], k),
            Biquad::from_analog([0.0, 0.0, w4 * w4], [2.0 * w4, w4 * w4], k),
        ];
        let g: f64 = sections.iter().map(|s| s.gain_at(1000.0, fs)).product();
        Self {
            sections,
            scale: 1.0 / g,
        }
    }

    pub fn process(&mut self, x: f64) -> f64 {
        self.sections.iter_mut().fold(x, |v, s| s.process(v)) * self.scale
    }

    /// Gain in dB at `f` Hz (documents the curve; used by the tests).
    #[allow(dead_code)]
    pub fn response_db(&self, f: f64, fs: f64) -> f64 {
        20.0 * (self
            .sections
            .iter()
            .map(|s| s.gain_at(f, fs))
            .product::<f64>()
            * self.scale)
            .log10()
    }
}

/// Exponential time weighting of the mean square: tau 0.125 s = fast, 1 s = slow.
#[derive(Debug, Clone)]
pub struct TimeWeight {
    tau: f64,
    ms: Option<f64>,
}

impl TimeWeight {
    pub fn new(tau: f64) -> Self {
        Self { tau, ms: None }
    }

    /// Feed the mean square of a block of `dt` seconds.
    pub fn update(&mut self, block_ms: f64, dt: f64) -> f64 {
        let a = (-dt / self.tau).exp();
        let v = match self.ms {
            None => block_ms,
            Some(p) => p * a + block_ms * (1.0 - a),
        };
        self.ms = Some(v);
        v
    }
}

/// The whole chain with session statistics.
pub struct Meter {
    filter: AWeighting,
    fast: TimeWeight,
    slow: TimeWeight,
    rate: f64,
    pub offset_db: f32,
    pub calibrated: bool,
    block_sum: f64,
    block_n: usize,
    min: f32,
    max: f32,
    energy_sum: f64,
    energy_n: u64,
    last_slow_db: f32,
}

impl Meter {
    pub fn new(rate: u32, offset_db: f32, calibrated: bool) -> Self {
        Self {
            filter: AWeighting::new(rate as f64),
            fast: TimeWeight::new(0.125),
            slow: TimeWeight::new(1.0),
            rate: rate as f64,
            offset_db,
            calibrated,
            block_sum: 0.0,
            block_n: 0,
            min: f32::MAX,
            max: f32::MIN,
            energy_sum: 0.0,
            energy_n: 0,
            last_slow_db: FLOOR_DB,
        }
    }

    /// Feed samples; returns a reading each time 100 ms were collected.
    pub fn push(&mut self, samples: &[i16]) -> Option<DbReading> {
        let mut out = None;
        let block = (self.rate * 0.1) as usize;
        for s in samples {
            let y = self.filter.process(*s as f64 / 32768.0);
            self.block_sum += y * y;
            self.block_n += 1;
            if self.block_n >= block {
                let ms = self.block_sum / self.block_n as f64;
                let dt = self.block_n as f64 / self.rate;
                self.block_sum = 0.0;
                self.block_n = 0;
                out = Some(self.block_done(ms, dt));
            }
        }
        out
    }

    fn block_done(&mut self, ms: f64, dt: f64) -> DbReading {
        let off = self.offset_db;
        let fast = mean_square_to_db(self.fast.update(ms, dt)) + off;
        let slow = mean_square_to_db(self.slow.update(ms, dt)) + off;
        self.last_slow_db = slow - off;
        self.min = self.min.min(fast);
        self.max = self.max.max(fast);
        self.energy_sum += ms;
        self.energy_n += 1;
        DbReading {
            db_a_fast: fast,
            db_a_slow: slow,
            min: self.min,
            max: self.max,
            avg: mean_square_to_db(self.energy_sum / self.energy_n as f64) + off,
            calibrated: self.calibrated,
            label: if self.calibrated {
                "dB(A)".into()
            } else {
                "dB(A) estimate, not calibrated".into()
            },
        }
    }

    /// Make the current slow reading equal `reference_db` (measured with a real meter). Returns the new offset.
    pub fn calibrate(&mut self, reference_db: f32) -> Option<f32> {
        (self.last_slow_db > FLOOR_DB + 10.0).then(|| {
            self.offset_db = reference_db - self.last_slow_db;
            self.calibrated = true;
            self.offset_db
        })
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Stored {
    calibration_db: Option<f32>,
}

pub struct DbService {
    bus: Bus,
    path: std::path::PathBuf,
    offset: Mutex<(f32, bool)>,
    running: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    calib_req: Mutex<Option<f32>>,
    last: Mutex<Option<DbReading>>,
}

impl DbService {
    pub fn new_in(bus: Bus, config: &crate::config::Config, data_dir: &std::path::Path) -> Self {
        let cfg: DbConfig = config.section("dbmeter");
        let path = data_dir.join("state").join("dbmeter.json");
        let stored: Stored = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let offset = match (cfg.calibration_db, stored.calibration_db) {
            (Some(c), _) => (c, true),
            (None, Some(c)) => (c, true),
            _ => (DEFAULT_OFFSET_DB, false),
        };
        Self {
            bus,
            path,
            offset: Mutex::new(offset),
            running: Mutex::new(None),
            calib_req: Mutex::new(None),
            last: Mutex::new(None),
        }
    }

    pub fn is_on(&self) -> bool {
        self.running.lock().unwrap().is_some()
    }

    /// The newest reading of this session (None while closed).
    pub fn last(&self) -> Option<DbReading> {
        self.last.lock().unwrap().clone()
    }

    pub fn offset(&self) -> (f32, bool) {
        *self.offset.lock().unwrap()
    }

    fn save_offset(&self, v: f32) {
        *self.offset.lock().unwrap() = (v, true);
        if let Some(d) = self.path.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if let Ok(t) = serde_json::to_string(&Stored {
            calibration_db: Some(v),
        }) {
            let _ = std::fs::write(&self.path, t);
        }
    }

    pub fn calibrate(&self, reference_db: f32) {
        if (30.0..=130.0).contains(&reference_db) {
            *self.calib_req.lock().unwrap() = Some(reference_db);
        }
    }

    pub fn stop(&self) {
        if let Some(tx) = self.running.lock().unwrap().take() {
            let _ = tx.send(());
        }
    }

    /// Start listening to the microphone stream (does nothing without one).
    pub fn start(self: &Arc<Self>, rt: &tokio::runtime::Handle) {
        if self.is_on() {
            return;
        }
        let Some(mic) = crate::voice::mic_handle() else {
            self.bus
                .emit(Event::Toast("No microphone on this machine".into()));
            return;
        };
        let (tx, mut stop_rx) = tokio::sync::oneshot::channel();
        *self.running.lock().unwrap() = Some(tx);
        let me = self.clone();
        let mut rx = mic.subscribe();
        rt.spawn(async move {
            let (off, cal) = me.offset();
            let mut meter = Meter::new(crate::voice::mic::TARGET_RATE, off, cal);
            loop {
                tokio::select! {
                    _ = &mut stop_rx => break,
                    frame = rx.recv() => match frame {
                        Ok(f) => {
                            if let Some(r) = meter.push(&f[..]) {
                                if let Some(reference) = me.calib_req.lock().unwrap().take() {
                                    if let Some(o) = meter.calibrate(reference) {
                                        me.save_offset(o);
                                        me.bus.emit(Event::Toast(format!("Calibrated: offset {o:.1} dB")));
                                    }
                                }
                                *me.last.lock().unwrap() = Some(r.clone());
                                me.bus.emit(Event::DbLevel(r));
                            }
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                        Err(_) => break,
                    },
                    _ = tokio::time::sleep(Duration::from_secs(5)) => {}
                }
            }
            *me.running.lock().unwrap() = None;
            *me.last.lock().unwrap() = None;
        });
    }
}

pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    let mut rx = st.bus.subscribe_commands();
    let rt2 = rt.clone();
    rt.spawn(async move {
        loop {
            match rx.recv().await {
                Ok(Command::DbMeter { on }) => {
                    if on {
                        st.tools.db.start(&rt2)
                    } else {
                        st.tools.db.stop()
                    }
                }
                Ok(Command::DbCalibrate { reference_db }) => st.tools.db.calibrate(reference_db),
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(f: f64, fs: f64, amp: f64, n: usize) -> Vec<i16> {
        (0..n)
            .map(|i| ((2.0 * PI * f * i as f64 / fs).sin() * amp * 32767.0) as i16)
            .collect()
    }

    /// RMS of the filtered tone after the filter has settled, in dB relative to the input RMS.
    fn measured_gain_db(f: f64, fs: f64) -> f64 {
        let mut w = AWeighting::new(fs);
        let x = sine(f, fs, 0.5, (fs * 2.0) as usize);
        let (mut si, mut so, mut n) = (0.0, 0.0, 0usize);
        for (i, s) in x.iter().enumerate() {
            let xin = *s as f64 / 32768.0;
            let y = w.process(xin);
            if i > x.len() / 2 {
                si += xin * xin;
                so += y * y;
                n += 1;
            }
        }
        10.0 * ((so / n as f64) / (si / n as f64)).log10()
    }

    #[test]
    fn rms_to_dbfs() {
        assert!((dbfs(1.0)).abs() < 1e-6);
        assert!((dbfs(0.5) + 6.0206).abs() < 1e-3);
        assert_eq!(dbfs(0.0), FLOOR_DB);
        assert!((mean_square_to_db(0.5 * 0.5 / 2.0 * 2.0) + 6.02).abs() < 0.01);
    }

    #[test]
    fn a_weighting_follows_the_standard_curve() {
        let fs = 16_000.0;
        let w = AWeighting::new(fs);
        assert!(w.response_db(1000.0, fs).abs() < 0.01);
        for (f, want, tol) in [
            (63.0, -26.2, 1.5),
            (100.0, -19.1, 1.2),
            (250.0, -8.6, 0.8),
            (500.0, -3.2, 0.6),
            (2000.0, 1.2, 0.6),
            (4000.0, 1.0, 1.3),
        ] {
            let got = w.response_db(f, fs);
            assert!(
                (got - want).abs() <= tol,
                "{f} Hz: {got:.2} dB, want {want} +-{tol}"
            );
        }
        // the running filter agrees with the formula
        assert!((measured_gain_db(1000.0, fs)).abs() < 0.1);
        assert!((measured_gain_db(100.0, fs) - w.response_db(100.0, fs)).abs() < 0.3);
    }

    #[test]
    fn full_scale_sine_and_calibration_offset() {
        let mut m = Meter::new(16_000, 100.0, true);
        let x = sine(1000.0, 16_000.0, 1.0, 16_000 * 3);
        let mut last = None;
        for chunk in x.chunks(160) {
            if let Some(r) = m.push(chunk) {
                last = Some(r);
            }
        }
        let r = last.unwrap();
        // a full-scale sine has RMS 0.707 = -3.01 dBFS, 1 kHz is unweighted, offset 100 dB
        assert!((r.db_a_slow - 96.99).abs() < 0.3, "{r:?}");
        assert!((r.db_a_fast - 96.99).abs() < 0.3);
        assert!((r.avg - 96.99).abs() < 0.3 && r.max >= r.min);
        assert!(r.calibrated && r.label == "dB(A)");
        // silence falls towards the floor
        for _ in 0..40 {
            m.push(&[0i16; 1600]);
        }
        let quiet = m.push(&[0i16; 1600]).unwrap();
        assert!(quiet.db_a_fast < 0.0 && quiet.min < 0.0 && quiet.max > 90.0);
        // calibrating against a known level
        let mut m = Meter::new(16_000, DEFAULT_OFFSET_DB, false);
        let loud = sine(1000.0, 16_000.0, 0.1, 16_000 * 2);
        let mut r = None;
        for c in loud.chunks(160) {
            r = m.push(c).or(r);
        }
        assert!(!r.unwrap().calibrated && m.push(&[]).is_none());
        let off = m.calibrate(60.0).unwrap();
        let mut r = None;
        for c in loud.chunks(160) {
            r = m.push(c).or(r);
        }
        assert!((r.clone().unwrap().db_a_slow - 60.0).abs() < 0.5 && r.unwrap().calibrated);
        assert!((off - (60.0 - (-23.0 - 0.0))).abs() < 1.0, "{off}");
        assert!(
            Meter::new(16_000, 0.0, false).calibrate(60.0).is_none(),
            "no signal, no calibration"
        );
    }

    #[test]
    fn time_weighting_fast_reacts_before_slow() {
        let (mut f, mut s) = (TimeWeight::new(0.125), TimeWeight::new(1.0));
        f.update(0.0, 0.1);
        s.update(0.0, 0.1);
        let (a, b) = (f.update(1.0, 0.1), s.update(1.0, 0.1));
        assert!(a > b * 2.0 && a < 1.0 && b > 0.0);
    }
}
