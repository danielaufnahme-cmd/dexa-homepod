//! Wires the Slint window to the controller, the pad gesture engines and the helper programs.

use crate::audio;
use crate::clip;
use crate::config::{Config, Tile, TileAction, NEUTRAL};
use crate::ctl::{Controller, TileResult};
use crate::exec;
use crate::gesture::{Out, Pad, PadConfig, Surface};
use crate::keys::{BTN_LEFT, BTN_RIGHT};
use crate::layout::{self, KeyAction, KeyDef};
use crate::sink::{InputSink, NullSink};
use crate::sticky::{Level, Mod};
use crate::sysinfo;
use crate::touch::{PadCall, Phase, Router};
use crate::uinput::Uinput;
use crate::unicode::{Method, SYMBOLS};
use crate::{KeyView, MainWindow, SymView};
use slint::winit_030::WinitWindowAccessor;
use slint::{ComponentHandle, Model, ModelRc, SharedString, Timer, TimerMode, VecModel};
use std::cell::RefCell;
use std::process::Child;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const WORKSPACE_LONG_PRESS_MS: u128 = 600;

pub struct Models {
    pub keys: Rc<VecModel<KeyView>>,
    pub deck: Rc<VecModel<crate::DeckTileView>>,
}

fn tint_color(c: (u8, u8, u8)) -> slint::Color {
    slint::Color::from_rgb_u8(c.0, c.1, c.2)
}

/// 24x24 vector icons for the Stream Deck tiles (most copied from homepot/ui/icons.slint `IconPaths`).
mod icon {
    pub const SCREENSHOT: &str = "M 3 3 H 9 V 5 H 5 V 9 H 3 Z M 15 3 H 21 V 9 H 19 V 5 H 15 Z M 3 15 H 5 V 19 H 9 V 21 H 3 Z M 19 15 H 21 V 21 H 15 V 19 H 19 Z M 8 8 H 11 V 11 H 8 Z M 13 8 H 16 V 11 H 13 Z M 8 13 H 11 V 16 H 8 Z M 13 13 H 16 V 16 H 13 Z";
    pub const PULL: &str = "M 11 3 H 13 V 13.2 L 16.6 9.6 L 18 11 L 12 17 L 6 11 L 7.4 9.6 L 11 13.2 Z M 5 19 H 19 V 21 H 5 Z";
    pub const PUSH: &str = "M 11 17 H 13 V 6.8 L 16.6 10.4 L 18 9 L 12 3 L 6 9 L 7.4 10.4 L 11 6.8 Z M 5 19 H 19 V 21 H 5 Z";
    pub const TERMINAL: &str = "M 2 4 H 22 V 20 H 2 Z M 4 8 V 18 H 20 V 8 Z M 6 10 L 10.5 13 L 6 16 V 14.2 L 8 13 L 6 11.8 Z M 11.5 15 H 16 V 16.5 H 11.5 Z";
    pub const GRID: &str = "M 3 3 H 10.5 V 10.5 H 3 Z M 13.5 3 H 21 V 10.5 H 13.5 Z M 3 13.5 H 10.5 V 21 H 3 Z M 13.5 13.5 H 21 V 21 H 13.5 Z";
    pub const LOCK: &str = "M 5 10 H 19 V 21 H 5 Z M 11 14 V 17.5 H 13 V 14 Z M 7.5 10 V 7 C 7.5 4.5 9.5 2.5 12 2.5 C 14.5 2.5 16.5 4.5 16.5 7 V 10 H 14.5 V 7 C 14.5 5.6 13.4 4.5 12 4.5 C 10.6 4.5 9.5 5.6 9.5 7 V 10 Z";
    pub const VOLUME_UP: &str = "M 3 9 V 15 H 7 L 12 20 V 4 L 7 9 H 3 Z M 16.5 12 C 16.5 10.23 15.48 8.71 14 7.97 V 16.02 C 15.48 15.29 16.5 13.77 16.5 12 Z M 14 3.23 V 5.29 C 16.89 6.15 19 8.83 19 12 C 19 15.17 16.89 17.85 14 18.71 V 20.77 C 18.01 19.86 21 16.28 21 12 C 21 7.72 18.01 4.14 14 3.23 Z";
    pub const VOLUME_DOWN: &str = "M 3 9 V 15 H 7 L 12 20 V 4 L 7 9 H 3 Z M 16.5 12 C 16.5 10.23 15.48 8.71 14 7.97 V 16.02 C 15.48 15.29 16.5 13.77 16.5 12 Z";
    pub const MUTE: &str = "M 3 9 V 15 H 7 L 12 20 V 4 L 7 9 H 3 Z M 14.6 9 L 16.5 10.9 L 18.4 9 L 19.8 10.4 L 17.9 12.3 L 19.8 14.2 L 18.4 15.6 L 16.5 13.7 L 14.6 15.6 L 13.2 14.2 L 15.1 12.3 L 13.2 10.4 Z";
    pub const PLAY_PAUSE: &str =
        "M 3 5 V 19 L 11 12 Z M 13 5 H 16 V 19 H 13 Z M 18 5 H 21 V 19 H 18 Z";
    pub const KEYBOARD: &str = "M 2 6 H 22 V 18 H 2 Z M 4 8 V 16 H 20 V 8 Z M 5 9 H 7 V 11 H 5 Z M 8 9 H 10 V 11 H 8 Z M 11 9 H 13 V 11 H 11 Z M 14 9 H 16 V 11 H 14 Z M 17 9 H 19 V 11 H 17 Z M 7 13 H 17 V 15 H 7 Z";
    pub const BOLT: &str = "M 13 2 L 4 14 H 11 L 10 22 L 20 10 H 13 Z";
}

/// Icon for a tile: by its label (the built-in tiles and common custom ones), else by its kind.
pub fn tile_icon(t: &Tile) -> &'static str {
    let l = t.label.to_lowercase().replace('\n', " ");
    let has = |w: &str| l.contains(w);
    if has("screenshot") || has("qr") || has("snip") {
        icon::SCREENSHOT
    } else if has("pull") {
        icon::PULL
    } else if has("push") {
        icon::PUSH
    } else if has("terminal") {
        icon::TERMINAL
    } else if has("launcher") {
        icon::GRID
    } else if has("lock") {
        icon::LOCK
    } else if has("mute") {
        icon::MUTE
    } else if has("volume") && (has("+") || has("up")) {
        icon::VOLUME_UP
    } else if has("volume") {
        icon::VOLUME_DOWN
    } else if has("play") || has("pause") {
        icon::PLAY_PAUSE
    } else if matches!(t.action, TileAction::Keys(_)) {
        icon::KEYBOARD
    } else {
        icon::BOLT
    }
}

pub fn deck_views(tiles: &[Tile], confirming: Option<usize>) -> Vec<crate::DeckTileView> {
    tiles
        .iter()
        .enumerate()
        .map(|(i, t)| crate::DeckTileView {
            label: t.label.as_str().into(),
            tint: tint_color(t.color),
            has_tint: t.color != NEUTRAL,
            icon: tile_icon(t).into(),
            danger: t.confirm,
            confirm: confirming == Some(i),
        })
        .collect()
}

pub fn key_views(defs: &[KeyDef], ctl: &Controller) -> Vec<KeyView> {
    let shift = ctl.sticky.active(Mod::Shift);
    defs.iter()
        .map(|k| {
            let (label, _) = layout::resolve(k, shift, ctl.fn_on);
            let (level, kind) = match k.action {
                KeyAction::Code(_) => (0, 0),
                KeyAction::Mod(m) => (
                    match ctl.mod_level(m) {
                        Level::Off => 0,
                        Level::Latched => 1,
                        Level::Locked => 2,
                    },
                    1,
                ),
                KeyAction::Fn => (ctl.fn_on as i32, 1),
                KeyAction::Symbols => (0, 1),
            };
            KeyView {
                label: label.as_str().into(),
                x: k.x,
                y: k.y,
                w: k.w,
                h: k.h,
                level,
                kind,
            }
        })
        .collect()
}

pub fn symbol_views() -> Vec<SymView> {
    SYMBOLS
        .iter()
        .map(|c| SymView {
            label: c.to_string().into(),
        })
        .collect()
}

/// Creates the models and pushes the static content into the window.
pub fn init_models(ui: &MainWindow, defs: &[KeyDef], ctl: &Controller, cfg: &Config) -> Models {
    let keys = Rc::new(VecModel::from(key_views(defs, ctl)));
    let deck = Rc::new(VecModel::from(deck_views(&cfg.tiles, None)));
    ui.set_keys(ModelRc::from(keys.clone()));
    ui.set_sym_keys(ModelRc::from(Rc::new(VecModel::from(symbol_views()))));
    ui.set_deck_tiles(ModelRc::from(deck.clone()));
    ui.set_input_ok(ctl.input_available());
    set_workspaces(ui, None);
    ui.set_unicode_note(
        match cfg.unicode_method {
            Method::Uinput => "Ctrl+Shift+U".to_string(),
            Method::External => cfg.unicode_cmd.join(" "),
        }
        .into(),
    );
    Models { keys, deck }
}

pub fn set_pi_stats(ui: &MainWindow, s: &sysinfo::PiStats) {
    let (t, tv) = sysinfo::fmt_temp(s.temp_c);
    let cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    let (l, lv) = sysinfo::fmt_load(s.load1, cores);
    let (r, rv) = sysinfo::fmt_ram(s.ram);
    ui.set_pi_temp(t.into());
    ui.set_pi_temp_v(tv);
    ui.set_pi_load(l.into());
    ui.set_pi_load_v(lv);
    ui.set_pi_ram(r.into());
    ui.set_pi_ram_v(rv);
}

pub fn set_pc(ui: &MainWindow, status: &str, ok: bool, t: &sysinfo::PcTelemetry) {
    let (c, cv) = sysinfo::fmt_temp(t.cpu_temp);
    let (g, gv) = sysinfo::fmt_temp(t.gpu_temp);
    ui.set_pc_status(status.into());
    ui.set_pc_ok(ok);
    ui.set_pc_cpu(c.into());
    ui.set_pc_cpu_v(cv);
    ui.set_pc_gpu(g.into());
    ui.set_pc_gpu_v(gv);
    ui.set_pc_build(t.build.clone().unwrap_or_else(|| "--".into()).into());
}

fn mix_rows_model(rows: Vec<(String, f32, bool)>) -> ModelRc<crate::MixRow> {
    ModelRc::from(Rc::new(VecModel::from(
        rows.into_iter()
            .map(|(name, volume, muted)| crate::MixRow {
                name: name.into(),
                volume: volume.min(1.0),
                muted,
            })
            .collect::<Vec<_>>(),
    )))
}

pub fn set_mix_demo_rows(ui: &MainWindow, rows: Vec<(String, f32, bool)>) {
    ui.set_mix_rows(mix_rows_model(rows));
}

pub fn set_clip_rows(ui: &MainWindow, rows: Vec<String>) {
    let v: Vec<crate::ClipRow> = rows
        .into_iter()
        .map(|t| crate::ClipRow { text: t.into() })
        .collect();
    ui.set_clip_rows(ModelRc::from(Rc::new(VecModel::from(v))));
}

/// Workspace tiles: `None` = no data from the compositor (plain numbered tiles).
pub fn set_workspaces(ui: &MainWindow, ws: Option<&sysinfo::Workspaces>) {
    ui.set_ws_known(ws.is_some());
    let w = ws.cloned().unwrap_or_default();
    ui.set_ws_active(w.active);
    ui.set_ws_windows(ModelRc::from(Rc::new(VecModel::from(w.windows.to_vec()))));
}

/// One read-only `mmsg get all-monitors` in a worker thread; `busy` keeps it to one at a time.
fn refresh_workspaces(
    weak: slint::Weak<MainWindow>,
    own_output: Option<String>,
    busy: Arc<Mutex<bool>>,
) {
    {
        let mut b = busy.lock().unwrap();
        if *b {
            return;
        }
        *b = true;
    }
    std::thread::spawn(move || {
        let ws = exec::run_capture(&sysinfo::workspaces_argv())
            .ok()
            .and_then(|t| sysinfo::parse_workspaces(&t, own_output.as_deref()));
        *busy.lock().unwrap() = false;
        let _ = weak.upgrade_in_event_loop(move |ui| set_workspaces(&ui, ws.as_ref()));
    });
}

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

fn refresh_mixer(weak: slint::Weak<MainWindow>, ids: Arc<Mutex<Vec<u32>>>) {
    std::thread::spawn(move || {
        let streams = exec::run_capture(&audio::status_argv()).map(|t| audio::parse_streams(&t));
        let (rows, note) = match streams {
            Ok(list) => {
                let rows: Vec<(u32, String, f32, bool)> = list
                    .into_iter()
                    .take(6)
                    .map(|s| {
                        let (v, m) = exec::run_capture(&audio::get_volume_argv(s.id))
                            .ok()
                            .and_then(|t| audio::parse_volume(&t))
                            .unwrap_or((1.0, false));
                        (s.id, s.name, v, m)
                    })
                    .collect();
                (rows, String::new())
            }
            Err(e) => (Vec::new(), e),
        };
        *ids.lock().unwrap() = rows.iter().map(|r| r.0).collect();
        let _ = weak.upgrade_in_event_loop(move |ui| {
            ui.set_mix_note(note.into());
            ui.set_mix_rows(mix_rows_model(
                rows.into_iter().map(|r| (r.1, r.2, r.3)).collect(),
            ));
        });
    });
}

fn refresh_clip(weak: slint::Weak<MainWindow>, ids: Arc<Mutex<Vec<String>>>) {
    std::thread::spawn(move || {
        let entries = exec::run_capture(&clip::list_argv())
            .map(|t| clip::parse_list(&t))
            .unwrap_or_default();
        *ids.lock().unwrap() = entries.iter().map(|e| e.id.clone()).collect();
        let _ = weak.upgrade_in_event_loop(move |ui| {
            set_clip_rows(&ui, entries.into_iter().map(|e| e.preview).collect())
        });
    });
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
    let run: crate::ctl::Runner = Box::new(|argv| exec::spawn_detached(argv));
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

    // keyboard
    {
        let ctl_up = ctl.clone();
        let (ctl, defs, keys, weak) =
            (ctl.clone(), defs.clone(), models.keys.clone(), ui.as_weak());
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
    // key repeat
    let repeat_timer = Rc::new(Timer::default());
    {
        let ctl = ctl.clone();
        repeat_timer.start(TimerMode::Repeated, Duration::from_millis(20), move || {
            ctl.borrow_mut().tick(now())
        });
    }
    // symbols
    {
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
    // touchpad: Slint's pointer events, plus raw multi-touch points from winit when the window has them (see touch.rs)
    {
        let router = Rc::new(RefCell::new(Router::new()));
        let (ctl_b, pads_s) = (ctl.clone(), pads.clone());
        let (ctl_p, pads_p, router_p, weak) =
            (ctl.clone(), pads.clone(), router.clone(), ui.as_weak());
        let apply = Rc::new(move |calls: Vec<PadCall>, ui: Option<&MainWindow>| {
            let mut pads = pads_p.borrow_mut();
            let t = now();
            let mut outs: Vec<Out> = Vec::new();
            for call in calls {
                match call {
                    PadCall::Down { source, id, x, y } => {
                        let pad = &mut pads[source.min(1)];
                        if source == 1 {
                            if let Some(ui) = ui {
                                pad.set_surface(Surface::Full {
                                    width: ui.window().size().width as f32
                                        / ui.window().scale_factor(),
                                });
                            }
                        }
                        pad.down(id, x, y, t);
                    }
                    PadCall::Move { source, id, x, y } => {
                        outs.extend(pads[source.min(1)].moved(id, x, y, t))
                    }
                    PadCall::Up { source, id, x } => outs.extend(pads[source.min(1)].up(id, x, t)),
                }
            }
            ctl_p.borrow_mut().pad(&outs);
        });
        let apply_ev = apply.clone();
        ui.on_pad_event(move |kind, source, x, y| {
            let ui = weak.upgrade();
            let calls = router_p
                .borrow_mut()
                .pointer(kind, (source as usize).min(1), x, y);
            apply_ev(calls, ui.as_ref());
        });
        // Raw touch points. The hook only observes (Propagate): Slint still handles the buttons and keys itself.
        // UNVERIFIED on hardware: that the Pi's touch controller reports several winit `Touch` ids under MangoWC.
        let weak = ui.as_weak();
        ui.window().on_winit_window_event(move |window, ev| {
            use slint::winit_030::{
                winit::event::{TouchPhase, WindowEvent},
                EventResult,
            };
            let scale = window.scale_factor().max(0.1);
            let calls = match ev {
                WindowEvent::Touch(t) => {
                    let phase = match t.phase {
                        TouchPhase::Started => Phase::Start,
                        TouchPhase::Moved => Phase::Move,
                        TouchPhase::Ended | TouchPhase::Cancelled => Phase::End,
                    };
                    router.borrow_mut().raw(
                        phase,
                        t.id,
                        t.location.x as f32 / scale,
                        t.location.y as f32 / scale,
                    )
                }
                WindowEvent::Focused(false) => router.borrow_mut().reset(),
                _ => Vec::new(),
            };
            if !calls.is_empty() {
                let ui = weak.upgrade();
                apply(calls, ui.as_ref());
            }
            EventResult::Propagate
        });
        ui.on_mouse_button(move |which, down| {
            ctl_b
                .borrow_mut()
                .button(if which == 0 { BTN_LEFT } else { BTN_RIGHT }, down)
        });
        ui.on_scroll_mode_changed(move |on| pads_s.borrow_mut()[0].set_scroll_mode(on));
    }
    // stream deck
    {
        let (ctl, tiles, deck, weak, tt) = (
            ctl.clone(),
            tiles.clone(),
            models.deck.clone(),
            ui.as_weak(),
            toast_timer.clone(),
        );
        ui.on_deck_tap(move |i| {
            let Some(ui) = weak.upgrade() else { return };
            let mut c = ctl.borrow_mut();
            let res = c.tile_tap(i as usize, &tiles, now());
            let confirming = c.confirming(now());
            for (n, v) in deck_views(&tiles, confirming).into_iter().enumerate() {
                deck.set_row_data(n, v);
            }
            let name = tiles
                .get(i as usize)
                .map(|t| t.label.replace('\n', " "))
                .unwrap_or_default();
            match res {
                TileResult::Ran => toast(&ui, &tt, &name),
                TileResult::Failed(e) => toast(&ui, &tt, &e),
                TileResult::AskConfirm | TileResult::None => {}
            }
        });
    }
    // workspaces
    let ws_busy: Arc<Mutex<bool>> = Arc::default();
    let ws_after = Rc::new(Timer::default());
    {
        let (ctl, pressed) = (ctl.clone(), Rc::new(RefCell::new(None::<(i32, Instant)>)));
        let (weak, out, busy, after) = (
            ui.as_weak(),
            own_output.clone(),
            ws_busy.clone(),
            ws_after.clone(),
        );
        ui.on_ws_event(move |n, down| {
            if down {
                *pressed.borrow_mut() = Some((n, Instant::now()));
            } else if let Some((m, at)) = pressed.borrow_mut().take() {
                if m == n {
                    ctl.borrow_mut()
                        .workspace(n as u8, at.elapsed().as_millis() >= WORKSPACE_LONG_PRESS_MS);
                    // Show the result of the switch / move without waiting for the next 1 s poll.
                    let (weak, out, busy) = (weak.clone(), out.clone(), busy.clone());
                    after.start(
                        TimerMode::SingleShot,
                        Duration::from_millis(250),
                        move || refresh_workspaces(weak.clone(), out.clone(), busy.clone()),
                    );
                }
            }
        });
    }
    // mixer + monitor
    let mix_ids: Arc<Mutex<Vec<u32>>> = Arc::default();
    let tint_child: Rc<RefCell<Option<Child>>> = Rc::default();
    {
        let (ids, weak) = (mix_ids.clone(), ui.as_weak());
        ui.on_mix_refresh(move || refresh_mixer(weak.clone(), ids.clone()));
        let ids = mix_ids.clone();
        ui.on_mix_set(move |i, v| {
            if let Some(&id) = ids.lock().unwrap().get(i as usize) {
                let _ = exec::spawn_detached(&audio::set_volume_argv(id, v));
            }
        });
        ui.on_brightness_set(|v| {
            let _ = exec::spawn_detached(&audio::brightness_argv((v * 100.0).round() as u32));
        });
        let tc = tint_child.clone();
        let (weak, tt) = (ui.as_weak(), toast_timer.clone());
        ui.on_tint_set(move |v| {
            if let Some(mut old) = tc.borrow_mut().take() {
                let _ = old.kill();
                let _ = old.wait();
            }
            let kelvin = (audio::TINT_MIN_K as f32
                + v * (audio::TINT_NEUTRAL_K - audio::TINT_MIN_K) as f32)
                .round() as u32;
            if kelvin >= audio::TINT_NEUTRAL_K {
                let _ = exec::spawn_detached(&audio::tint_reset_argv());
            } else {
                match exec::spawn_child(&audio::tint_argv(kelvin)) {
                    Ok(c) => *tc.borrow_mut() = Some(c),
                    Err(e) => {
                        if let Some(ui) = weak.upgrade() {
                            toast(&ui, &tt, &e);
                        }
                    }
                }
            }
        });
        let tc = tint_child.clone();
        let weak = ui.as_weak();
        ui.on_tint_reset(move || {
            if let Some(mut old) = tc.borrow_mut().take() {
                let _ = old.kill();
                let _ = old.wait();
            }
            let _ = exec::spawn_detached(&audio::tint_reset_argv());
            if let Some(ui) = weak.upgrade() {
                ui.set_tint(1.0);
            }
        });
    }
    // clipboard
    let clip_ids: Arc<Mutex<Vec<String>>> = Arc::default();
    {
        let (ids, weak) = (clip_ids.clone(), ui.as_weak());
        ui.on_clip_refresh(move || refresh_clip(weak.clone(), ids.clone()));
        let (ids, weak, tt) = (clip_ids.clone(), ui.as_weak(), toast_timer.clone());
        ui.on_clip_tap(move |i| {
            let Some(id) = ids.lock().unwrap().get(i as usize).cloned() else {
                return;
            };
            let stages = vec![clip::decode_argv(&id), clip::copy_argv()];
            let w = weak.clone();
            std::thread::spawn(move || {
                let msg = match exec::run_pipeline(&stages, b"", false) {
                    Ok(_) => "Copied".to_string(),
                    Err(e) => e,
                };
                let _ = w.upgrade_in_event_loop(move |ui| ui.set_toast(msg.into()));
            });
            if let Some(ui) = weak.upgrade() {
                // The worker thread sets the result text; this timer clears it again.
                toast(&ui, &tt, "Copying...");
            }
        });
    }
    // page changes
    {
        let weak = ui.as_weak();
        let (mids, cids) = (mix_ids.clone(), clip_ids.clone());
        let (out, busy) = (own_output.clone(), ws_busy.clone());
        ui.on_page_changed(move |p| match p {
            2 => refresh_workspaces(weak.clone(), out.clone(), busy.clone()),
            3 => {
                if let Some(ui) = weak.upgrade() {
                    set_pi_stats(&ui, &sysinfo::read_pi_stats());
                }
            }
            4 => refresh_mixer(weak.clone(), mids.clone()),
            5 => refresh_clip(weak.clone(), cids.clone()),
            _ => {}
        });
    }
    // housekeeping: workspace state and Pi stats while on that page, confirm flag expiry
    let tick = Rc::new(Timer::default());
    {
        let (weak, ctl, tiles, deck) = (
            ui.as_weak(),
            ctl.clone(),
            tiles.clone(),
            models.deck.clone(),
        );
        let (out, busy) = (own_output.clone(), ws_busy.clone());
        tick.start(
            TimerMode::Repeated,
            Duration::from_millis(1000),
            move || {
                let Some(ui) = weak.upgrade() else { return };
                if ui.get_page() == 2 {
                    refresh_workspaces(weak.clone(), out.clone(), busy.clone());
                }
                if ui.get_page() == 3 {
                    set_pi_stats(&ui, &sysinfo::read_pi_stats());
                }
                if ui.get_page() == 1 {
                    let confirming = ctl.borrow().confirming(now());
                    for (n, v) in deck_views(&tiles, confirming).into_iter().enumerate() {
                        if deck
                            .row_data(n)
                            .map(|o| o.confirm != v.confirm)
                            .unwrap_or(true)
                        {
                            deck.set_row_data(n, v);
                        }
                    }
                }
            },
        );
    }
    // PC link
    match cfg.pc_url.clone() {
        None => set_pc(
            ui,
            "not configured",
            false,
            &sysinfo::PcTelemetry::default(),
        ),
        Some(url) => {
            set_pc(ui, "connecting", false, &sysinfo::PcTelemetry::default());
            let token = cfg.pc_token.clone();
            let weak = ui.as_weak();
            std::thread::spawn(move || loop {
                let argv = sysinfo::pc_fetch_argv(&url, token.as_deref());
                let res = exec::run_capture(&argv)
                    .ok()
                    .and_then(|b| sysinfo::parse_pc_telemetry(&b));
                let sent = weak.upgrade_in_event_loop(move |ui| match res {
                    Some(t) => set_pc(&ui, "linked", true, &t),
                    None => set_pc(&ui, "offline", false, &sysinfo::PcTelemetry::default()),
                });
                if sent.is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_secs(5));
            });
        }
    }
    set_pi_stats(ui, &sysinfo::read_pi_stats());
    Running {
        _timers: vec![toast_timer, repeat_timer, tick, ws_after],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deck_tiles_are_neutral_with_icons_and_marked_confirm() {
        let cfg = Config::defaults("/home/u");
        let v = deck_views(&cfg.tiles, Some(2));
        // Built-in tiles have no colour of their own: the icon uses the theme accent.
        assert!(v.iter().all(|t| !t.has_tint));
        // Every built-in tile gets its own icon, none falls back to the generic one.
        assert!(v.iter().all(|t| t.icon.as_str() != icon::BOLT));
        assert_eq!(v[1].icon.as_str(), icon::PULL);
        assert_eq!(v[2].icon.as_str(), icon::PUSH);
        assert_eq!(v[6].icon.as_str(), icon::VOLUME_UP);
        assert_eq!(v[7].icon.as_str(), icon::VOLUME_DOWN);
        assert_eq!(v[8].icon.as_str(), icon::MUTE);
        // Git push asks to confirm: marked as a danger tile, and it is the one waiting for the second tap.
        assert!(v[2].danger && v[2].confirm);
        assert_eq!(v.iter().filter(|t| t.danger).count(), 1);
        // Custom tiles: a colour only tints the icon; unknown labels get an icon by kind.
        let c = Config::parse("[[tile]]\nlabel='Snip'\ncolor='#7fb3e0'\nkeys='SUPER+SHIFT+S'\n[[tile]]\nlabel='Foo'\nkeys='CTRL+C'\n[[tile]]\nlabel='Bar'\ncommand=['x']", "/h").unwrap();
        let v = deck_views(&c.tiles, None);
        assert!(v[0].has_tint && !v[1].has_tint);
        assert_eq!(v[0].icon.as_str(), icon::SCREENSHOT);
        assert_eq!(v[1].icon.as_str(), icon::KEYBOARD);
        assert_eq!(v[2].icon.as_str(), icon::BOLT);
    }
}
