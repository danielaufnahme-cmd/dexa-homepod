//! The touch test: marks where the screen was tapped.

use crate::ui::{MainWindow, Pack, TouchMark};
use slint::ComponentHandle;
use slint::Model;

use super::state::PackState;

/// Target centres (normalized), in tap order: the four corners, then the centre.
/// Keep in step with `TouchTestOverlay` in `ui/extras.slint`.
pub const TOUCH_TARGETS: [(f32, f32); 5] = [
    (0.08, 0.12),
    (0.92, 0.12),
    (0.92, 0.88),
    (0.08, 0.88),
    (0.5, 0.5),
];
/// A tap this close to the target centre (logical px) counts as a hit.
pub const TOUCH_HIT_RADIUS: f32 = 34.0;
const TOUCH_MAX_MARKS: usize = 60;

/// Distance in logical px between a tap and target `step` on a screen `lw`x`lh` logical px.
pub fn touch_offset(step: usize, x: f32, y: f32, lw: f32, lh: f32) -> Option<(f32, f32)> {
    let (tx, ty) = *TOUCH_TARGETS.get(step)?;
    Some(((x - tx) * lw, (y - ty) * lh))
}

impl PackState {
    // ---- #25 touch test ----

    pub fn set_touch_test(&mut self, w: &MainWindow, on: bool) {
        self.touch_step = 0;
        self.touch_marks.set_vec(Vec::new());
        let pack = w.global::<Pack>();
        pack.set_touch_step(0);
        pack.set_touch_last("".into());
        pack.set_touch_test(on);
    }

    /// Draw the tap and move on to the next target when it was close enough.
    pub fn touch_tap(&mut self, w: &MainWindow, x: f32, y: f32) {
        let (x, y) = (x.clamp(0.0, 1.0), y.clamp(0.0, 1.0));
        if self.touch_marks.row_count() >= TOUCH_MAX_MARKS {
            self.touch_marks.remove(0);
        }
        self.touch_marks.push(TouchMark { x, y });
        let size = w.window().size().to_logical(w.window().scale_factor());
        let pack = w.global::<Pack>();
        let mut last = format!("Last tap  x {x:.3}  ·  y {y:.3}");
        if let Some((dx, dy)) = touch_offset(self.touch_step, x, y, size.width, size.height) {
            if dx.hypot(dy) <= TOUCH_HIT_RADIUS {
                self.touch_step += 1;
                pack.set_touch_step(self.touch_step as i32);
                last.push_str(&format!("  ·  off by {dx:+.0}, {dy:+.0} px"));
            } else {
                last.push_str("  ·  missed the target");
            }
        }
        pack.set_touch_last(last.into());
    }
}
