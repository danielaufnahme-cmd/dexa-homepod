//! Hardware self-test: one list that says, for every part, OK / failed / not tested / not available with a
//! one-line reason.
//!
//! The checks sit behind the [`Probes`] trait (the real one reads the device, the tests use fakes) and each runs
//! on its own thread with a timeout, so a part that does not answer shows "timed out" instead of hanging the screen.
//! Parts the user has to operate (the four buttons, the knob turn and press) are ticked off live while the
//! screen is open: [`capture_button`], [`capture_power`], [`capture_knob_turn`] and [`capture_knob_press`] are
//! called by the button and knob readers and swallow the input while the test is open, so a test press of POWER
//! does not switch the screen off. Touch and the speaker tone start from a button on the screen.
//!
//! Without hardware (`HOMEPOT_NO_GPIO=1`, or no GPIO chip) every hardware item says "not available on this
//! machine"; nothing is probed, nothing can fail or hang.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::bus::{Button, Command, Event};
use crate::services::ServiceState;

/// How long one automatic check may take.
pub const CHECK_TIMEOUT: Duration = Duration::from_secs(5);
/// How long the screen waits for a button press or a knob turn before it says "timed out".
pub const OPERATE_TIMEOUT: Duration = Duration::from_secs(60);
/// Taps the touch test needs to count as working.
pub const TOUCH_TAPS_NEEDED: usize = 4;
const UNAVAILABLE: &str = "not available on this machine";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Status {
    NotTested,
    /// Waiting for the user to press / turn it.
    Waiting,
    Ok,
    Failed,
    Unavailable,
    Timeout,
}

impl Status {
    pub fn word(self) -> &'static str {
        match self {
            Status::NotTested => "Not tested",
            Status::Waiting => "Waiting",
            Status::Ok => "OK",
            Status::Failed => "Failed",
            Status::Unavailable => "Not available",
            Status::Timeout => "Timed out",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub id: String,
    pub label: String,
    pub status: Status,
    /// One line: why.
    pub detail: String,
    /// "auto" (checked by itself), "operate" (the user presses or turns it) or "action" (a button on the screen starts it).
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SelfTestView {
    pub items: Vec<Item>,
    pub running: bool,
    /// "9 of 15 OK, 2 failed".
    pub summary: String,
    /// Live microphone level, dBFS.
    pub mic_db: Option<f32>,
}

/// (id, label, kind)
pub const ITEMS: &[(&str, &str, &str)] = &[
    ("touch", "Touch screen", "action"),
    ("btn_power", "Button POWER", "operate"),
    ("btn_mute", "Button MUTE", "operate"),
    ("btn_mode", "Button MODE", "operate"),
    ("btn_aux", "Button AUX", "operate"),
    ("knob_turn", "Knob: turn", "operate"),
    ("knob_press", "Knob: press", "operate"),
    ("mic", "Microphone", "auto"),
    ("speaker", "Speaker tone", "action"),
    ("radar", "Radar", "auto"),
    ("camera", "Camera", "auto"),
    ("battery", "Battery sensor", "auto"),
    ("thermal", "Temperature and fan", "auto"),
    ("storage", "Storage (NVMe)", "auto"),
    ("network", "Network", "auto"),
];

pub fn blank_items() -> Vec<Item> {
    ITEMS
        .iter()
        .map(|(id, label, kind)| Item {
            id: (*id).into(),
            label: (*label).into(),
            status: Status::NotTested,
            detail: String::new(),
            kind: (*kind).into(),
        })
        .collect()
}

pub fn summary(items: &[Item]) -> String {
    let ok = items.iter().filter(|i| i.status == Status::Ok).count();
    let failed = items
        .iter()
        .filter(|i| matches!(i.status, Status::Failed | Status::Timeout))
        .count();
    let na = items
        .iter()
        .filter(|i| i.status == Status::Unavailable)
        .count();
    let mut s = format!("{ok} of {} OK", items.len());
    if failed > 0 {
        s.push_str(&format!(", {failed} failed"));
    }
    if na > 0 {
        s.push_str(&format!(", {na} not available"));
    }
    s
}

// ------------------------------------------------------------------ probes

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

// ------------------------------------------------------------------ live input

#[derive(Default)]
struct Capture {
    active: bool,
    seen: Vec<&'static str>,
}

static CAPTURE: Mutex<Capture> = Mutex::new(Capture {
    active: false,
    seen: Vec::new(),
});

pub fn set_capturing(on: bool) {
    let mut c = CAPTURE.lock().unwrap();
    c.active = on;
    c.seen.clear();
}

pub fn capturing() -> bool {
    CAPTURE.lock().unwrap().active
}

fn note(id: &'static str) -> bool {
    let mut c = CAPTURE.lock().unwrap();
    if c.active {
        if !c.seen.contains(&id) {
            c.seen.push(id);
        }
    }
    c.active
}

/// A side button was pressed. True = the self-test took it (the normal action must not run).
pub fn capture_button(b: Button) -> bool {
    note(match b {
        Button::Power => "btn_power",
        Button::Mute => "btn_mute",
        Button::Mode => "btn_mode",
        Button::AuxMode => "btn_aux",
    })
}

/// The POWER pin changed level. True = taken (so holding it does not count down to a shutdown).
pub fn capture_power(down: bool) -> bool {
    if down {
        note("btn_power")
    } else {
        capturing()
    }
}

pub fn capture_knob_turn(_steps: i32) -> bool {
    note("knob_turn")
}

pub fn capture_knob_press() -> bool {
    note("knob_press")
}

fn take_seen() -> Vec<&'static str> {
    std::mem::take(&mut CAPTURE.lock().unwrap().seen)
}

/// Tick off what the user operated; returns true when something changed.
pub fn mark_operated(items: &mut [Item], seen: &[&str]) -> bool {
    let mut changed = false;
    for id in seen {
        if let Some(i) = items
            .iter_mut()
            .find(|i| i.id == *id && i.kind == "operate" && i.status == Status::Waiting)
        {
            i.status = Status::Ok;
            i.detail = if id.starts_with("knob_turn") {
                "turn detected".into()
            } else {
                "press detected".into()
            };
            changed = true;
        }
    }
    changed
}

/// Items still waiting for the user after `waited` become "timed out".
pub fn expire_waiting(items: &mut [Item], waited: Duration, limit: Duration) -> bool {
    if waited < limit {
        return false;
    }
    let mut changed = false;
    for i in items.iter_mut().filter(|i| i.status == Status::Waiting) {
        i.status = Status::Timeout;
        i.detail = format!("not operated within {} s", limit.as_secs());
        changed = true;
    }
    changed
}

/// The touch test is over: enough taps = OK.
pub fn touch_result(taps: usize) -> (Status, String) {
    if taps >= TOUCH_TAPS_NEEDED {
        (Status::Ok, format!("{taps} taps registered"))
    } else {
        (
            Status::NotTested,
            format!("test ended after {taps} of {TOUCH_TAPS_NEEDED} taps"),
        )
    }
}

// ------------------------------------------------------------------ the real device

/// Reads the real parts. `hardware` is false on a machine without the Pi's GPIO: then everything that is
/// hardware answers [`ProbeError::Unavailable`] without being touched.
pub struct RealProbes {
    st: Arc<ServiceState>,
    hardware: bool,
}

impl RealProbes {
    pub fn new(st: Arc<ServiceState>) -> Self {
        let hardware = crate::gpio::chip().is_some();
        Self { st, hardware }
    }

    pub fn with_hardware(st: Arc<ServiceState>, hardware: bool) -> Self {
        Self { st, hardware }
    }

    pub fn hardware(&self) -> bool {
        self.hardware
    }

    fn need_hw(&self) -> Probe<()> {
        if self.hardware {
            Ok(())
        } else {
            Err(ProbeError::Unavailable(UNAVAILABLE.into()))
        }
    }
}

/// `(name, up)` from `<root>/<iface>/operstate`: Ethernet (eth*, en*), Wi-Fi (wlan*, wl*), Tailscale (tailscale0).
pub fn net_states(root: &Path) -> Vec<(String, bool)> {
    let mut eth = false;
    let mut wifi = false;
    let mut tail = false;
    if let Ok(dir) = std::fs::read_dir(root) {
        for e in dir.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let state = std::fs::read_to_string(e.path().join("operstate")).unwrap_or_default();
            let state = state.trim();
            if name == "tailscale0" {
                tail |= matches!(state, "up" | "unknown");
            } else if name.starts_with("wlan") || name.starts_with("wl") {
                wifi |= state == "up";
            } else if name.starts_with("eth") || name.starts_with("en") {
                eth |= state == "up";
            }
        }
    }
    vec![
        ("Ethernet".into(), eth),
        ("Wi-Fi".into(), wifi),
        ("Tailscale".into(), tail),
    ]
}

/// True when `/proc/mounts` text lists an NVMe device.
pub fn nvme_mounted(mounts: &str) -> bool {
    mounts.lines().any(|l| l.starts_with("/dev/nvme"))
}

fn read_fan_rpm(pwm: &Path) -> Option<u32> {
    std::fs::read_to_string(pwm.parent()?.join("fan1_input"))
        .ok()?
        .trim()
        .parse()
        .ok()
}

impl Probes for RealProbes {
    fn mic_db(&self) -> Probe<Option<f32>> {
        self.need_hw()?;
        Ok(crate::services::diag::mic_dbfs())
    }

    fn radar(&self) -> Probe<RadarReading> {
        self.need_hw()?;
        let v = self.st.radar.snapshot_json();
        Ok(RadarReading {
            data: v["uart"].as_bool().unwrap_or(false) || v["online"].as_bool().unwrap_or(false),
            present: v["present"].as_bool().unwrap_or(false),
        })
    }

    fn camera_frame(&self) -> Probe<(u32, u32)> {
        self.need_hw()?;
        let bytes =
            self.st.vision.fresh_camera_frame().ok_or_else(|| {
                ProbeError::Failed("no camera picture in the last seconds".into())
            })?;
        let dims = image::ImageReader::new(std::io::Cursor::new(&bytes))
            .with_guessed_format()
            .ok()
            .and_then(|r| r.into_dimensions().ok());
        Ok(dims.unwrap_or((0, 0)))
    }

    fn battery(&self) -> Probe<Battery> {
        self.need_hw()?;
        let p = self.st.power.snapshot();
        if !p.available {
            return Err(ProbeError::Failed(
                "no reading from the INA219 (check the I2C wiring)".into(),
            ));
        }
        Ok(Battery {
            volts: p.voltage,
            amps: p.current_a,
            percent: p.percent,
        })
    }

    fn thermal(&self) -> Probe<Thermal> {
        self.need_hw()?;
        let fan = crate::services::guards::find_fan(Path::new("/sys/class/hwmon"));
        Ok(Thermal {
            temp_c: crate::services::guards::read_cpu_temp(Path::new("/sys/class/thermal")),
            fan_rpm: fan.as_ref().and_then(|f| read_fan_rpm(&f.pwm)),
            fan_found: fan.is_some(),
        })
    }

    fn storage(&self) -> Probe<Storage> {
        self.need_hw()?;
        let mounts = std::fs::read_to_string("/proc/mounts").unwrap_or_default();
        let free = crate::services::health::read_system_status(&self.st.data_dir).disk_free_mb;
        Ok(Storage {
            nvme_mounted: nvme_mounted(&mounts),
            free_mb: free,
        })
    }

    fn network(&self) -> Probe<Vec<(String, bool)>> {
        // Interface state only: no packets are sent, so this cannot stall.
        Ok(net_states(Path::new("/sys/class/net")))
    }
}

// ------------------------------------------------------------------ the screen's controller

pub struct SelfTest {
    st: Arc<ServiceState>,
    probes: Arc<dyn Probes>,
    hardware: bool,
    items: Mutex<Vec<Item>>,
    opened: Mutex<Option<Instant>>,
    touch_taps: Mutex<Option<usize>>,
    running: Mutex<bool>,
}

impl SelfTest {
    pub fn new(st: Arc<ServiceState>, probes: Arc<dyn Probes>, hardware: bool) -> Arc<Self> {
        Arc::new(Self {
            st,
            probes,
            hardware,
            items: Mutex::new(blank_items()),
            opened: Mutex::new(None),
            touch_taps: Mutex::new(None),
            running: Mutex::new(false),
        })
    }

    pub fn view(&self) -> SelfTestView {
        let items = self.items.lock().unwrap().clone();
        let mic_db = if self.hardware {
            crate::services::diag::mic_dbfs()
        } else {
            None
        };
        SelfTestView {
            summary: summary(&items),
            items,
            running: *self.running.lock().unwrap(),
            mic_db,
        }
    }

    fn publish(&self) {
        self.st.bus.emit(Event::SelfTest(self.view()));
    }

    fn set(&self, id: &str, status: Status, detail: &str) {
        if let Some(i) = self.items.lock().unwrap().iter_mut().find(|i| i.id == id) {
            i.status = status;
            i.detail = detail.to_owned();
        }
    }

    /// The screen was opened (or "Run again"): reset the list, start listening for presses, run the automatic checks.
    pub async fn open(self: &Arc<Self>) {
        *self.items.lock().unwrap() = blank_items();
        *self.opened.lock().unwrap() = Some(Instant::now());
        *self.touch_taps.lock().unwrap() = None;
        *self.running.lock().unwrap() = true;
        {
            let mut items = self.items.lock().unwrap();
            if self.hardware {
                for i in items.iter_mut().filter(|i| i.kind == "operate") {
                    i.status = Status::Waiting;
                    i.detail = match i.id.as_str() {
                        "knob_turn" => "turn the knob".into(),
                        "knob_press" => "press the knob".into(),
                        _ => "press it".into(),
                    };
                }
            } else {
                for i in items.iter_mut().filter(|i| i.kind != "auto") {
                    i.status = Status::Unavailable;
                    i.detail = UNAVAILABLE.into();
                }
            }
        }
        set_capturing(self.hardware);
        self.publish();
        for (id, status, detail) in run_auto(self.probes.clone(), CHECK_TIMEOUT).await {
            self.set(&id, status, &detail);
        }
        *self.running.lock().unwrap() = false;
        self.publish();
    }

    pub fn close(&self) {
        set_capturing(false);
        *self.opened.lock().unwrap() = None;
    }

    pub fn is_open(&self) -> bool {
        self.opened.lock().unwrap().is_some()
    }

    /// "touch" opens the touch test; "speaker" plays a short tone.
    pub fn action(self: &Arc<Self>, id: &str) {
        if !self.hardware {
            return;
        }
        match id {
            "touch" => {
                *self.touch_taps.lock().unwrap() = Some(0);
                crate::services::diag::touch_test(&self.st, true);
            }
            "speaker" => {
                self.set("speaker", Status::Waiting, "playing the tone...");
                self.publish();
                let me = self.clone();
                self.st.rt.spawn(async move {
                    me.st.bus.send(Command::Duck(true));
                    let play = tokio::task::spawn_blocking(|| {
                        crate::voice::tts::play_audio_bytes(
                            crate::services::diag::sweep_wav(660.0, 660.0, 1.2, 0.4),
                            "wav",
                        )
                    });
                    let result = tokio::time::timeout(Duration::from_secs(10), play).await;
                    me.st.bus.send(Command::Duck(false));
                    match result {
                        Ok(Ok(Ok(()))) => me.set(
                            "speaker",
                            Status::Ok,
                            "tone played: you should have heard it",
                        ),
                        Ok(Ok(Err(e))) => {
                            me.set("speaker", Status::Failed, &format!("cannot play: {e}"))
                        }
                        Ok(Err(_)) => {
                            me.set("speaker", Status::Failed, "the player stopped unexpectedly")
                        }
                        Err(_) => me.set(
                            "speaker",
                            Status::Timeout,
                            "the tone did not finish within 10 s",
                        ),
                    }
                    me.publish();
                });
            }
            _ => {}
        }
    }

    pub fn note_touch_tap(&self) {
        if let Some(n) = self.touch_taps.lock().unwrap().as_mut() {
            *n += 1;
        }
    }

    pub fn touch_done(&self) {
        let taps = self.touch_taps.lock().unwrap().take();
        if let Some(n) = taps {
            let (status, detail) = touch_result(n);
            self.set("touch", status, &detail);
            self.publish();
        }
    }

    /// Called twice a second while the screen is open.
    pub fn tick(&self) {
        let seen = take_seen();
        let waited = self
            .opened
            .lock()
            .unwrap()
            .map(|t| t.elapsed())
            .unwrap_or_default();
        let changed = {
            let mut items = self.items.lock().unwrap();
            let a = mark_operated(&mut items, &seen);
            let b = expire_waiting(&mut items, waited, OPERATE_TIMEOUT);
            a || b
        };
        // Also publish for the live microphone meter.
        if changed || self.hardware {
            self.publish();
        }
    }
}

/// Listen for the screen's commands. Does nothing until the self-test screen is opened.
pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    let hardware = crate::gpio::chip().is_some();
    let test = SelfTest::new(
        st.clone(),
        Arc::new(RealProbes::with_hardware(st.clone(), hardware)),
        hardware,
    );
    let mut cmds = st.bus.subscribe_commands();
    rt.spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_millis(500));
        loop {
            tokio::select! {
                cmd = cmds.recv() => match cmd {
                    Ok(Command::SelfTestOpen) => {
                        let t = test.clone();
                        tokio::spawn(async move { t.open().await });
                    }
                    Ok(Command::SelfTestClose) => test.close(),
                    Ok(Command::SelfTestAction { id }) => test.action(&id),
                    Ok(Command::TouchTestTap { .. }) => test.note_touch_tap(),
                    Ok(Command::TouchTestDone) => test.touch_done(),
                    Ok(Command::Quit) | Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    Ok(_) | Err(_) => {}
                },
                _ = tick.tick(), if test.is_open() => test.tick(),
            }
        }
    });
}

/// The list for the web panel: only the checks that need nobody to operate anything; the rest stays "not tested"
/// (on a machine without hardware they say "not available").
pub async fn snapshot(st: &Arc<ServiceState>) -> SelfTestView {
    let hardware = crate::gpio::chip().is_some();
    let probes: Arc<dyn Probes> = Arc::new(RealProbes::with_hardware(st.clone(), hardware));
    let mut items = blank_items();
    for i in items.iter_mut().filter(|i| i.kind != "auto") {
        if hardware {
            i.detail = "test it on the device screen (Tools > System > Self-test)".into();
        } else {
            i.status = Status::Unavailable;
            i.detail = UNAVAILABLE.into();
        }
    }
    for (id, status, detail) in run_auto(probes, CHECK_TIMEOUT).await {
        if let Some(i) = items.iter_mut().find(|i| i.id == id) {
            i.status = status;
            i.detail = detail;
        }
    }
    let mic_db = if hardware {
        crate::services::diag::mic_dbfs()
    } else {
        None
    };
    SelfTestView {
        summary: summary(&items),
        items,
        running: false,
        mic_db,
    }
}

/// Rows for the screenshot set and the web panel when there is no device: a made-up mix of every state.
pub fn demo_view() -> SelfTestView {
    let mut items = blank_items();
    let set = |items: &mut Vec<Item>, id: &str, s: Status, d: &str| {
        if let Some(i) = items.iter_mut().find(|i| i.id == id) {
            i.status = s;
            i.detail = d.into();
        }
    };
    set(&mut items, "touch", Status::Ok, "6 taps registered");
    set(&mut items, "btn_power", Status::Ok, "press detected");
    set(&mut items, "btn_mute", Status::Ok, "press detected");
    set(&mut items, "btn_mode", Status::Waiting, "press it");
    set(&mut items, "btn_aux", Status::Waiting, "press it");
    set(&mut items, "knob_turn", Status::Ok, "turn detected");
    set(
        &mut items,
        "knob_press",
        Status::Timeout,
        "not operated within 60 s",
    );
    set(&mut items, "mic", Status::Ok, "level -38 dBFS");
    set(&mut items, "speaker", Status::NotTested, "");
    set(
        &mut items,
        "radar",
        Status::Failed,
        "no data from the radar serial port",
    );
    set(
        &mut items,
        "camera",
        Status::Ok,
        "frame received (1640x1232)",
    );
    set(&mut items, "battery", Status::Ok, "12.31 V, -0.42 A, 78 %");
    set(
        &mut items,
        "thermal",
        Status::Ok,
        "52 \u{b0}C, fan 2400 rpm",
    );
    set(
        &mut items,
        "storage",
        Status::Ok,
        "NVMe mounted, 212 GB free",
    );
    set(
        &mut items,
        "network",
        Status::Ok,
        "Ethernet down, Wi-Fi up, Tailscale up",
    );
    SelfTestView {
        summary: summary(&items),
        items,
        running: false,
        mic_db: Some(-38.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Answers whatever the test sets; `slow` blocks longer than any timeout.
    struct Fake {
        mode: &'static str,
    }

    impl Fake {
        fn r<T>(&self, ok: T) -> Probe<T> {
            match self.mode {
                "ok" => Ok(ok),
                "unavailable" => Err(ProbeError::Unavailable("x".into())),
                "slow" => {
                    std::thread::sleep(Duration::from_millis(600));
                    Ok(ok)
                }
                _ => Err(ProbeError::Failed("broken".into())),
            }
        }
    }

    impl Probes for Fake {
        fn mic_db(&self) -> Probe<Option<f32>> {
            self.r(Some(-40.0))
        }
        fn radar(&self) -> Probe<RadarReading> {
            self.r(RadarReading {
                data: true,
                present: true,
            })
        }
        fn camera_frame(&self) -> Probe<(u32, u32)> {
            self.r((640, 480))
        }
        fn battery(&self) -> Probe<Battery> {
            self.r(Battery {
                volts: 12.3,
                amps: -0.4,
                percent: 80.0,
            })
        }
        fn thermal(&self) -> Probe<Thermal> {
            self.r(Thermal {
                temp_c: Some(50.0),
                fan_rpm: Some(2000),
                fan_found: true,
            })
        }
        fn storage(&self) -> Probe<Storage> {
            self.r(Storage {
                nvme_mounted: true,
                free_mb: Some(100_000),
            })
        }
        fn network(&self) -> Probe<Vec<(String, bool)>> {
            self.r(vec![("Ethernet".into(), true)])
        }
    }

    fn status_of(results: &[(String, Status, String)], id: &str) -> Status {
        results.iter().find(|(i, _, _)| i == id).unwrap().1
    }

    #[tokio::test]
    async fn each_check_can_be_ok_failed_unavailable_or_timeout() {
        for (mode, want) in [
            ("ok", Status::Ok),
            ("fail", Status::Failed),
            ("unavailable", Status::Unavailable),
        ] {
            let r = run_auto(Arc::new(Fake { mode }), Duration::from_secs(2)).await;
            assert_eq!(r.len(), 7);
            assert!(
                r.iter().all(|(_, s, d)| *s == want && !d.is_empty()),
                "{mode}: {r:?}"
            );
        }
        let r = run_auto(Arc::new(Fake { mode: "slow" }), Duration::from_millis(100)).await;
        assert!(
            r.iter()
                .all(|(_, s, d)| *s == Status::Timeout && d.contains("no answer")),
            "{r:?}"
        );
    }

    #[test]
    fn readings_are_judged() {
        struct P(Thermal, Storage);
        impl Probes for P {
            fn mic_db(&self) -> Probe<Option<f32>> {
                Ok(None)
            }
            fn radar(&self) -> Probe<RadarReading> {
                Ok(RadarReading {
                    data: false,
                    present: false,
                })
            }
            fn camera_frame(&self) -> Probe<(u32, u32)> {
                Err(ProbeError::Failed("no picture".into()))
            }
            fn battery(&self) -> Probe<Battery> {
                Ok(Battery {
                    volts: 0.0,
                    amps: 0.0,
                    percent: 0.0,
                })
            }
            fn thermal(&self) -> Probe<Thermal> {
                Ok(self.0.clone())
            }
            fn storage(&self) -> Probe<Storage> {
                Ok(self.1.clone())
            }
            fn network(&self) -> Probe<Vec<(String, bool)>> {
                Ok(vec![("Ethernet".into(), false), ("Wi-Fi".into(), false)])
            }
        }
        let p = P(
            Thermal {
                temp_c: Some(90.0),
                fan_rpm: None,
                fan_found: true,
            },
            Storage {
                nvme_mounted: false,
                free_mb: None,
            },
        );
        assert_eq!(check("mic", &p).0, Status::Failed);
        assert_eq!(check("radar", &p).0, Status::Failed);
        assert_eq!(check("camera", &p), (Status::Failed, "no picture".into()));
        assert_eq!(check("battery", &p).0, Status::Failed);
        assert!(check("thermal", &p).1.contains("too hot"));
        assert!(check("storage", &p).1.contains("not mounted"));
        let net = check("network", &p);
        assert_eq!(net.0, Status::Failed);
        assert!(net.1.contains("keeps working"));
        let low = P(
            Thermal {
                temp_c: Some(50.0),
                fan_rpm: None,
                fan_found: false,
            },
            Storage {
                nvme_mounted: true,
                free_mb: Some(100),
            },
        );
        assert!(check("thermal", &low).1.contains("fan was not found"));
        assert!(check("storage", &low).1.contains("only 100 MB"));
    }

    #[test]
    fn operated_parts_are_ticked_off_and_time_out() {
        let mut items = blank_items();
        for i in items.iter_mut().filter(|i| i.kind == "operate") {
            i.status = Status::Waiting;
        }
        assert!(mark_operated(&mut items, &["btn_mute", "knob_turn", "mic"]));
        fn st(items: &[Item], id: &str) -> Status {
            items.iter().find(|i| i.id == id).unwrap().status
        }
        assert_eq!(
            (
                st(&items, "btn_mute"),
                st(&items, "knob_turn"),
                st(&items, "btn_mode"),
                st(&items, "mic")
            ),
            (Status::Ok, Status::Ok, Status::Waiting, Status::NotTested)
        );
        assert!(!mark_operated(&mut items, &["btn_mute"]), "already ticked");
        assert!(!expire_waiting(
            &mut items,
            Duration::from_secs(10),
            OPERATE_TIMEOUT
        ));
        assert!(expire_waiting(&mut items, OPERATE_TIMEOUT, OPERATE_TIMEOUT));
        assert_eq!(
            (st(&items, "btn_mode"), st(&items, "btn_mute")),
            (Status::Timeout, Status::Ok)
        );
        assert_eq!(touch_result(5).0, Status::Ok);
        assert_eq!(touch_result(1).0, Status::NotTested);
        assert!(summary(&items).contains("failed"));
    }

    #[test]
    fn capture_swallows_input_only_while_the_screen_is_open() {
        // One test owns the global capture state.
        set_capturing(false);
        assert!(!capture_button(Button::Power) && !capture_knob_press() && !capture_power(true));
        set_capturing(true);
        assert!(
            capture_button(Button::Mode)
                && capture_knob_turn(1)
                && capture_knob_press()
                && capture_power(true)
        );
        let mut seen = take_seen();
        seen.sort();
        assert_eq!(
            seen,
            vec!["btn_mode", "btn_power", "knob_press", "knob_turn"]
        );
        set_capturing(false);
        assert!(take_seen().is_empty());
    }

    #[test]
    fn network_and_mount_parsers() {
        let root = std::env::temp_dir().join(format!("homepot-net-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for (n, s) in [
            ("eth0", "down"),
            ("wlan0", "up"),
            ("tailscale0", "unknown"),
            ("lo", "unknown"),
        ] {
            std::fs::create_dir_all(root.join(n)).unwrap();
            std::fs::write(root.join(n).join("operstate"), format!("{s}\n")).unwrap();
        }
        assert_eq!(
            net_states(&root),
            vec![
                ("Ethernet".into(), false),
                ("Wi-Fi".into(), true),
                ("Tailscale".into(), true)
            ]
        );
        assert!(nvme_mounted("/dev/nvme0n1p2 / ext4 rw 0 0\n"));
        assert!(!nvme_mounted("/dev/mmcblk0p2 / ext4 rw 0 0\n"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn without_hardware_every_hardware_item_is_not_available_and_nothing_hangs() {
        use crate::bus::Bus;
        let dir = std::env::temp_dir().join(format!("homepot-selftest-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let st = ServiceState::new_for_test(
            Bus::new(),
            Arc::new(crate::config::Config::default()),
            dir.clone(),
        );
        let probes = Arc::new(RealProbes::with_hardware(st.clone(), false));
        let t = SelfTest::new(st, probes, false);
        let started = Instant::now();
        t.open().await;
        assert!(started.elapsed() < Duration::from_secs(5));
        let v = t.view();
        assert!(!v.running);
        for i in &v.items {
            if i.id != "network" {
                assert_eq!(
                    (i.status, i.detail.as_str()),
                    (Status::Unavailable, "not available on this machine"),
                    "{}",
                    i.id
                );
            }
        }
        assert!(!capturing());
        t.action("touch"); // no hardware: does nothing, does not open an overlay
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn demo_view_covers_every_state() {
        let v = demo_view();
        for s in [
            Status::Ok,
            Status::Failed,
            Status::Waiting,
            Status::NotTested,
            Status::Timeout,
        ] {
            assert!(v.items.iter().any(|i| i.status == s), "{s:?}");
        }
        assert_eq!(v.items.len(), ITEMS.len());
    }
}
