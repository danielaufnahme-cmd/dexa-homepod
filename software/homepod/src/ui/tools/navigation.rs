//! Opening, leaving and going back in the Tools area; the per-tick refresh.

use super::*;

impl ToolsUi {
    /// Once per tick: the lockout countdown, and tools that must not outlive the screen.
    pub fn tick(&mut self, w: &MainWindow, now: u64) -> Out {
        let t = w.global::<Tools>();
        if t.get_pin_open() {
            self.show_lockout(w, now);
        }
        if w.get_screen_off() && t.get_tool() == "terminal" {
            return self.leave_tool(w);
        }
        Out::default()
    }

    // ---------------------------------------------------------------- navigation

    /// The launcher is the Tools / Info slide of the carousel; `Tools.open` only covers it with a tool screen.
    pub fn show(&mut self, w: &MainWindow) -> Out {
        w.set_settings_open(false);
        let t = w.global::<Tools>();
        t.set_tool("".into());
        t.set_folder("".into());
        t.set_open(false);
        w.global::<Pack>().set_slide(crate::ui::slides::SLIDE_TOOLS);
        Out::default()
    }

    pub fn open_tool(&mut self, w: &MainWindow, id: &str) -> Out {
        let t = w.global::<Tools>();
        if let Some(area) = tool_area(id) {
            if self.gated(area) {
                return self.ask_pin(
                    w,
                    area,
                    Some(Pending::Tool(id.to_string())),
                    daily::now_ms(),
                );
            }
        }
        let close_all = |t: &Tools| {
            t.set_open(false);
            t.set_tool("".into());
            t.set_folder("".into());
        };
        // A tool of the System folder keeps the folder (back returns to it); anything else is opened from the main grid.
        if !SYSTEM_TOOLS.contains(&id) {
            t.set_folder("".into());
        }
        // Every tool screen: the Tools view comes up over the slides.
        let reset = |t: &Tools| {
            t.set_kb_target("".into());
            t.set_desktop_confirm(false);
            t.set_open(true);
        };
        match id {
            // The System folder: a second grid on the tool screen, with a back button.
            "system" => {
                reset(&t);
                t.set_tool("".into());
                t.set_folder("system".into());
                Out::default()
            }
            // School & Learning suite: their views are drawn by `ui/school.rs` over the launcher.
            "carry" | "carry_panel" | "schoolcarry" | "studyhub" | "record" | "stemref" => {
                let s = w.global::<School>();
                let mode = s.get_carry_mode();
                match id {
                    // The Carry switch: off -> the default profile (Settings); any profile on -> off.
                    "carry" => Out::cmd(Command::SetCarryMode(
                        carry_switch_target(&mode, &w.global::<Pack>().get_carry_profile()).into(),
                    )),
                    // The rest of the Carry tile: the panel (profile picker, Travel Mode, trip card).
                    "carry_panel" => {
                        s.set_carry_open(true);
                        Out::default()
                    }
                    // Former tile id, still accepted: School Carry on / off.
                    "schoolcarry" => Out::cmd(Command::SetCarryMode(
                        if mode == "school" { "off" } else { "school" }.into(),
                    )),
                    "studyhub" => {
                        crate::ui::school::show_hub_front(w);
                        Out::default()
                    }
                    "record" => Out::cmd(Command::LectureToggle {
                        subject: String::new(),
                    }),
                    _ => Out::cmd(Command::HubOpen {
                        tool: "reference".into(),
                        arg: String::new(),
                    }),
                }
            }
            "guest" => {
                close_all(&t);
                Out::cmd(Command::ShowGuestWifi)
            }
            "call" => {
                close_all(&t);
                Out::cmd(Command::SetInCall(!w.global::<Pack>().get_in_call()))
            }
            "travel" => Out::cmd(Command::SetTravelMode(
                !w.global::<Pack>().get_travel_mode(),
            )),
            "bedtime" => self.bedtime(w),
            "alarms" => {
                reset(&t);
                t.set_tool("alarms".into());
                t.set_al_confirm("".into());
                self.close_time_editor(w);
                self.fill_alarms(w);
                Out::default()
            }
            "desktop" => {
                t.set_desktop_note("".into());
                t.set_desktop_confirm(true);
                Out::default()
            }
            "terminal" => {
                reset(&t);
                self.term_from_ssh = false;
                let (cols, rows) = self.show_terminal(w, "");
                Out::cmd(Command::TermOpen { cols, rows })
            }
            "tunnels" => {
                reset(&t);
                t.set_tool("tunnels".into());
                t.set_tn_form(false);
                t.set_tn_confirm("".into());
                t.set_qc_server("".into());
                t.set_qc_form(false);
                Out::cmd(Command::TunnelsRefresh)
            }
            "cinema" => {
                reset(&t);
                t.set_tool("cinema".into());
                self.cin_show = None;
                self.cin_season = None;
                self.fill_cinema(w);
                Out::cmd(Command::CinemaScan)
            }
            "usb" => {
                reset(&t);
                t.set_tool("usb".into());
                t.set_usb_result("".into());
                Out::cmd(Command::UsbRefresh)
            }
            // USB movie import (from the notice, Movies & TV or Eject USB).
            "usbimport" => {
                reset(&t);
                t.set_tool("usbimport".into());
                self.open_import(w)
            }
            "selftest" => {
                reset(&t);
                t.set_tool("selftest".into());
                Out::cmd(Command::SelfTestOpen)
            }
            "health" => {
                reset(&t);
                t.set_tool("health".into());
                Out::cmd(Command::HealthRefresh)
            }
            "hotspot" => {
                reset(&t);
                t.set_tool("hotspot".into());
                Out::cmd(Command::HotspotRefresh)
            }
            "mixer" => {
                reset(&t);
                t.set_tool("mixer".into());
                Out::cmd(Command::MixerRefresh)
            }
            // Info tools (former carousel slides and the former home stats card).
            "cheats" => {
                reset(&t);
                t.set_tool("cheats".into());
                // Re-read the open sheet: it may have changed in the panel.
                let name = w.global::<Pack>().get_sheet_name().to_string();
                if name.is_empty() {
                    Out::default()
                } else {
                    Out::cmd(Command::OpenCheatsheet(name))
                }
            }
            "markets" => {
                reset(&t);
                t.set_tool("markets".into());
                // Quotes refresh only while the markets are looked at.
                Out::cmd(Command::SlideShown(crate::services::slides::SLIDE_MARKETS))
            }
            "stats" => {
                reset(&t);
                t.set_tool("stats".into());
                Out::default()
            }
            // The "Summarized" meetings and Start / Stop recording (formerly a Settings tab).
            "meetings" => {
                reset(&t);
                t.set_tool("meetings".into());
                Out::default()
            }
            _ => Out::default(),
        }
    }

    /// The terminal screen, empty, waiting for the first output. Returns the size the session should get.
    pub(super) fn show_terminal(&mut self, w: &MainWindow, note: &str) -> (u16, u16) {
        let t = w.global::<Tools>();
        t.set_tool("terminal".into());
        t.set_term_kb(false);
        t.set_term_ctrl(false);
        t.set_term_lines(model(Vec::new()));
        t.set_term_note(ss(note));
        t.set_term_open(false);
        t.set_term_scroll_offset(0);
        self.term_ctrl = false;
        let (cols, rows) = self.term_dims(w, false);
        self.term_cols = cols;
        self.term_rows = rows;
        (cols, rows)
    }

    /// Back to the launcher slide; the tool's close / off command goes out.
    pub fn leave_tool(&mut self, w: &MainWindow) -> Out {
        let t = w.global::<Tools>();
        let tool = t.get_tool().to_string();
        let mut out = Out::default();
        match tool.as_str() {
            "terminal" => {
                out.push(Command::TermClose);
                t.set_term_open(false);
                t.set_term_lines(model(Vec::new()));
                t.set_term_kb(false);
                self.term_ctrl = false;
                t.set_term_ctrl(false);
                // An SSH session goes back to the server list.
                if std::mem::take(&mut self.term_from_ssh) {
                    t.set_kb_target("".into());
                    t.set_tool("tunnels".into());
                    out.push(Command::TunnelsRefresh);
                    return out;
                }
            }
            "selftest" => {
                out.push(Command::SelfTestClose);
            }
            "cinema" => {
                if self.pb_state != "stopped" && !self.pb_state.is_empty() {
                    out.push(Command::CinemaCtl {
                        action: "stop".into(),
                        value: 0.0,
                    });
                }
            }
            "tunnels" => {
                t.set_tn_form(false);
                t.set_tn_confirm("".into());
                t.set_qc_server("".into());
                t.set_qc_form(false);
            }
            "alarms" => {
                t.set_al_confirm("".into());
                self.close_time_editor(w);
            }
            _ => {}
        }
        t.set_kb_target("".into());
        t.set_tool("".into());
        // Opened from the System folder: back to the folder, else back to the Tools / Info slide.
        t.set_open(!t.get_folder().is_empty());
        out
    }

    pub fn back(&mut self, w: &MainWindow) -> Out {
        let t = w.global::<Tools>();
        if t.get_desktop_confirm() {
            return Out::default();
        }
        // Back inside the SSH tool: the quick commands form, then the quick commands, then the server list.
        if t.get_tool() == "tunnels" && !t.get_qc_server().is_empty() {
            return if t.get_qc_form() {
                self.qc_cancel(w)
            } else {
                self.qc_close(w)
            };
        }
        if !t.get_tool().is_empty() {
            return self.leave_tool(w);
        }
        t.set_folder("".into());
        t.set_open(false);
        Out::default()
    }

    // ---------------------------------------------------------------- Desktop Mode

    /// The confirm button: the service checks the privacy lock and the device, and answers with a toast either way.
    pub fn desktop_go(&mut self, w: &MainWindow) -> Out {
        let t = w.global::<Tools>();
        t.set_desktop_note("".into());
        t.set_desktop_confirm(false);
        Out::cmd(Command::EnterDesktopMode)
    }
}
