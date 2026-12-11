//! #U9 Nightly backup over Git or Tailscale.
//!
//! Settings live in `<data_dir>/state/backup.toml`. A backup first builds a clean snapshot in
//! `<data_dir>/backup_stage/` (state/ with every settings and queue file, meetings/, notes/ with the dictation
//! audio, receipts/, whereis/, cheatsheets/, scans/, study/, faces/, favorites.json and config.toml), then either commits and pushes it to a private Git repository or copies it with
//! `rsync -az` (or `scp`) to a PC over Tailscale.
//!
//! Secrets never leave the device: `secrets.toml`, key files and anything that looks like an API
//! key or token is left out while staging, and the finished snapshot is checked once more
//! (`verify_stage`) before anything is committed or copied. A failed check stops the backup.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result};
use chrono::{DateTime, Local, Timelike};
use serde::{Deserialize, Serialize};

use crate::bus::Event;
use crate::services::ServiceState;

mod archives;
mod config;
mod denylist;
mod restore;
mod service;
mod staging;
mod transport;

pub use self::archives::*;
pub use self::config::*;
pub use self::denylist::*;
pub use self::restore::*;
pub use self::service::*;
pub use self::staging::*;
use self::transport::*;

/// Folders of the data dir that are backed up (faces = the enrolled Face ID photos).
const DIRS: &[(&str, &str)] = &[
    ("state", "state"),
    ("meetings", "meetings"),
    ("notes", "notes"),
    ("receipts", "receipts"),
    ("whereis", "whereis"),
    ("cheatsheets", "cheatsheets"),
    ("scans", "scans"),
    ("study", "study"),
    ("vision/faces", "faces"),
];
/// Folders that are never copied, wherever they sit inside a backed-up folder, and why. Everything else of the
/// data dir (`music`, `models`, `wiki`, ...) is simply not in `DIRS`; they are listed here too so a folder of
/// that name that ends up inside `notes/` or `state/` is still kept out.
const DENIED_DIRS: &[(&str, &str)] = &[
    ("ssh", "private keys"),
    (".ssh", "private keys"),
    ("models", "too large"),
    ("wiki", "too large"),
    ("music", "too large"),
    ("music_cache", "too large"),
    ("movies", "too large"),
    ("series", "too large"),
    ("backup_stage", "the snapshot itself"),
];
const STAGE_DIR: &str = "backup_stage";
/// Text files up to this size are searched for secrets.
const SCAN_MAX_BYTES: u64 = 1024 * 1024;
const RUN_TIMEOUT: Duration = Duration::from_secs(15 * 60);

#[cfg(test)]
mod tests;
