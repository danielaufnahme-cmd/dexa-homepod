//! Keyboard page: key presses, key repeat and the symbols sub-page.

use super::toast;
use crate::ctl::Controller;
use crate::layout::{KeyAction, KeyDef};
use crate::unicode::SYMBOLS;
use crate::{KeyView, MainWindow};
use slint::{ComponentHandle, Model, Timer, TimerMode, VecModel};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use super::views::key_views;

/// Key down / key up callbacks; key down also refreshes the key models (sticky modifier state).
pub(super) fn wire_keys(
    ui: &MainWindow,
    ctl: &Rc<RefCell<Controller>>,
    defs: &Rc<Vec<KeyDef>>,
    keys: &Rc<VecModel<KeyView>>,
    now: impl Fn() -> u64 + Copy + 'static,
) {
    let ctl_up = ctl.clone();
    let (ctl, defs, keys, weak) = (ctl.clone(), defs.clone(), keys.clone(), ui.as_weak());
    ui.on_key_down(move |i| {
        let Some(k) = defs.get(i as usize) else {
            return;
        };
        if k.action == KeyAction::Symbols {
            if let Some(ui) = weak.upgrade() {
                ui.set_sym_open(true);
            }
            return;
        }
        let mut c = ctl.borrow_mut();
        c.key_down(k, now());
        for (n, v) in key_views(&defs, &c).into_iter().enumerate() {
            keys.set_row_data(n, v);
        }
    });
    ui.on_key_up(move |_| ctl_up.borrow_mut().key_up());
}

/// Starts the 20 ms tick that drives key repeat. The timer must be kept alive by the caller.
pub(super) fn start_key_repeat(
    ctl: &Rc<RefCell<Controller>>,
    now: impl Fn() -> u64 + Copy + 'static,
) -> Rc<Timer> {
    let repeat_timer = Rc::new(Timer::default());
    let ctl = ctl.clone();
    repeat_timer.start(TimerMode::Repeated, Duration::from_millis(20), move || {
        ctl.borrow_mut().tick(now())
    });
    repeat_timer
}

/// Tapping a symbol types it through the controller; errors show as a toast.
pub(super) fn wire_symbols(
    ui: &MainWindow,
    ctl: &Rc<RefCell<Controller>>,
    toast_timer: &Rc<Timer>,
) {
    let (ctl, weak, tt) = (ctl.clone(), ui.as_weak(), toast_timer.clone());
    ui.on_sym_tap(move |i| {
        let Some(&ch) = SYMBOLS.get(i as usize) else {
            return;
        };
        if let Err(e) = ctl.borrow_mut().type_char(ch) {
            if let Some(ui) = weak.upgrade() {
                toast(&ui, &tt, &e);
            }
        }
    });
}
