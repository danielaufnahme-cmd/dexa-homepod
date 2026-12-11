//! Privacy lock: PIN pad, lockout countdown and the action waiting behind a locked area.

use super::*;

pub(super) fn lockout_text(secs: u64) -> String {
    format!(
        "Too many tries. Try again in {}:{:02}",
        secs / 60,
        secs % 60
    )
}

impl ToolsUi {
    pub(super) fn gated(&self, area: &str) -> bool {
        self.locked && self.areas.iter().any(|a| a == area)
    }

    pub(super) fn apply_lock_flags(&self, w: &MainWindow) {
        let t = w.global::<Tools>();
        t.set_locked(self.locked);
        t.set_lock_terminal(self.gated("terminal"));
        t.set_lock_tunnels(self.gated("tunnels"));
        t.set_lock_desktop(self.gated("desktop"));
        t.set_lock_meetings(self.gated("meetings"));
        t.set_lock_deck(self.gated("macros") || self.gated("pc_screenshots"));
    }

    pub(super) fn ask_pin(
        &mut self,
        w: &MainWindow,
        area: &str,
        pending: Option<Pending>,
        now: u64,
    ) -> Out {
        let t = w.global::<Tools>();
        self.pin.clear();
        self.awaiting = false;
        self.pending = pending;
        t.set_pin_len(0);
        t.set_pin_area(ss(area_label(area)));
        t.set_pin_open(true);
        self.show_lockout(w, now);
        if !self.lockout_shown {
            t.set_pin_info("".into());
        }
        Out::default()
    }

    /// Is the PIN pad blocked by a lockout? Updates the line under the dots.
    pub(super) fn show_lockout(&mut self, w: &MainWindow, now: u64) {
        let t = w.global::<Tools>();
        if self.lockout_until > now {
            let secs = (self.lockout_until - now).div_ceil(1000);
            t.set_pin_info(ss(lockout_text(secs)));
            t.set_pin_locked_out(true);
            self.lockout_shown = true;
        } else if self.lockout_shown {
            self.lockout_shown = false;
            t.set_pin_locked_out(false);
            t.set_pin_info("".into());
        }
    }

    /// `guard` callback: may this area open now? If not, the PIN pad opens and the action waits for the unlock.
    pub fn guard(&mut self, w: &MainWindow, area: &str) -> Out {
        let now = daily::now_ms();
        if area.is_empty() {
            let mut o = self.ask_pin(w, "", None, now);
            o.ok = false;
            return o;
        }
        if !self.gated(area) {
            return Out {
                ok: true,
                ..Out::default()
            };
        }
        let pending = match area {
            "meetings" => Some(Pending::Tool("meetings".into())),
            "pc_screenshots" => Some(Pending::Chat),
            _ => None,
        };
        self.ask_pin(w, area, pending, now)
    }

    /// Gate for code paths in `mod.rs` (Stream Deck tile, meeting summary): true = go ahead.
    pub fn allow_deck_tap(&mut self, w: &MainWindow, tile: &str) -> bool {
        if self.gated("macros") || self.gated("pc_screenshots") {
            let area = if self.gated("macros") {
                "macros"
            } else {
                "pc_screenshots"
            };
            self.ask_pin(
                w,
                area,
                Some(Pending::DeckTap(tile.to_string())),
                daily::now_ms(),
            );
            false
        } else {
            true
        }
    }

    pub fn allow_meeting(&mut self, w: &MainWindow, id: &str) -> bool {
        if self.gated("meetings") {
            self.ask_pin(
                w,
                "meetings",
                Some(Pending::MeetingOpen(id.to_string())),
                daily::now_ms(),
            );
            false
        } else {
            true
        }
    }

    pub fn pin_digit(&mut self, w: &MainWindow, d: i32) -> Out {
        let t = w.global::<Tools>();
        let now = daily::now_ms();
        if !t.get_pin_open() || !(0..=9).contains(&d) {
            return Out::default();
        }
        self.show_lockout(w, now);
        if self.lockout_until > now || self.awaiting {
            return Out::default();
        }
        t.set_pin_info("".into());
        self.pin.push(char::from(b'0' + d as u8));
        t.set_pin_len(self.pin.len() as i32);
        if self.pin.len() < 4 {
            return Out::default();
        }
        // Send and forget: the digits leave this struct and the dots reset at once.
        let pin = std::mem::take(&mut self.pin);
        t.set_pin_len(0);
        self.awaiting = true;
        Out::cmd(Command::UnlockPin(pin.into()))
    }

    pub fn pin_back(&mut self, w: &MainWindow) -> Out {
        self.pin.pop();
        w.global::<Tools>().set_pin_len(self.pin.len() as i32);
        Out::default()
    }

    pub fn pin_cancel(&mut self, w: &MainWindow) -> Out {
        self.close_pin(w);
        self.pending = None;
        Out::default()
    }

    pub(super) fn close_pin(&mut self, w: &MainWindow) {
        let t = w.global::<Tools>();
        self.pin.clear();
        self.awaiting = false;
        t.set_pin_len(0);
        t.set_pin_info("".into());
        t.set_pin_locked_out(false);
        self.lockout_shown = false;
        t.set_pin_open(false);
    }

    /// The lock service answers a wrong PIN with a toast ("Wrong PIN (3 tries left)"): show it on the pad instead.
    /// True = it was for the PIN pad and must not become a toast (keeps the pad's own wording).
    pub fn pin_feedback(&mut self, w: &MainWindow, msg: &str, now: u64) -> bool {
        let t = w.global::<Tools>();
        if !t.get_pin_open() || !self.awaiting {
            return false;
        }
        if let Some(rest) = msg.strip_prefix("Wrong PIN") {
            self.awaiting = false;
            let tries: String = rest.chars().filter(|c| c.is_ascii_digit()).collect();
            let info = match tries.parse::<u32>() {
                Ok(1) => "Wrong PIN, 1 try left".to_string(),
                Ok(n) => format!("Wrong PIN, {n} tries left"),
                Err(_) => "Wrong PIN".to_string(),
            };
            t.set_pin_info(ss(info));
            t.set_pin_shake(t.get_pin_shake() + 1);
            true
        } else if let Some(rest) = msg.strip_prefix("Too many tries") {
            self.awaiting = false;
            let secs: u64 = rest
                .chars()
                .filter(|c| c.is_ascii_digit())
                .collect::<String>()
                .parse()
                .unwrap_or(60);
            self.lockout_until = now + secs * 1000;
            self.show_lockout(w, now);
            t.set_pin_shake(t.get_pin_shake() + 1);
            true
        } else if msg.starts_with("A PIN is 4") {
            self.awaiting = false;
            true
        } else {
            false
        }
    }

    pub(super) fn apply_lock_state(
        &mut self,
        w: &MainWindow,
        locked: bool,
        areas: Vec<String>,
        lockout_until: u64,
        guest: bool,
    ) -> Out {
        w.global::<Tools>().set_guest_mode(guest);
        let now = daily::now_ms();
        self.locked = locked;
        self.areas = areas;
        self.lockout_until = lockout_until;
        self.apply_lock_flags(w);
        let t = w.global::<Tools>();
        let mut out = Out::default();
        if !locked {
            let was_open = t.get_pin_open();
            self.close_pin(w);
            if was_open {
                if let Some(p) = self.pending.take() {
                    out.extend(self.run_pending(w, p));
                }
            }
            return out;
        }
        self.awaiting = false;
        self.show_lockout(w, now);
        // A protected tool that is open when the lock closes is closed with it.
        let tool = t.get_tool().to_string();
        if tool_area(&tool).is_some_and(|a| self.gated(a)) {
            out.extend(self.leave_tool(w));
        }
        out
    }

    pub(super) fn run_pending(&mut self, w: &MainWindow, p: Pending) -> Out {
        match p {
            Pending::Tool(id) => self.open_tool(w, &id),
            Pending::Ssh(id) => self.tn_connect(w, &id),
            Pending::DeckTap(tile_id) => Out::cmd(Command::DeckAction { tile_id }),
            Pending::MeetingOpen(id) => Out::cmd(Command::OpenMeetingSummary(id)),
            Pending::Chat => {
                w.global::<Pack>().set_chat_open(true);
                Out::default()
            }
        }
    }
}
