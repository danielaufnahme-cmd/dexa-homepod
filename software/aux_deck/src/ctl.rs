//! Controller: turns key presses, pad gestures, deck taps and workspace taps into sink events and commands.
//! No UI toolkit in here, so it is tested with a recording sink and a recording command runner.

use crate::config::{Tile, TileAction};
use crate::gesture::Out;
use crate::keys::*;
use crate::layout::{resolve, KeyAction, KeyDef};
use crate::repeat::RepeatTiming;
use crate::sink::InputSink;
use crate::sticky::{Level, Mod, Sticky};
use crate::unicode::{external_argv, hex_entry_events, Method};

pub type Runner = Box<dyn FnMut(&[String]) -> Result<(), String>>;

struct Held {
    code: u16,
    mods: Vec<Mod>,
    since_ms: u64,
    emitted: u64,
}

#[derive(Debug, PartialEq)]
pub enum TileResult {
    Ran,
    AskConfirm,
    Failed(String),
    None,
}

pub const CONFIRM_WINDOW_MS: u64 = 4000;

pub struct Controller {
    sink: Box<dyn InputSink>,
    run: Runner,
    pub sticky: Sticky,
    pub fn_on: bool,
    pub repeat: RepeatTiming,
    pub unicode: Method,
    pub unicode_cmd: Vec<String>,
    held: Option<Held>,
    confirm: Option<(usize, u64)>,
}

impl Controller {
    pub fn new(
        sink: Box<dyn InputSink>,
        run: Runner,
        repeat: RepeatTiming,
        unicode: Method,
        unicode_cmd: Vec<String>,
    ) -> Controller {
        Controller {
            sink,
            run,
            sticky: Sticky::default(),
            fn_on: false,
            repeat,
            unicode,
            unicode_cmd,
            held: None,
            confirm: None,
        }
    }

    pub fn input_available(&self) -> bool {
        self.sink.available()
    }

    fn tap_with(&mut self, code: u16, mods: &[Mod]) {
        for m in mods {
            self.sink.key(m.code(), true);
        }
        self.sink.key(code, true);
        self.sink.key(code, false);
        for m in mods.iter().rev() {
            self.sink.key(m.code(), false);
        }
    }

    /// Finger down on a key.
    pub fn key_down(&mut self, k: &KeyDef, now_ms: u64) {
        match k.action {
            KeyAction::Mod(m) => self.sticky.tap(m, now_ms),
            KeyAction::Fn => self.fn_on = !self.fn_on,
            KeyAction::Symbols => {}
            KeyAction::Code(_) => {
                let shift = self.sticky.active(Mod::Shift);
                let Some(code) = resolve(k, shift, self.fn_on).1 else {
                    return;
                };
                self.fn_on = false;
                let mods = self.sticky.consume();
                self.tap_with(code, &mods);
                self.held = Some(Held {
                    code,
                    mods,
                    since_ms: now_ms,
                    emitted: 0,
                });
            }
        }
    }

    pub fn key_up(&mut self) {
        self.held = None;
    }

    /// Call every ~20 ms while a key is held: emits the repeats that are due.
    pub fn tick(&mut self, now_ms: u64) {
        let Some(h) = &mut self.held else { return };
        let due = self.repeat.due(now_ms.saturating_sub(h.since_ms));
        let (code, mods, n) = (h.code, h.mods.clone(), due.saturating_sub(h.emitted));
        h.emitted = due.max(h.emitted);
        for _ in 0..n {
            self.tap_with(code, &mods);
        }
    }

    pub fn mod_level(&self, m: Mod) -> Level {
        self.sticky.level(m)
    }

    pub fn pad(&mut self, outs: &[Out]) {
        for o in outs {
            match *o {
                Out::Move(dx, dy) => self.sink.rel(dx, dy),
                Out::Wheel(h, v) => self.sink.wheel(v, h),
                Out::Click(b) => {
                    self.sink.button(b, true);
                    self.sink.button(b, false);
                }
                // Pinch = Ctrl + wheel, the zoom gesture of browsers, image viewers and terminals.
                Out::Zoom(n) => {
                    self.sink.key(crate::keys::KEY_LEFTCTRL, true);
                    self.sink.wheel(n, 0);
                    self.sink.key(crate::keys::KEY_LEFTCTRL, false);
                }
            }
        }
    }

    pub fn button(&mut self, code: u16, down: bool) {
        self.sink.button(code, down);
    }

    pub fn events(&mut self, ev: &[(u16, bool)]) {
        for &(c, d) in ev {
            self.sink.key(c, d);
        }
    }

    /// Type one Unicode character with the configured method.
    pub fn type_char(&mut self, c: char) -> Result<(), String> {
        match self.unicode {
            Method::Uinput => {
                self.events(&hex_entry_events(c));
                Ok(())
            }
            Method::External => (self.run)(&external_argv(&self.unicode_cmd, c)),
        }
    }

    /// Workspace tile: SUPER+n, or SUPER+SHIFT+n on a long press.
    pub fn workspace(&mut self, n: u8, move_window: bool) {
        let Some(code) = name_to_code(&n.to_string()) else {
            return;
        };
        let mut codes = vec![KEY_LEFTMETA];
        if move_window {
            codes.push(KEY_LEFTSHIFT);
        }
        codes.push(code);
        self.events(&combo_events(&codes));
    }

    pub fn tile_tap(&mut self, i: usize, tiles: &[Tile], now_ms: u64) -> TileResult {
        let Some(t) = tiles.get(i) else {
            return TileResult::None;
        };
        if t.confirm {
            match self.confirm {
                Some((j, at)) if j == i && now_ms.saturating_sub(at) <= CONFIRM_WINDOW_MS => {
                    self.confirm = None
                }
                _ => {
                    self.confirm = Some((i, now_ms));
                    return TileResult::AskConfirm;
                }
            }
        }
        match &t.action {
            TileAction::Keys(ev) => {
                self.events(ev);
                TileResult::Ran
            }
            TileAction::Command(argv) => match (self.run)(argv) {
                Ok(()) => TileResult::Ran,
                Err(e) => TileResult::Failed(e),
            },
        }
    }

    /// Index of the tile waiting for its confirm tap, if still valid.
    pub fn confirming(&self, now_ms: u64) -> Option<usize> {
        self.confirm
            .filter(|&(_, at)| now_ms.saturating_sub(at) <= CONFIRM_WINDOW_MS)
            .map(|(i, _)| i)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::layout::keyboard;
    use crate::sink::fake::{Ev, RecordingSink};
    use std::cell::RefCell;
    use std::rc::Rc;

    type Log = Rc<RefCell<Vec<Ev>>>;
    type Ran = Rc<RefCell<Vec<Vec<String>>>>;

    fn setup(method: Method) -> (Controller, Log, Ran) {
        let sink = RecordingSink::default();
        let log = sink.log.clone();
        let ran: Ran = Rc::default();
        let r2 = ran.clone();
        let run: Runner = Box::new(move |argv| {
            r2.borrow_mut().push(argv.to_vec());
            Ok(())
        });
        (
            Controller::new(
                Box::new(sink),
                run,
                RepeatTiming::default(),
                method,
                vec!["wtype".into()],
            ),
            log,
            ran,
        )
    }

    fn key(code: u16) -> KeyDef {
        keyboard()
            .into_iter()
            .find(|k| k.action == KeyAction::Code(code))
            .unwrap()
    }

    fn modkey(m: Mod) -> KeyDef {
        keyboard()
            .into_iter()
            .find(|k| k.action == KeyAction::Mod(m))
            .unwrap()
    }

    #[test]
    fn plain_key_is_a_tap() {
        let (mut c, log, _) = setup(Method::Uinput);
        c.key_down(&key(30), 0);
        c.key_up();
        assert_eq!(*log.borrow(), vec![Ev::Key(30, true), Ev::Key(30, false)]);
    }

    #[test]
    fn latched_shift_wraps_exactly_one_key() {
        let (mut c, log, _) = setup(Method::Uinput);
        c.key_down(&modkey(Mod::Shift), 0);
        c.key_up();
        assert!(log.borrow().is_empty());
        c.key_down(&key(30), 100);
        c.key_up();
        c.key_down(&key(30), 200);
        c.key_up();
        assert_eq!(
            *log.borrow(),
            vec![
                Ev::Key(KEY_LEFTSHIFT, true),
                Ev::Key(30, true),
                Ev::Key(30, false),
                Ev::Key(KEY_LEFTSHIFT, false),
                Ev::Key(30, true),
                Ev::Key(30, false),
            ]
        );
    }

    #[test]
    fn locked_ctrl_stays_for_every_key() {
        let (mut c, log, _) = setup(Method::Uinput);
        c.key_down(&modkey(Mod::Ctrl), 0);
        c.key_down(&modkey(Mod::Ctrl), 200);
        assert_eq!(c.mod_level(Mod::Ctrl), Level::Locked);
        c.key_down(&key(46), 400);
        c.key_down(&key(47), 500);
        let n = log
            .borrow()
            .iter()
            .filter(|e| **e == Ev::Key(KEY_LEFTCTRL, true))
            .count();
        assert_eq!(n, 2);
    }

    #[test]
    fn fn_layer_sends_f_key_once() {
        let (mut c, log, _) = setup(Method::Uinput);
        c.key_down(
            &keyboard()
                .into_iter()
                .find(|k| k.action == KeyAction::Fn)
                .unwrap(),
            0,
        );
        c.key_down(&key(2), 10);
        c.key_up();
        c.key_down(&key(2), 20);
        assert_eq!(
            *log.borrow(),
            vec![
                Ev::Key(59, true),
                Ev::Key(59, false),
                Ev::Key(2, true),
                Ev::Key(2, false)
            ]
        );
    }

    #[test]
    fn holding_repeats_after_delay_and_stops_on_release() {
        let (mut c, log, _) = setup(Method::Uinput);
        c.key_down(&key(14), 1000);
        c.tick(1200);
        assert_eq!(log.borrow().len(), 2);
        c.tick(1400);
        assert_eq!(log.borrow().len(), 4);
        c.tick(1480);
        assert_eq!(log.borrow().len(), 8);
        c.key_up();
        c.tick(3000);
        assert_eq!(log.borrow().len(), 8);
    }

    #[test]
    fn modifier_keys_never_repeat() {
        let (mut c, log, _) = setup(Method::Uinput);
        c.key_down(&modkey(Mod::Alt), 0);
        c.tick(5000);
        assert!(log.borrow().is_empty());
    }

    #[test]
    fn unicode_via_uinput_and_external() {
        let (mut c, log, ran) = setup(Method::Uinput);
        c.type_char('€').unwrap();
        assert_eq!(log.borrow().first(), Some(&Ev::Key(KEY_LEFTCTRL, true)));
        assert!(ran.borrow().is_empty());
        let (mut c, log, ran) = setup(Method::External);
        c.type_char('ß').unwrap();
        assert!(log.borrow().is_empty());
        assert_eq!(
            *ran.borrow(),
            vec![vec!["wtype".to_string(), "ß".to_string()]]
        );
    }

    #[test]
    fn workspace_tap_and_long_press() {
        let (mut c, log, _) = setup(Method::Uinput);
        c.workspace(3, false);
        assert_eq!(
            *log.borrow(),
            vec![
                Ev::Key(125, true),
                Ev::Key(4, true),
                Ev::Key(4, false),
                Ev::Key(125, false)
            ]
        );
        log.borrow_mut().clear();
        c.workspace(9, true);
        assert_eq!(
            *log.borrow(),
            vec![
                Ev::Key(125, true),
                Ev::Key(42, true),
                Ev::Key(10, true),
                Ev::Key(10, false),
                Ev::Key(42, false),
                Ev::Key(125, false)
            ]
        );
    }

    #[test]
    fn git_push_needs_a_confirm_tap_within_the_window() {
        let (mut c, _, ran) = setup(Method::Uinput);
        let cfg = Config::defaults("/h");
        assert_eq!(c.tile_tap(2, &cfg.tiles, 0), TileResult::AskConfirm);
        assert_eq!(c.confirming(100), Some(2));
        assert!(ran.borrow().is_empty());
        assert_eq!(c.tile_tap(2, &cfg.tiles, 1000), TileResult::Ran);
        assert_eq!(ran.borrow()[0], vec!["git", "-C", "/h", "push"]);
        // Too late: asks again instead of running.
        assert_eq!(c.tile_tap(2, &cfg.tiles, 20000), TileResult::AskConfirm);
        assert_eq!(
            c.tile_tap(2, &cfg.tiles, 20000 + CONFIRM_WINDOW_MS + 1),
            TileResult::AskConfirm
        );
        assert_eq!(ran.borrow().len(), 1);
    }

    #[test]
    fn key_tiles_send_events_and_commands_run_argv_without_shell() {
        let (mut c, log, ran) = setup(Method::Uinput);
        let cfg = Config::parse("[[tile]]\nlabel='a'\nkeys='SUPER+SHIFT+S'\n[[tile]]\nlabel='b'\ncommand=['echo','a b; rm -rf /']", "/h").unwrap();
        assert_eq!(c.tile_tap(0, &cfg.tiles, 0), TileResult::Ran);
        assert_eq!(log.borrow().len(), 6);
        assert_eq!(c.tile_tap(1, &cfg.tiles, 0), TileResult::Ran);
        assert_eq!(ran.borrow()[0], vec!["echo", "a b; rm -rf /"]);
        assert_eq!(c.tile_tap(9, &cfg.tiles, 0), TileResult::None);
    }

    #[test]
    fn pad_outputs_map_to_mouse_events() {
        let (mut c, log, _) = setup(Method::Uinput);
        c.pad(&[Out::Move(3, -2), Out::Wheel(1, 2), Out::Click(BTN_LEFT)]);
        assert_eq!(
            *log.borrow(),
            vec![
                Ev::Rel(3, -2),
                Ev::Wheel(2, 1),
                Ev::Button(BTN_LEFT, true),
                Ev::Button(BTN_LEFT, false)
            ]
        );
    }

    #[test]
    fn pinch_is_ctrl_plus_wheel() {
        let (mut c, log, _) = setup(Method::Uinput);
        c.pad(&[Out::Zoom(2)]);
        let l = log.borrow();
        assert_eq!(l.len(), 3, "{l:?}");
        assert!(matches!(l[1], Ev::Wheel(2, 0)));
    }
}
