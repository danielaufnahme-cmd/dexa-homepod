//! Built-in terminal (Tools tab): one PTY session running the service user's shell, shown on the touchscreen as a
//! character grid. ON-DEVICE ONLY: there is deliberately no web endpoint for this module.
//!
//! * `Screen` is a pure VT100/ANSI model (cursor moves, erase, scroll regions, alternate screen, SGR colours as xterm
//!   palette indexes, UTF-8, scrollback, resize). Wide (CJK) characters are drawn one cell wide: first version.
//! * `Command::TermOpen / TermInput / TermResize / TermScroll / TermClose`, `Event::TermOutput(TermScreen)`.
//! * One session at a time; it is killed on close and after `[terminal] idle_timeout_s` (default 900) without input.
//! * `allowed()` says whether the privacy lock lets the terminal open.

mod palette;
mod pty;
mod reader;
mod screen;
mod service;

use serde::Deserialize;

use crate::services::tooltypes::{TermRun, TermScreen, DEFAULT_COLOR};
use crate::services::ServiceState;

const ATTR_BOLD: u8 = 1;
const ATTR_UNDERLINE: u8 = 2;
const ATTR_INVERSE: u8 = 4;
const MAX_SCROLLBACK: usize = 1000;
/// Smallest and largest terminal size (columns and rows) a session accepts; requests are clamped.
pub const MIN_COLS: u16 = 20;
pub const MAX_COLS: u16 = 240;
pub const MIN_ROWS: u16 = 5;
pub const MAX_ROWS: u16 = 100;

/// `[terminal]` config: on/off, the shell, and the idle time-out.
#[derive(Debug, Deserialize)]
#[serde(default)]
pub struct TermConfig {
    pub enabled: bool,
    /// "" = `$SHELL`, else `/bin/sh`.
    pub shell: String,
    pub idle_timeout_s: u64,
}

impl Default for TermConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            shell: String::new(),
            idle_timeout_s: 900,
        }
    }
}

/// May the terminal be used now? Follows the privacy lock's `Terminal` area (`lock::allowed`: true while no PIN is set,
/// the area is not protected or the lock is open).
pub fn allowed(_st: &ServiceState) -> bool {
    crate::services::lock::allowed(crate::services::lock::Area::Terminal)
}

pub use palette::{palette_rgb, rgb_to_256};
pub use pty::spawn_pty;
pub use screen::Screen;
pub use service::{spawn, TermService};

#[cfg(test)]
mod tests;
