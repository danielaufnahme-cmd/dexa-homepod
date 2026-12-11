//! Automatic checks: the `Probes` trait, what each probe reports, and running them with a timeout.

use std::sync::Arc;
use std::time::Duration;

use super::model::{Status, ITEMS, UNAVAILABLE};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeError {
    /// The part (or the whole hardware layer) is not there.
    Unavailable(String),
    Failed(String),
}

pub type Probe<T> = Result<T, ProbeError>;

#[derive(Debug, Clone, PartialEq)]
pub struct RadarReading {
    /// Serial data from the sensor is arriving.
    pub data: bool,
    pub present: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Thermal {
    pub temp_c: Option<f32>,
    pub fan_rpm: Option<u32>,
    pub fan_found: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Storage {
    pub nvme_mounted: bool,
    pub free_mb: Option<u64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Battery {
    pub volts: f32,
    pub amps: f32,
    pub percent: f32,
}

/// What the checks need from the device. Every method may block for a short time; the runner times it out.
pub trait Probes: Send + Sync + 'static {
    fn mic_db(&self) -> Probe<Option<f32>>;
    fn radar(&self) -> Probe<RadarReading>;
    fn camera_frame(&self) -> Probe<(u32, u32)>;
    fn battery(&self) -> Probe<Battery>;
    fn thermal(&self) -> Probe<Thermal>;
    fn storage(&self) -> Probe<Storage>;
    /// (name, up) for Ethernet, Wi-Fi and Tailscale.
    fn network(&self) -> Probe<Vec<(String, bool)>>;
}

fn outcome<T>(r: Probe<T>, ok: impl FnOnce(T) -> (Status, String)) -> (Status, String) {
    match r {
        Ok(v) => ok(v),
        Err(ProbeError::Unavailable(_)) => (Status::Unavailable, UNAVAILABLE.into()),
        Err(ProbeError::Failed(why)) => (Status::Failed, why),
    }
}

/// Run the automatic check for `id` (one of the "auto" items).
pub fn check(id: &str, p: &dyn Probes) -> (Status, String) {
    match id {
        "mic" => outcome(p.mic_db(), |db| match db {
            Some(db) if db > -90.0 => (Status::Ok, format!("level {db:.0} dBFS")),
            Some(_) => (Status::Failed, "the input is silent".into()),
            None => (
                Status::Failed,
                "no sound from the microphone in the last 2 seconds".into(),
            ),
        }),
        "radar" => outcome(p.radar(), |r| {
            if r.data {
                (
                    Status::Ok,
                    format!(
                        "data arriving, {}",
                        if r.present {
                            "someone is there"
                        } else {
                            "nobody detected"
                        }
                    ),
                )
            } else {
                (Status::Failed, "no data from the radar serial port".into())
            }
        }),
        "camera" => outcome(p.camera_frame(), |(w, h)| {
            (Status::Ok, format!("frame received ({w}x{h})"))
        }),
        "battery" => outcome(p.battery(), |b| {
            if (3.0..=30.0).contains(&b.volts) {
                (
                    Status::Ok,
                    format!("{:.2} V, {:.2} A, {:.0} %", b.volts, b.amps, b.percent),
                )
            } else {
                (
                    Status::Failed,
                    format!("reading {:.2} V does not look right", b.volts),
                )
            }
        }),
        "thermal" => outcome(p.thermal(), |t| match (t.temp_c, t.fan_found) {
            (None, _) => (Status::Failed, "the temperature cannot be read".into()),
            (Some(c), _) if c >= 85.0 => (Status::Failed, format!("{c:.0} \u{b0}C is too hot")),
            (Some(c), false) => (
                Status::Failed,
                format!("{c:.0} \u{b0}C, but the fan was not found"),
            ),
            (Some(c), true) => (
                Status::Ok,
                match t.fan_rpm {
                    Some(rpm) => format!("{c:.0} \u{b0}C, fan {rpm} rpm"),
                    None => format!("{c:.0} \u{b0}C, fan found"),
                },
            ),
        }),
        "storage" => outcome(p.storage(), |s| match (s.nvme_mounted, s.free_mb) {
            (false, _) => (Status::Failed, "the NVMe drive is not mounted".into()),
            (true, Some(free)) if free < 500 => (
                Status::Failed,
                format!("NVMe mounted, but only {free} MB free"),
            ),
            (true, Some(free)) => (Status::Ok, format!("NVMe mounted, {} free", fmt_mb(free))),
            (true, None) => (Status::Ok, "NVMe mounted".into()),
        }),
        "network" => outcome(p.network(), |list| {
            let text = list
                .iter()
                .map(|(n, up)| format!("{n} {}", if *up { "up" } else { "down" }))
                .collect::<Vec<_>>()
                .join(", ");
            if list.iter().any(|(_, up)| *up) {
                (Status::Ok, text)
            } else {
                (
                    Status::Failed,
                    format!("no connection ({text}); everything local keeps working"),
                )
            }
        }),
        _ => (Status::NotTested, String::new()),
    }
}

pub fn fmt_mb(mb: u64) -> String {
    if mb >= 1024 {
        format!("{:.0} GB", mb as f64 / 1024.0)
    } else {
        format!("{mb} MB")
    }
}

/// Run one automatic check on its own thread; no answer in `limit` = [`Status::Timeout`].
pub async fn run_check(id: &str, p: Arc<dyn Probes>, limit: Duration) -> (Status, String) {
    let owned = id.to_owned();
    let job = tokio::task::spawn_blocking(move || check(&owned, p.as_ref()));
    match tokio::time::timeout(limit, job).await {
        Ok(Ok(r)) => r,
        Ok(Err(_)) => (Status::Failed, "the check stopped unexpectedly".into()),
        Err(_) => (
            Status::Timeout,
            format!("no answer within {} s", limit.as_secs()),
        ),
    }
}

/// All automatic checks at the same time.
pub async fn run_auto(p: Arc<dyn Probes>, limit: Duration) -> Vec<(String, Status, String)> {
    let ids: Vec<&str> = ITEMS
        .iter()
        .filter(|(_, _, k)| *k == "auto")
        .map(|(id, _, _)| *id)
        .collect();
    let futures = ids.iter().map(|id| {
        let p = p.clone();
        async move {
            let (s, d) = run_check(id, p, limit).await;
            ((*id).to_owned(), s, d)
        }
    });
    futures_util::future::join_all(futures).await
}
