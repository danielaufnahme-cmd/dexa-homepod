//! Callbacks to commands: the `School` global callbacks become bus commands.

use super::{Sender, MAX_ENTRY};
use slint::ComponentHandle;
use slint::SharedString;

use crate::bus::Command;
use crate::services::schooltypes::HubScreen;
use crate::ui::{MainWindow, School};

use super::apply::apply_screen;
use super::format::ss;
use super::tiles::{phys_key, set_tiles, PhysKey};

/// The text field after one key of the on-screen keyboard (a character or "back").
pub fn edit_entry(text: &str, key: &str) -> String {
    let mut t = text.to_string();
    if key == "back" {
        t.pop();
    } else if t.chars().count() + key.chars().count() <= MAX_ENTRY {
        t.push_str(key);
    }
    t
}

/// Enter / the send button: the question goes to Dexa, or the text to the open tool. Sends nothing for an empty field.
fn submit(w: &MainWindow, send: &Sender) {
    let s = w.global::<School>();
    let text = s.get_entry_text().trim().to_string();
    if text.is_empty() {
        return;
    }
    if s.get_ask_open() {
        s.set_entry_text(SharedString::default());
        s.set_ask_open(false);
        // The answer arrives as `Event::StudyHub` (tool "ask"); until then the question is on screen.
        apply_screen(
            &s,
            &HubScreen {
                open: true,
                tool: "ask".into(),
                title: "Ask Dexa".into(),
                subtitle: text.clone(),
                busy: true,
                progress: -1.0,
                ..Default::default()
            },
        );
        send(w, Command::AskDexa(text));
    } else if s.get_screen_open() && s.get_screen_input() {
        s.set_entry_text(SharedString::default());
        send(w, Command::HubInput(text));
    }
}

fn on_key(w: &MainWindow, send: &Sender, key: &str) {
    let s = w.global::<School>();
    if key == "enter" {
        submit(w, send);
    } else {
        s.set_entry_text(ss(edit_entry(&s.get_entry_text(), key)));
    }
}

/// Connect every `School` callback. `send` gets the commands.
pub fn wire(win: &MainWindow, send: Sender) {
    let s = win.global::<School>();
    set_tiles(win);
    macro_rules! cb {
        ($on:ident ($($a:ident),*) => |$w:ident, $send:ident| $body:expr) => {{
            let $send = send.clone();
            let weak = win.as_weak();
            s.$on(move |$($a),*| {
                if let Some($w) = weak.upgrade() {
                    let $w = &$w;
                    $body
                }
            });
        }};
    }
    cb!(on_set_school_mode(on) => |w, send| send(w, Command::SetSchoolMode(on)));
    cb!(on_set_allow_sound(on) => |w, send| send(w, Command::SetAllowSchoolSound(on)));
    cb!(on_set_carry(mode) => |w, send| send(w, Command::SetCarryMode(mode.to_string())));
    cb!(on_carry_action(action, value) => |w, send| send(w, Command::CarryAction { action: action.to_string(), value: value.to_string() }));
    cb!(on_go_standby() => |w, send| send(w, Command::Standby(true)));
    cb!(on_lecture_toggle() => |w, send| {
        w.global::<School>().set_rec_panel(false);
        send(w, Command::LectureToggle { subject: String::new() })
    });
    cb!(on_lecture_confused() => |w, send| send(w, Command::LectureConfused));
    cb!(on_lecture_calendar(id, add) => |w, send| send(w, Command::LectureCalendar { id: id.to_string(), add }));
    cb!(on_hub_open_tool(tool, arg) => |w, send| send(w, Command::HubOpen { tool: tool.to_string(), arg: arg.to_string() }));
    cb!(on_hub_chip(id) => |w, send| send(w, Command::HubChip(id.to_string())));
    cb!(on_hub_photo() => |w, send| send(w, Command::HubPhoto));
    cb!(on_hub_knob(steps) => |w, send| send(w, Command::HubKnob(steps)));
    cb!(on_hub_close() => |w, send| {
        let s = w.global::<School>();
        s.set_screen_open(false);
        s.set_kb_open(false);
        s.set_entry_text(SharedString::default());
        send(w, Command::HubClose)
    });
    cb!(on_open_ask() => |w, send| {
        let _ = &send;
        let s = w.global::<School>();
        s.set_entry_text(SharedString::default());
        s.set_kb_open(false);
        s.set_ask_open(true);
    });
    cb!(on_key(key) => |w, send| on_key(w, &send, &key));
    {
        let send = send.clone();
        let weak = win.as_weak();
        s.on_phys_key(move |text| {
            let Some(w) = weak.upgrade() else {
                return false;
            };
            let s = w.global::<School>();
            match phys_key(&text) {
                PhysKey::Insert(t) => on_key(&w, &send, &t),
                PhysKey::Back => on_key(&w, &send, "back"),
                PhysKey::Enter => on_key(&w, &send, "enter"),
                PhysKey::Escape if s.get_ask_open() => s.set_ask_open(false),
                PhysKey::Escape if s.get_kb_open() => s.set_kb_open(false),
                PhysKey::Escape | PhysKey::Other => return false,
            }
            true
        });
    }
}
