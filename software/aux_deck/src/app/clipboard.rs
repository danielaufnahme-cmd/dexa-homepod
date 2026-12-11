//! Clipboard page: history list from cliphist, tap copies an entry back to the clipboard.

use super::toast;
use super::views::set_clip_rows;
use crate::clip;
use crate::exec;
use crate::MainWindow;
use slint::{ComponentHandle, Timer};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

/// Connects the refresh and tap callbacks. `clip_ids` maps list rows to cliphist entry ids.
pub(super) fn wire_clipboard(
    ui: &MainWindow,
    clip_ids: &Arc<Mutex<Vec<String>>>,
    toast_timer: &Rc<Timer>,
) {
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

/// Reads the clipboard history in a worker thread and fills the list.
pub(super) fn refresh_clip(weak: slint::Weak<MainWindow>, ids: Arc<Mutex<Vec<String>>>) {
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
