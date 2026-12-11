//! Screen: resizing and the view handed to the UI (visible rows as coloured text runs).

use super::*;

impl Screen {
    /// Change the size (clamped); the grid keeps what fits and the cursor stays on screen.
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
