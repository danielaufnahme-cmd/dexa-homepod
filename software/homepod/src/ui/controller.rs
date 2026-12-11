//! `UiState` helpers: settings, clock, timers, toasts, HUD, cover and wallpaper loading.

use super::*;

impl UiState {
    pub(super) fn apply_settings(&self, w: &MainWindow) {
        w.set_wallpaper_dim(self.settings.wallpaper_dim.clamp(0.0, 0.9));
        if w.get_weather_city().is_empty() || w.get_weather_temp() == "--°" {
            w.set_weather_city(self.settings.city.clone().into());
        }
    }

    pub(super) fn apply_player_palette(&self, w: &MainWindow) {
        let pal = palette::build_player_palette(self.cover_palette, self.night_mode);
        w.set_player_bg(pal.bg.to_slint());
        w.set_player_surface(pal.surface.to_slint());
        w.set_player_accent(pal.accent.to_slint());
        w.set_player_text(pal.text.to_slint());
        w.set_player_muted_text(pal.muted_text.to_slint());
    }

    /// Sunrise wake-up progress (0 = off) for the glow behind the clock and the backlight ramp.
    pub(super) fn set_sunrise(&mut self, w: &MainWindow, p: f32, now: Instant) {
        let p = p.clamp(0.0, 1.0);
        self.sunrise_progress = p;
        w.set_sunrise_progress(p);
        if self.backlight.set_sunrise_progress(p, now) {
            self.sync_screen_off(w);
        }
    }

    pub(super) fn sync_screen_off(&self, w: &MainWindow) {
        let off = self.backlight.is_screen_off();
        w.set_screen_off(off);
        // The lock rules (touch, knob, side buttons) follow the real screen state.
        crate::services::school::set_screen_off(off);
    }

    /// Standby, a carry mode or a class recording changed: put the screen under its guard (or lift it).
    pub(super) fn apply_screen_guard(&mut self, w: &MainWindow) {
        let sleep = crate::services::school::take_sleep_request();
        self.backlight.set_guard(
            crate::services::school::current_guard(),
            sleep,
            Instant::now(),
        );
        self.sync_screen_off(w);
    }

    /// The knob or POWER woke a guarded screen.
    pub(super) fn guard_wake(&mut self, w: &MainWindow) {
        self.backlight.guard_wake(Instant::now());
        self.sync_screen_off(w);
    }

    pub(super) fn emit_ui_cmd(&mut self, w: &MainWindow, cmd: Command) {
        // In the bag (screen off under a guard) every tap and swipe is ignored.
        if crate::services::school::touch_locked() {
            return;
        }
        if self.backlight.wake(Instant::now()) {
            self.sync_screen_off(w);
        }
        self.bus.send(cmd);
    }

    /// Load a wallpaper file off the UI thread and show it as soon as it is decoded.
    /// `announce`: show a toast with the result (not wanted at startup).
    pub(super) fn start_wallpaper_load(
        &self,
        w: &MainWindow,
        path: std::path::PathBuf,
        announce: bool,
    ) {
        let size = w.window().size();
        let (tw, th) = if size.width >= 480 && size.height >= 320 {
            (size.width, size.height)
        } else {
            (480, 320)
        };
        let weak = w.as_weak();
        self.rt.spawn_blocking(move || {
            let buf = std::fs::read(&path)
                .ok()
                .and_then(|bytes| decode_wallpaper(&bytes, tw, th));
            if buf.is_none() {
                tracing::warn!("wallpaper {} could not be loaded", path.display());
            }
            let _ = slint::invoke_from_event_loop(move || {
                let Some(win) = weak.upgrade() else { return };
                let loaded = buf.is_some();
                if let Some(buf) = buf {
                    win.set_custom_wallpaper(Image::from_rgb8(buf));
                    win.set_has_custom_wallpaper(true);
                    tracing::info!("wallpaper shown ({tw}x{th})");
                }
                if announce {
                    UI_STATE_REF.with(|cell| {
                        if let Some(rc) = cell.borrow().as_ref() {
                            let msg = if loaded {
                                "Wallpaper updated"
                            } else {
                                "Wallpaper could not be loaded"
                            };
                            rc.borrow_mut().show_toast(&win, msg.into());
                        }
                    });
                }
            });
        });
    }

    pub(super) fn update_clock(&mut self, w: &MainWindow) {
        let now = Local::now();
        let (t, ampm, d) = format_clock(now, self.settings.use_24h);
        pack::apply_clock_parts(w, now);
        if t != self.last_time_str {
            self.last_time_str = t.clone();
            w.set_clock_time(t.into());
            // Which alarm is next changes as the clock passes one.
            self.tools.refresh_next_alarm(w);
        }
        if ampm != self.last_ampm_str {
            self.last_ampm_str = ampm.clone();
            w.set_clock_ampm(ampm.into());
        }
        if d != self.last_date_str {
            self.last_date_str = d.clone();
            w.set_clock_date(d.into());
        }
    }

    pub(super) fn update_timers_ui(&self, w: &MainWindow) {
        let count = self.timers.len() as i32;
        w.set_timers_count(count);
        if self.timers.is_empty() {
            w.set_timer_label("".into());
            w.set_timer_remaining("00:00".into());
            w.set_second_timer_label("".into());
            w.set_second_timer_remaining("".into());
            w.set_recipe_active_timer("".into());
            return;
        }
        let now = Local::now();
        let mut sorted: Vec<&Timer> = self.timers.iter().collect();
        sorted.sort_by_key(|t| t.ends_at);

        let next = sorted[0];
        let rem = (next.ends_at - now).num_seconds().max(0) as u64;
        let rem_str = format_countdown(rem);
        let total = next.total_s.max(1);
        let progress = (1.0 - (rem as f32 / total as f32)).clamp(0.0, 1.0);
        w.set_timer_label(next.label.clone().into());
        w.set_timer_remaining(rem_str.clone().into());
        w.set_timer_long(rem >= 3600);
        w.set_timer_progress(progress);
        w.set_recipe_active_timer(rem_str.into());

        if let Some(second) = sorted.get(1) {
            let rem2 = (second.ends_at - now).num_seconds().max(0) as u64;
            let lbl2 = if second.label.is_empty() {
                "Timer 2".to_string()
            } else {
                second.label.clone()
            };
            w.set_second_timer_label(lbl2.into());
            w.set_second_timer_remaining(format_countdown(rem2).into());
        } else {
            w.set_second_timer_label("".into());
            w.set_second_timer_remaining("".into());
        }
    }

    pub(super) fn update_recipe_ui(&self, w: &MainWindow) {
        let Some(r) = &self.recipe else {
            w.set_recipe_visible(false);
            w.set_recipe_ingredients(ModelRc::default());
            w.set_recipe_ingredients_open(false);
            w.set_recipe_photo_open(false);
            return;
        };
        let total = r.steps.len();
        let idx = if total == 0 {
            0
        } else {
            self.recipe_step.min(total - 1)
        };
        w.set_recipe_visible(true);
        w.set_recipe_title(r.title.clone().into());
        w.set_recipe_servings(r.servings.clone().into());
        w.set_recipe_total_time(r.total_time.clone().into());
        w.set_recipe_step(idx as i32);
        w.set_recipe_total_steps(total.max(1) as i32);

        let ingredients: Vec<SharedString> =
            r.ingredients.iter().map(|s| s.clone().into()).collect();
        w.set_recipe_ingredients(ModelRc::new(VecModel::from(ingredients)));

        if let Some(step) = r.steps.get(idx) {
            w.set_recipe_step_text(step.text.clone().into());
            let timer_str = step.timer_s.map(format_step_timer).unwrap_or_default();
            w.set_recipe_step_timer(timer_str.into());
        } else {
            w.set_recipe_step_text("".into());
            w.set_recipe_step_timer("".into());
        }
    }

    /// Show an opened cheat sheet; pictures are decoded off the UI thread.
    pub(super) fn show_sheet(
        &mut self,
        w: &MainWindow,
        view: crate::services::slides::CheatsheetView,
    ) {
        self.slides.open_sheet = view.name.clone();
        self.slides.sheet_gen = self.slides.sheet_gen.wrapping_add(1);
        slides::apply_sheet_view(w, &view);
        if view.image_path.is_empty() {
            return;
        }
        let gen_id = self.slides.sheet_gen;
        let weak = w.as_weak();
        let path = std::path::PathBuf::from(view.image_path);
        self.rt.spawn(async move {
            let buf = tokio::task::spawn_blocking(move || slides::decode_sheet_image(&path))
                .await
                .ok()
                .flatten();
            let _ = slint::invoke_from_event_loop(move || {
                let Some(win) = weak.upgrade() else { return };
                UI_STATE_REF.with(|cell| {
                    if let Some(rc) = cell.borrow().as_ref() {
                        if rc.borrow().slides.sheet_gen == gen_id {
                            slides::apply_sheet_image(&win, buf);
                        }
                    }
                });
            });
        });
    }

    pub(super) fn show_toast(&mut self, w: &MainWindow, msg: String) {
        self.toast_gen = self.toast_gen.wrapping_add(1);
        let gen_id = self.toast_gen;
        CURRENT_TOAST_GEN.with(|g| *g.borrow_mut() = gen_id);
        w.set_toast_text(msg.into());
        w.set_toast_visible(true);
        let weak = w.as_weak();
        self.rt.spawn(async move {
            tokio::time::sleep(Duration::from_millis(1500)).await;
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(win) = weak.upgrade() {
                    if CURRENT_TOAST_GEN.with(|g| *g.borrow() == gen_id) {
                        win.set_toast_visible(false);
                    }
                }
            });
        });
    }

    /// Knob HUD pill: show `text` for about 1.8 s (a newer pill replaces an older one).
    pub(super) fn show_hud(&mut self, w: &MainWindow, text: String) {
        let gen_id = HUD_GEN.with(|g| {
            let n = g.borrow().wrapping_add(1);
            *g.borrow_mut() = n;
            n
        });
        let pack = w.global::<Pack>();
        pack.set_hud_text(text.into());
        pack.set_hud_visible(true);
        let weak = w.as_weak();
        self.rt.spawn(async move {
            tokio::time::sleep(Duration::from_millis(1800)).await;
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(win) = weak.upgrade() {
                    if HUD_GEN.with(|g| *g.borrow() == gen_id) {
                        win.global::<Pack>().set_hud_visible(false);
                    }
                }
            });
        });
    }

    pub(super) fn start_cover_fetch(&mut self, w: &MainWindow, cover_url: String) {
        if cover_url == self.cover_url {
            return;
        }
        self.cover_url = cover_url.clone();
        self.cover_gen = self.cover_gen.wrapping_add(1);
        let gen_id = self.cover_gen;

        if cover_url.is_empty() {
            self.cover_palette = None;
            w.set_has_cover_image(false);
            w.set_cover_image(Image::default());
            w.set_mini_cover_image(Image::default());
            self.apply_player_palette(w);
            return;
        }

        let http = self.http.clone();
        let weak = w.as_weak();
        self.rt.spawn(async move {
            let bytes = fetch_image_bytes(&http, &cover_url).await;
            let decoded = match bytes {
                Some(b) => tokio::task::spawn_blocking(move || decode_cover_pair(&b))
                    .await
                    .ok()
                    .flatten(),
                None => None,
            };

            let _ = slint::invoke_from_event_loop(move || {
                let Some(win) = weak.upgrade() else { return };
                UI_STATE_REF.with(|cell| {
                    if let Some(rc) = cell.borrow().as_ref() {
                        let mut st = rc.borrow_mut();
                        if st.cover_gen != gen_id {
                            return;
                        }
                        if let Some((full_buf, mini_buf, pal)) = decoded {
                            st.cover_palette = Some(pal);
                            win.set_cover_image(Image::from_rgba8_premultiplied(full_buf));
                            win.set_mini_cover_image(Image::from_rgba8_premultiplied(mini_buf));
                            win.set_has_cover_image(true);
                        } else {
                            st.cover_palette = None;
                            win.set_cover_image(Image::default());
                            win.set_mini_cover_image(Image::default());
                            win.set_has_cover_image(false);
                        }
                        st.apply_player_palette(&win);
                    }
                });
            });
        });
    }

    pub(super) fn start_recipe_photo_fetch(&mut self, w: &MainWindow, image_url: String) {
        if image_url == self.recipe_image_url {
            return;
        }
        self.recipe_image_url = image_url.clone();
        self.recipe_photo_gen = self.recipe_photo_gen.wrapping_add(1);
        let gen_id = self.recipe_photo_gen;

        if image_url.is_empty() {
            w.set_recipe_has_photo(false);
            w.set_recipe_photo(Image::default());
            w.set_recipe_photo_open(false);
            return;
        }

        let http = self.http.clone();
        let weak = w.as_weak();
        self.rt.spawn(async move {
            let bytes = fetch_image_bytes(&http, &image_url).await;
            let decoded = match bytes {
                Some(b) => tokio::task::spawn_blocking(move || decode_recipe_photo(&b))
                    .await
                    .ok()
                    .flatten(),
                None => None,
            };

            let _ = slint::invoke_from_event_loop(move || {
                let Some(win) = weak.upgrade() else { return };
                UI_STATE_REF.with(|cell| {
                    if let Some(rc) = cell.borrow().as_ref() {
                        let st = rc.borrow();
                        if st.recipe_photo_gen != gen_id {
                            return;
                        }
                        if let Some(buf) = decoded {
                            win.set_recipe_photo(Image::from_rgba8_premultiplied(buf));
                            win.set_recipe_has_photo(true);
                        } else {
                            win.set_recipe_photo(Image::default());
                            win.set_recipe_has_photo(false);
                            win.set_recipe_photo_open(false);
                        }
                    }
                });
            });
        });
    }
}
