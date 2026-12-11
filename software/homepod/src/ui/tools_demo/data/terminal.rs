//! Demo terminal screen.

use super::*;

pub(in crate::ui::tools_demo) fn run(text: &str, fg: u16) -> TermRun {
    TermRun {
        text: text.into(),
        fg,
        bg: DEFAULT_COLOR,
        bold: false,
        underline: false,
        inverse: false,
    }
}

pub(in crate::ui::tools_demo) fn bold(text: &str, fg: u16) -> TermRun {
    TermRun {
        bold: true,
        ..run(text, fg)
    }
}

pub(in crate::ui::tools_demo) fn prompt() -> Vec<TermRun> {
    vec![
        bold("daniel@homepod", 10),
        run(":", 256),
        bold("~/projects", 12),
        run("$ ", 256),
    ]
}

/// A shell screen with colours, an inverse bar and the cursor after the prompt.
pub fn term_screen(typed: &str, rows: u16, scroll: u32) -> TermScreen {
    let mut lines: Vec<Vec<TermRun>> = Vec::new();
    let mut p = prompt();
    p.push(run("ls --color", 256));
    lines.push(p);
    lines.push(vec![
        bold("Documents", 12),
        run("  ", 256),
        bold("Music", 12),
        run("  ", 256),
        bold("Pictures", 12),
        run("  ", 256),
        run("notes.txt", 256),
        run("  ", 256),
        bold("homepod-start", 10),
    ]);
    let mut p = prompt();
    p.push(run("systemctl --user status homepod | head -4", 256));
    lines.push(p);
    lines.push(vec![
        bold("●", 10),
        run(" homepod.service - Dexa HomePod", 256),
    ]);
    lines.push(vec![
        run(
            "     Loaded: loaded (/home/daniel/.config/systemd/user/homepod.service; ",
            256,
        ),
        run("enabled", 10),
        run(")", 256),
    ]);
    lines.push(vec![
        run("     Active: ", 256),
        bold("active (running)", 10),
        run(" since Tue 2026-12-08 07:31:02 CET; 14h ago", 256),
    ]);
    lines.push(vec![run("   Main PID: 1184 (homepod)", 256)]);
    let mut p = prompt();
    p.push(run("tail -n 3 /var/log/homepod.log", 256));
    lines.push(p);
    lines.push(vec![
        run("[07:31:04] ", 8),
        run("INFO", 14),
        run(" screen 1280x720 at scale 1.8", 256),
    ]);
    lines.push(vec![
        run("[07:31:05] ", 8),
        run("WARN", 11),
        run(" bluetooth: no adapter yet, retrying", 256),
    ]);
    lines.push(vec![
        run("[07:31:09] ", 8),
        run("ERROR", 9),
        run(" weather: request timed out", 256),
    ]);
    lines.push(vec![
        TermRun {
            text: " 1 ".into(),
            fg: 0,
            bg: 12,
            bold: false,
            underline: false,
            inverse: false,
        },
        TermRun {
            text: " bash ".into(),
            fg: DEFAULT_COLOR,
            bg: DEFAULT_COLOR,
            bold: false,
            underline: false,
            inverse: true,
        },
    ]);
    let mut p = prompt();
    let col = 12 + 8 + 4 + 2 + typed.chars().count();
    p.push(run(typed, 256));
    lines.push(p);
    let cursor_row = (lines.len() - 1) as u16;
    while lines.len() < rows as usize {
        lines.push(Vec::new());
    }
    lines.truncate(rows as usize);
    TermScreen {
        open: true,
        cols: 80,
        rows,
        cursor_row,
        cursor_col: (col as u16).min(79),
        cursor_visible: true,
        title: "daniel@homepod: ~/projects".into(),
        lines,
        scrollback_len: 342,
        scroll_offset: scroll,
        note: String::new(),
    }
}
