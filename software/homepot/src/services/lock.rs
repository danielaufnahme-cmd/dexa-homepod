//! Privacy lock: Face ID or a 4-digit PIN opens the protected areas (meetings, receipts, emails, desktop mode,
//! SSH tunnels, PC macros, terminal, PC screenshots).
//!
//! - State lives in `<data_dir>/state/lock.json`: the PIN is stored only as an Argon2id hash with a random salt.
//! - 5 wrong PINs in a row lock the PIN pad for 60 s; every further block of 5 doubles it, up to 15 minutes.
//! - Unlock: a recognised known face (`Event::FaceRecognized { known: true }`, optionally limited to a name list)
//!   or the PIN. Lock: `Command::LockNow`, guest mode, idle for N minutes, or an unknown face while no known face is around.
//! - Without a PIN the lock is off and `allowed()` is always true (nothing could open it again).
//! - The PIN is never logged, never put on an event, never returned by an endpoint.
//!
//! The web panel has no login. So the FIRST PIN can only be set from the device itself (a request from
//! loopback, `127.0.0.1`): otherwise anyone on the LAN or hotspot could set one and lock the owner out.
//! Changing or removing a PIN from another device needs the current PIN even while unlocked
//! (`pin_change_gate`). On the device itself an open session may change it without.
//!
//! Other code asks `lock::allowed(Area::X)`. The web panel and the assistant's tool loop also use the tables
//! `path_area` and `tool_area`, so one check covers every endpoint and tool that is listed there.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::bus::{Bus, Command, Event};
use crate::services::ServiceState;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Area {
    Meetings,
    Receipts,
    Emails,
    Desktop,
    Tunnels,
    Macros,
    Terminal,
    PcScreenshots,
    // Appended later: stored lock settings that predate them do not list them (the owner can add them in the lock card).
    Mixer,
    QrScan,
    Hotspot,
    Usb,
    Packages,
}

impl Area {
    pub const ALL: [Area; 13] = [
        Area::Meetings,
        Area::Receipts,
        Area::Emails,
        Area::Desktop,
        Area::Tunnels,
        Area::Macros,
        Area::Terminal,
        Area::PcScreenshots,
        Area::Mixer,
        Area::QrScan,
        Area::Hotspot,
        Area::Usb,
        Area::Packages,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Area::Meetings => "meetings",
            Area::Receipts => "receipts",
            Area::Emails => "emails",
            Area::Desktop => "desktop",
            Area::Tunnels => "tunnels",
            Area::Macros => "macros",
            Area::Terminal => "terminal",
            Area::PcScreenshots => "pc_screenshots",
            Area::Mixer => "mixer",
            Area::QrScan => "qr_scan",
            Area::Hotspot => "hotspot",
            Area::Usb => "usb",
            Area::Packages => "packages",
        }
    }

    pub fn parse(raw: &str) -> Option<Area> {
        Area::ALL.into_iter().find(|a| a.name() == raw.trim())
    }
}

/// Which protected area a web request touches (None = open). `/api/lock*` is never protected.
pub fn path_area(path: &str) -> Option<Area> {
    let p = path.trim_end_matches('/');
    let starts = |prefix: &str| p == prefix || p.starts_with(&format!("{prefix}/"));
    if starts("/api/meetings") || starts("/api/meeting") {
        Some(Area::Meetings)
    } else if starts("/api/receipts") {
        Some(Area::Receipts)
    } else if starts("/api/email") || starts("/api/emails") || starts("/api/inbox") {
        Some(Area::Emails)
    } else if starts("/api/desktop") {
        Some(Area::Desktop)
    } else if starts("/api/tunnels") || starts("/api/tunnel") || starts("/api/ssh") {
        Some(Area::Tunnels)
    } else if starts("/api/macros") || starts("/api/pc/macro") || starts("/api/pc/macros") {
        Some(Area::Macros)
    } else if starts("/api/term") || starts("/api/terminal") {
        Some(Area::Terminal)
    } else if starts("/api/pc/screenshot") || starts("/api/pcscreen") || starts("/api/screenshots")
    {
        Some(Area::PcScreenshots)
    } else if starts("/api/mixer") || starts("/api/pc/brightness") || starts("/api/pc/nightlight") {
        Some(Area::Mixer)
    } else if starts("/api/qrscan") {
        Some(Area::QrScan)
    } else if starts("/api/hotspot") || starts("/api/net") {
        // `/api/net` (not `/api/nettest`) carries the hotspot name, password and Wi-Fi QR, and its on/off switch.
        Some(Area::Hotspot)
    } else if starts("/api/usb") {
        Some(Area::Usb)
    } else if starts("/api/packages") || starts("/api/notifications") {
        Some(Area::Packages)
    } else {
        None
    }
}

/// Assistant tools that sit entirely inside one protected area. Every name must be a tool the registry really
/// has (`tools::all()`); the test `tool_table_names_are_registered_tools` checks that.
pub const TOOL_AREAS: &[(&str, Area)] = &[
    ("meetings_search", Area::Meetings),
    ("meetings_latest", Area::Meetings),
    ("receipts", Area::Receipts),
    ("email_read", Area::Emails),
    ("inbox_triage", Area::Emails),
    ("look_at_pc_screen", Area::PcScreenshots),
    ("ssh_tunnels", Area::Tunnels),
    ("cinema", Area::Desktop),
    ("mixer", Area::Mixer),
    ("qr_scan", Area::QrScan),
    ("hotspot", Area::Hotspot),
    ("usb_drives", Area::Usb),
    ("package_track", Area::Packages),
    ("package_list", Area::Packages),
];

/// Which protected area an assistant tool call touches (None = open).
pub fn tool_area(name: &str, input: &Value) -> Option<Area> {
    if let Some((_, area)) = TOOL_AREAS.iter().find(|(n, _)| *n == name) {
        return Some(*area);
    }
    // `dexa_pc_link` is open for playing music; the actions that reach mail, macros or the PC screen are not.
    if name == "dexa_pc_link" {
        let action = input.get("action").and_then(Value::as_str).unwrap_or("");
        return if action.contains("email") {
            Some(Area::Emails)
        } else if action.contains("macro") {
            Some(Area::Macros)
        } else if action.contains("screenshot") {
            Some(Area::PcScreenshots)
        } else {
            None
        };
    }
    None
}

/// Verdict of [`pin_change_gate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinChangeGate {
    Allowed,
    /// No PIN yet and the request came over the network.
    NeedLoopback,
    /// A PIN is set, the session is open, and a network client gave no old PIN.
    NeedOldPin,
}

/// May the web panel (which has no login) set, change or remove the PIN? Without a PIN anyone on the LAN could
/// set the first one and lock the owner out, so the first PIN can only be set from the device itself
/// (loopback). With a PIN, a network client must give the old PIN even while the session is open; a
/// loopback client on an open session may change it without. While locked, `LockService::set_pin` always
/// demands the old PIN.
pub fn pin_change_gate(
    has_pin: bool,
    locked: bool,
    from_loopback: bool,
    old_given: bool,
) -> PinChangeGate {
    if !has_pin {
        return if from_loopback {
            PinChangeGate::Allowed
        } else {
            PinChangeGate::NeedLoopback
        };
    }
    if locked || from_loopback || old_given {
        PinChangeGate::Allowed
    } else {
        PinChangeGate::NeedOldPin
    }
}

/// `Ok` while `area` is open; otherwise the error text every guarded entry point gives back. Tools that return
/// meeting, receipt or email content call this themselves, so they stay closed even if a caller skips `tool_area`.
pub fn ensure(area: Area) -> Result<()> {
    anyhow::ensure!(
        allowed(area),
        "The privacy lock is closed. Ask the user to unlock Dexa with Face ID or their PIN."
    );
    Ok(())
}

// ------------------------------------------------------------------ PIN hashing

const KDF_M_KIB: u32 = 8 * 1024;
const KDF_T: u32 = 2;
const KDF_P: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PinRecord {
    pub salt: String,
    pub hash: String,
    pub m: u32,
    pub t: u32,
    pub p: u32,
}

fn to_hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn from_hex(s: &str) -> Option<Vec<u8>> {
    (s.len() % 2 == 0).then_some(())?;
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok())
        .collect()
}

/// A PIN is exactly four ASCII digits.
pub fn valid_pin(pin: &str) -> bool {
    pin.len() == 4 && pin.bytes().all(|b| b.is_ascii_digit())
}

fn derive(pin: &str, salt: &[u8], m: u32, t: u32, p: u32) -> Result<[u8; 32]> {
    let params = argon2::Params::new(m, t, p, Some(32))
        .map_err(|e| anyhow::anyhow!("argon2 params: {e}"))?;
    let a = argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params);
    let mut out = [0u8; 32];
    a.hash_password_into(pin.as_bytes(), salt, &mut out)
        .map_err(|e| anyhow::anyhow!("argon2: {e}"))?;
    Ok(out)
}

pub fn hash_pin(pin: &str) -> Result<PinRecord> {
    let mut salt = [0u8; 16];
    use std::io::Read;
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut salt))
        .context("no random source for the PIN salt")?;
    let hash = derive(pin, &salt, KDF_M_KIB, KDF_T, KDF_P)?;
    Ok(PinRecord {
        salt: to_hex(&salt),
        hash: to_hex(&hash),
        m: KDF_M_KIB,
        t: KDF_T,
        p: KDF_P,
    })
}

/// Constant-time comparison.
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

pub fn pin_matches(rec: &PinRecord, pin: &str) -> bool {
    let (Some(salt), Some(want)) = (from_hex(&rec.salt), from_hex(&rec.hash)) else {
        return false;
    };
    match derive(pin, &salt, rec.m, rec.t, rec.p) {
        Ok(got) => ct_eq(&got, &want),
        Err(_) => false,
    }
}

/// Seconds of lockout after the `strikes`-th block of 5 wrong tries: 60, 120, 240 ... up to 900.
pub fn lockout_secs(strikes: u32) -> u64 {
    if strikes == 0 {
        return 0;
    }
    (60u64 << (strikes - 1).min(10)).min(900)
}

pub const MAX_TRIES: u32 = 5;
const KNOWN_FACE_WINDOW_MS: u64 = 30_000;

// ------------------------------------------------------------------ state

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct LockConfig {
    pub auto_lock_minutes: u32,
    pub lock_on_unknown_face: bool,
    pub face_unlock: bool,
    /// Face ID names allowed to unlock; empty = every enrolled (known) face.
    pub face_names: Vec<String>,
}

impl Default for LockConfig {
    fn default() -> Self {
        Self {
            auto_lock_minutes: 10,
            lock_on_unknown_face: true,
            face_unlock: true,
            face_names: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
struct Stored {
    pin: Option<PinRecord>,
    areas: Vec<Area>,
    auto_lock_minutes: u32,
    lock_on_unknown_face: bool,
    face_unlock: bool,
    face_names: Vec<String>,
    locked: bool,
    strikes: u32,
    lockout_until_ms: u64,
}

impl Default for Stored {
    fn default() -> Self {
        Stored::from_config(&LockConfig::default())
    }
}

impl Stored {
    fn from_config(c: &LockConfig) -> Self {
        Self {
            pin: None,
            areas: Area::ALL.to_vec(),
            auto_lock_minutes: c.auto_lock_minutes,
            lock_on_unknown_face: c.lock_on_unknown_face,
            face_unlock: c.face_unlock,
            face_names: c.face_names.clone(),
            locked: false,
            strikes: 0,
            lockout_until_ms: 0,
        }
    }
}

#[derive(Default)]
struct Runtime {
    fails: u32,
    last_activity_ms: u64,
    known_seen_ms: u64,
    guest: bool,
}

/// What the lock card and the touchscreen show.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LockInfo {
    pub locked: bool,
    pub has_pin: bool,
    pub areas: Vec<String>,
    pub lockout_until: u64,
    pub auto_lock_minutes: u32,
    pub lock_on_unknown_face: bool,
    pub face_unlock: bool,
    pub face_names: Vec<String>,
    pub guest: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PinResult {
    Ok,
    Wrong { tries_left: u32 },
    LockedOut { secs: u64 },
    NoPin,
    BadFormat,
}

pub struct LockService {
    path: PathBuf,
    bus: Bus,
    stored: Mutex<Stored>,
    rt: Mutex<Runtime>,
}

static GLOBAL: OnceLock<Arc<LockService>> = OnceLock::new();

/// The running lock service, if the app started it.
pub fn global() -> Option<Arc<LockService>> {
    GLOBAL.get().cloned()
}

/// May this area be used right now? True while no PIN is set, the area is not protected, or the lock is open.
pub fn allowed(area: Area) -> bool {
    global().is_none_or(|l| l.allowed(area))
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

impl LockService {
    pub fn new_in(bus: Bus, data_dir: &Path, cfg: &LockConfig) -> Self {
        let path = data_dir.join("state").join("lock.json");
        let stored = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str::<Stored>(&s).ok())
            .unwrap_or_else(|| Stored::from_config(cfg));
        Self {
            path,
            bus,
            stored: Mutex::new(stored),
            rt: Mutex::new(Runtime {
                last_activity_ms: now_ms(),
                ..Default::default()
            }),
        }
    }

    fn persist(&self, s: &Stored) {
        let _ = std::fs::create_dir_all(self.path.parent().unwrap_or(Path::new(".")));
        let tmp = self.path.with_extension("json.tmp");
        if let Ok(json) = serde_json::to_vec_pretty(s) {
            if std::fs::write(&tmp, &json).is_ok() {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
                }
                let _ = std::fs::rename(&tmp, &self.path);
            }
        }
    }

    pub fn allowed(&self, area: Area) -> bool {
        let s = self.stored.lock().unwrap();
        s.pin.is_none() || !s.locked || !s.areas.contains(&area)
    }

    pub fn is_locked(&self) -> bool {
        let s = self.stored.lock().unwrap();
        s.pin.is_some() && s.locked
    }

    pub fn has_pin(&self) -> bool {
        self.stored.lock().unwrap().pin.is_some()
    }

    pub fn info(&self) -> LockInfo {
        let s = self.stored.lock().unwrap();
        let guest = self.rt.lock().unwrap().guest;
        LockInfo {
            locked: s.pin.is_some() && s.locked,
            has_pin: s.pin.is_some(),
            areas: s.areas.iter().map(|a| a.name().to_owned()).collect(),
            lockout_until: s.lockout_until_ms,
            auto_lock_minutes: s.auto_lock_minutes,
            lock_on_unknown_face: s.lock_on_unknown_face,
            face_unlock: s.face_unlock,
            face_names: s.face_names.clone(),
            guest,
        }
    }

    /// Tell everyone the current state. Never contains the PIN or its hash.
    pub fn emit(&self) {
        let i = self.info();
        self.bus.emit(Event::LockState {
            locked: i.locked,
            areas: i.areas,
            lockout_until: i.lockout_until,
            guest: i.guest,
        });
    }

    fn set_locked(&self, locked: bool) {
        let changed = {
            let mut s = self.stored.lock().unwrap();
            let changed = s.locked != locked;
            s.locked = locked;
            self.persist(&s);
            changed
        };
        if changed {
            self.emit();
        }
    }

    /// Lock now. Needs a PIN (otherwise nothing could open it again).
    pub fn lock_now(&self, now: u64) -> Result<()> {
        anyhow::ensure!(self.has_pin(), "Set a PIN first");
        self.rt.lock().unwrap().last_activity_ms = now;
        self.set_locked(true);
        Ok(())
    }

    /// Check a PIN with the try counter and the lockout. `Ok` clears the counters.
    pub fn check_pin(&self, pin: &str, now: u64) -> PinResult {
        let rec = {
            let s = self.stored.lock().unwrap();
            if s.lockout_until_ms > now {
                return PinResult::LockedOut {
                    secs: (s.lockout_until_ms - now).div_ceil(1000),
                };
            }
            match s.pin.clone() {
                Some(r) => r,
                None => return PinResult::NoPin,
            }
        };
        if !valid_pin(pin) {
            return PinResult::BadFormat;
        }
        let good = pin_matches(&rec, pin);
        let mut s = self.stored.lock().unwrap();
        let mut rt = self.rt.lock().unwrap();
        if good {
            rt.fails = 0;
            s.strikes = 0;
            s.lockout_until_ms = 0;
            self.persist(&s);
            return PinResult::Ok;
        }
        rt.fails += 1;
        if rt.fails >= MAX_TRIES {
            rt.fails = 0;
            s.strikes += 1;
            let secs = lockout_secs(s.strikes);
            s.lockout_until_ms = now + secs * 1000;
            self.persist(&s);
            drop(rt);
            drop(s);
            self.emit();
            return PinResult::LockedOut { secs };
        }
        let left = MAX_TRIES - rt.fails;
        PinResult::Wrong { tries_left: left }
    }

    /// Unlock with the PIN. The guest mode ends with it.
    pub fn unlock_pin(&self, pin: &str, now: u64) -> PinResult {
        let r = self.check_pin(pin, now);
        if r == PinResult::Ok {
            {
                let mut rt = self.rt.lock().unwrap();
                rt.guest = false;
                rt.last_activity_ms = now;
            }
            self.set_locked(false);
        }
        r
    }

    /// Set, change or (new = "") remove the PIN. With a PIN set it needs the old PIN or an unlocked session.
    pub fn set_pin(&self, old: Option<&str>, new: &str, now: u64) -> Result<()> {
        let (has_pin, locked) = {
            let s = self.stored.lock().unwrap();
            (s.pin.is_some(), s.locked)
        };
        if has_pin && locked {
            match self.check_pin(old.unwrap_or(""), now) {
                PinResult::Ok => {}
                PinResult::LockedOut { secs } => {
                    anyhow::bail!("Too many tries. Wait {secs} seconds")
                }
                PinResult::Wrong { tries_left } => {
                    anyhow::bail!("Wrong PIN ({tries_left} tries left)")
                }
                _ => anyhow::bail!("Enter the old PIN"),
            }
        } else if has_pin {
            // Unlocked session: an old PIN, when given, still has to be right.
            if let Some(o) = old.filter(|o| !o.is_empty()) {
                if self.check_pin(o, now) != PinResult::Ok {
                    anyhow::bail!("The old PIN is wrong");
                }
            }
        }
        let mut s = self.stored.lock().unwrap();
        if new.is_empty() {
            s.pin = None;
            s.locked = false;
        } else {
            anyhow::ensure!(valid_pin(new), "A PIN is exactly 4 digits");
            s.pin = Some(hash_pin(new)?);
            s.strikes = 0;
            s.lockout_until_ms = 0;
        }
        self.persist(&s);
        drop(s);
        self.emit();
        Ok(())
    }

    /// Change the options. The caller makes sure the session is unlocked.
    pub fn set_options(
        &self,
        areas: Option<Vec<Area>>,
        auto_lock_minutes: Option<u32>,
        lock_on_unknown_face: Option<bool>,
        face_unlock: Option<bool>,
        face_names: Option<Vec<String>>,
    ) {
        let mut s = self.stored.lock().unwrap();
        if let Some(a) = areas {
            s.areas = a;
        }
        if let Some(m) = auto_lock_minutes {
            s.auto_lock_minutes = m.min(24 * 60);
        }
        if let Some(b) = lock_on_unknown_face {
            s.lock_on_unknown_face = b;
        }
        if let Some(b) = face_unlock {
            s.face_unlock = b;
        }
        if let Some(n) = face_names {
            s.face_names = n
                .into_iter()
                .map(|x| x.trim().to_owned())
                .filter(|x| !x.is_empty())
                .collect();
        }
        self.persist(&s);
        drop(s);
        self.emit();
    }

    /// Anything that proves someone is using the device (touch, button, speech): restarts the idle timer.
    pub fn touch(&self, now: u64) {
        self.rt.lock().unwrap().last_activity_ms = now;
    }

    pub fn set_guest(&self, on: bool, now: u64) {
        self.rt.lock().unwrap().guest = on;
        if on {
            let _ = self.lock_now(now);
        }
        // Always tell the screen: ending guest mode changes nothing else, but the switch must follow the truth.
        self.emit();
    }

    pub fn on_face(&self, name: &str, known: bool, now: u64) {
        let (has_pin, locked, face_unlock, lock_unknown, names) = {
            let s = self.stored.lock().unwrap();
            (
                s.pin.is_some(),
                s.locked,
                s.face_unlock,
                s.lock_on_unknown_face,
                s.face_names.clone(),
            )
        };
        if !has_pin {
            return;
        }
        let guest = self.rt.lock().unwrap().guest;
        if known {
            let name_ok = names.is_empty() || names.iter().any(|n| n.eq_ignore_ascii_case(name));
            if name_ok {
                self.rt.lock().unwrap().known_seen_ms = now;
                if locked && face_unlock && !guest {
                    self.rt.lock().unwrap().last_activity_ms = now;
                    self.set_locked(false);
                }
            }
        } else if !locked && lock_unknown && !guest {
            let seen = self.rt.lock().unwrap().known_seen_ms;
            if seen == 0 || now.saturating_sub(seen) > KNOWN_FACE_WINDOW_MS {
                let _ = self.lock_now(now);
            }
        }
    }

    /// Idle auto-lock; call about every few seconds.
    pub fn tick(&self, now: u64) {
        let (due, mins) = {
            let s = self.stored.lock().unwrap();
            (
                s.pin.is_some() && !s.locked && s.auto_lock_minutes > 0,
                s.auto_lock_minutes,
            )
        };
        if due
            && now.saturating_sub(self.rt.lock().unwrap().last_activity_ms) >= mins as u64 * 60_000
        {
            let _ = self.lock_now(now);
        }
    }
}

/// Start the lock: restores state, then follows faces, touches and its commands.
pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    let cfg: LockConfig = st.config.section("lock");
    let svc = Arc::new(LockService::new_in(st.bus.clone(), &st.data_dir, &cfg));
    let _ = GLOBAL.set(svc.clone());
    let svc = GLOBAL.get().cloned().unwrap_or(svc);
    svc.emit();
    let mut events = st.bus.subscribe();
    let mut cmds = st.bus.subscribe_commands();
    rt.spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(5));
        loop {
            tokio::select! {
                _ = tick.tick() => svc.tick(now_ms()),
                ev = events.recv() => match ev {
                    Ok(Event::FaceRecognized { name, known }) => svc.on_face(&name, known, now_ms()),
                    Ok(Event::Heard { partial: false, .. }) => svc.touch(now_ms()),
                    Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(_) => break,
                },
                c = cmds.recv() => match c {
                    Ok(Command::LockNow) => {
                        if let Err(e) = svc.lock_now(now_ms()) {
                            st.bus.emit(Event::Toast(e.to_string()));
                        }
                    }
                    Ok(Command::UnlockPin(pin)) => {
                        let msg = match svc.unlock_pin(pin.as_str(), now_ms()) {
                            PinResult::Ok => None,
                            PinResult::Wrong { tries_left } => Some(format!("Wrong PIN ({tries_left} tries left)")),
                            PinResult::LockedOut { secs } => Some(format!("Too many tries. Wait {secs} s")),
                            PinResult::BadFormat => Some("A PIN is 4 digits".to_owned()),
                            PinResult::NoPin => None,
                        };
                        if let Some(m) = msg {
                            st.bus.emit(Event::Toast(m));
                        }
                    }
                    Ok(Command::SetGuestMode(on)) => svc.set_guest(on, now_ms()),
                    Ok(Command::Touched) | Ok(Command::Button(..)) => svc.touch(now_ms()),
                    Ok(Command::UiReady) => svc.emit(),
                    Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(_) => break,
                },
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn svc(tag: &str) -> LockService {
        let dir = std::env::temp_dir().join(format!("homepot-lock-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        LockService::new_in(Bus::new(), &dir, &LockConfig::default())
    }

    #[test]
    fn lockout_doubles_up_to_fifteen_minutes() {
        let v: Vec<u64> = (1..=7).map(lockout_secs).collect();
        assert_eq!(v, [60, 120, 240, 480, 900, 900, 900]);
        assert_eq!(lockout_secs(0), 0);
        assert_eq!(lockout_secs(500), 900);
    }

    #[test]
    fn pin_format_and_hash() {
        assert!(valid_pin("0042"));
        for bad in ["", "123", "12345", "12a4", "١٢٣٤", " 123"] {
            assert!(!valid_pin(bad), "{bad:?}");
        }
        let rec = hash_pin("1234").unwrap();
        assert!(pin_matches(&rec, "1234"));
        assert!(!pin_matches(&rec, "1235"));
        let again = hash_pin("1234").unwrap();
        assert_ne!(rec.salt, again.salt, "random salt");
        assert!(!rec.hash.contains("1234"));
        assert!(ct_eq(b"abc", b"abc") && !ct_eq(b"abc", b"abd") && !ct_eq(b"abc", b"ab"));
    }

    #[test]
    fn five_wrong_tries_lock_the_pad_and_a_good_pin_resets() {
        let s = svc("tries");
        s.set_pin(None, "4321", 0).unwrap();
        s.lock_now(0).unwrap();
        for i in 1..=4 {
            assert_eq!(
                s.unlock_pin("0000", 1000),
                PinResult::Wrong { tries_left: 5 - i }
            );
        }
        assert_eq!(
            s.unlock_pin("0000", 1000),
            PinResult::LockedOut { secs: 60 }
        );
        // Even the right PIN is refused during the lockout.
        assert_eq!(
            s.unlock_pin("4321", 2000),
            PinResult::LockedOut { secs: 59 }
        );
        assert!(s.is_locked());
        // After it: the right PIN works and clears the strikes.
        assert_eq!(s.unlock_pin("4321", 61_001), PinResult::Ok);
        assert!(!s.is_locked());
        s.lock_now(70_000).unwrap();
        for _ in 0..5 {
            s.unlock_pin("1111", 70_000);
        }
        assert_eq!(
            s.info().lockout_until,
            70_000 + 60_000,
            "strikes were reset, so 60 s again"
        );
        // A second block doubles.
        for _ in 0..5 {
            s.unlock_pin("1111", 131_000);
        }
        assert_eq!(s.info().lockout_until, 131_000 + 120_000);
    }

    #[test]
    fn allowed_follows_pin_lock_and_areas() {
        let s = svc("allowed");
        assert!(s.allowed(Area::Meetings), "no PIN: open");
        assert!(s.lock_now(0).is_err());
        s.set_pin(None, "1111", 0).unwrap();
        s.set_options(
            Some(vec![Area::Meetings, Area::Terminal]),
            None,
            None,
            None,
            None,
        );
        assert!(s.allowed(Area::Meetings));
        s.lock_now(0).unwrap();
        assert!(!s.allowed(Area::Meetings));
        assert!(!s.allowed(Area::Terminal));
        assert!(s.allowed(Area::Receipts), "not a protected area");
        assert_eq!(s.unlock_pin("1111", 1), PinResult::Ok);
        assert!(s.allowed(Area::Meetings));
    }

    #[test]
    fn changing_the_pin_needs_old_pin_or_unlocked_session() {
        let s = svc("change");
        s.set_pin(None, "1111", 0).unwrap();
        // Unlocked: allowed without the old PIN.
        s.set_pin(None, "2222", 0).unwrap();
        s.lock_now(0).unwrap();
        assert!(s.set_pin(None, "3333", 1).is_err());
        assert!(s.set_pin(Some("9999"), "3333", 1).is_err());
        s.set_pin(Some("2222"), "3333", 1).unwrap();
        assert_eq!(s.unlock_pin("3333", 2), PinResult::Ok);
        assert!(s.set_pin(None, "12", 3).is_err(), "must be 4 digits");
        s.set_pin(None, "", 3).unwrap();
        assert!(!s.has_pin() && s.allowed(Area::Meetings));
    }

    #[test]
    fn faces_unlock_and_unknown_faces_lock() {
        let s = svc("faces");
        s.set_pin(None, "1111", 0).unwrap();
        s.set_options(None, None, None, None, Some(vec!["Dad".into()]));
        s.lock_now(0).unwrap();
        s.on_face("Stranger", true, 10);
        assert!(s.is_locked(), "known but not on the list");
        s.on_face("dad", true, 20);
        assert!(!s.is_locked());
        // Unknown face while the owner is around: stays open.
        s.on_face("", false, 25_000);
        assert!(!s.is_locked());
        // Unknown face, owner gone for more than 30 s: locks.
        s.on_face("", false, 60_000);
        assert!(s.is_locked());
        // Guest mode blocks face unlock until the PIN.
        s.set_guest(true, 70_000);
        s.on_face("Dad", true, 71_000);
        assert!(s.is_locked());
        assert_eq!(s.unlock_pin("1111", 72_000), PinResult::Ok);
        assert!(!s.info().guest);
    }

    #[test]
    fn idle_auto_lock() {
        let s = svc("idle");
        s.set_pin(None, "1111", 0).unwrap();
        s.set_options(None, Some(2), None, None, None);
        s.touch(1_000);
        s.tick(100_000);
        assert!(!s.is_locked());
        s.touch(100_000);
        s.tick(100_000 + 119_000);
        assert!(!s.is_locked());
        s.tick(100_000 + 120_000);
        assert!(s.is_locked());
        // 0 = never.
        s.unlock_pin("1111", 300_000);
        s.set_options(None, Some(0), None, None, None);
        s.tick(300_000 + 99_999_999);
        assert!(!s.is_locked());
    }

    #[test]
    fn state_survives_a_restart_and_never_stores_the_pin() {
        let dir = std::env::temp_dir().join(format!("homepot-lock-persist-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let a = LockService::new_in(Bus::new(), &dir, &LockConfig::default());
        a.set_pin(None, "7391", 0).unwrap();
        a.lock_now(0).unwrap();
        let raw = std::fs::read_to_string(dir.join("state/lock.json")).unwrap();
        assert!(!raw.contains("7391"));
        let b = LockService::new_in(Bus::new(), &dir, &LockConfig::default());
        assert!(b.is_locked());
        assert_eq!(b.unlock_pin("7391", 5), PinResult::Ok);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn event_never_carries_the_pin() {
        let bus = Bus::new();
        let mut rx = bus.subscribe();
        let dir = std::env::temp_dir().join(format!("homepot-lock-ev-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let s = LockService::new_in(bus, &dir, &LockConfig::default());
        s.set_pin(None, "5555", 0).unwrap();
        s.lock_now(0).unwrap();
        while let Ok(e) = rx.try_recv() {
            assert!(!format!("{e:?}").contains("5555"));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tables_map_paths_and_tools() {
        assert_eq!(path_area("/api/meetings/detail"), Some(Area::Meetings));
        assert_eq!(path_area("/api/receipts"), Some(Area::Receipts));
        assert_eq!(path_area("/api/lock/unlock"), None);
        assert_eq!(path_area("/api/music/library"), None);
        assert_eq!(path_area("/api/pcscreen/ask"), Some(Area::PcScreenshots));
        assert_eq!(
            tool_area("meetings_latest", &Value::Null),
            Some(Area::Meetings)
        );
        assert_eq!(
            tool_area("dexa_pc_link", &serde_json::json!({"action": "play_on_pc"})),
            None
        );
        assert_eq!(
            tool_area("dexa_pc_link", &serde_json::json!({"action": "run_macro"})),
            Some(Area::Macros)
        );
        assert_eq!(
            tool_area("dexa_pc_link", &serde_json::json!({"action": "open_email"})),
            Some(Area::Emails)
        );
        assert_eq!(tool_area("receipts", &Value::Null), Some(Area::Receipts));
        assert_eq!(
            tool_area("terminal", &Value::Null),
            None,
            "there is no such tool; the terminal is on-device only"
        );
        assert_eq!(Area::parse("pc_screenshots"), Some(Area::PcScreenshots));
        for a in Area::ALL {
            assert_eq!(Area::parse(a.name()), Some(a));
        }
    }

    #[test]
    fn first_pin_only_from_the_device_and_changes_need_the_old_pin_from_the_network() {
        use PinChangeGate::*;
        assert_eq!(pin_change_gate(false, false, false, false), NeedLoopback);
        assert_eq!(pin_change_gate(false, false, false, true), NeedLoopback);
        assert_eq!(pin_change_gate(false, false, true, false), Allowed);
        assert_eq!(pin_change_gate(true, false, false, false), NeedOldPin);
        assert_eq!(pin_change_gate(true, false, false, true), Allowed);
        assert_eq!(pin_change_gate(true, false, true, false), Allowed);
        assert_eq!(
            pin_change_gate(true, true, false, false),
            Allowed,
            "set_pin itself demands the old PIN while locked"
        );
    }

    #[test]
    fn tool_table_names_are_registered_tools() {
        let names: Vec<String> = crate::tools::all()
            .iter()
            .map(|t| t.spec()["name"].as_str().unwrap_or_default().to_owned())
            .collect();
        assert!(names.len() > 40, "registry looks empty: {names:?}");
        for (name, _) in TOOL_AREAS {
            assert!(
                names.iter().any(|n| n == name),
                "lock table names '{name}', which is not a registered tool: {names:?}"
            );
        }
        assert!(names.iter().any(|n| n == "dexa_pc_link"));
        // No duplicates in the table.
        for (i, (a, _)) in TOOL_AREAS.iter().enumerate() {
            assert!(TOOL_AREAS[i + 1..].iter().all(|(b, _)| a != b), "{a} twice");
        }
    }

    /// Mixer, QR scan, hotspot, USB, parcels: every web path and voice tool is mapped, and the area follows the lock.
    #[test]
    fn mixer_qr_hotspot_usb_and_parcels_are_behind_the_lock() {
        let none = Value::Null;
        let paths = [
            ("/api/mixer", Area::Mixer),
            ("/api/mixer/pc/brightness", Area::Mixer),
            ("/api/pc/brightness", Area::Mixer),
            ("/api/pc/nightlight", Area::Mixer),
            ("/api/qrscan/start", Area::QrScan),
            ("/api/qrscan", Area::QrScan),
            ("/api/hotspot/off", Area::Hotspot),
            ("/api/net", Area::Hotspot),
            ("/api/net/hotspot", Area::Hotspot),
            ("/api/net/wifi-qr.png", Area::Hotspot),
            ("/api/usb/eject", Area::Usb),
            ("/api/packages", Area::Packages),
            ("/api/notifications", Area::Packages),
        ];
        for (p, a) in paths {
            assert_eq!(path_area(p), Some(a), "{p}");
        }
        assert_eq!(
            path_area("/api/nettest/speed"),
            None,
            "the speed test shows no secrets"
        );
        assert_eq!(path_area("/api/pc/chat"), None);
        let tools = [
            ("mixer", Area::Mixer),
            ("qr_scan", Area::QrScan),
            ("hotspot", Area::Hotspot),
            ("usb_drives", Area::Usb),
            ("package_track", Area::Packages),
            ("package_list", Area::Packages),
        ];
        for (t, a) in tools {
            assert_eq!(tool_area(t, &none), Some(a), "{t}");
        }
        // Locked: refused. Unlocked, or no PIN at all: allowed.
        let s = svc("new_areas");
        let new = [
            Area::Mixer,
            Area::QrScan,
            Area::Hotspot,
            Area::Usb,
            Area::Packages,
        ];
        assert!(new.iter().all(|a| s.allowed(*a)), "no PIN: open");
        s.set_pin(None, "1111", 0).unwrap();
        assert!(new.iter().all(|a| s.allowed(*a)), "unlocked");
        s.lock_now(0).unwrap();
        assert!(new.iter().all(|a| !s.allowed(*a)), "locked");
        assert_eq!(s.unlock_pin("1111", 10), PinResult::Ok);
        assert!(new.iter().all(|a| s.allowed(*a)));
        // An area the owner switched off stays open while locked.
        s.set_options(Some(vec![Area::Mixer]), None, None, None, None);
        s.lock_now(20).unwrap();
        assert!(!s.allowed(Area::Mixer) && s.allowed(Area::Usb));
    }
}
