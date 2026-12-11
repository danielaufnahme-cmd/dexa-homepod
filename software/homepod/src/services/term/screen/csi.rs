//! Screen: CSI sequences (cursor moves, erase, scroll regions, modes), the alternate screen and SGR colours.

use super::*;

impl Screen {
    pub(super) fn run_csi(&mut self, raw: &str, fin: char) {
        let private = raw.starts_with('?');
        let body = raw.trim_start_matches(['?', '>', '=', '!']);
        let nums: Vec<usize> = body
            .split([';', ':'])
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
                row.extend(std::iter::repeat_n(BLANK, n));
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
}
