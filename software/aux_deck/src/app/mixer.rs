//! Mixer page: per-stream volume, external monitor brightness and the warm tint helper process.

use super::toast;
use super::views::mix_rows_model;
use crate::audio;
use crate::exec;
use crate::MainWindow;
use slint::{ComponentHandle, Timer};
use std::cell::RefCell;
use std::process::Child;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

/// Connects the refresh, volume, brightness and tint callbacks. `tint_child` holds the running tint process.
pub(super) fn wire_mixer(
    ui: &MainWindow,
    mix_ids: &Arc<Mutex<Vec<u32>>>,
    tint_child: &Rc<RefCell<Option<Child>>>,
    toast_timer: &Rc<Timer>,
) {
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

/// Reads the audio streams in a worker thread and fills the mixer rows.
pub(super) fn refresh_mixer(weak: slint::Weak<MainWindow>, ids: Arc<Mutex<Vec<u32>>>) {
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
