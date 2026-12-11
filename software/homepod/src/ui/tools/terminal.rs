//! Terminal tool: key encoding, colour mapping and screen drawing.

use super::*;

/// Terminal cell in logical px (Liberation Mono 11 px); must match `ui/term.slint`.
pub(super) const CELL_W: f32 = 6.6;

pub(super) const CELL_H: f32 = 13.0;

pub(super) const KB_H: f32 = 126.0;

/// Longest text a field of the on-screen keyboard takes.
pub(super) const MAX_FIELD: usize = 80;

/// Longest text a keyboard field takes (a quick command line may be longer than the other fields).
fn field_max(target: &str) -> usize {
    match target {
        "qc-cmd" => crate::services::tunnels::quick::MAX_COMMAND_LEN,
        "qc-name" => 40,
        _ => MAX_FIELD,
    }
}

/// Bytes for a key of the USB keyboard (`text` as Slint reports it). Arrow and editing keys are Slint's private-use
/// characters; Ctrl + letter gives the control code; Alt sends Escape first.
pub fn key_bytes(text: &str, ctrl: bool, alt: bool) -> Vec<u8> {
    use slint::platform::Key;
    let k = |key: Key| String::from(char::from(key));
    let seq: Option<&str> = if text == k(Key::UpArrow) {
        Some("\x1b[A")
    } else if text == k(Key::DownArrow) {
        Some("\x1b[B")
    } else if text == k(Key::RightArrow) {
        Some("\x1b[C")
    } else if text == k(Key::LeftArrow) {
        Some("\x1b[D")
    } else if text == k(Key::Home) {
        Some("\x1b[H")
    } else if text == k(Key::End) {
        Some("\x1b[F")
    } else if text == k(Key::PageUp) {
        Some("\x1b[5~")
    } else if text == k(Key::PageDown) {
        Some("\x1b[6~")
    } else if text == k(Key::Delete) {
        Some("\x1b[3~")
    } else if text == k(Key::Backspace) {
        Some("\x7f")
    } else if text == k(Key::Tab) {
        Some("\t")
    } else if text == k(Key::Return) {
        Some("\r")
    } else if text == k(Key::Escape) {
        Some("\x1b")
    } else {
        None
    };
    let mut out: Vec<u8> = Vec::new();
    if let Some(s) = seq {
        out.extend_from_slice(s.as_bytes());
    } else {
        let mut chars = text.chars();
        let (Some(c), None) = (chars.next(), chars.next()) else {
            return Vec::new();
        };
        // Other private-use characters are keys without a terminal meaning (F-keys, modifiers).
        if ('\u{f700}'..='\u{f8ff}').contains(&c) {
            return Vec::new();
        }
        if ctrl && c.is_ascii() && (c.is_ascii_alphabetic() || "@[\\]^_".contains(c)) {
            out.push((c.to_ascii_uppercase() as u8) & 0x1f);
        } else {
            out.extend_from_slice(c.to_string().as_bytes());
        }
    }
    if alt {
        out.insert(0, 0x1b);
    }
    out
}

/// Bytes for the key row and the on-screen keyboard of the terminal; the Ctrl latch applies to one letter.
pub(super) fn soft_bytes(key: &str, ctrl: bool) -> Vec<u8> {
    match key {
        "esc" => vec![0x1b],
        "tab" => vec![b'\t'],
        "enter" => vec![b'\r'],
        "back" => vec![0x7f],
        "up" => b"\x1b[A".to_vec(),
        "down" => b"\x1b[B".to_vec(),
        "right" => b"\x1b[C".to_vec(),
        "left" => b"\x1b[D".to_vec(),
        other => key_bytes(other, ctrl, false),
    }
}

pub(super) fn term_color(idx: u16) -> Option<Color> {
    if idx >= DEFAULT_COLOR {
        return None;
    }
    crate::services::term::palette_rgb(idx).map(|(r, g, b)| Color::from_rgb_u8(r, g, b))
}

pub(super) const TERM_FG: Color = Color::from_rgb_u8(0xf2, 0xf4, 0xee);
pub(super) const TERM_BG: Color = Color::from_rgb_u8(0x06, 0x09, 0x06);

/// One screen row as runs with their first column (inverse swaps the colours; the default background draws nothing).
pub(super) fn term_line(runs: &[crate::services::tooltypes::TermRun]) -> TermLineUi {
    let mut col = 0i32;
    let mut out = Vec::new();
    for r in runs {
        let n = r.text.chars().count() as i32;
        if n == 0 {
            continue;
        }
        let (mut fg, mut bg) = (term_color(r.fg), term_color(r.bg));
        if r.inverse {
            let f = fg.unwrap_or(TERM_FG);
            let b = bg.unwrap_or(TERM_BG);
            fg = Some(b);
            bg = Some(f);
        }
        out.push(TermRunUi {
            col,
            text: ss(&r.text),
            fg: fg.unwrap_or(TERM_FG),
            bg: bg.unwrap_or(Color::from_argb_u8(0, 0, 0, 0)),
            has_bg: bg.is_some(),
            bold: r.bold,
            underline: r.underline,
        });
        col += n;
    }
    TermLineUi { runs: model(out) }
}

impl ToolsUi {
    pub(super) fn term_dims(&self, w: &MainWindow, kb: bool) -> (u16, u16) {
        let size = w.window().size();
        let scale = pack::ui_scale().max(0.5);
        let (lw, lh) = (size.width as f32 / scale, size.height as f32 / scale);
        let grid_h = lh - 40.0 - 24.0 - if kb { KB_H } else { 0.0 } - 6.0;
        let cols = (((lw - 12.0) / CELL_W).floor() as i32).clamp(20, 240) as u16;
        let rows = ((grid_h / CELL_H).floor() as i32).clamp(5, 100) as u16;
        (cols, rows)
    }

    pub fn kb_focus(&mut self, w: &MainWindow, target: &str) -> Out {
        w.global::<Tools>().set_kb_target(ss(target));
        Out::default()
    }

    pub fn kb_key(&mut self, w: &MainWindow, key: &str) -> Out {
        let t = w.global::<Tools>();
        // The SSH form picks its field by `kb-target`.
        let target = t.get_kb_target().to_string();
        let cur: String = match target.as_str() {
            "tn-name" => t.get_tn_name().into(),
            "tn-host" => t.get_tn_host().into(),
            "tn-user" => t.get_tn_user().into(),
            "tn-port" => t.get_tn_port().into(),
            "tn-bind" => t.get_tn_bind().into(),
            "tn-dest" => t.get_tn_dest().into(),
            "qc-name" => t.get_qc_name().into(),
            "qc-cmd" => t.get_qc_cmd().into(),
            _ => return Out::default(),
        };
        if key == "enter" {
            let next = match target.as_str() {
                "tn-name" => "tn-host",
                "tn-host" => "tn-user",
                "tn-user" => "tn-port",
                "tn-port" => "tn-bind",
                "tn-bind" => "tn-dest",
                "qc-name" => "qc-cmd",
                _ => "",
            };
            t.set_kb_target(ss(next));
            return Out::default();
        }
        let mut s = cur;
        if key == "back" {
            s.pop();
        } else if s.chars().count() < field_max(&target) && key.chars().count() == 1 {
            if target == "tn-port" && !key.chars().all(|c| c.is_ascii_digit()) {
                return Out::default();
            }
            s.push_str(key);
        }
        let v = ss(&s);
        match target.as_str() {
            "tn-name" => t.set_tn_name(v),
            "tn-host" => t.set_tn_host(v),
            "tn-user" => t.set_tn_user(v),
            "tn-port" => t.set_tn_port(v),
            "tn-bind" => t.set_tn_bind(v),
            "qc-name" => t.set_qc_name(v),
            "qc-cmd" => t.set_qc_cmd(v),
            _ => t.set_tn_dest(v),
        }
        Out::default()
    }

    // ---------------------------------------------------------------- terminal

    pub fn term_resize(&mut self, w: &MainWindow, cols: i32, rows: i32) -> Out {
        let (cols, rows) = (cols.clamp(20, 240) as u16, rows.clamp(5, 100) as u16);
        if (cols, rows) == (self.term_cols, self.term_rows) {
            return Out::default();
        }
        self.term_cols = cols;
        self.term_rows = rows;
        if w.global::<Tools>().get_tool() == "terminal" {
            return Out::cmd(Command::TermResize { cols, rows });
        }
        Out::default()
    }

    pub fn term_scroll(&mut self, w: &MainWindow, lines: i32) -> Out {
        if lines == 0 || w.global::<Tools>().get_tool() != "terminal" {
            return Out::default();
        }
        Out::cmd(Command::TermScroll(lines))
    }

    /// A key of the USB keyboard.
    pub fn term_key(&mut self, w: &MainWindow, text: &str, ctrl: bool, alt: bool) -> Out {
        if w.global::<Tools>().get_tool() != "terminal" {
            return Out::default();
        }
        let bytes = key_bytes(text, ctrl, alt);
        if bytes.is_empty() {
            return Out::default();
        }
        Out::cmd(Command::TermInput(bytes))
    }

    /// A key of the key row or the on-screen keyboard.
    pub fn term_soft(&mut self, w: &MainWindow, key: &str) -> Out {
        let t = w.global::<Tools>();
        if t.get_tool() != "terminal" {
            return Out::default();
        }
        if key == "ctrl" {
            self.term_ctrl = !self.term_ctrl;
            t.set_term_ctrl(self.term_ctrl);
            return Out::default();
        }
        let bytes = soft_bytes(key, self.term_ctrl);
        if self.term_ctrl {
            self.term_ctrl = false;
            t.set_term_ctrl(false);
        }
        if bytes.is_empty() {
            return Out::default();
        }
        Out::cmd(Command::TermInput(bytes))
    }

    pub(super) fn apply_term(&mut self, w: &MainWindow, s: &TermScreen) {
        let t = w.global::<Tools>();
        let lines: Vec<TermLineUi> = s.lines.iter().map(|l| term_line(l)).collect();
        t.set_term_lines(model(lines));
        t.set_term_open(s.open);
        t.set_term_note(ss(&s.note));
        t.set_term_title(ss(&s.title));
        t.set_term_cursor_row(s.cursor_row as i32);
        t.set_term_cursor_col(s.cursor_col as i32);
        t.set_term_cursor_visible(s.cursor_visible);
        t.set_term_scroll_offset(s.scroll_offset as i32);
        t.set_term_scrollback(s.scrollback_len as i32);
    }
}
