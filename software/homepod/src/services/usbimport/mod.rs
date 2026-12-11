//! USB movie import (Movies & TV, for trips without Wi-Fi).
//!
//! * A USB stick or SD card reader that is mounted (the drives of the safe-eject picker, `usbdrives.rs`: USB partitions
//!   under `/media`, `/run/media` or `/mnt` only) and holds video files raises a "USB drive found" notice
//!   (`Event::UsbVideosFound`, a non-critical notice: Do Not Disturb drops it, the radar / call hold keep it back).
//! * `Command::UsbImportScan` lists the video files (mkv, mp4, avi, mov, m4v, webm) of every listed drive with name and
//!   size (no length: `ffprobe` is not a dependency), and the free space of the library. Folders of series in the
//!   `Show/Season N/file` layout (or `S01E02` names) go to `[movies] series_dir`, everything else to `movies_dir`.
//! * `Command::UsbImportStart { ids }` COPIES (never moves: the drive is only read) the chosen files in the background,
//!   one at a time, into a hidden temp name in the destination folder (`.<name>.importing`, which the library scan
//!   skips) and renames it at the end. A name that is taken gets " (2)", " (3)", … A cancelled or failed copy removes
//!   its temp file (and the folders this import created, when they are empty). A selection that does not fit with
//!   [`SAFETY_MARGIN`] to spare is refused.
//! * Only regular files below the mount point of a listed drive are read: no `..`, no symlinks (a symlinked folder or
//!   file that points out of the mount is refused, [`resolve_source`]).
//! * While an import runs [`busy`] is true and `usbdrives::eject` refuses.

mod copy;
mod import;
mod list;
mod listener;
mod plan;

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// The video files the import offers.
pub const IMPORT_EXT: &[&str] = &["mkv", "mp4", "avi", "mov", "m4v", "webm"];

/// Room that must stay free on the library's disk after the copy.
pub const SAFETY_MARGIN: u64 = 1024 * 1024 * 1024;

const MAX_ENTRIES: usize = 2000;

const MAX_DEPTH: usize = 6;

const CHUNK: usize = 1024 * 1024;

const PROGRESS_EVERY: Duration = Duration::from_millis(250);

/// Suffix of the temp file a copy writes (hidden: `.<name>.importing`).
pub const TEMP_SUFFIX: &str = ".importing";

static BUSY: AtomicBool = AtomicBool::new(false);

static CANCEL: AtomicBool = AtomicBool::new(false);

/// Is an import copying right now? (The eject tool refuses then.)
pub fn busy() -> bool {
    BUSY.load(Ordering::SeqCst)
}

/// Marks an import as running for as long as it lives.
struct BusyGuard;

impl BusyGuard {
    fn take() -> Option<Self> {
        BUSY.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .ok()
            .map(|_| Self)
    }
}

impl Drop for BusyGuard {
    fn drop(&mut self) {
        BUSY.store(false, Ordering::SeqCst);
    }
}

#[cfg(test)]
pub(crate) fn set_busy_for_test(on: bool) {
    BUSY.store(on, Ordering::SeqCst);
}

pub use copy::{check_space, copy_to_library, resolve_source};
pub use list::{build_list, selection_bytes};
pub use listener::spawn;
pub use plan::{plan_dest, scan_mount};

#[cfg(test)]
mod tests;
