//! The mirror: shows the latest camera frame while it is on.

use slint::ComponentHandle;
use std::sync::atomic::Ordering;

use slint::Image;

use crate::ui::{MainWindow, Pack};

use super::images::decode_cover_crop;
use super::state::{with_pack, PackState, MIRROR_POLL};

impl PackState {
    // ---- #12 mirror ----

    pub fn set_mirror(&mut self, w: &MainWindow, on: bool, frame_path: String) {
        let pack = w.global::<Pack>();
        self.mirror_gen = self.mirror_gen.wrapping_add(1);
        self.mirror_on = on;
        if on {
            self.mirror_path = frame_path;
            self.mirror_stamp = None;
            pack.set_mirror_has_frame(false);
            pack.set_mirror_on(true);
            let weak = w.as_weak();
            self.mirror_timer
                .start(slint::TimerMode::Repeated, MIRROR_POLL, move || {
                    let Some(win) = weak.upgrade() else { return };
                    with_pack(|st| st.mirror_poll(&win));
                });
            self.mirror_poll(w);
        } else {
            self.mirror_timer.stop();
            pack.set_mirror_on(false);
            pack.set_mirror_has_frame(false);
            pack.set_mirror_frame(Image::default());
        }
    }

    /// Reload the frame file when it changed (skipped while the previous frame is still decoding).
    fn mirror_poll(&mut self, w: &MainWindow) {
        if !self.mirror_on
            || self.mirror_path.is_empty()
            || self.mirror_busy.load(Ordering::Acquire)
        {
            return;
        }
        let Ok(meta) = std::fs::metadata(&self.mirror_path) else {
            return;
        };
        let stamp = (meta.modified().ok(), meta.len());
        if self.mirror_stamp == Some(stamp) {
            return;
        }
        self.mirror_stamp = Some(stamp);
        self.mirror_busy.store(true, Ordering::Release);
        let busy = self.mirror_busy.clone();
        let path = self.mirror_path.clone();
        let gen_id = self.mirror_gen;
        let (pw, ph) = self.screen_px;
        let weak = w.as_weak();
        std::thread::spawn(move || {
            // A frame caught half-written does not decode: keep the last good one.
            let buf = std::fs::read(&path)
                .ok()
                .and_then(|b| decode_cover_crop(&b, pw, ph, true));
            busy.store(false, Ordering::Release);
            let Some(buf) = buf else { return };
            let _ = slint::invoke_from_event_loop(move || {
                let Some(win) = weak.upgrade() else { return };
                with_pack(|st| {
                    if st.mirror_on && st.mirror_gen == gen_id {
                        let pack = win.global::<Pack>();
                        pack.set_mirror_frame(Image::from_rgb8(buf));
                        pack.set_mirror_has_frame(true);
                    }
                });
            });
        });
    }
}
