//! The photo-frame slideshow: idle timer, photo list and slide loading.

use slint::ComponentHandle;
use std::path::Path;
use std::time::{Duration, Instant};

use slint::{Image, Rgb8Pixel, SharedPixelBuffer};

use crate::ui::{MainWindow, Pack};

use super::images::decode_cover_crop;
use super::state::{with_pack, PackState};

impl PackState {
    // ---- #8 photo frame slideshow ----

    pub fn set_photos(&mut self, w: &MainWindow, photos: Vec<String>) {
        if photos == self.photos {
            return;
        }
        self.photos = photos;
        self.slide_idx = 0;
        if self.photos.is_empty() {
            self.stop_slideshow(w);
        }
    }

    fn stop_slideshow(&mut self, w: &MainWindow) {
        self.slide_gen = self.slide_gen.wrapping_add(1);
        self.slide_loading = false;
        let pack = w.global::<Pack>();
        if pack.get_slideshow_active() {
            pack.set_slideshow_active(false);
        }
    }

    /// Call about twice a second: starts the slideshow after the idle time on the plain home
    /// screen, advances it every `slideshow_interval_s`, and stops it when anything else shows.
    pub fn tick_slideshow(&mut self, w: &MainWindow, now: Instant) {
        let pack = w.global::<Pack>();
        let active = pack.get_slideshow_active();
        if !w.get_home_clean() {
            self.last_activity = now;
            if active || self.slide_loading {
                self.stop_slideshow(w);
            }
            return;
        }
        if !self.prefs.slideshow || self.photos.is_empty() {
            if active || self.slide_loading {
                self.stop_slideshow(w);
            }
            return;
        }
        if self.slide_loading {
            return;
        }
        if !active {
            if now.duration_since(self.last_activity) >= self.idle_after {
                self.load_slide(w);
            }
        } else {
            let every = Duration::from_secs(self.prefs.slideshow_interval_s.clamp(3, 3600) as u64);
            if now.duration_since(self.slide_changed) >= every && self.photos.len() > 1 {
                self.load_slide(w);
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn slide_gen(&self) -> u64 {
        self.slide_gen
    }

    /// Start the photo frame now instead of waiting for the idle time (simulator demo button).
    pub fn start_slideshow_now(&mut self, w: &MainWindow) {
        if !self.photos.is_empty()
            && !self.slide_loading
            && !w.global::<Pack>().get_slideshow_active()
        {
            self.load_slide(w);
        }
    }

    /// Decode the next photo off the UI thread; `slide_loaded` shows it.
    fn load_slide(&mut self, w: &MainWindow) {
        let Some(path) = self
            .photos
            .get(self.slide_idx % self.photos.len().max(1))
            .cloned()
        else {
            return;
        };
        self.slide_gen = self.slide_gen.wrapping_add(1);
        self.slide_loading = true;
        let gen_id = self.slide_gen;
        let (pw, ph) = self.screen_px;
        let weak = w.as_weak();
        std::thread::spawn(move || {
            let buf = std::fs::read(&path)
                .ok()
                .and_then(|b| decode_cover_crop(&b, pw, ph, false));
            let _ = slint::invoke_from_event_loop(move || {
                let Some(win) = weak.upgrade() else { return };
                with_pack(|st| st.slide_loaded(&win, gen_id, &path, buf));
            });
        });
    }

    pub(crate) fn slide_loaded(
        &mut self,
        w: &MainWindow,
        gen_id: u64,
        path: &str,
        buf: Option<SharedPixelBuffer<Rgb8Pixel>>,
    ) {
        if gen_id != self.slide_gen {
            return;
        }
        self.slide_loading = false;
        let Some(buf) = buf else {
            // Missing or broken file: drop it so the frame never stalls on it.
            tracing::warn!("photo frame: {path} could not be loaded");
            self.photos.retain(|p| p != path);
            return;
        };
        let pack = w.global::<Pack>();
        let img = Image::from_rgb8(buf);
        if !pack.get_slideshow_active() {
            if !w.get_home_clean() {
                return;
            }
            pack.set_slide_a(img);
            pack.set_slide_front_b(false);
            pack.set_slideshow_active(true);
        } else if pack.get_slide_front_b() {
            pack.set_slide_a(img);
            pack.set_slide_front_b(false);
        } else {
            pack.set_slide_b(img);
            pack.set_slide_front_b(true);
        }
        self.slide_changed = Instant::now();
        self.slide_idx = (self.slide_idx + 1) % self.photos.len().max(1);
    }
}

/// Paths of the pictures in `dir` (jpg / jpeg / png / webp), sorted. Empty if the folder is missing.
pub fn list_photos(dir: &Path) -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .map(|e| {
                        matches!(
                            e.to_ascii_lowercase().as_str(),
                            "jpg" | "jpeg" | "png" | "webp"
                        )
                    })
                    .unwrap_or(false)
        })
        .filter_map(|p| p.to_str().map(str::to_owned))
        .collect();
    out.sort();
    out
}
