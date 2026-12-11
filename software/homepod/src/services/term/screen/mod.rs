//! The VT100/ANSI screen model: cells, cursor, scroll regions, scrollback and the byte-stream parser.

mod csi;
mod view;

use std::collections::VecDeque;

use super::*;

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

/// The terminal screen: grid, cursor, scroll region, scrollback and the escape-sequence parser state.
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

impl Screen {
    /// A blank screen of `cols` x `rows` (clamped to the allowed size).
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

    /// `(cols, rows)`.
    #[allow(dead_code)] // tests and the screen renderer
    pub fn size(&self) -> (u16, u16) {
        (self.cols as u16, self.rows as u16)
    }

    /// Cursor position as `(row, column)`.
    #[allow(dead_code)] // tests and the screen renderer
    pub fn cursor(&self) -> (u16, u16) {
        (self.cur_r as u16, self.cur_c as u16)
    }

    /// Number of lines kept above the live screen.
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

    /// All screen rows as plain text, one per line.
    #[allow(dead_code)] // tests and the screen renderer
    pub fn screen_text(&self) -> String {
        (0..self.rows)
            .map(|r| self.row_text(r))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Parse program output (UTF-8, escape sequences) and update the screen.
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
}
