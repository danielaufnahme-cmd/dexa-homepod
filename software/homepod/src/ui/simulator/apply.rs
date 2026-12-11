//! Writes the simulator state to the window: the player, the recipe and the toast.

use super::state::{SharedSim, SimState};
use super::*;

pub(super) const SIM_STEPS: &[(&str, Option<u64>)] = &[
        ("Pat salmon fillets dry and season generously with sea salt and cracked black pepper.", None),
        ("Sear the salmon fillets skin-side down in olive oil for 4 minutes until crisp, then baste with melted garlic butter, lemon zest, and fresh thyme.", Some(240)),
        ("Flip carefully and cook for 2 minutes until medium-rare and flaky.", Some(120)),
        ("Squeeze fresh lemon juice over the pan and rest 1 minute before serving.", Some(60)),
    ];
const BASE_INGREDIENTS: &[(f64, &str)] = &[
    (2.0, "salmon fillets (180 g each)"),
    (2.0, "tbsp unsalted butter"),
    (3.0, "cloves garlic, minced"),
    (1.0, "tsp fresh thyme leaves"),
    (1.0, "lemon, zested & halved"),
    (1.0, "tbsp extra-virgin olive oil"),
];

/// Shows the current track, its colours and the play state.
pub(super) fn apply_track(w: &MainWindow, st: &SimState) {
    let tr = &st.tracks[st.track_idx];
    let pal = palette::build_player_palette(Some(tr.pal), st.night_mode);
    w.set_track_title(tr.title.into());
    w.set_track_artist(tr.artist.into());
    w.set_track_album(tr.album.into());
    w.set_cover_image(Image::from_rgba8_premultiplied(tr.cover_buf.clone()));
    w.set_mini_cover_image(Image::from_rgba8_premultiplied(tr.mini_buf.clone()));
    w.set_has_cover_image(true);
    w.set_playing(st.playing);
    let frac = if tr.dur_s > 0.0 {
        (st.pos_s / tr.dur_s).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    w.set_track_progress(frac);
    w.set_track_pos_text(format_duration(st.pos_s).into());
    w.set_track_rem_text(format_remaining(st.pos_s, tr.dur_s).into());
    w.set_track_dur_text(format_duration(tr.dur_s).into());
    w.set_player_bg(pal.bg.to_slint());
    w.set_player_surface(pal.surface.to_slint());
    w.set_player_accent(pal.accent.to_slint());
    w.set_player_text(pal.text.to_slint());
    w.set_player_muted_text(pal.muted_text.to_slint());
}

/// Shows the current recipe step and the ingredients for the chosen scale.
pub(super) fn apply_recipe(w: &MainWindow, st: &SimState, dish: &Image) {
    let idx = st.recipe_step.min(SIM_STEPS.len() - 1);
    w.set_recipe_title("Garlic Butter Salmon".into());
    w.set_recipe_servings(format!("{} serv", (2.0 * st.recipe_scale).round() as i32).into());
    w.set_recipe_total_time("25 min".into());
    w.set_recipe_step(idx as i32);
    w.set_recipe_total_steps(SIM_STEPS.len() as i32);
    w.set_recipe_step_text(SIM_STEPS[idx].0.into());
    w.set_recipe_step_timer(
        SIM_STEPS[idx]
            .1
            .map(format_step_timer)
            .unwrap_or_default()
            .into(),
    );
    w.set_recipe_has_photo(true);
    w.set_recipe_photo(dish.clone());
    let scaled: Vec<SharedString> = BASE_INGREDIENTS
        .iter()
        .map(|(q, rest)| {
            let v = q * st.recipe_scale as f64;
            let num = if (v - v.round()).abs() < 1e-6 {
                format!("{}", v.round() as i64)
            } else {
                format!("{v:.1}")
            };
            SharedString::from(format!("{num} {rest}"))
        })
        .collect();
    w.set_recipe_ingredients(ModelRc::new(VecModel::from(scaled)));
}

/// Shows `msg` as a toast for 1.5 seconds; a newer toast replaces it.
pub(super) fn trigger_toast(w: &MainWindow, sim: &SharedSim, msg: &str) {
    let mut s = sim.borrow_mut();
    s.toast_gen = s.toast_gen.wrapping_add(1);
    let g = s.toast_gen;
    w.set_toast_text(msg.into());
    w.set_toast_visible(true);
    let weak = w.as_weak();
    let sim2 = sim.clone();
    slint::Timer::single_shot(Duration::from_millis(1500), move || {
        if let Some(win) = weak.upgrade() {
            if sim2.borrow().toast_gen == g {
                win.set_toast_visible(false);
            }
        }
    });
}
