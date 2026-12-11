//! Start-up timing and the start screen.
//!
//! `mark` logs how long after process start a step finished (`startup: first frame at 412 ms`), so a slow
//! start shows up in the journal. The start screen (`Pack.booting`, drawn in main.slint) covers the home
//! slide from the first frame until the home slide has real data: the first weather answer (or a failed
//! fetch, then the home shows the offline state), at most `BOOT_SCREEN_MAX` after the window is up.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use slint::{ComponentHandle, Weak};

use super::{MainWindow, Pack};

static PROCESS_START: OnceLock<Instant> = OnceLock::new();

/// The start screen never stays longer than this, whatever the network does.
pub const BOOT_SCREEN_MAX: Duration = Duration::from_secs(4);

/// Remember when the process started (call first thing in `main`).
pub fn mark_process_start() {
    let _ = PROCESS_START.get_or_init(Instant::now);
}

/// Milliseconds since `mark_process_start` (0 if it was never called).
pub fn elapsed_ms() -> u128 {
    PROCESS_START.get().map_or(0, |t| t.elapsed().as_millis())
}

/// Log one start-up step with its time since process start.
pub fn mark(step: &str) {
    tracing::info!("startup: {step} at {} ms", elapsed_ms());
}

/// The home slide has real data: lift the start screen (once; later calls do nothing).
pub fn home_ready(weak: &Weak<MainWindow>) {
    let weak = weak.clone();
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(w) = weak.upgrade() {
            lift(&w, "home ready");
        }
    });
}

/// Hide the start screen now (on the UI thread).
pub(super) fn lift(w: &MainWindow, why: &str) {
    let pack = w.global::<Pack>();
    if pack.get_booting() {
        pack.set_booting(false);
        mark(why);
    }
}
