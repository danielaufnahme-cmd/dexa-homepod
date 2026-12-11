//! Lock state (persisted in `state/lock.json`) and the `LockService` that locks, unlocks and counts PIN tries.

use super::areas::Area;
use super::pin::{hash_pin, lockout_secs, pin_matches, valid_pin, PinRecord};
use crate::bus::{Bus, Event};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

pub const MAX_TRIES: u32 = 5;
pub(super) const KNOWN_FACE_WINDOW_MS: u64 = 30_000;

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
pub(super) struct Stored {
    pin: Option<PinRecord>,
    #[serde(deserialize_with = "known_areas")]
    areas: Vec<Area>,
    auto_lock_minutes: u32,
    lock_on_unknown_face: bool,
    face_unlock: bool,
    face_names: Vec<String>,
    locked: bool,
    strikes: u32,
    lockout_until_ms: u64,
}

/// Area names of removed features (e.g. `qr_scan`, see delete/removed-r5/REMOVED.md) are skipped, so an older
/// lock.json still loads with its PIN instead of falling back to "no lock".
pub(super) fn known_areas<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<Area>, D::Error> {
    Ok(Vec::<String>::deserialize(d)?
        .iter()
        .filter_map(|n| Area::parse(n))
        .collect())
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
pub(super) struct Runtime {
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

pub(super) static GLOBAL: OnceLock<Arc<LockService>> = OnceLock::new();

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
