//! Built-in terminal (Tools tab): one PTY session running the service user's shell, shown on the touchscreen as a
//! character grid. ON-DEVICE ONLY: there is deliberately no web endpoint for this module.
//!
//! * `Screen` is a pure VT100/ANSI model (cursor moves, erase, scroll regions, alternate screen, SGR colours as xterm
//!   palette indexes, UTF-8, scrollback, resize). Wide (CJK) characters are drawn one cell wide: first version.
//! * `Command::TermOpen / TermInput / TermResize / TermScroll / TermClose`, `Event::TermOutput(TermScreen)`.
//! * One session at a time; it is killed on close and after `[terminal] idle_timeout_s` (default 900) without input.
//! * `allowed()` says whether the privacy lock lets the terminal open.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Deserialize;

use crate::bus::{Bus, Command, Event};
use crate::services::tooltypes::{TermRun, TermScreen, DEFAULT_COLOR};
use crate::services::ServiceState;

const ATTR_BOLD: u8 = 1;
const ATTR_UNDERLINE: u8 = 2;
const ATTR_INVERSE: u8 = 4;
const MAX_SCROLLBACK: usize = 1000;
pub const MIN_COLS: u16 = 20;
pub const MAX_COLS: u16 = 240;
pub const MIN_ROWS: u16 = 5;
pub const MAX_ROWS: u16 = 100;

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

// ---------------------------------------------------------------------------------------------------- VT model

#[derive(Debug, Clone, Copy, PartialEq)]
struct Cell {
    ch: char,
    fg: u16,
    bg: u16,
    attr: u8,
}

const BLANK: Cell = Cell {
    ch: ' ',
    fg: DEFAULT_COLOR,
    bg: DEFAULT_COLOR,
    attr: 0,
};

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Ground,
    Esc,
    /// ESC followed by one intermediate byte (charset selection): swallow the next char.
    EscSkip,
    Csi,
    Osc,
    OscEsc,
}

pub struct Screen {
    cols: usize,
    rows: usize,
    grid: Vec<Vec<Cell>>,
    scrollback: VecDeque<Vec<Cell>>,
    cur_r: usize,
    cur_c: usize,
    wrap_pending: bool,
    pen: Cell,
    saved: (usize, usize),
    top: usize,
    bottom: usize,
    cursor_visible: bool,
    alt: Option<(Vec<Vec<Cell>>, usize, usize)>,
    mode: Mode,
    csi: String,
    osc: String,
    utf8: Vec<u8>,
    reply: Vec<u8>,
    pub title: String,
}

fn blank_row(cols: usize) -> Vec<Cell> {
    vec![BLANK; cols]
}

/// Nearest xterm-256 colour of an RGB value (colour cube only).
pub fn rgb_to_256(r: u8, g: u8, b: u8) -> u16 {
    let q = |v: u8| ((v as f32 / 255.0) * 5.0).round() as u16;
    16 + 36 * q(r) + 6 * q(g) + q(b)
}

#[allow(dead_code)] // for the screen renderer
/// RGB of an xterm palette index (UI helper). `DEFAULT_COLOR` and above give None.
pub fn palette_rgb(idx: u16) -> Option<(u8, u8, u8)> {
    const BASE: [(u8, u8, u8); 16] = [
        (0, 0, 0),
        (205, 49, 49),
        (13, 188, 121),
        (229, 229, 16),
        (36, 114, 200),
        (188, 63, 188),
        (17, 168, 205),
        (229, 229, 229),
        (102, 102, 102),
        (241, 76, 76),
        (35, 209, 139),
        (245, 245, 67),
        (59, 142, 234),
        (214, 112, 214),
        (41, 184, 219),
        (255, 255, 255),
    ];
    match idx {
        0..=15 => Some(BASE[idx as usize]),
        16..=231 => {
            const L: [u8; 6] = [0, 95, 135, 175, 215, 255];
            let i = idx - 16;
            Some((
                L[(i / 36) as usize],
                L[((i / 6) % 6) as usize],
                L[(i % 6) as usize],
            ))
        }
        232..=255 => {
            let v = 8 + 10 * (idx - 232) as u8;
            Some((v, v, v))
        }
        _ => None,
    }
}

impl Screen {
    pub fn new(cols: u16, rows: u16) -> Self {
        let (cols, rows) = (
            cols.clamp(MIN_COLS, MAX_COLS) as usize,
            rows.clamp(MIN_ROWS, MAX_ROWS) as usize,
        );
        Self {
            cols,
            rows,
            grid: vec![blank_row(cols); rows],
            scrollback: VecDeque::new(),
            cur_r: 0,
            cur_c: 0,
            wrap_pending: false,
            pen: BLANK,
            saved: (0, 0),
            top: 0,
            bottom: rows - 1,
            cursor_visible: true,
            alt: None,
            mode: Mode::Ground,
            csi: String::new(),
            osc: String::new(),
            utf8: Vec::new(),
            reply: Vec::new(),
            title: String::new(),
        }
    }

    #[allow(dead_code)] // tests and the screen renderer
    pub fn size(&self) -> (u16, u16) {
        (self.cols as u16, self.rows as u16)
    }

    #[allow(dead_code)] // tests and the screen renderer
    pub fn cursor(&self) -> (u16, u16) {
        (self.cur_r as u16, self.cur_c as u16)
    }

    pub fn scrollback_len(&self) -> usize {
        self.scrollback.len()
    }

    /// Bytes the terminal answers to the program (cursor position report, device attributes).
    pub fn take_reply(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.reply)
    }

    /// The text of screen row `r`, trailing blanks removed (tests, `wiki`-style plain reads).
    pub fn row_text(&self, r: usize) -> String {
        self.grid
            .get(r)
            .map(|row| {
                row.iter()
                    .map(|c| c.ch)
                    .collect::<String>()
                    .trim_end()
                    .to_owned()
            })
            .unwrap_or_default()
    }

    #[allow(dead_code)] // tests and the screen renderer
    pub fn screen_text(&self) -> String {
        (0..self.rows)
            .map(|r| self.row_text(r))
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        self.utf8.extend_from_slice(bytes);
        let data = std::mem::take(&mut self.utf8);
        let mut rest: &[u8] = &data;
        loop {
            match std::str::from_utf8(rest) {
                Ok(s) => {
                    s.chars().for_each(|c| self.feed_char(c));
                    break;
                }
                Err(e) => {
                    let (good, bad) = rest.split_at(e.valid_up_to());
                    // SAFETY-free: `good` is valid UTF-8 by definition of valid_up_to.
                    std::str::from_utf8(good)
                        .unwrap_or("")
                        .chars()
                        .for_each(|c| self.feed_char(c));
                    match e.error_len() {
                        Some(n) => {
                            self.feed_char('\u{FFFD}');
                            rest = &bad[n..];
                        }
                        None => {
                            self.utf8 = bad.to_vec(); // incomplete sequence: wait for the rest
                            break;
                        }
                    }
                }
            }
        }
    }

    fn feed_char(&mut self, c: char) {
        match self.mode {
            Mode::Ground => match c {
                '\x1b' => self.mode = Mode::Esc,
                '\n' | '\x0b' | '\x0c' => self.linefeed(),
                '\r' => {
                    self.cur_c = 0;
                    self.wrap_pending = false;
                }
                '\x08' => {
                    self.cur_c = self.cur_c.saturating_sub(1);
                    self.wrap_pending = false;
                }
                '\t' => {
                    self.cur_c = ((self.cur_c / 8 + 1) * 8).min(self.cols - 1);
                    self.wrap_pending = false;
                }
                c if (c as u32) < 0x20 || c == '\x7f' => {}
                c => self.put(c),
            },
            Mode::Esc => {
                self.mode = Mode::Ground;
                match c {
                    '[' => {
                        self.csi.clear();
                        self.mode = Mode::Csi;
                    }
                    ']' => {
                        self.osc.clear();
                        self.mode = Mode::Osc;
                    }
                    '(' | ')' | '*' | '+' | '#' | '%' => self.mode = Mode::EscSkip,
                    '7' => self.saved = (self.cur_r, self.cur_c),
                    '8' => {
                        self.cur_r = self.saved.0.min(self.rows - 1);
                        self.cur_c = self.saved.1.min(self.cols - 1);
                    }
                    'M' => self.reverse_index(),
                    'D' => self.linefeed(),
                    'E' => {
                        self.cur_c = 0;
                        self.linefeed();
                    }
                    'c' => *self = Screen::new(self.cols as u16, self.rows as u16),
                    _ => {}
                }
            }
            Mode::EscSkip => self.mode = Mode::Ground,
            Mode::Csi => {
                if ('\x40'..='\x7e').contains(&c) {
                    self.mode = Mode::Ground;
                    let params = std::mem::take(&mut self.csi);
                    self.run_csi(&params, c);
                } else if self.csi.len() < 64 && !c.is_control() {
                    self.csi.push(c);
                } else if c == '\x1b' {
                    self.mode = Mode::Esc;
                }
            }
            Mode::Osc => match c {
                '\x07' => self.finish_osc(),
                '\x1b' => self.mode = Mode::OscEsc,
                c => {
                    if self.osc.len() < 256 {
                        self.osc.push(c);
                    }
                }
            },
            Mode::OscEsc => self.finish_osc(),
        }
    }

    fn finish_osc(&mut self) {
        self.mode = Mode::Ground;
        let osc = std::mem::take(&mut self.osc);
        if let Some((code, text)) = osc.split_once(';') {
            if code == "0" || code == "2" {
                self.title = text.chars().filter(|c| !c.is_control()).take(80).collect();
            }
        }
    }

    fn put(&mut self, c: char) {
        if self.wrap_pending {
            self.cur_c = 0;
            self.linefeed();
        }
        let cell = Cell { ch: c, ..self.pen };
        self.grid[self.cur_r][self.cur_c] = cell;
        if self.cur_c + 1 >= self.cols {
            self.wrap_pending = true;
        } else {
            self.cur_c += 1;
        }
    }

    fn linefeed(&mut self) {
        self.wrap_pending = false;
        if self.cur_r == self.bottom {
            self.scroll_up(1);
        } else if self.cur_r + 1 < self.rows {
            self.cur_r += 1;
        }
    }

    fn reverse_index(&mut self) {
        self.wrap_pending = false;
        if self.cur_r == self.top {
            self.scroll_down(1);
        } else {
            self.cur_r = self.cur_r.saturating_sub(1);
        }
    }

    fn scroll_up(&mut self, n: usize) {
        for _ in 0..n.min(self.bottom - self.top + 1) {
            let row = self.grid.remove(self.top);
            if self.top == 0 && self.alt.is_none() {
                self.scrollback.push_back(row);
                if self.scrollback.len() > MAX_SCROLLBACK {
                    self.scrollback.pop_front();
                }
            }
            self.grid.insert(self.bottom, blank_row(self.cols));
        }
    }

    fn scroll_down(&mut self, n: usize) {
        for _ in 0..n.min(self.bottom - self.top + 1) {
            self.grid.remove(self.bottom);
            self.grid.insert(self.top, blank_row(self.cols));
        }
    }

    fn erase_cells(&mut self, r: usize, from: usize, to: usize) {
        let blank = Cell {
            bg: self.pen.bg,
            ..BLANK
        };
        for c in from..to.min(self.cols) {
            self.grid[r][c] = blank;
        }
    }

    fn run_csi(&mut self, raw: &str, fin: char) {
        let private = raw.starts_with('?');
        let body = raw.trim_start_matches(|c| c == '?' || c == '>' || c == '=' || c == '!');
        let nums: Vec<usize> = body
            .split(|c| c == ';' || c == ':')
            .map(|s| s.parse().unwrap_or(0))
            .collect();
        let p = |i: usize, d: usize| nums.get(i).copied().filter(|v| *v != 0).unwrap_or(d);
        self.wrap_pending = false;
        match fin {
            'A' => {
                self.cur_r = self
                    .cur_r
                    .saturating_sub(p(0, 1))
                    .max(if self.cur_r >= self.top { self.top } else { 0 })
            }
            'B' => {
                self.cur_r = (self.cur_r + p(0, 1)).min(if self.cur_r <= self.bottom {
                    self.bottom
                } else {
                    self.rows - 1
                })
            }
            'C' => self.cur_c = (self.cur_c + p(0, 1)).min(self.cols - 1),
            'D' => self.cur_c = self.cur_c.saturating_sub(p(0, 1)),
            'E' => {
                self.cur_r = (self.cur_r + p(0, 1)).min(self.rows - 1);
                self.cur_c = 0;
            }
            'F' => {
                self.cur_r = self.cur_r.saturating_sub(p(0, 1));
                self.cur_c = 0;
            }
            'G' | '`' => self.cur_c = (p(0, 1) - 1).min(self.cols - 1),
            'H' | 'f' => {
                self.cur_r = (p(0, 1) - 1).min(self.rows - 1);
                self.cur_c = (p(1, 1) - 1).min(self.cols - 1);
            }
            'd' => self.cur_r = (p(0, 1) - 1).min(self.rows - 1),
            'J' => match nums.first().copied().unwrap_or(0) {
                0 => {
                    self.erase_cells(self.cur_r, self.cur_c, self.cols);
                    for r in self.cur_r + 1..self.rows {
                        self.erase_cells(r, 0, self.cols);
                    }
                }
                1 => {
                    for r in 0..self.cur_r {
                        self.erase_cells(r, 0, self.cols);
                    }
                    self.erase_cells(self.cur_r, 0, self.cur_c + 1);
                }
                2 => {
                    for r in 0..self.rows {
                        self.erase_cells(r, 0, self.cols);
                    }
                }
                3 => self.scrollback.clear(),
                _ => {}
            },
            'K' => match nums.first().copied().unwrap_or(0) {
                0 => self.erase_cells(self.cur_r, self.cur_c, self.cols),
                1 => self.erase_cells(self.cur_r, 0, self.cur_c + 1),
                2 => self.erase_cells(self.cur_r, 0, self.cols),
                _ => {}
            },
            'L' if (self.top..=self.bottom).contains(&self.cur_r) => {
                for _ in 0..p(0, 1).min(self.bottom - self.cur_r + 1) {
                    self.grid.remove(self.bottom);
                    self.grid.insert(self.cur_r, blank_row(self.cols));
                }
            }
            'M' if (self.top..=self.bottom).contains(&self.cur_r) => {
                for _ in 0..p(0, 1).min(self.bottom - self.cur_r + 1) {
                    self.grid.remove(self.cur_r);
                    self.grid.insert(self.bottom, blank_row(self.cols));
                }
            }
            'P' => {
                let n = p(0, 1).min(self.cols - self.cur_c);
                let row = &mut self.grid[self.cur_r];
                row.drain(self.cur_c..self.cur_c + n);
                row.extend(std::iter::repeat(BLANK).take(n));
            }
            '@' => {
                let n = p(0, 1).min(self.cols - self.cur_c);
                let row = &mut self.grid[self.cur_r];
                for _ in 0..n {
                    row.insert(self.cur_c, BLANK);
                    row.pop();
                }
            }
            'X' => self.erase_cells(self.cur_r, self.cur_c, self.cur_c + p(0, 1)),
            'S' => self.scroll_up(p(0, 1)),
            'T' => self.scroll_down(p(0, 1)),
            'm' => self.sgr(&nums),
            'r' => {
                let (t, b) = (p(0, 1) - 1, p(1, self.rows) - 1);
                if t < b && b < self.rows {
                    self.top = t;
                    self.bottom = b;
                } else {
                    self.top = 0;
                    self.bottom = self.rows - 1;
                }
                self.cur_r = 0;
                self.cur_c = 0;
            }
            's' if !private => self.saved = (self.cur_r, self.cur_c),
            'u' => {
                self.cur_r = self.saved.0.min(self.rows - 1);
                self.cur_c = self.saved.1.min(self.cols - 1);
            }
            'n' if !private && nums.first() == Some(&6) => {
                self.reply.extend_from_slice(
                    format!("\x1b[{};{}R", self.cur_r + 1, self.cur_c + 1).as_bytes(),
                );
            }
            'c' if !raw.starts_with('>') => self.reply.extend_from_slice(b"\x1b[?1;2c"),
            'h' | 'l' if private => {
                let on = fin == 'h';
                for mode in &nums {
                    match mode {
                        25 => self.cursor_visible = on,
                        47 | 1047 | 1049 => self.set_alt(on),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    fn set_alt(&mut self, on: bool) {
        if on && self.alt.is_none() {
            let main = std::mem::replace(&mut self.grid, vec![blank_row(self.cols); self.rows]);
            self.alt = Some((main, self.cur_r, self.cur_c));
            self.cur_r = 0;
            self.cur_c = 0;
            self.top = 0;
            self.bottom = self.rows - 1;
        } else if !on {
            if let Some((main, r, c)) = self.alt.take() {
                self.grid = main;
                self.cur_r = r.min(self.rows - 1);
                self.cur_c = c.min(self.cols - 1);
                self.top = 0;
                self.bottom = self.rows - 1;
            }
        }
    }

    fn sgr(&mut self, nums: &[usize]) {
        let mut i = 0;
        let list: &[usize] = if nums.is_empty() { &[0] } else { nums };
        while i < list.len() {
            match list[i] {
                0 => self.pen = BLANK,
                1 => self.pen.attr |= ATTR_BOLD,
                4 => self.pen.attr |= ATTR_UNDERLINE,
                7 => self.pen.attr |= ATTR_INVERSE,
                22 => self.pen.attr &= !ATTR_BOLD,
                24 => self.pen.attr &= !ATTR_UNDERLINE,
                27 => self.pen.attr &= !ATTR_INVERSE,
                n @ 30..=37 => self.pen.fg = (n - 30) as u16,
                n @ 40..=47 => self.pen.bg = (n - 40) as u16,
                n @ 90..=97 => self.pen.fg = (n - 90 + 8) as u16,
                n @ 100..=107 => self.pen.bg = (n - 100 + 8) as u16,
                39 => self.pen.fg = DEFAULT_COLOR,
                49 => self.pen.bg = DEFAULT_COLOR,
                n @ (38 | 48) => {
                    let color = match list.get(i + 1) {
                        Some(5) => {
                            let v = list.get(i + 2).copied().unwrap_or(0).min(255) as u16;
                            i += 2;
                            Some(v)
                        }
                        Some(2) => {
                            let g = |k: usize| list.get(i + k).copied().unwrap_or(0).min(255) as u8;
                            let v = rgb_to_256(g(2), g(3), g(4));
                            i += 4;
                            Some(v)
                        }
                        _ => None,
                    };
                    if let Some(v) = color {
                        if n == 38 {
                            self.pen.fg = v
                        } else {
                            self.pen.bg = v
                        }
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        let (cols, rows) = (
            cols.clamp(MIN_COLS, MAX_COLS) as usize,
            rows.clamp(MIN_ROWS, MAX_ROWS) as usize,
        );
        if cols == self.cols && rows == self.rows {
            return;
        }
        if self.alt.is_none() && self.cur_r >= rows {
            let shift = self.cur_r + 1 - rows;
            for _ in 0..shift {
                let row = self.grid.remove(0);
                self.scrollback.push_back(row);
            }
            self.cur_r -= shift;
        }
        self.grid.truncate(rows);
        while self.grid.len() < rows {
            self.grid.push(blank_row(cols));
        }
        for row in &mut self.grid {
            row.resize(cols, BLANK);
        }
        for row in &mut self.scrollback {
            row.resize(cols, BLANK);
        }
        if let Some((main, _, _)) = &mut self.alt {
            main.resize(rows, blank_row(cols));
            main.iter_mut().for_each(|r| r.resize(cols, BLANK));
        }
        self.cols = cols;
        self.rows = rows;
        self.cur_r = self.cur_r.min(rows - 1);
        self.cur_c = self.cur_c.min(cols - 1);
        self.top = 0;
        self.bottom = rows - 1;
        self.wrap_pending = false;
    }

    /// What the UI draws. `offset` lines of scrollback are shown above the live screen (0 = live).
    pub fn view(&self, offset: usize, open: bool, note: &str) -> TermScreen {
        let offset = offset.min(self.scrollback.len());
        let total = self.scrollback.len() + self.rows;
        let end = total - offset;
        let lines = (end - self.rows..end)
            .map(|i| {
                let row = if i < self.scrollback.len() {
                    &self.scrollback[i]
                } else {
                    &self.grid[i - self.scrollback.len()]
                };
                row_runs(row)
            })
            .collect();
        TermScreen {
            open,
            cols: self.cols as u16,
            rows: self.rows as u16,
            cursor_row: self.cur_r as u16,
            cursor_col: self.cur_c as u16,
            cursor_visible: self.cursor_visible && offset == 0 && open,
            title: self.title.clone(),
            lines,
            scrollback_len: self.scrollback.len() as u32,
            scroll_offset: offset as u32,
            note: note.to_owned(),
        }
    }
}

fn row_runs(row: &[Cell]) -> Vec<TermRun> {
    let plain_blank = |c: &Cell| {
        c.ch == ' ' && c.bg == DEFAULT_COLOR && c.attr & (ATTR_INVERSE | ATTR_UNDERLINE) == 0
    };
    let end = row
        .iter()
        .rposition(|c| !plain_blank(c))
        .map_or(0, |i| i + 1);
    let mut runs: Vec<TermRun> = Vec::new();
    for c in &row[..end] {
        match runs.last_mut() {
            Some(r)
                if r.fg == c.fg
                    && r.bg == c.bg
                    && r.bold == (c.attr & ATTR_BOLD != 0)
                    && r.underline == (c.attr & ATTR_UNDERLINE != 0)
                    && r.inverse == (c.attr & ATTR_INVERSE != 0) =>
            {
                r.text.push(c.ch)
            }
            _ => runs.push(TermRun {
                text: c.ch.to_string(),
                fg: c.fg,
                bg: c.bg,
                bold: c.attr & ATTR_BOLD != 0,
                underline: c.attr & ATTR_UNDERLINE != 0,
                inverse: c.attr & ATTR_INVERSE != 0,
            }),
        }
    }
    runs
}

// ---------------------------------------------------------------------------------------------------- PTY

pub struct Pty {
    master: std::fs::File,
    child: std::process::Child,
}

/// Start `program args` on a fresh pseudo-terminal (own session, controlling terminal, `TERM=xterm-256color`).
pub fn spawn_pty(
    program: &str,
    args: &[String],
    cols: u16,
    rows: u16,
    cwd: Option<&std::path::Path>,
) -> std::io::Result<Pty> {
    let ws = libc::winsize {
        ws_row: rows,
        ws_col: cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    let (mut m, mut s) = (0i32, 0i32);
    // SAFETY: plain libc call with valid out-pointers; the fds are wrapped right after.
    let rc = unsafe { libc::openpty(&mut m, &mut s, std::ptr::null_mut(), std::ptr::null(), &ws) };
    if rc != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: openpty returned two fresh descriptors that nothing else owns.
    let (master, slave) = unsafe { (OwnedFd::from_raw_fd(m), OwnedFd::from_raw_fd(s)) };
    // SAFETY: fcntl on a descriptor we own.
    unsafe {
        libc::fcntl(master.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC);
        libc::fcntl(slave.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC);
    }
    let mut cmd = std::process::Command::new(program);
    cmd.args(args)
        .env("TERM", "xterm-256color")
        .env("COLORTERM", "")
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY");
    if let Some(dir) = cwd.filter(|d| d.is_dir()) {
        cmd.current_dir(dir);
    }
    cmd.stdin(slave.try_clone()?)
        .stdout(slave.try_clone()?)
        .stderr(slave);
    // SAFETY: only async-signal-safe calls (setsid, ioctl) run between fork and exec.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() < 0 {
                return Err(std::io::Error::last_os_error());
            }
            libc::ioctl(0, libc::TIOCSCTTY as _, 0);
            Ok(())
        });
    }
    let child = cmd.spawn()?;
    drop(cmd);
    Ok(Pty {
        master: std::fs::File::from(master),
        child,
    })
}

fn set_winsize(master: &std::fs::File, cols: u16, rows: u16) {
    let ws = libc::winsize {
        ws_row: rows,
        ws_col: cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: ioctl on a descriptor we own with a valid winsize pointer.
    unsafe {
        libc::ioctl(master.as_raw_fd(), libc::TIOCSWINSZ as _, &ws);
    }
}

fn poll_readable(fd: i32, timeout_ms: i32) -> (bool, bool) {
    let mut p = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: one valid pollfd.
    let rc = unsafe { libc::poll(&mut p, 1, timeout_ms) };
    (
        rc > 0 && p.revents & libc::POLLIN != 0,
        rc > 0 && p.revents & (libc::POLLHUP | libc::POLLERR) != 0,
    )
}

// ---------------------------------------------------------------------------------------------------- service

struct Session {
    gen: u64,
    master: std::fs::File,
    pid: i32,
    screen: Arc<Mutex<Screen>>,
    offset: Arc<Mutex<usize>>,
    last_input: Arc<Mutex<Instant>>,
    alive: Arc<AtomicBool>,
}

pub struct TermService {
    bus: Bus,
    cfg: TermConfig,
    inner: Arc<Mutex<Option<Session>>>,
    gen: Mutex<u64>,
}

impl TermService {
    pub fn new(bus: Bus, config: &crate::config::Config) -> Self {
        Self {
            bus,
            cfg: config.section("terminal"),
            inner: Arc::new(Mutex::new(None)),
            gen: Mutex::new(0),
        }
    }

    pub fn is_open(&self) -> bool {
        self.inner.lock().unwrap().is_some()
    }

    fn shell(&self) -> String {
        Some(self.cfg.shell.clone())
            .filter(|s| !s.is_empty())
            .or_else(|| {
                std::env::var("SHELL")
                    .ok()
                    .filter(|s| std::path::Path::new(s).is_file())
            })
            .unwrap_or_else(|| "/bin/sh".into())
    }

    pub fn emit_closed(&self, note: &str) {
        self.bus.emit(Event::TermOutput(TermScreen {
            open: false,
            note: note.into(),
            ..Default::default()
        }));
    }

    pub fn emit_state(&self) {
        let g = self.inner.lock().unwrap();
        match g.as_ref() {
            Some(s) => {
                let off = *s.offset.lock().unwrap();
                self.bus.emit(Event::TermOutput(
                    s.screen.lock().unwrap().view(off, true, ""),
                ));
            }
            None => self.emit_closed(""),
        }
    }

    /// Open the user's shell (or re-send the screen if a session already runs).
    pub fn open(&self, cols: u16, rows: u16) -> anyhow::Result<()> {
        if !self.cfg.enabled {
            self.emit_closed("terminal is disabled in the config");
            anyhow::bail!("terminal is disabled");
        }
        if self.is_open() {
            self.emit_state();
            return Ok(());
        }
        let home = dirs::home_dir();
        self.open_program(
            &self.shell(),
            &["-i".to_owned()],
            cols,
            rows,
            home.as_deref(),
        )
    }

    /// Start any program on the terminal (the shell, or a harmless child in tests).
    pub fn open_program(
        &self,
        program: &str,
        args: &[String],
        cols: u16,
        rows: u16,
        cwd: Option<&std::path::Path>,
    ) -> anyhow::Result<()> {
        let (cols, rows) = (
            cols.clamp(MIN_COLS, MAX_COLS),
            rows.clamp(MIN_ROWS, MAX_ROWS),
        );
        let pty = match spawn_pty(program, args, cols, rows, cwd) {
            Ok(p) => p,
            Err(e) => {
                self.emit_closed("no shell");
                anyhow::bail!("cannot start {program}: {e}");
            }
        };
        let gen = {
            let mut g = self.gen.lock().unwrap();
            *g += 1;
            *g
        };
        let screen = Arc::new(Mutex::new(Screen::new(cols, rows)));
        let offset = Arc::new(Mutex::new(0usize));
        let last_input = Arc::new(Mutex::new(Instant::now()));
        let alive = Arc::new(AtomicBool::new(true));
        let pid = pty.child.id() as i32;
        let reader = pty.master.try_clone()?;
        let writer = pty.master.try_clone()?;
        *self.inner.lock().unwrap() = Some(Session {
            gen,
            master: pty.master,
            pid,
            screen: screen.clone(),
            offset: offset.clone(),
            last_input: last_input.clone(),
            alive: alive.clone(),
        });
        let bus = self.bus.clone();
        let idle = Duration::from_secs(self.cfg.idle_timeout_s.max(10));
        let slot = self.inner.clone();
        let mut child = pty.child;
        std::thread::Builder::new()
            .name("homepot-term".into())
            .spawn(move || {
                run_reader(
                    reader, writer, &mut child, screen, offset, last_input, alive, bus, idle, gen,
                    slot,
                );
            })?;
        self.emit_state();
        Ok(())
    }

    pub fn input(&self, bytes: &[u8]) {
        let g = self.inner.lock().unwrap();
        if let Some(s) = g.as_ref() {
            *s.last_input.lock().unwrap() = Instant::now();
            *s.offset.lock().unwrap() = 0;
            let mut f = &s.master;
            let _ = f.write_all(&bytes[..bytes.len().min(4096)]);
        }
    }

    pub fn resize(&self, cols: u16, rows: u16) {
        let g = self.inner.lock().unwrap();
        if let Some(s) = g.as_ref() {
            let (cols, rows) = (
                cols.clamp(MIN_COLS, MAX_COLS),
                rows.clamp(MIN_ROWS, MAX_ROWS),
            );
            s.screen.lock().unwrap().resize(cols, rows);
            set_winsize(&s.master, cols, rows);
        }
        drop(g);
        self.emit_state();
    }

    /// Scroll back (+) or forward (-) by `lines`.
    pub fn scroll(&self, lines: i32) {
        {
            let g = self.inner.lock().unwrap();
            let Some(s) = g.as_ref() else { return };
            let max = s.screen.lock().unwrap().scrollback_len();
            let mut off = s.offset.lock().unwrap();
            *off = (*off as i64 + lines as i64).clamp(0, max as i64) as usize;
        }
        self.emit_state();
    }

    pub fn close(&self) {
        let session = self.inner.lock().unwrap().take();
        if let Some(s) = session {
            kill_session(s.pid, &s.alive);
        }
        self.emit_closed("closed");
    }
}

fn kill_session(pid: i32, alive: &Arc<AtomicBool>) {
    // The child leads its own session/process group (setsid), so `-pid` reaches everything it started.
    // SAFETY: kill(2) with a pid we spawned and have not yet reaped (alive is still true).
    if alive.load(Ordering::SeqCst) {
        unsafe { libc::kill(-pid, libc::SIGHUP) };
        let alive = alive.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(600));
            if alive.load(Ordering::SeqCst) {
                // SAFETY: still not reaped, so the pid has not been reused.
                unsafe { libc::kill(-pid, libc::SIGKILL) };
            }
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn run_reader(
    mut reader: std::fs::File,
    mut writer: std::fs::File,
    child: &mut std::process::Child,
    screen: Arc<Mutex<Screen>>,
    offset: Arc<Mutex<usize>>,
    last_input: Arc<Mutex<Instant>>,
    alive: Arc<AtomicBool>,
    bus: Bus,
    idle: Duration,
    gen: u64,
    slot: Arc<Mutex<Option<Session>>>,
) {
    let fd = reader.as_raw_fd();
    let mut buf = [0u8; 4096];
    let mut dirty = false;
    let mut last_emit = Instant::now() - Duration::from_secs(1);
    let mut note = "closed";
    let pid = child.id() as i32;
    loop {
        let (readable, hup) = poll_readable(fd, if dirty { 30 } else { 500 });
        if readable {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let reply = {
                        let mut s = screen.lock().unwrap();
                        s.feed(&buf[..n]);
                        s.take_reply()
                    };
                    if !reply.is_empty() {
                        let _ = writer.write_all(&reply);
                    }
                    dirty = true;
                }
            }
        } else if hup {
            break;
        }
        if dirty && last_emit.elapsed() >= Duration::from_millis(30) {
            let off = *offset.lock().unwrap();
            bus.emit(Event::TermOutput(
                screen.lock().unwrap().view(off, true, ""),
            ));
            last_emit = Instant::now();
            dirty = false;
        }
        if last_input.lock().unwrap().elapsed() > idle {
            note = "idle timeout";
            kill_session(pid, &alive);
            // keep looping: the HUP arrives when the child is gone
            *last_input.lock().unwrap() = Instant::now();
        }
    }
    let _ = child.wait();
    alive.store(false, Ordering::SeqCst);
    // Final picture: whatever the program printed last, marked closed.
    let mut view = screen.lock().unwrap().view(0, false, note);
    view.cursor_visible = false;
    {
        let mut g = slot.lock().unwrap();
        if g.as_ref().is_some_and(|s| s.gen == gen) {
            *g = None;
        }
    }
    bus.emit(Event::TermOutput(view));
}

/// Command listener: Term* commands. The lock check happens here.
pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    // Locking the HomePod closes an open shell, so its screen cannot stay visible behind the lock.
    let mut ev = st.bus.subscribe();
    let st_lock = st.clone();
    rt.spawn(async move {
        loop {
            match ev.recv().await {
                Ok(Event::LockState { locked: true, .. }) if !allowed(&st_lock) => {
                    st_lock.tools.term.close();
                    st_lock.tools.term.emit_closed("locked");
                }
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
    let mut rx = st.bus.subscribe_commands();
    rt.spawn(async move {
        loop {
            match rx.recv().await {
                Ok(Command::TermOpen { cols, rows }) => {
                    if !allowed(&st) {
                        st.tools.term.emit_closed("locked");
                        continue;
                    }
                    let st2 = st.clone();
                    let _ = tokio::task::spawn_blocking(move || {
                        if let Err(e) = st2.tools.term.open(cols, rows) {
                            tracing::info!("terminal: {e}");
                        }
                    })
                    .await;
                }
                Ok(Command::TermInput(bytes)) if allowed(&st) => st.tools.term.input(&bytes),
                Ok(Command::TermResize { cols, rows }) => st.tools.term.resize(cols, rows),
                Ok(Command::TermScroll(n)) => st.tools.term.scroll(n),
                Ok(Command::TermClose) => st.tools.term.close(),
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(s: &mut Screen, text: &str) {
        s.feed(text.as_bytes());
    }

    #[test]
    fn prints_wraps_and_scrolls_into_scrollback() {
        let mut s = Screen::new(20, 5);
        feed(&mut s, "hello\r\nworld");
        assert_eq!(s.row_text(0), "hello");
        assert_eq!(s.row_text(1), "world");
        assert_eq!(s.cursor(), (1, 5));
        // wrap at the right edge
        let mut w = Screen::new(20, 5);
        feed(&mut w, &"x".repeat(25));
        assert_eq!(w.row_text(0).len(), 20);
        assert_eq!(w.row_text(1), "xxxxx");
        // scrolling pushes the top line to scrollback
        let mut sc = Screen::new(20, 5);
        for i in 0..8 {
            feed(&mut sc, &format!("line{i}\r\n"));
        }
        assert_eq!(sc.scrollback_len(), 4);
        assert_eq!(sc.row_text(0), "line4");
        let v = sc.view(2, true, "");
        assert_eq!(v.lines[0][0].text, "line2");
        assert_eq!(v.scroll_offset, 2);
        assert!(!v.cursor_visible);
    }

    #[test]
    fn cursor_movement_and_erase() {
        let mut s = Screen::new(20, 5);
        feed(&mut s, "abcdef\x1b[3D\x1b[K");
        assert_eq!(s.row_text(0), "abc");
        feed(&mut s, "\x1b[2;4Hxy");
        assert_eq!(s.row_text(1), "   xy");
        feed(&mut s, "\x1b[2J");
        assert_eq!(s.screen_text().trim(), "");
        feed(&mut s, "\x1b[1;1Hone\x1b[2;1Htwo\x1b[1;2H\x1b[1J");
        assert_eq!(s.row_text(0), "  e");
        feed(&mut s, "\x1b[2;1H\x1b[2K");
        assert_eq!(s.row_text(1), "");
    }

    #[test]
    fn sgr_colours_map_to_the_palette() {
        let mut s = Screen::new(20, 5);
        feed(
            &mut s,
            "\x1b[1;31mred\x1b[0m \x1b[38;5;200mx\x1b[48;2;255;0;0my\x1b[7mz\x1b[0m!",
        );
        let v = s.view(0, true, "");
        let runs = &v.lines[0];
        assert_eq!(
            (runs[0].text.as_str(), runs[0].fg, runs[0].bold),
            ("red", 1, true)
        );
        assert_eq!(runs[1].fg, DEFAULT_COLOR);
        assert_eq!(runs[2].fg, 200);
        assert_eq!(runs[3].bg, rgb_to_256(255, 0, 0));
        assert!(runs[4].inverse);
        assert_eq!(runs[5].text, "!");
        assert_eq!(rgb_to_256(255, 0, 0), 196);
        assert_eq!(palette_rgb(196), Some((255, 0, 0)));
        assert_eq!(palette_rgb(232), Some((8, 8, 8)));
        assert_eq!(palette_rgb(256), None);
        feed(&mut s, "\x1b[91mb\x1b[39m");
        assert_eq!(s.view(0, true, "").lines[0].last().unwrap().fg, 9);
    }

    #[test]
    fn utf8_split_across_reads_and_invalid_bytes() {
        let mut s = Screen::new(20, 5);
        let bytes = "ä€".as_bytes();
        s.feed(&bytes[..1]);
        s.feed(&bytes[1..3]);
        s.feed(&bytes[3..]);
        assert_eq!(s.row_text(0), "ä€");
        s.feed(&[0xff, b'a']);
        assert_eq!(s.row_text(0), "ä€\u{FFFD}a");
    }

    #[test]
    fn scroll_region_insert_delete_and_alt_screen() {
        let mut s = Screen::new(20, 6);
        feed(&mut s, "\x1b[1;1Ha\r\nb\r\nc\r\nd\r\ne\r\nf");
        feed(&mut s, "\x1b[2;4r\x1b[4;1H\n"); // scroll region rows 2-4
        assert_eq!(s.row_text(0), "a");
        assert_eq!(s.row_text(1), "c");
        assert_eq!(s.row_text(2), "d");
        assert_eq!(s.row_text(3), "");
        assert_eq!(s.row_text(5), "f");
        feed(&mut s, "\x1b[r\x1b[1;1H\x1b[L");
        assert_eq!(s.row_text(0), "");
        assert_eq!(s.row_text(1), "a");
        let before = s.screen_text();
        feed(&mut s, "\x1b[?1049hALT");
        assert_eq!(s.row_text(0), "ALT");
        feed(&mut s, "\x1b[?1049l");
        assert_eq!(s.screen_text(), before);
        feed(&mut s, "\x1b[?25l");
        assert!(!s.view(0, true, "").cursor_visible);
    }

    #[test]
    fn replies_to_cursor_position_and_device_queries() {
        let mut s = Screen::new(20, 5);
        feed(&mut s, "\x1b[3;7H\x1b[6n\x1b[c");
        assert_eq!(s.take_reply(), b"\x1b[3;7R\x1b[?1;2c".to_vec());
        assert!(s.take_reply().is_empty());
    }

    #[test]
    fn osc_title_and_charset_sequences_are_swallowed() {
        let mut s = Screen::new(20, 5);
        feed(&mut s, "\x1b]0;my title\x07\x1b(Bhi\x1b]2;x\x1b\\!");
        assert_eq!(s.title, "x");
        assert_eq!(s.row_text(0), "hi!");
    }

    #[test]
    fn resize_keeps_the_cursor_on_screen() {
        let mut s = Screen::new(40, 10);
        for i in 0..9 {
            feed(&mut s, &format!("row{i}\r\n"));
        }
        feed(&mut s, "last");
        s.resize(30, 6);
        assert_eq!(s.size(), (30, 6));
        assert!(s.cursor().0 < 6);
        assert!(s.screen_text().contains("last"));
        assert!(s.scrollback_len() > 0);
        s.resize(1000, 1000);
        assert_eq!(s.size(), (MAX_COLS, MAX_ROWS));
    }

    fn wait_for(
        rx: &mut tokio::sync::broadcast::Receiver<Event>,
        f: impl Fn(&TermScreen) -> bool,
    ) -> Option<TermScreen> {
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            match rx.try_recv() {
                Ok(Event::TermOutput(s)) if f(&s) => return Some(s),
                Ok(_) => {}
                Err(_) => std::thread::sleep(Duration::from_millis(10)),
            }
        }
        None
    }

    fn text(s: &TermScreen) -> String {
        s.lines
            .iter()
            .map(|l| l.iter().map(|r| r.text.as_str()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn real_pty_runs_echo_and_ends() {
        let bus = Bus::new();
        let mut rx = bus.subscribe();
        let svc = TermService::new(bus, &crate::config::Config::default());
        svc.open_program("/bin/echo", &["hello pty".into()], 40, 8, None)
            .unwrap();
        let s = wait_for(&mut rx, |s| !s.open && text(s).contains("hello pty"))
            .expect("echo output and close");
        assert_eq!(s.note, "closed");
        let end = Instant::now() + Duration::from_secs(3);
        while svc.is_open() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!svc.is_open());
    }

    #[test]
    fn real_pty_cat_echoes_input_resizes_and_closes() {
        let bus = Bus::new();
        let mut rx = bus.subscribe();
        let svc = TermService::new(bus, &crate::config::Config::default());
        svc.open_program("/bin/cat", &[], 40, 8, None).unwrap();
        assert!(svc.is_open());
        svc.input(b"typed text\r");
        assert!(wait_for(&mut rx, |s| s.open && text(s).contains("typed text")).is_some());
        svc.resize(60, 12);
        assert!(wait_for(&mut rx, |s| s.open && s.cols == 60 && s.rows == 12).is_some());
        svc.close();
        let end = Instant::now() + Duration::from_secs(3);
        while svc.is_open() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!svc.is_open());
        assert!(wait_for(&mut rx, |s| !s.open).is_some());
    }
}
