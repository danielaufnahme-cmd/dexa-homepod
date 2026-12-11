//! Wires the Slint window to the controller, the pad gesture engines and the helper programs.
//! One submodule per page; `wire` only creates the shared state and calls each page's `wire_*`.

mod clipboard;
mod deck;
mod icons;
mod keyboard;
mod mixer;
mod periodic;
#[cfg(test)]
mod tests;
mod touchpad;
mod views;
mod workspaces;

use crate::config::Config;
use crate::ctl::Controller;
use crate::exec;
use crate::gesture::{Pad, PadConfig, Surface};
use crate::layout;
use crate::sink::{InputSink, NullSink};
use crate::sysinfo;
use crate::uinput::Uinput;
use crate::MainWindow;
use slint::{ComponentHandle, SharedString, Timer, TimerMode};
use std::cell::RefCell;
use std::process::Child;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub use views::{
    deck_views, init_models, set_clip_rows, set_mix_demo_rows, set_pc, set_pi_stats, set_workspaces,
};

fn toast(ui: &MainWindow, timer: &Rc<Timer>, msg: &str) {
    ui.set_toast(msg.into());
    let weak = ui.as_weak();
    timer.start(
        TimerMode::SingleShot,
        Duration::from_millis(2500),
        move || {
            if let Some(ui) = weak.upgrade() {
                ui.set_toast(SharedString::new());
            }
        },
    );
}

pub fn open_sink() -> Box<dyn InputSink> {
    match Uinput::open() {
        Ok(u) => Box::new(u),
        Err(e) => {
            eprintln!(
                "homepod-aux: /dev/uinput not available ({e}); running without input injection"
            );
            Box::new(NullSink)
        }
    }
}

/// Everything the running app needs to keep alive besides the window.
pub struct Running {
    _timers: Vec<Rc<Timer>>,
}

/// `own_output`: the output the deck itself is on (`--output`), skipped when reading the workspace state.
pub fn wire(
    ui: &MainWindow,
    cfg: Config,
    sink: Box<dyn InputSink>,
    own_output: Option<String>,
) -> Running {
    let t0 = Instant::now();
    let now = move || t0.elapsed().as_millis() as u64;
    let run: crate::ctl::Runner = Box::new(exec::spawn_detached);
    let ctl = Rc::new(RefCell::new(Controller::new(
        sink,
        run,
        cfg.repeat,
        cfg.unicode_method,
        cfg.unicode_cmd.clone(),
    )));
    let defs = Rc::new(layout::keyboard());
    let models = init_models(ui, &defs, &ctl.borrow(), &cfg);
    let tiles = Rc::new(cfg.tiles.clone());
    let toast_timer = Rc::new(Timer::default());
    if !cfg.warnings.is_empty() {
        toast(ui, &toast_timer, &format!("deck.toml: {}", cfg.warnings[0]));
    }

    let pads = Rc::new(RefCell::new([
        Pad::new(PadConfig::default(), Surface::Bar),
        Pad::new(PadConfig::default(), Surface::Full { width: 1280.0 }),
    ]));

    keyboard::wire_keys(ui, &ctl, &defs, &models.keys, now);
    let repeat_timer = keyboard::start_key_repeat(&ctl, now);
    keyboard::wire_symbols(ui, &ctl, &toast_timer);
    touchpad::wire_touchpad(ui, &ctl, &pads, now);
    deck::wire_deck(ui, &ctl, &tiles, &models.deck, &toast_timer, now);
    let ws_busy: Arc<Mutex<bool>> = Arc::default();
    let ws_after = Rc::new(Timer::default());
    workspaces::wire_workspaces(ui, &ctl, &own_output, &ws_busy, &ws_after);
    let mix_ids: Arc<Mutex<Vec<u32>>> = Arc::default();
    let tint_child: Rc<RefCell<Option<Child>>> = Rc::default();
    mixer::wire_mixer(ui, &mix_ids, &tint_child, &toast_timer);
    let clip_ids: Arc<Mutex<Vec<String>>> = Arc::default();
    clipboard::wire_clipboard(ui, &clip_ids, &toast_timer);
    periodic::wire_page_changes(ui, &own_output, &ws_busy, &mix_ids, &clip_ids);
    let tick =
        periodic::start_housekeeping(ui, &ctl, &tiles, &models.deck, &own_output, &ws_busy, now);
    periodic::start_pc_link(ui, &cfg);
    set_pi_stats(ui, &sysinfo::read_pi_stats());
    Running {
        _timers: vec![toast_timer, repeat_timer, tick, ws_after],
    }
}
