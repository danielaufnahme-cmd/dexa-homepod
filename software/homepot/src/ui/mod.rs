//! Slint UI controller, cover loader, timer/clock tick, and offscreen screenshot renderer.

pub mod backlight;
pub mod daily;
pub mod pack;
pub mod palette;
pub mod school;
pub mod slides;
pub mod tools;
pub mod tools_demo;
pub mod weather;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use chrono::{DateTime, Local};
use image::imageops::FilterType;
use slint::platform::software_renderer::{
    MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType,
};
use slint::platform::{EventLoopProxy, Platform, WindowAdapter};
use slint::{
    ComponentHandle, EventLoopError, Image, ModelRc, PlatformError, Rgb8Pixel, Rgba8Pixel,
    SharedPixelBuffer, SharedString, VecModel,
};
use tokio::sync::{broadcast, watch};

use crate::bus::{
    AgendaItem, AlarmChallenge, Bus, Command, Event, LyricLine, MeetingBrief, MeetingDetail,
    PackageItem, PackageStatus, PowerInfo, Recipe, Ringing, StudyCardView, SystemStats, Timer,
    Track, TripItem, UiPrefs, UiSettings, VoiceState, WifiSetupInfo,
};
use crate::config::{self, Config};

slint::include_modules!();

const COVER_SIZE_PX: u32 = 142;
const COVER_RADIUS_PX: u32 = 12;
const MINI_COVER_SIZE_PX: u32 = 36;
const MINI_COVER_RADIUS_PX: u32 = 8;
const RECIPE_PHOTO_MAX_W: u32 = 440;
const RECIPE_PHOTO_MAX_H: u32 = 260;
const RECIPE_PHOTO_RADIUS_PX: u32 = 8;
const MAX_COVER_BYTES: usize = 8 * 1024 * 1024;

/// Format local date/time for Clock Home (`(time, ampm, date)`).
pub fn format_clock(now: DateTime<Local>, use_24h: bool) -> (String, String, String) {
    let time = if use_24h {
        now.format("%H:%M").to_string()
    } else {
        now.format("%-I:%M").to_string()
    };
    let ampm = if use_24h {
        String::new()
    } else {
        now.format("%p").to_string()
    };
    let date = now.format("%A, %b %-d").to_string();
    (time, ampm, date)
}

/// Format audio duration (`M:SS` or `H:MM:SS`).
pub fn format_duration(secs: f64) -> String {
    let total = secs.max(0.0).floor() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// Format remaining audio time (`-M:SS` or `-H:MM:SS`).
pub fn format_remaining(pos_s: f64, dur_s: f64) -> String {
    let rem = (dur_s - pos_s).max(0.0);
    format!("-{}", format_duration(rem))
}

/// Format timer countdown (`MM:SS` or `HH:MM:SS`).
pub fn format_countdown(secs: u64) -> String {
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    if h > 0 {
        format!("{h:02}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

/// Format a recipe step's timer badge (e.g. `12:00` or `1h 05m`).
pub fn format_step_timer(secs: u64) -> String {
    if secs >= 3600 {
        let h = secs / 3600;
        let m = (secs % 3600) / 60;
        if m > 0 {
            format!("{h}h {m:02}m timer")
        } else {
            format!("{h}h timer")
        }
    } else {
        let m = secs / 60;
        let s = secs % 60;
        format!("{m:02}:{s:02} timer")
    }
}

/// Resolve `(has_lyrics, prev, curr, next)` at playback timestamp `pos_s`.
pub fn active_lyric_triplet(lyrics: &[LyricLine], pos_s: f64) -> (bool, String, String, String) {
    if lyrics.is_empty() {
        return (false, String::new(), String::new(), String::new());
    }
    let idx = lyrics.iter().rposition(|l| l.t_s <= pos_s + 0.15);
    let norm = |s: &str| {
        let t = s.trim();
        if t.is_empty() {
            "♪".to_string()
        } else {
            t.to_string()
        }
    };
    match idx {
        None => (true, String::new(), "♪".to_string(), norm(&lyrics[0].text)),
        Some(i) => {
            let prev = if i > 0 {
                norm(&lyrics[i - 1].text)
            } else {
                String::new()
            };
            let curr = norm(&lyrics[i].text);
            let next = if i + 1 < lyrics.len() {
                norm(&lyrics[i + 1].text)
            } else {
                String::new()
            };
            (true, prev, curr, next)
        }
    }
}

/// Decode cover bytes, downscale to `px`x`px` (saving Pi RAM), extract palette,
/// and bake premultiplied rounded corners for Slint's software renderer.
#[allow(dead_code)]
pub fn decode_cover_image(
    bytes: &[u8],
    px: u32,
    radius: u32,
) -> Option<(SharedPixelBuffer<Rgba8Pixel>, palette::CoverPalette)> {
    let img = image::load_from_memory(bytes).ok()?;
    let resized = img.resize_to_fill(px, px, FilterType::Triangle).to_rgba8();
    let cover_pal = palette::palette_from_pixels(resized.as_raw());
    let buf = round_and_premultiply(&resized, radius);
    Some((buf, cover_pal))
}

/// Decode cover once into `(full_cover 142x142 r=12, mini_cover 36x36 r=8, palette)`.
pub fn decode_cover_pair(
    bytes: &[u8],
) -> Option<(
    SharedPixelBuffer<Rgba8Pixel>,
    SharedPixelBuffer<Rgba8Pixel>,
    palette::CoverPalette,
)> {
    // Sizes are logical px: decode at the screen scale so covers stay sharp at 1.5x.
    let img = image::load_from_memory(bytes).ok()?;
    let full_px = pack::px(COVER_SIZE_PX);
    let mini_px = pack::px(MINI_COVER_SIZE_PX);
    let full_rgba = img
        .resize_to_fill(full_px, full_px, FilterType::Triangle)
        .to_rgba8();
    let cover_pal = palette::palette_from_pixels(full_rgba.as_raw());
    let full_buf = round_and_premultiply(&full_rgba, pack::px(COVER_RADIUS_PX));
    let mini_rgba = image::imageops::resize(&full_rgba, mini_px, mini_px, FilterType::Triangle);
    let mini_buf = round_and_premultiply(&mini_rgba, pack::px(MINI_COVER_RADIUS_PX));
    Some((full_buf, mini_buf, cover_pal))
}

/// Decode recipe dish photo, preserving aspect ratio within 440x260 to save Pi RAM.
pub fn decode_recipe_photo(bytes: &[u8]) -> Option<SharedPixelBuffer<Rgba8Pixel>> {
    let img = image::load_from_memory(bytes).ok()?;
    let resized = img
        .resize(
            pack::px(RECIPE_PHOTO_MAX_W),
            pack::px(RECIPE_PHOTO_MAX_H),
            FilterType::Triangle,
        )
        .to_rgba8();
    Some(round_and_premultiply(
        &resized,
        pack::px(RECIPE_PHOTO_RADIUS_PX),
    ))
}

async fn fetch_image_bytes(http: &reqwest::Client, source: &str) -> Option<Vec<u8>> {
    if source.starts_with("http://") || source.starts_with("https://") {
        match http.get(source).send().await {
            Ok(resp) if resp.status().is_success() => match resp.bytes().await {
                Ok(b) if b.len() <= MAX_COVER_BYTES => Some(b.to_vec()),
                _ => None,
            },
            _ => None,
        }
    } else {
        tokio::fs::read(source)
            .await
            .ok()
            .filter(|b| b.len() <= MAX_COVER_BYTES)
    }
}

fn round_and_premultiply(img: &image::RgbaImage, radius: u32) -> SharedPixelBuffer<Rgba8Pixel> {
    let (w, h) = img.dimensions();
    let mut buf = SharedPixelBuffer::<Rgba8Pixel>::new(w, h);
    let out = buf.make_mut_bytes();
    let raw = img.as_raw();
    let r = radius as f32;

    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            let mut cov = 1.0f32;
            if radius > 0 {
                let fx = x as f32 + 0.5;
                let fy = y as f32 + 0.5;
                let cx = if fx < r {
                    r
                } else if fx > w as f32 - r {
                    w as f32 - r
                } else {
                    fx
                };
                let cy = if fy < r {
                    r
                } else if fy > h as f32 - r {
                    h as f32 - r
                } else {
                    fy
                };
                let d = ((fx - cx).powi(2) + (fy - cy).powi(2)).sqrt();
                cov = (r - d + 0.5).clamp(0.0, 1.0);
            }
            let a = raw[i + 3] as f32 / 255.0 * cov;
            out[i] = (raw[i] as f32 * a).round() as u8;
            out[i + 1] = (raw[i + 1] as f32 * a).round() as u8;
            out[i + 2] = (raw[i + 2] as f32 * a).round() as u8;
            out[i + 3] = (a * 255.0).round() as u8;
        }
    }
    buf
}

/// Decode a wallpaper picture and scale + crop it so it covers `w`×`h` exactly.
pub fn decode_wallpaper(bytes: &[u8], w: u32, h: u32) -> Option<SharedPixelBuffer<Rgb8Pixel>> {
    let img = image::load_from_memory(bytes).ok()?;
    let fitted = img.resize_to_fill(w, h, FilterType::Triangle).to_rgb8();
    Some(SharedPixelBuffer::clone_from_slice(fitted.as_raw(), w, h))
}

fn load_initial_settings(config: &Config) -> UiSettings {
    let wcfg: weather::WeatherConfig = config.section("weather");
    let mut settings = UiSettings {
        city: wcfg.city,
        lat: wcfg.lat,
        lon: wcfg.lon,
        fahrenheit: wcfg.fahrenheit,
        use_24h: wcfg.use_24h,
        ..UiSettings::default()
    };
    if config::data_dir().join("state").join("ui.toml").exists() {
        settings = config::load_state::<UiSettings>("ui");
    }
    settings
}

struct UiState {
    bus: Bus,
    rt: tokio::runtime::Handle,
    http: reqwest::Client,
    settings: UiSettings,
    settings_tx: watch::Sender<UiSettings>,
    night_mode: bool,
    sunrise_progress: f32,
    backlight: backlight::BacklightController,
    track: Option<Track>,
    cover_url: String,
    cover_gen: u64,
    cover_palette: Option<palette::CoverPalette>,
    lyrics: Vec<LyricLine>,
    pos_s: f64,
    dur_s: f64,
    timers: Vec<Timer>,
    recipe: Option<Recipe>,
    recipe_step: usize,
    recipe_image_url: String,
    recipe_photo_gen: u64,
    toast_gen: u64,
    last_time_str: String,
    last_ampm_str: String,
    last_date_str: String,
    /// 24-feature pack state (prefs, slideshow, mirror feed, touch test).
    pack: Rc<RefCell<pack::PackState>>,
    /// Top-level slides: PC jobs and load history, ticker draft, open cheat sheet.
    slides: slides::SlidesUi,
    /// Login code banner, QR views, call sign, quick card, chat.
    daily: daily::DailyUi,
    /// Tools area, privacy lock PIN pad, library / AI settings.
    tools: tools::ToolsUi,
}

impl UiState {
    fn apply_settings(&self, w: &MainWindow) {
        w.set_wallpaper_dim(self.settings.wallpaper_dim.clamp(0.0, 0.9));
        if w.get_weather_city().is_empty() || w.get_weather_temp() == "--°" {
            w.set_weather_city(self.settings.city.clone().into());
        }
    }

    fn apply_player_palette(&self, w: &MainWindow) {
        let pal = palette::build_player_palette(self.cover_palette, self.night_mode);
        w.set_player_bg(pal.bg.to_slint());
        w.set_player_surface(pal.surface.to_slint());
        w.set_player_accent(pal.accent.to_slint());
        w.set_player_text(pal.text.to_slint());
        w.set_player_muted_text(pal.muted_text.to_slint());
    }

    /// Sunrise wake-up progress (0 = off) for the glow behind the clock and the backlight ramp.
    fn set_sunrise(&mut self, w: &MainWindow, p: f32, now: Instant) {
        let p = p.clamp(0.0, 1.0);
        self.sunrise_progress = p;
        w.set_sunrise_progress(p);
        if self.backlight.set_sunrise_progress(p, now) {
            self.sync_screen_off(w);
        }
    }

    fn sync_screen_off(&self, w: &MainWindow) {
        let off = self.backlight.is_screen_off();
        w.set_screen_off(off);
        // The lock rules (touch, knob, side buttons) follow the real screen state.
        crate::services::school::set_screen_off(off);
    }

    /// Standby, a carry mode or a class recording changed: put the screen under its guard (or lift it).
    fn apply_screen_guard(&mut self, w: &MainWindow) {
        let sleep = crate::services::school::take_sleep_request();
        self.backlight.set_guard(
            crate::services::school::current_guard(),
            sleep,
            Instant::now(),
        );
        self.sync_screen_off(w);
    }

    /// The knob or POWER woke a guarded screen.
    fn guard_wake(&mut self, w: &MainWindow) {
        self.backlight.guard_wake(Instant::now());
        self.sync_screen_off(w);
    }

    fn emit_ui_cmd(&mut self, w: &MainWindow, cmd: Command) {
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
    fn start_wallpaper_load(&self, w: &MainWindow, path: std::path::PathBuf, announce: bool) {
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

    fn update_clock(&mut self, w: &MainWindow) {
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

    fn update_timers_ui(&self, w: &MainWindow) {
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

    fn update_lyrics_ui(&self, w: &MainWindow) {
        let (has, prev, curr, next) = active_lyric_triplet(&self.lyrics, self.pos_s);
        w.set_has_lyrics(has);
        w.set_lyric_prev(prev.into());
        w.set_lyric_curr(curr.into());
        w.set_lyric_next(next.into());
    }

    fn update_recipe_ui(&self, w: &MainWindow) {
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
    fn show_sheet(&mut self, w: &MainWindow, view: crate::services::slides::CheatsheetView) {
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

    fn show_toast(&mut self, w: &MainWindow, msg: String) {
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
    fn show_hud(&mut self, w: &MainWindow, text: String) {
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

    fn start_cover_fetch(&mut self, w: &MainWindow, cover_url: String) {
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

    fn start_recipe_photo_fetch(&mut self, w: &MainWindow, image_url: String) {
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

    fn handle_event(&mut self, w: &MainWindow, ev: Event) {
        let now = Instant::now();
        match ev {
            Event::Voice(vs) => {
                let code = match vs {
                    VoiceState::Idle => 0,
                    VoiceState::Listening => 1,
                    VoiceState::Thinking => 2,
                    VoiceState::Speaking => 3,
                    VoiceState::Error => 4,
                };
                w.set_voice_state(code);
                if vs == VoiceState::Listening {
                    w.set_voice_heard_text("".into());
                    w.set_voice_answer_text("".into());
                    if self.backlight.wake(now) {
                        self.sync_screen_off(w);
                    }
                } else if vs == VoiceState::Idle {
                    w.set_voice_heard_text("".into());
                    w.set_voice_answer_text("".into());
                }
            }
            Event::Heard { text, .. } => {
                w.set_voice_heard_text(text.into());
            }
            Event::Answer { text } => {
                self.tools.answer_seen(w, &text);
                w.set_voice_answer_text(text.into());
            }
            Event::Muted(m) => {
                w.set_muted(m);
            }
            Event::DisplayMode(mode) => {
                self.backlight.set_mode(mode, now);
                self.sync_screen_off(w);
                // Keep the Settings chip in step with changes made elsewhere (web panel, MODE button).
                w.set_setting_display_mode(format!("{mode:?}").into());
            }
            Event::NightMode(on) => {
                self.night_mode = on;
                w.set_night_mode(on);
                self.backlight.set_night_mode(on);
                self.apply_player_palette(w);
            }
            Event::WakeScreen => {
                if self.backlight.wake(now) {
                    self.sync_screen_off(w);
                }
            }
            // The radar's "desk is empty": sleep only in TouchWake, never over an alarm, login code, call sign or listen-in.
            Event::ScreenSleep => {
                let p = w.global::<Pack>();
                let busy = w.get_ringing_active()
                    || p.get_login_active()
                    || p.get_in_call()
                    || p.get_listen_in();
                if !busy && self.backlight.sleep_now() {
                    self.sync_screen_off(w);
                }
            }
            Event::NowPlaying(opt_track) => {
                if self.backlight.wake(now) {
                    self.sync_screen_off(w);
                }
                match opt_track {
                    Some(track) => {
                        let new_id = self.track.as_ref().map(|t| t.id.as_str()) != Some(&track.id);
                        w.set_has_track(true);
                        w.set_track_title(track.title.clone().into());
                        w.set_track_artist(track.artist.clone().into());
                        w.set_track_album(track.album.clone().into());
                        if new_id {
                            self.pos_s = 0.0;
                            self.dur_s = track.duration_s.max(0.0);
                            self.lyrics.clear();
                            w.set_track_progress(0.0);
                            w.set_track_pos_text("0:00".into());
                            w.set_track_rem_text(format_remaining(0.0, self.dur_s).into());
                            w.set_track_dur_text(format_duration(self.dur_s).into());
                            self.update_lyrics_ui(w);
                            w.set_player_expanded(true);
                        }
                        let cover_url = track.cover_url.clone();
                        self.track = Some(track);
                        self.start_cover_fetch(w, cover_url);
                    }
                    None => {
                        self.track = None;
                        self.lyrics.clear();
                        self.cover_url.clear();
                        self.cover_gen = self.cover_gen.wrapping_add(1);
                        self.cover_palette = None;
                        w.set_has_track(false);
                        w.set_player_expanded(false);
                        w.set_playing(false);
                        w.set_has_cover_image(false);
                        w.set_cover_image(Image::default());
                        w.set_mini_cover_image(Image::default());
                        self.update_lyrics_ui(w);
                        self.apply_player_palette(w);
                    }
                }
            }
            Event::Playing(p) => {
                w.set_playing(p);
            }
            Event::Position { pos_s, dur_s } => {
                self.pos_s = pos_s.max(0.0);
                if dur_s > 0.0 {
                    self.dur_s = dur_s;
                }
                let frac = if self.dur_s > 0.0 {
                    (self.pos_s / self.dur_s).clamp(0.0, 1.0) as f32
                } else {
                    0.0
                };
                w.set_track_progress(frac);
                w.set_track_pos_text(format_duration(self.pos_s).into());
                w.set_track_rem_text(format_remaining(self.pos_s, self.dur_s).into());
                w.set_track_dur_text(format_duration(self.dur_s).into());
                self.update_lyrics_ui(w);
            }
            Event::Lyrics(lines) => {
                let mut lines = lines;
                lines.sort_by(|a, b| a.t_s.total_cmp(&b.t_s));
                self.lyrics = lines;
                self.update_lyrics_ui(w);
            }
            Event::Volume(_v) => {}
            Event::Timers(timers) => {
                self.timers = timers;
                self.update_timers_ui(w);
            }
            Event::Ringing(opt) => match opt {
                Some(r) => {
                    self.backlight.set_ringing(true, now);
                    self.sync_screen_off(w);
                    match r {
                        Ringing::Timer { label, .. } => {
                            w.set_ringing_kind("TIMER".into());
                            w.set_ringing_label(
                                (if label.is_empty() {
                                    "Timer finished".to_string()
                                } else {
                                    label
                                })
                                .into(),
                            );
                            w.set_ringing_music(false);
                        }
                        Ringing::Alarm { label, music, .. } => {
                            w.set_ringing_kind("ALARM".into());
                            w.set_ringing_label(
                                (if label.is_empty() {
                                    "Alarm".to_string()
                                } else {
                                    label
                                })
                                .into(),
                            );
                            w.set_ringing_music(music);
                        }
                        Ringing::Reminder { text, .. } => {
                            w.set_ringing_kind("REMINDER".into());
                            w.set_ringing_label(text.into());
                            w.set_ringing_music(false);
                        }
                    }
                    w.set_ringing_active(true);
                }
                None => {
                    self.backlight.set_ringing(false, now);
                    w.set_ringing_active(false);
                    pack::apply_challenge(w, None);
                }
            },
            Event::Recipe(opt_recipe) => {
                let same_recipe = match (&self.recipe, &opt_recipe) {
                    (Some(prev), Some(next)) => prev.title == next.title,
                    _ => false,
                };
                let photo_url = opt_recipe
                    .as_ref()
                    .map(|r| r.image_url.clone())
                    .unwrap_or_default();
                if !same_recipe {
                    self.recipe_step = 0;
                    w.set_recipe_ingredients_open(false);
                    w.set_recipe_photo_open(false);
                    w.set_recipe_scale_factor(1.0);
                    w.set_recipe_saved(false);
                } else if let Some(r) = &opt_recipe {
                    if !r.steps.is_empty() {
                        self.recipe_step = self.recipe_step.min(r.steps.len() - 1);
                    }
                }
                self.recipe = opt_recipe;
                self.update_recipe_ui(w);
                self.start_recipe_photo_fetch(w, photo_url);
            }
            Event::RecipeStep(idx) => {
                self.recipe_step = idx;
                self.update_recipe_ui(w);
            }
            Event::Toast(msg) => {
                // A wrong PIN is shown on the PIN pad itself, never as a toast.
                if !self.tools.pin_feedback(w, &msg, daily::now_ms()) {
                    self.show_toast(w, msg);
                }
            }
            Event::Caption {
                original,
                translated,
            } => {
                let visible = !original.is_empty() || !translated.is_empty();
                let pack = w.global::<Pack>();
                pack.set_caption_tutor(false);
                pack.set_caption_correction("".into());
                w.set_caption_original(original.into());
                w.set_caption_translated(translated.into());
                w.set_caption_visible(visible);
            }
            Event::Bluetooth { connected } => {
                w.set_bt_device(connected.unwrap_or_default().into());
            }
            Event::UiSettings(new_settings) => {
                let weather_changed = (new_settings.lat - self.settings.lat).abs() > 1e-4
                    || (new_settings.lon - self.settings.lon).abs() > 1e-4
                    || new_settings.fahrenheit != self.settings.fahrenheit
                    || new_settings.city != self.settings.city;
                self.settings = new_settings.clone();
                self.backlight.set_brightness(self.settings.brightness);
                self.apply_settings(w);
                self.update_clock(w);
                if weather_changed {
                    let _ = self.settings_tx.send(new_settings);
                }
            }
            Event::SoundAlert { kind, .. } => {
                self.show_toast(w, format!("Sound alert: {kind}"));
            }
            Event::Offline(off) => {
                w.set_offline(off);
            }
            Event::SunriseProgress(p) => self.set_sunrise(w, p, now),
            Event::MorningBadge(text) => {
                w.set_morning_badge(text.into());
            }
            Event::WallpaperChanged(path) => {
                if self.backlight.wake(now) {
                    self.sync_screen_off(w);
                }
                self.start_wallpaper_load(w, path.into(), true);
            }
            Event::VisionSettings {
                enabled,
                wake_owner_only,
                greet_on_face,
                ambient_dimming,
                away_mode,
                users_count,
            } => {
                w.set_vision_enabled(enabled);
                w.set_vision_owner_only(wake_owner_only);
                w.set_vision_greet(greet_on_face);
                w.set_vision_auto_dim(ambient_dimming);
                w.set_vision_away(away_mode);
                w.set_vision_users_count(users_count as i32);
            }
            Event::PhotoPreview { path } => {
                if let Ok(bytes) = std::fs::read(&path) {
                    if let Ok(img) = image::load_from_memory(&bytes) {
                        let resized = img
                            .resize(pack::px(440), pack::px(210), FilterType::Triangle)
                            .to_rgba8();
                        let (rw, rh) = resized.dimensions();
                        let buf = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
                            resized.as_raw(),
                            rw,
                            rh,
                        );
                        w.set_photo_preview_image(Image::from_rgba8(buf));
                        w.set_photo_preview_has_image(true);
                    }
                }
                LAST_PHOTO_PATH.with(|p| *p.borrow_mut() = path);
                w.set_photo_preview_open(true);
            }
            Event::PhotoPreviewClose => {
                w.set_photo_preview_open(false);
            }
            Event::UpdateRequested { version, summary } => {
                w.set_update_version(version.into());
                w.set_update_summary(summary.into());
                w.set_update_modal_open(true);
            }
            Event::UpdateStatus(msg) => {
                self.show_toast(w, msg);
            }
            Event::FaceRecognized { name, known } => {
                if known && !name.is_empty() {
                    self.show_toast(w, format!("Hello, {name}"));
                }
            }
            // ---- 24-feature pack ----
            Event::WifiSetup(info) => {
                if info.active && self.backlight.wake(now) {
                    self.sync_screen_off(w);
                }
                pack::apply_wifi(w, &info);
            }
            Event::SleepSound(kind) => {
                w.global::<Pack>().set_sleep_sound(kind.into());
            }
            Event::Power(info) => {
                pack::apply_power(w, &info);
            }
            Event::SystemStats(stats) => {
                pack::apply_system_stats(w, &stats);
            }
            Event::UiPrefs(prefs) => {
                self.pack.borrow_mut().set_prefs(w, prefs);
            }
            Event::FramePhotos(paths) => {
                self.pack.borrow_mut().set_photos(w, paths);
            }
            Event::Agenda { events, tasks } => {
                pack::apply_agenda(w, &events, &tasks);
            }
            Event::Mirror { on, frame_path } => {
                if on && self.backlight.wake(now) {
                    self.sync_screen_off(w);
                }
                self.pack.borrow_mut().set_mirror(w, on, frame_path);
            }
            Event::HealthNudge(text) => {
                // Gentle by design: no sound, and it does not wake a sleeping screen.
                w.global::<Pack>().set_nudge_text(text.trim().into());
            }
            Event::Tutor { on, lang } => {
                let pack = w.global::<Pack>();
                pack.set_tutor_on(on);
                if !lang.is_empty() {
                    pack.set_tutor_lang(lang.into());
                }
                if !on && pack.get_caption_tutor() {
                    pack.set_caption_tutor(false);
                    pack.set_caption_correction("".into());
                    w.set_caption_visible(false);
                }
            }
            Event::TutorCaption {
                heard,
                correction,
                translation,
            } => {
                let visible =
                    !heard.is_empty() || !correction.is_empty() || !translation.is_empty();
                let pack = w.global::<Pack>();
                pack.set_caption_tutor(true);
                pack.set_caption_correction(correction.into());
                w.set_caption_original(heard.into());
                w.set_caption_translated(translation.into());
                w.set_caption_visible(visible);
            }
            Event::Dictation { active, text } => {
                if active && self.backlight.wake(now) {
                    self.sync_screen_off(w);
                }
                let pack = w.global::<Pack>();
                pack.set_dictation_text(text.into());
                pack.set_dictation_active(active);
            }
            Event::AlarmChallenge(challenge) => {
                pack::apply_challenge(w, challenge.as_ref());
            }
            Event::TouchTest(on) => {
                if on && self.backlight.wake(now) {
                    self.sync_screen_off(w);
                }
                self.pack.borrow_mut().set_touch_test(w, on);
            }
            Event::MeetingState {
                recording,
                summarizing,
                elapsed_s,
            } => {
                pack::apply_meeting_state(w, recording, summarizing, elapsed_s);
            }
            Event::MeetingSummaryReady {
                id,
                title,
                duration_s: _,
            } => {
                if self.backlight.wake(now) {
                    self.sync_screen_off(w);
                }
                self.pack.borrow_mut().show_meeting_banner(w, id, &title);
            }
            // Bare signal: the list itself follows as `MeetingList`.
            Event::MeetingsUpdated => {}
            Event::MeetingList(meetings) => {
                pack::apply_meeting_list(w, &meetings);
            }
            Event::MeetingDetail(detail) => {
                if self.backlight.wake(now) {
                    self.sync_screen_off(w);
                }
                self.pack.borrow_mut().open_meeting(w, &detail);
            }
            Event::PackagesUpdated(items) => pack::apply_packages(w, &items),
            Event::TravelUpdated(trips) => pack::apply_trips(w, &trips, Local::now()),
            Event::StudyCard(card) => {
                if card.is_some() && self.backlight.wake(now) {
                    self.sync_screen_off(w);
                }
                pack::apply_study(w, card.as_ref());
            }
            Event::KnobHud { mode: _, text } => {
                if self.backlight.wake(now) {
                    self.sync_screen_off(w);
                }
                self.show_hud(w, text);
            }
            // For the future PC link; nothing to show.
            Event::PcWheel { .. } => {}
            Event::RadarPresence {
                present,
                target,
                distance_cm,
                ..
            } => {
                w.global::<Pack>()
                    .set_radar_text(pack::radar_text(present, target, distance_cm).into());
            }
            Event::DistanceUi { glance, touch } => {
                let pack = w.global::<Pack>();
                pack.set_glance_mode(glance);
                pack.set_touch_mode(touch);
            }
            Event::UrgentAlert { title, body } => {
                if self.backlight.wake(now) {
                    self.sync_screen_off(w);
                }
                self.show_toast(w, format!("{title}: {body}"));
            }
            Event::TravelMode(on) => w.global::<Pack>().set_travel_mode(on),
            // PC link, listen-in badge and notification feed: the UI agent shows these.
            // Do Not Disturb: the PC chat is still kept, but nothing lights the screen or pops up.
            Event::PcChat { text } => {
                self.daily
                    .add_chat(w, &text, false, &Local::now().format("%H:%M").to_string());
                if !w.global::<Pack>().get_dnd() {
                    if self.backlight.wake(now) {
                        self.sync_screen_off(w);
                    }
                    self.show_toast(w, format!("PC: {}", daily::one_line(&text, 80)));
                }
            }
            Event::PcDrop { .. } | Event::PcScreenshot { .. } if w.global::<Pack>().get_dnd() => {}
            Event::PcDrop { kind, content } => {
                if self.backlight.wake(now) {
                    self.sync_screen_off(w);
                }
                self.show_toast(
                    w,
                    format!("From PC ({kind}): {}", daily::one_line(&content, 70)),
                );
            }
            Event::PcScreenshot { .. } => {
                if self.backlight.wake(now) {
                    self.sync_screen_off(w);
                }
                self.show_toast(w, "Screenshot from the PC saved".to_string());
            }
            Event::ListenIn(on) => {
                if on && self.backlight.wake(now) {
                    self.sync_screen_off(w);
                }
                self.daily.set_listen_in(w, on);
            }
            // Feed items reach the screen through the slides service (Event::NotificationsUpdated).
            Event::Notification { .. } => {}
            // ---- Top-level slides ----
            Event::PcTelemetry {
                cpu_temp_c,
                gpu_temp_c,
                ram_used_mb,
                ram_total_mb,
                vram_used_mb,
                vram_total_mb,
                online,
            } => {
                self.slides.on_telemetry(
                    w,
                    cpu_temp_c,
                    gpu_temp_c,
                    ram_used_mb,
                    ram_total_mb,
                    vram_used_mb,
                    vram_total_mb,
                    online,
                    Local::now(),
                );
            }
            Event::PcJobDone {
                command,
                exit_code,
                duration_ms,
            } => {
                self.slides
                    .on_job_done(w, &command, exit_code, duration_ms, Local::now());
            }
            Event::NotificationsUpdated(items) => slides::apply_notes(w, &items, Local::now()),
            Event::CheatsheetsUpdated(list) => {
                slides::apply_sheets(w, &list);
                let open = self.slides.open_sheet.clone();
                if !open.is_empty() && !list.iter().any(|c| c.name == open) {
                    self.slides.open_sheet.clear();
                    slides::clear_sheet(w);
                }
                // Open the first sheet so the viewer is never empty.
                if self.slides.open_sheet.is_empty() {
                    if let Some(first) = list.first() {
                        self.slides.open_sheet = first.name.clone();
                        self.bus.send(Command::OpenCheatsheet(first.name.clone()));
                    }
                }
            }
            Event::CheatsheetOpened(view) => self.show_sheet(w, view),
            Event::DeckUpdated(tiles) => slides::apply_deck(w, &tiles),
            Event::MarketsUpdated(snap) => slides::apply_markets(w, &snap, Local::now()),
            // ---- Daily helpers (ui/daily.slint) ----
            Event::LoginCode {
                code,
                sender,
                service,
                expires_at_ms,
            } => {
                if self.backlight.wake(now) {
                    self.sync_screen_off(w);
                }
                self.daily
                    .show_login(w, &code, &sender, &service, expires_at_ms, daily::now_ms());
            }
            Event::LoginCodeCleared => self.daily.clear_login(w),
            // Tools tab events (services/tooltypes.rs): drawn by ui/tools.rs.
            ev @ (Event::TermOutput(_)
            | Event::Tunnels(_)
            | Event::QrScanStatus { .. }
            | Event::QrScanResult { .. }
            | Event::CinemaLibrary(_)
            | Event::CinemaPlayback(_)
            | Event::DisplayHandover { .. }
            | Event::WikiPacks(_)
            | Event::WikiResults { .. }
            | Event::WikiArticle { .. }
            | Event::SpecialChars(_)
            | Event::CharBuffer(_)
            | Event::UsbDrives(_)
            | Event::UsbEjectResult { .. }
            | Event::HotspotState(_)
            | Event::NetTest(_)
            | Event::DbLevel(_)
            | Event::Mixer(_)
            | Event::Alarms(_)
            | Event::SelfTest(_)
            | Event::HealthReport(_)) => self.tools_event(w, ev),
            // The bedtime routine listens for it in the services.
            Event::AlarmDismissed => {}
            // School & Learning suite (drawn by `ui/school.rs`).
            ev @ (Event::School(_)
            | Event::Carry(_)
            | Event::PowerCountdown(_)
            | Event::Standby(_)
            | Event::CarDashboard(_)
            | Event::MonitorPicker(_)
            | Event::TripCard(_)
            | Event::Lecture(_)
            | Event::StudyOverview(_)
            | Event::StudyHub(_)) => {
                match &ev {
                    Event::Standby(_) | Event::Carry(_) | Event::Lecture(_) => {
                        self.apply_screen_guard(w)
                    }
                    // The countdown must be seen: POWER held lights a guarded screen.
                    Event::PowerCountdown(Some(_)) => self.guard_wake(w),
                    _ => {}
                }
                self.school_event(w, ev);
            }
            Event::QrDrop {
                id: _,
                text,
                qr_png_path,
            } => {
                if self.backlight.wake(now) {
                    self.sync_screen_off(w);
                }
                self.daily.show_qr_drop(w, &text, &qr_png_path);
            }
            Event::ClipboardHistory(entries) => self.daily.apply_clipboard(w, &entries),
            Event::GuestWifi {
                ssid,
                password,
                qr_png_path,
            } => {
                if self.backlight.wake(now) {
                    self.sync_screen_off(w);
                }
                self.daily
                    .show_guest_wifi(w, &ssid, &password, &qr_png_path);
            }
            Event::InCall(on) => {
                if on && self.backlight.wake(now) {
                    self.sync_screen_off(w);
                }
                self.daily.set_in_call(w, on);
            }
            Event::QuickCard { title, lines } => {
                if self.backlight.wake(now) {
                    self.sync_screen_off(w);
                }
                self.daily.show_quick_card(w, &title, &lines);
            }
            // The progress itself arrives as SunriseProgress too (same value); this adds colour and brightness.
            Event::Sunrise {
                progress,
                brightness,
                rgb,
            } => {
                self.daily.apply_sunrise(w, brightness, rgb);
                self.set_sunrise(w, progress, now);
            }
            // Music library, audio options, offline AI and the privacy lock: ui/tools.rs.
            ev @ (Event::LibraryState(_)
            | Event::AudioRoute { .. }
            | Event::PlaybackSpeed(_)
            | Event::SummaryLanguage { .. }
            | Event::OfflineAi(_)
            | Event::OfflineAnswer { .. }
            | Event::LockState { .. }) => self.tools_event(w, ev),
        }
    }
}

thread_local! {
    static LAST_PHOTO_PATH: RefCell<String> = const { RefCell::new(String::new()) };
}

thread_local! {
    static CURRENT_TOAST_GEN: RefCell<u64> = const { RefCell::new(0) };
    static HUD_GEN: RefCell<u64> = const { RefCell::new(0) };
    static UI_STATE_REF: RefCell<Option<Rc<RefCell<UiState>>>> = const { RefCell::new(None) };
}

fn wire_cmd(
    st: &Rc<RefCell<UiState>>,
    win: &MainWindow,
    bind: impl FnOnce(&MainWindow, Box<dyn Fn()>),
    cmd: Command,
) {
    let st = st.clone();
    let weak = win.as_weak();
    bind(
        win,
        Box::new(move || {
            if let Some(w) = weak.upgrade() {
                st.borrow_mut().emit_ui_cmd(&w, cmd.clone());
            }
        }),
    );
}

fn wire_callbacks(state: &Rc<RefCell<UiState>>, win: &MainWindow) {
    // School & Learning suite (`ui/school.rs`): its callbacks go out as commands through the same touch lock.
    {
        let st = state.clone();
        school::wire(
            win,
            Rc::new(move |w, cmd| {
                if let Ok(mut s) = st.try_borrow_mut() {
                    s.emit_ui_cmd(w, cmd);
                }
            }),
        );
    }
    wire_cmd(state, win, |w, f| w.on_touched(f), Command::Touched);
    wire_cmd(state, win, |w, f| w.on_prev_track(f), Command::MusicPrev);
    wire_cmd(
        state,
        win,
        |w, f| w.on_toggle_play(f),
        Command::MusicTogglePlay,
    );
    wire_cmd(state, win, |w, f| w.on_next_track(f), Command::MusicNext);
    wire_cmd(
        state,
        win,
        |w, f| w.on_recipe_start_timer(f),
        Command::RecipeStartStepTimer,
    );
    wire_cmd(
        state,
        win,
        |w, f| w.on_recipe_speak(f),
        Command::RecipeSpeakStep,
    );
    wire_cmd(
        state,
        win,
        |w, f| w.on_recipe_toggle_units(f),
        Command::RecipeToggleUnits,
    );
    wire_cmd(state, win, |w, f| w.on_recipe_save(f), Command::RecipeSave);
    wire_cmd(
        state,
        win,
        |w, f| w.on_confirm_update(f),
        Command::ConfirmUpdate,
    );
    wire_cmd(
        state,
        win,
        |w, f| w.on_cancel_update(f),
        Command::CancelUpdate,
    );

    {
        let st = state.clone();
        let weak = win.as_weak();
        win.on_photo_action(move |act| {
            let Some(w) = weak.upgrade() else { return };
            let path = LAST_PHOTO_PATH.with(|p| p.borrow().clone());
            w.set_photo_preview_open(false);
            let mut st = st.borrow_mut();
            match act.as_str() {
                "ask" if !path.is_empty() => {
                    st.emit_ui_cmd(
                        &w,
                        Command::AskClaudeVision {
                            path,
                            prompt: "Describe what is in this photo concisely in 1-2 spoken sentences.".into(),
                        },
                    );
                }
                "translate" if !path.is_empty() => {
                    st.emit_ui_cmd(
                        &w,
                        Command::AskClaudeVision {
                            path,
                            prompt: "Read any visible text in this photo and translate it naturally into English.".into(),
                        },
                    );
                }
                // #11 Scan Document from the photo just taken
                "scan" if !path.is_empty() => {
                    st.emit_ui_cmd(&w, Command::ScanDocument { path });
                }
                "flashcards" if !path.is_empty() => {
                    st.emit_ui_cmd(&w, Command::MakeFlashcards { path });
                }
                "save" => {
                    st.show_toast(&w, "Photo saved".into());
                }
                _ => {}
            }
        });
    }

    {
        let st = state.clone();
        let weak = win.as_weak();
        win.on_toggle_night_mode(move || {
            let Some(w) = weak.upgrade() else { return };
            let mut st = st.borrow_mut();
            st.night_mode = !st.night_mode;
            let on = st.night_mode;
            w.set_night_mode(on);
            st.backlight.set_night_mode(on);
            st.apply_player_palette(&w);
            st.emit_ui_cmd(&w, Command::SetNightMode(on));
        });
    }
    {
        let st = state.clone();
        let weak = win.as_weak();
        win.on_expand_player(move || {
            let Some(w) = weak.upgrade() else { return };
            w.set_player_expanded(true);
            st.borrow_mut().emit_ui_cmd(&w, Command::ExpandPlayer);
        });
    }
    {
        let st = state.clone();
        let weak = win.as_weak();
        win.on_minimize_player(move || {
            let Some(w) = weak.upgrade() else { return };
            w.set_player_expanded(false);
            st.borrow_mut().emit_ui_cmd(&w, Command::MinimizePlayer);
        });
    }
    {
        let st = state.clone();
        let weak = win.as_weak();
        win.on_seek_to(move |frac| {
            let Some(w) = weak.upgrade() else { return };
            let mut st = st.borrow_mut();
            if st.backlight.wake(Instant::now()) {
                st.sync_screen_off(&w);
            }
            let frac = frac.clamp(0.0, 1.0);
            if st.dur_s > 0.0 {
                let target_s = frac as f64 * st.dur_s;
                st.pos_s = target_s;
                w.set_track_progress(frac);
                w.set_track_pos_text(format_duration(target_s).into());
                w.set_track_rem_text(format_remaining(target_s, st.dur_s).into());
                st.update_lyrics_ui(&w);
                st.bus.send(Command::Seek(target_s));
            }
        });
    }
    {
        let st = state.clone();
        let weak = win.as_weak();
        win.on_dismiss_ringing(move || {
            let Some(w) = weak.upgrade() else { return };
            let mut st = st.borrow_mut();
            st.backlight.set_ringing(false, Instant::now());
            st.sync_screen_off(&w);
            w.set_ringing_active(false);
            st.bus.send(Command::DismissRinging);
        });
    }
    {
        let st = state.clone();
        let weak = win.as_weak();
        win.on_snooze_ringing(move || {
            let Some(w) = weak.upgrade() else { return };
            let mut st = st.borrow_mut();
            st.backlight.set_ringing(false, Instant::now());
            st.sync_screen_off(&w);
            w.set_ringing_active(false);
            st.bus.send(Command::Snooze);
        });
    }
    {
        let st = state.clone();
        let weak = win.as_weak();
        win.on_recipe_goto(move |idx| {
            let Some(w) = weak.upgrade() else { return };
            let mut st = st.borrow_mut();
            let target = idx.max(0) as usize;
            st.recipe_step = target;
            st.update_recipe_ui(&w);
            st.emit_ui_cmd(&w, Command::RecipeGoto(target));
        });
    }
    {
        let st = state.clone();
        let weak = win.as_weak();
        win.on_recipe_close(move || {
            let Some(w) = weak.upgrade() else { return };
            let mut st = st.borrow_mut();
            st.recipe = None;
            st.recipe_image_url.clear();
            st.recipe_photo_gen = st.recipe_photo_gen.wrapping_add(1);
            w.set_recipe_has_photo(false);
            w.set_recipe_photo(Image::default());
            st.update_recipe_ui(&w);
            st.emit_ui_cmd(&w, Command::RecipeClose);
        });
    }
    {
        let st = state.clone();
        let weak = win.as_weak();
        win.on_recipe_scale(move |factor| {
            let Some(w) = weak.upgrade() else { return };
            st.borrow_mut()
                .emit_ui_cmd(&w, Command::RecipeScale(factor));
        });
    }
    {
        let st = state.clone();
        let weak = win.as_weak();
        win.on_toggle_24h(move || {
            let Some(w) = weak.upgrade() else { return };
            let mut st = st.borrow_mut();
            st.settings.use_24h = !st.settings.use_24h;
            w.set_setting_24h(st.settings.use_24h);
            let _ = config::save_state("ui", &st.settings);
            st.update_clock(&w);
        });
    }
    {
        let st = state.clone();
        let weak = win.as_weak();
        win.on_toggle_auto_night(move || {
            let Some(w) = weak.upgrade() else { return };
            let next = !w.get_setting_auto_night();
            w.set_setting_auto_night(next);
            let st = st.borrow_mut();
            st.bus.emit(Event::Toast(format!(
                "Auto night mode: {}",
                if next { "on" } else { "manual" }
            )));
        });
    }
    {
        let st = state.clone();
        let weak = win.as_weak();
        win.on_toggle_sound_guard(move || {
            let Some(w) = weak.upgrade() else { return };
            let next = !w.get_setting_sound_guard();
            w.set_setting_sound_guard(next);
            st.borrow_mut()
                .emit_ui_cmd(&w, Command::SetSoundGuard(next));
        });
    }
    {
        let st = state.clone();
        let weak = win.as_weak();
        win.on_cycle_display_mode(move || {
            let Some(w) = weak.upgrade() else { return };
            let cur = w.get_setting_display_mode().to_string();
            let (next_mode, label) = match cur.as_str() {
                "Off" => (crate::bus::DisplayMode::TouchWake, "TouchWake"),
                "TouchWake" => (crate::bus::DisplayMode::AlwaysOn, "AlwaysOn"),
                _ => (crate::bus::DisplayMode::Off, "Off"),
            };
            w.set_setting_display_mode(label.into());
            st.borrow_mut()
                .emit_ui_cmd(&w, Command::SetDisplayMode(next_mode));
        });
    }
    {
        let st = state.clone();
        let weak = win.as_weak();
        win.on_toggle_vision(move |key| {
            let Some(w) = weak.upgrade() else { return };
            let mut st = st.borrow_mut();
            if key == "users" {
                // Users need a face photo, so they are added in the web panel.
                st.show_toast(&w, "Add users at http://homepot:8080".into());
            } else {
                // The service saves it and answers with Event::VisionSettings, which updates the chips.
                st.emit_ui_cmd(&w, Command::ToggleVisionSetting(key.to_string()));
            }
        });
    }
    {
        let weak = win.as_weak();
        win.on_cycle_eq_preset(move || {
            let Some(w) = weak.upgrade() else { return };
            let cur = w.get_setting_eq_preset().to_string();
            let (next_eq, label) = match cur.as_str() {
                "Normal" => (crate::voice::tts::EqPreset::Bass, "Bass"),
                "Bass" => (crate::voice::tts::EqPreset::Voice, "Voice"),
                "Voice" => (crate::voice::tts::EqPreset::LateNight, "LateNight"),
                _ => (crate::voice::tts::EqPreset::Normal, "Normal"),
            };
            crate::voice::tts::set_eq_preset(next_eq);
            w.set_setting_eq_preset(label.into());
        });
    }
    wire_pack_callbacks(state, win);
}

/// Callbacks of the Slint `Pack` global (24-feature pack) -> bus commands.
fn wire_pack_callbacks(state: &Rc<RefCell<UiState>>, win: &MainWindow) {
    let pack = win.global::<Pack>();
    // Run `f` with the UI state and the window, if both are still alive and free.
    fn bound<A: 'static>(
        state: &Rc<RefCell<UiState>>,
        win: &MainWindow,
        f: impl Fn(&mut UiState, &MainWindow, A) + 'static,
    ) -> impl Fn(A) + 'static {
        let st = state.clone();
        let weak = win.as_weak();
        move |arg| {
            let Some(w) = weak.upgrade() else { return };
            if let Ok(mut st) = st.try_borrow_mut() {
                f(&mut st, &w, arg);
            }
        }
    }

    let f = bound(state, win, |st, _w, ()| {
        st.pack.borrow_mut().note_activity(Instant::now())
    });
    pack.on_activity(move || f(()));

    let f = bound(
        state,
        win,
        |st, w, (key, value): (SharedString, SharedString)| {
            // Shown at once; the service saves it and confirms with Event::UiPrefs.
            if st.pack.borrow_mut().set_pref_local(w, &key, &value) {
                st.emit_ui_cmd(
                    w,
                    Command::SetUiPref {
                        key: key.into(),
                        value: value.into(),
                    },
                );
            }
        },
    );
    pack.on_set_pref(move |key, value| f((key, value)));

    let f = bound(state, win, |st, w, kind: SharedString| {
        if kind.is_empty() || pack::SLEEP_SOUNDS.contains(&kind.as_str()) {
            let pack = w.global::<Pack>();
            pack.set_sleep_sound(kind.clone());
            // The sleep timer from Settings (0 = until stopped).
            let minutes = pack.get_sleep_minutes().max(0) as u32;
            st.emit_ui_cmd(
                w,
                Command::SleepSound {
                    kind: kind.into(),
                    minutes,
                },
            );
        }
    });
    pack.on_sleep_sound_pick(f);

    let f = bound(state, win, |st, w, on: bool| {
        if !on {
            // Close at once; turning on waits for Event::Mirror, which brings the frame path.
            st.pack.borrow_mut().set_mirror(w, false, String::new());
        }
        st.emit_ui_cmd(w, Command::SetMirror(on));
    });
    pack.on_set_mirror(f);

    let f = bound(state, win, |st, w, ()| {
        w.global::<Pack>().set_nudge_text("".into());
        st.emit_ui_cmd(w, Command::DismissNudge);
    });
    pack.on_dismiss_nudge(move || f(()));

    let f = bound(state, win, |st, w, (on, lang): (bool, SharedString)| {
        let lang = if pack::TUTOR_LANGS.contains(&lang.as_str()) {
            lang.to_string()
        } else {
            pack::TUTOR_LANGS[0].to_string()
        };
        let pack = w.global::<Pack>();
        pack.set_tutor_on(on);
        pack.set_tutor_lang(lang.as_str().into());
        st.emit_ui_cmd(w, Command::SetTutor { on, lang });
    });
    pack.on_set_tutor(move |on, lang| f((on, lang)));

    let f = bound(state, win, |st, w, ()| {
        st.emit_ui_cmd(w, Command::StartDictation)
    });
    pack.on_start_dictation(move || f(()));
    let f = bound(state, win, |st, w, ()| {
        w.global::<Pack>().set_dictation_active(false);
        st.emit_ui_cmd(w, Command::DictationSave);
    });
    pack.on_dictation_save(move || f(()));
    let f = bound(state, win, |st, w, ()| {
        w.global::<Pack>().set_dictation_active(false);
        st.emit_ui_cmd(w, Command::DictationCancel);
    });
    pack.on_dictation_cancel(move || f(()));

    // The alarm service checks the answer and ends the ringing itself (Event::Ringing(None)).
    let f = bound(state, win, |st, w, choice: SharedString| {
        st.emit_ui_cmd(w, Command::AlarmAnswer(choice.into()))
    });
    pack.on_alarm_answer(f);

    let f = bound(state, win, |st, w, (x, y): (f32, f32)| {
        st.pack.borrow_mut().touch_tap(w, x, y);
        st.emit_ui_cmd(
            w,
            Command::TouchTestTap {
                x: x.clamp(0.0, 1.0),
                y: y.clamp(0.0, 1.0),
            },
        );
    });
    pack.on_touch_tap(move |x, y| f((x, y)));
    let f = bound(state, win, |st, w, ()| {
        st.pack.borrow_mut().set_touch_test(w, false);
        st.emit_ui_cmd(w, Command::TouchTestDone);
    });
    pack.on_touch_done(move || f(()));

    // Meeting recorder: the services answer with Event::MeetingState / Event::MeetingDetail.
    let f = bound(state, win, |st, w, ()| {
        st.emit_ui_cmd(w, Command::ToggleMeetingRecording)
    });
    pack.on_meeting_toggle(move || f(()));
    let f = bound(state, win, |st, w, id: SharedString| {
        if !id.is_empty() && st.tools.allow_meeting(w, &id) {
            st.emit_ui_cmd(w, Command::OpenMeetingSummary(id.into()));
        }
    });
    pack.on_meeting_open_summary(f);
    let f = bound(state, win, |st, w, ()| {
        let id = st.pack.borrow_mut().hide_meeting_banner(w);
        if !id.is_empty() && st.tools.allow_meeting(w, &id) {
            st.emit_ui_cmd(w, Command::OpenMeetingSummary(id));
        }
    });
    pack.on_meeting_banner_open(move || f(()));
    let f = bound(state, win, |st, w, ()| {
        st.pack.borrow_mut().hide_meeting_banner(w);
    });
    pack.on_meeting_banner_dismiss(move || f(()));
    let f = bound(state, win, |st, w, index: i32| {
        let added = st.pack.borrow_mut().add_meeting_reminder(index);
        if let Some((id, index)) = added {
            st.emit_ui_cmd(w, Command::MeetingAddReminder { id, index });
        }
    });
    pack.on_meeting_add_reminder(f);

    // Flashcard quiz: the study service answers with a new Event::StudyCard.
    let f = bound(state, win, |st, w, ()| {
        st.emit_ui_cmd(w, Command::StudyReveal)
    });
    pack.on_study_reveal(move || f(()));
    let f = bound(state, win, |st, w, ()| {
        st.emit_ui_cmd(w, Command::StudyNext)
    });
    pack.on_study_next(move || f(()));
    let f = bound(state, win, |st, w, ()| {
        st.emit_ui_cmd(w, Command::StudyClose)
    });
    pack.on_study_close(move || f(()));

    // Daily helpers: login code banner, QR views, clipboard, call sign, quick card.
    let f = bound(state, win, |st, w, ()| {
        if st.daily.flash_extended(w) {
            st.emit_ui_cmd(w, Command::LoginCodeExtend);
        }
    });
    pack.on_login_extend(move || f(()));
    let f = bound(state, win, |st, w, ()| st.daily.clear_login(w));
    pack.on_login_close(move || f(()));
    let f = bound(state, win, |st, w, ()| st.daily.close_qr(w));
    pack.on_qr_close(move || f(()));
    let f = bound(state, win, |st, w, index: i32| {
        if index >= 0 {
            st.emit_ui_cmd(
                w,
                Command::QrFromClipboard {
                    index: index as usize,
                },
            );
        }
    });
    pack.on_clip_qr(f);
    let f = bound(state, win, |st, w, index: i32| {
        if index >= 0 {
            st.emit_ui_cmd(
                w,
                Command::ClipboardSendBack {
                    index: index as usize,
                },
            );
            st.show_toast(w, "Sent to PC".to_string());
        }
    });
    pack.on_clip_send(f);
    let f = bound(state, win, |st, w, ()| {
        st.emit_ui_cmd(w, Command::RecordMeetingFromCall)
    });
    pack.on_call_record(move || f(()));
    let f = bound(state, win, |st, w, ()| {
        st.emit_ui_cmd(w, Command::SetInCall(false))
    });
    pack.on_call_end(move || f(()));
    let f = bound(state, win, |st, w, ()| st.daily.close_quick_card(w));
    pack.on_qcard_close(move || f(()));

    let f = bound(state, win, |st, w, on: bool| {
        st.emit_ui_cmd(w, Command::SetTravelMode(on))
    });
    pack.on_set_travel(move |on| f(on));

    // ---- Top-level slides ----
    let f = bound(state, win, |st, w, index: i32| {
        st.pack.borrow_mut().note_activity(Instant::now());
        st.bus.send(Command::SlideShown(index.max(0) as u32));
        let _ = w;
    });
    pack.on_slide_changed(f);
    let f = bound(state, win, |st, w, ()| {
        st.emit_ui_cmd(w, Command::NotificationsClear)
    });
    pack.on_notes_clear(move || f(()));
    let f = bound(state, win, |st, w, name: SharedString| {
        st.slides.open_sheet = name.to_string();
        st.emit_ui_cmd(w, Command::OpenCheatsheet(name.to_string()));
    });
    pack.on_open_sheet(f);
    let f = bound(state, win, |st, w, id: SharedString| {
        // Behind the privacy lock the tile waits for the PIN.
        if st.tools.allow_deck_tap(w, &id) {
            st.emit_ui_cmd(
                w,
                Command::DeckAction {
                    tile_id: id.to_string(),
                },
            );
        }
    });
    pack.on_deck_tap(f);
    let f = bound(state, win, |st, w, key: SharedString| {
        st.slides.ticker_key(w, &key)
    });
    pack.on_ticker_key(f);
    let f = bound(state, win, |st, w, ()| match st.slides.take_draft(w) {
        Some(t) => st.emit_ui_cmd(w, Command::WatchlistAdd(t)),
        None => st.show_toast(w, "That is not a ticker".into()),
    });
    pack.on_watch_add(move || f(()));
    let f = bound(state, win, |st, w, sym: SharedString| {
        st.emit_ui_cmd(w, Command::WatchlistRemove(sym.to_string()))
    });
    pack.on_watch_remove(f);

    tools::wire(win, tools::state_runner(state));
}

/// Size a desktop window like the device screen (`logical = physical / scale`; the Pi is fullscreen).
fn size_desktop_window(win: &MainWindow, screen: (u32, u32)) {
    if cfg!(feature = "desktop") {
        let logical_w = screen.0 as f32 / pack::scale_for(screen.1);
        win.window()
            .set_size(slint::LogicalSize::new(logical_w, pack::LOGICAL_HEIGHT));
    }
}

pub fn run(bus: Bus, config: Arc<Config>, rt: tokio::runtime::Handle) -> Result<()> {
    // Screen size: env HOMEPOT_SCREEN=WxH, else config [display], else 1280x720. Sets the scale.
    let screen = pack::screen_size(Some(&config));
    let scale = pack::prepare_display_env(screen);
    tracing::info!("screen {}x{} at scale {scale}", screen.0, screen.1);
    let win = MainWindow::new().context("create MainWindow")?;
    size_desktop_window(&win, screen);
    let initial_settings = load_initial_settings(&config);
    let (settings_tx, settings_rx) = watch::channel(initial_settings.clone());

    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .user_agent("dexa-homepot/0.1")
        .build()
        .unwrap_or_else(|_| reqwest::Client::new());

    let backlight_ctrl = backlight::BacklightController::new(initial_settings.brightness);

    let state = Rc::new(RefCell::new(UiState {
        bus: bus.clone(),
        rt: rt.clone(),
        http,
        settings: initial_settings,
        settings_tx,
        night_mode: false,
        sunrise_progress: 0.0,
        backlight: backlight_ctrl,
        track: None,
        cover_url: String::new(),
        cover_gen: 0,
        cover_palette: None,
        lyrics: Vec::new(),
        pos_s: 0.0,
        dur_s: 0.0,
        timers: Vec::new(),
        recipe: None,
        recipe_step: 0,
        recipe_image_url: String::new(),
        recipe_photo_gen: 0,
        toast_gen: 0,
        last_time_str: String::new(),
        last_ampm_str: String::new(),
        last_date_str: String::new(),
        pack: pack::PackState::new(screen),
        slides: slides::SlidesUi::default(),
        daily: daily::DailyUi::default(),
        tools: tools::ToolsUi::default(),
    }));

    UI_STATE_REF.with(|cell| *cell.borrow_mut() = Some(state.clone()));
    pack::PackState::install(&state.borrow().pack, &win);

    {
        let mut st = state.borrow_mut();
        st.apply_settings(&win);
        st.apply_player_palette(&win);
        st.update_clock(&win);
        st.sync_screen_off(&win);
    }

    wire_callbacks(&state, &win);

    // The services sent their saved state before this window listened: read it directly.
    if let Some(svc) = crate::services::state() {
        let mut st = state.borrow_mut();
        st.handle_event(
            &win,
            Event::DisplayMode(svc.settings.snapshot().display_mode),
        );
        st.handle_event(
            &win,
            crate::services::vision::settings_event(&svc.vision.snapshot()),
        );
    }
    // Show the wallpaper chosen in the web panel, if there is one.
    {
        let wallpaper = config::data_dir().join("wallpaper.jpg");
        if wallpaper.is_file() {
            state.borrow().start_wallpaper_load(&win, wallpaper, false);
        }
    }

    // 500ms tick for wall clock, countdown timers, and TouchWake inactivity sleep
    let tick_timer = slint::Timer::default();
    {
        let st = state.clone();
        let weak = win.as_weak();
        tick_timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(500),
            move || {
                let Some(w) = weak.upgrade() else { return };
                let mut st = st.borrow_mut();
                st.update_clock(&w);
                st.daily.tick(&w, daily::now_ms());
                st.tools_tick(&w);
                if !st.timers.is_empty() {
                    st.update_timers_ui(&w);
                }
                let now = Instant::now();
                // Full-screen modes the user is looking at keep a TouchWake screen awake.
                let pack_ui = w.global::<Pack>();
                let keep_awake = pack_ui.get_mirror_on()
                || pack_ui.get_dictation_active()
                || pack_ui.get_wifi_active()
                || pack_ui.get_touch_test()
                // The listen-in badge must always be seen.
                || pack_ui.get_listen_in();
                if keep_awake && st.backlight.wake(now) {
                    st.sync_screen_off(&w);
                }
                // Battery saver: brightness range and the short screen sleep (the refresh rate stays 60 Hz).
                if st.backlight.set_plan(
                    crate::services::power_save::brightness_range(),
                    crate::services::power_save::screen_sleep_secs(),
                    now,
                ) {
                    st.sync_screen_off(&w);
                }
                if st.backlight.tick(now) {
                    st.sync_screen_off(&w);
                }
                // School Carry Mode / standby with the screen off: nothing to draw, nothing to do.
                if crate::services::power_save::render_suspended() && st.backlight.is_screen_off() {
                    return;
                }
                st.pack.borrow_mut().tick_slideshow(&w, now);
                // The PC link reports every few seconds; silence for 30 s means it is gone.
                st.slides.check_stale(&w, Local::now(), 30);
            },
        );
    }

    // Weather poller
    weather::spawn(&rt, settings_rx, win.as_weak());

    // Event bus listener
    {
        let mut rx = bus.subscribe();
        let weak = win.as_weak();
        rt.spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(ev) => {
                        let weak2 = weak.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            let Some(w) = weak2.upgrade() else { return };
                            UI_STATE_REF.with(|cell| {
                                if let Some(rc) = cell.borrow().as_ref() {
                                    rc.borrow_mut().handle_event(&w, ev);
                                }
                            });
                        });
                    }
                    Err(broadcast::error::RecvError::Lagged(n)) => {
                        tracing::warn!("UI event bus lagged by {n} events");
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        });
    }

    // Command bus listener (handles Command::Quit and external Command::Touched)
    {
        let mut rx = bus.subscribe_commands();
        let weak = win.as_weak();
        rt.spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(Command::Quit) => {
                        let _ = slint::invoke_from_event_loop(|| {
                            let _ = slint::quit_event_loop();
                        });
                        break;
                    }
                    Ok(Command::KnobScroll(steps)) => {
                        let weak2 = weak.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            let Some(w) = weak2.upgrade() else { return };
                            let pack = w.global::<Pack>();
                            pack.set_knob_scroll_delta(steps);
                            pack.set_knob_scroll_seq(pack.get_knob_scroll_seq().wrapping_add(1));
                        });
                    }
                    // The knob while the alarm time editor is open (knob.rs routes it here).
                    Ok(cmd @ (Command::TimeDialTurn(_) | Command::TimeDialPress)) => {
                        let weak2 = weak.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            let Some(w) = weak2.upgrade() else { return };
                            UI_STATE_REF.with(|cell| {
                                let Some(rc) = cell.borrow().as_ref().cloned() else {
                                    return;
                                };
                                let Ok(mut st) = rc.try_borrow_mut() else {
                                    return;
                                };
                                let out = match cmd {
                                    Command::TimeDialTurn(n) => st.tools.al_dial(&w, n),
                                    _ => st.tools.al_dial_press(&w),
                                };
                                st.finish_tools(&w, out);
                            });
                        });
                    }
                    Ok(Command::KnobWake) => {
                        let weak2 = weak.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            let Some(w) = weak2.upgrade() else { return };
                            UI_STATE_REF.with(|cell| {
                                if let Some(rc) = cell.borrow().as_ref() {
                                    rc.borrow_mut().guard_wake(&w);
                                }
                                // School Carry Mode: the knob wakes straight into the Study Hub front page.
                                school::knob_woke(&w);
                            });
                        });
                    }
                    Ok(Command::Touched) => {
                        let weak2 = weak.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            let Some(w) = weak2.upgrade() else { return };
                            UI_STATE_REF.with(|cell| {
                                if let Some(rc) = cell.borrow().as_ref() {
                                    let mut st = rc.borrow_mut();
                                    if st.backlight.wake(Instant::now()) {
                                        st.sync_screen_off(&w);
                                    }
                                }
                            });
                        });
                    }
                    Ok(_) => {}
                    Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        });
    }

    // Both bus listeners are subscribed: ask the services to send their current state again.
    bus.send(Command::UiReady);

    win.show().context("show MainWindow")?;
    slint::run_event_loop().context("run Slint event loop")?;
    UI_STATE_REF.with(|cell| *cell.borrow_mut() = None);
    pack::PackState::uninstall();
    Ok(())
}

// === Offscreen Software Screenshot Renderer ===

type Job = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct OffscreenQueue {
    jobs: VecDeque<Job>,
    quit: bool,
}

#[derive(Clone, Default)]
struct OffscreenShared(Arc<(Mutex<OffscreenQueue>, Condvar)>);

struct OffscreenProxy(OffscreenShared);

impl EventLoopProxy for OffscreenProxy {
    fn quit_event_loop(&self) -> std::result::Result<(), EventLoopError> {
        let (m, c) = &*self.0 .0;
        m.lock().unwrap().quit = true;
        c.notify_all();
        Ok(())
    }

    fn invoke_from_event_loop(&self, event: Job) -> std::result::Result<(), EventLoopError> {
        let (m, c) = &*self.0 .0;
        m.lock().unwrap().jobs.push_back(event);
        c.notify_all();
        Ok(())
    }
}

struct OffscreenPlatform {
    window: Rc<MinimalSoftwareWindow>,
    shared: OffscreenShared,
    start: Instant,
}

impl Platform for OffscreenPlatform {
    fn create_window_adapter(&self) -> std::result::Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.window.clone())
    }

    fn duration_since_start(&self) -> Duration {
        self.start.elapsed()
    }

    fn new_event_loop_proxy(&self) -> Option<Box<dyn EventLoopProxy>> {
        Some(Box::new(OffscreenProxy(self.shared.clone())))
    }

    fn run_event_loop(&self) -> std::result::Result<(), PlatformError> {
        let (m, c) = &*self.shared.0;
        loop {
            slint::platform::update_timers_and_animations();
            let jobs: Vec<Job> = {
                let mut q = m.lock().unwrap();
                if q.quit {
                    q.quit = false;
                    return Ok(());
                }
                q.jobs.drain(..).collect()
            };
            for j in jobs {
                j();
            }
            let q = m.lock().unwrap();
            if q.jobs.is_empty() && !q.quit {
                let _ = c.wait_timeout(q, Duration::from_millis(50)).unwrap();
            }
        }
    }
}

static OFFSCREEN_INSTALLED: OnceLock<()> = OnceLock::new();
thread_local! {
    static OFFSCREEN_WINDOW: RefCell<Option<Rc<MinimalSoftwareWindow>>> = const { RefCell::new(None) };
}

/// Give the offscreen window a physical size of `w`x`h` at the scale that makes it 320 logical px tall.
fn set_offscreen_size(window: &MinimalSoftwareWindow, w: u32, h: u32) {
    window.dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged {
        scale_factor: pack::scale_for(h),
    });
    window.set_size(slint::PhysicalSize::new(w, h));
}

fn ensure_offscreen_platform(w: u32, h: u32) -> Rc<MinimalSoftwareWindow> {
    if let Some(existing) = OFFSCREEN_WINDOW.with(|x| x.borrow().clone()) {
        set_offscreen_size(&existing, w, h);
        return existing;
    }
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    set_offscreen_size(&window, w, h);
    OFFSCREEN_WINDOW.with(|x| *x.borrow_mut() = Some(window.clone()));
    if OFFSCREEN_INSTALLED.get().is_none() {
        let _ = slint::platform::set_platform(Box::new(OffscreenPlatform {
            window: window.clone(),
            shared: OffscreenShared::default(),
            start: Instant::now(),
        }));
        let _ = OFFSCREEN_INSTALLED.set(());
    }
    window
}

fn render_to_png(window: &MinimalSoftwareWindow, path: &Path) -> Result<()> {
    let size = window.size();
    let (w, h) = (size.width as usize, size.height as usize);
    let mut buf = vec![PremultipliedRgbaColor::default(); w * h];
    window.request_redraw();
    window.draw_if_needed(|renderer| {
        renderer.render(&mut buf, w);
    });
    let mut rgba = Vec::with_capacity(w * h * 4);
    for p in buf {
        let a = p.alpha.max(1) as u32;
        let un = |c: u8| ((c as u32 * 255 + a / 2) / a).min(255) as u8;
        rgba.extend_from_slice(&[un(p.red), un(p.green), un(p.blue), 255]);
    }
    image::save_buffer(
        path,
        &rgba,
        w as u32,
        h as u32,
        image::ExtendedColorType::Rgba8,
    )
    .with_context(|| format!("save screenshot {}", path.display()))
}

/// Generate a rich synthetic sunset/indigo vinyl cover image in memory (112x112).
fn synthetic_cover_bytes() -> Vec<u8> {
    let mut img = image::RgbaImage::new(224, 224);
    let (cx, cy) = (112.0f32, 112.0f32);
    for y in 0..224u32 {
        for x in 0..224u32 {
            let fx = x as f32;
            let fy = y as f32;
            let t = fy / 224.0;
            // Rich deep indigo-violet to warm coral sunset gradient
            let mut r =
                (28.0 + 185.0 * (1.0 - t).powf(1.4) + 30.0 * (fx / 224.0)).clamp(0.0, 255.0);
            let mut g = (18.0 + 75.0 * (1.0 - (t - 0.35).abs() * 2.0).max(0.0)).clamp(0.0, 255.0);
            let mut b = (78.0 + 140.0 * t.powf(0.8) + 20.0 * (1.0 - fx / 224.0)).clamp(0.0, 255.0);

            // Stylized glowing sunset disc / vinyl silhouette
            let dist = ((fx - cx).powi(2) + (fy - (cy - 18.0)).powi(2)).sqrt();
            if dist < 56.0 {
                let disc_t = (fy - (cy - 74.0)) / 112.0;
                // Horizontal retro sun stripes on lower half
                let stripe = fy > cy - 12.0 && ((y / 6) % 2 == 0);
                if !stripe {
                    r = (255.0 - 20.0 * disc_t).clamp(0.0, 255.0);
                    g = (175.0 - 105.0 * disc_t).clamp(0.0, 255.0);
                    b = (92.0 - 40.0 * disc_t).clamp(0.0, 255.0);
                }
            }
            // Subtle vinyl groove ring
            if (dist - 82.0).abs() < 1.5 {
                r = (r + 35.0).min(255.0);
                g = (g + 25.0).min(255.0);
                b = (b + 45.0).min(255.0);
            }
            img.put_pixel(x, y, image::Rgba([r as u8, g as u8, b as u8, 255]));
        }
    }
    let mut png = Vec::new();
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .expect("encode synthetic cover");
    png
}

/// Generate a warm culinary dish photo in memory for screenshot rendering & tests.
fn synthetic_dish_photo_bytes() -> Vec<u8> {
    let mut img = image::RgbaImage::new(440, 260);
    for y in 0..260u32 {
        for x in 0..440u32 {
            let fx = x as f32 - 220.0;
            let fy = y as f32 - 130.0;
            let dist = (fx * fx + fy * fy).sqrt();
            let mut r = 42.0f32;
            let mut g = 36.0f32;
            let mut b = 30.0f32;
            if dist < 104.0 {
                // Warm ceramic plate
                r = 228.0 - dist * 0.25;
                g = 222.0 - dist * 0.25;
                b = 212.0 - dist * 0.28;
            }
            if fx.abs() < 64.0 && fy.abs() < 34.0 {
                // Seared salmon fillet + golden butter sheen
                let t = (fx + 64.0) / 128.0;
                r = (232.0 - 25.0 * t).clamp(0.0, 255.0);
                g = (122.0 + 35.0 * (1.0 - (fy / 34.0).abs())).clamp(0.0, 255.0);
                b = (72.0 + 18.0 * t).clamp(0.0, 255.0);
                if ((x + y * 2) % 23) < 3 {
                    // Fresh thyme herb flecks
                    r = 62.0;
                    g = 112.0;
                    b = 58.0;
                }
            }
            img.put_pixel(x, y, image::Rgba([r as u8, g as u8, b as u8, 255]));
        }
    }
    let mut png = Vec::new();
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .expect("encode synthetic dish photo");
    png
}

fn reset_window_defaults(w: &MainWindow) {
    w.set_clock_time("09:42".into());
    w.set_clock_ampm("".into());
    w.set_clock_date("Monday, Dec 7".into());
    w.set_night_mode(false);
    w.set_wallpaper_dim(0.45);
    w.set_screen_off(false);
    w.set_sunrise_progress(0.0);

    w.set_weather_temp("14°C".into());
    w.set_weather_cond("Partly cloudy".into());
    w.set_weather_hilo("H 16° · L 8°".into());
    w.set_weather_city("Prague".into());
    w.set_weather_icon(2);
    w.set_morning_badge("".into());

    w.set_muted(false);
    w.set_offline(false);
    w.set_bt_device("".into());

    w.set_has_track(false);
    w.set_player_expanded(false);
    w.set_playing(false);
    w.set_track_title("".into());
    w.set_track_artist("".into());
    w.set_track_album("".into());
    w.set_has_cover_image(false);
    w.set_cover_image(Image::default());
    w.set_mini_cover_image(Image::default());
    w.set_track_progress(0.0);
    w.set_track_pos_text("0:00".into());
    w.set_track_rem_text("-0:00".into());
    w.set_track_dur_text("0:00".into());

    let def_pal = palette::build_player_palette(None, false);
    w.set_player_bg(def_pal.bg.to_slint());
    w.set_player_surface(def_pal.surface.to_slint());
    w.set_player_accent(def_pal.accent.to_slint());
    w.set_player_text(def_pal.text.to_slint());
    w.set_player_muted_text(def_pal.muted_text.to_slint());

    w.set_has_lyrics(false);
    w.set_show_lyrics(false);
    w.set_lyric_prev("".into());
    w.set_lyric_curr("".into());
    w.set_lyric_next("".into());

    w.set_timers_count(0);
    w.set_timer_label("".into());
    w.set_timer_remaining("00:00".into());
    w.set_timer_long(false);
    w.set_timer_progress(0.0);
    w.set_second_timer_label("".into());
    w.set_second_timer_remaining("".into());

    w.set_ringing_active(false);
    w.set_ringing_kind("ALARM".into());
    w.set_ringing_label("".into());
    w.set_ringing_music(false);

    w.set_recipe_visible(false);
    w.set_recipe_title("".into());
    w.set_recipe_servings("".into());
    w.set_recipe_total_time("".into());
    w.set_recipe_step(0);
    w.set_recipe_total_steps(1);
    w.set_recipe_step_text("".into());
    w.set_recipe_step_timer("".into());
    w.set_recipe_active_timer("".into());
    w.set_recipe_ingredients(ModelRc::default());
    w.set_recipe_has_photo(false);
    w.set_recipe_photo(Image::default());
    w.set_recipe_photo_open(false);
    w.set_recipe_ingredients_open(false);
    w.set_recipe_scale_factor(1.0);
    w.set_recipe_saved(false);

    w.set_voice_state(0);
    w.set_voice_heard_text("".into());
    w.set_voice_answer_text("".into());

    w.set_caption_visible(false);
    w.set_caption_original("".into());
    w.set_caption_translated("".into());

    w.set_toast_visible(false);
    w.set_toast_text("".into());
    w.set_settings_open(false);
    w.set_simulator_mode(false);
    w.set_setting_24h(true);
    w.set_setting_auto_night(false);
    w.set_setting_sound_guard(false);
    w.set_setting_display_mode("TouchWake".into());
    w.set_setting_eq_preset("Normal".into());
    w.set_settings_tab(0);
    w.set_vision_enabled(true);
    w.set_vision_owner_only(false);
    w.set_vision_greet(true);
    w.set_vision_auto_dim(true);
    w.set_vision_away(false);
    w.set_vision_users_count(0);
    w.set_photo_preview_open(false);
    w.set_photo_preview_has_image(false);
    w.set_update_modal_open(false);
    reset_pack_defaults(w);
}

/// Defaults of the 24-feature pack views (everything hidden, default preferences).
fn reset_pack_defaults(w: &MainWindow) {
    {
        let p = w.global::<Pack>();
        p.set_next_alarm("".into());
        p.set_dnd(false);
        p.set_bedtime(false);
        p.set_sleep_minutes(0);
    }
    let p = w.global::<Pack>();
    pack::apply_prefs(w, &UiPrefs::default());
    p.set_home_page(0);
    p.set_clock_h(9);
    p.set_clock_m(42);
    p.set_clock_s(0);
    pack::apply_power(w, &PowerInfo::default());
    p.set_stats_system(ModelRc::default());
    pack::apply_agenda(w, &[], &[]);
    weather::apply_forecast(w, &[]);
    p.set_mirror_on(false);
    p.set_mirror_has_frame(false);
    p.set_wifi_active(false);
    p.set_wifi_has_qr(false);
    p.set_sleep_sound("".into());
    p.set_slideshow_active(false);
    p.set_slide_front_b(false);
    p.set_nudge_text("".into());
    p.set_tutor_on(false);
    p.set_tutor_lang("English".into());
    p.set_caption_tutor(false);
    p.set_caption_correction("".into());
    p.set_dictation_active(false);
    p.set_dictation_text("".into());
    pack::apply_challenge(w, None);
    p.set_touch_test(false);
    p.set_touch_step(0);
    p.set_touch_marks(ModelRc::default());
    p.set_touch_last("".into());
    pack::apply_meeting_state(w, false, false, 0);
    p.set_meeting_banner(false);
    p.set_meeting_banner_title("".into());
    p.set_meetings(ModelRc::default());
    p.set_meeting_open(false);
    p.set_meeting_tab(0);
    p.set_meeting_actions(ModelRc::default());
    pack::apply_packages(w, &[]);
    p.set_trips(ModelRc::default());
    pack::apply_study(w, None);
    p.set_login_active(false);
    p.set_login_extended(false);
    p.set_qr_open(false);
    p.set_qr_wifi(false);
    p.set_qr_has_image(false);
    p.set_qr_loading(false);
    p.set_clip_open(false);
    p.set_clip_items(ModelRc::default());
    p.set_in_call(false);
    p.set_qcard_open(false);
    p.set_sunrise_color(slint::Color::from_rgb_u8(0xff, 0xbe, 0x55));
    p.set_sunrise_brightness(1.0);
    p.set_listen_in(false);
    p.set_chat_open(false);
    p.set_chat(ModelRc::default());
    p.set_slide(slides::SLIDE_HOME);
}

// === Fake data for the simulator and the screenshots ===

fn demo_power() -> PowerInfo {
    PowerInfo {
        available: true,
        percent: 82.0,
        voltage: 7.92,
        current_a: 0.93,
        watts: 7.4,
        charging: false,
        runtime_min: Some(192),
        cycles: 41,
    }
}

fn demo_stats() -> SystemStats {
    SystemStats {
        cpu_temp_c: 48.5,
        load_1m: 0.42,
        rss_mb: 86.0,
        wifi_pct: 72,
        disk_free_mb: 11_469,
        uptime_s: 187_260,
        ip: "192.168.1.42".into(),
    }
}

fn demo_agenda() -> (Vec<AgendaItem>, Vec<String>) {
    let ev = |time: &str, title: &str| AgendaItem {
        time: time.into(),
        title: title.into(),
    };
    (
        vec![
            ev("09:30", "Stand-up call"),
            ev("12:00", "Lunch with Marta"),
            ev("15:15", "Dentist check-up"),
            ev("All day", "Anna's birthday"),
        ],
        vec![
            "Water the plants".into(),
            "Send the invoice".into(),
            "Book train tickets to Brno".into(),
        ],
    )
}

fn demo_forecast() -> Vec<weather::ForecastEntry> {
    [
        ("Today", 2, "16°", "8°"),
        ("Tue", 5, "13°", "7°"),
        ("Wed", 3, "12°", "5°"),
        ("Thu", 0, "15°", "4°"),
        ("Fri", 7, "17°", "9°"),
    ]
    .into_iter()
    .map(|(day, icon_kind, hi, lo)| weather::ForecastEntry {
        day: day.into(),
        icon_kind,
        hi_text: hi.into(),
        lo_text: lo.into(),
    })
    .collect()
}

const DEMO_QR_LINK: &str = "https://example.com/docs/getting-started?ref=homepot&utm=qr";

fn demo_clipboard() -> Vec<String> {
    [
        "https://github.com/slint-ui/slint/releases/tag/v1.18.0",
        "cargo test -p homepot -- --nocapture",
        "Meeting moved to Thursday 14:30, room B2",
        "192.168.1.42",
        "SELECT id, title FROM meetings ORDER BY date DESC LIMIT 20;",
        "https://doc.rust-lang.org/std/collections/struct.VecDeque.html",
        "Call the dentist about the appointment next week",
        "ssh daniel@homepot.local",
        "Invoice 2026-118, due 15 January",
        "Flight LH1234 Prague - Frankfurt 07:45",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

fn demo_quick_card_lines() -> Vec<String> {
    [
        "5 miles = 8.05 km",
        "1 km = 0.621 miles",
        "10 km = 6.21 miles",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

fn demo_chat() -> Vec<(&'static str, bool)> {
    vec![
        ("Are you free for a quick call at 3?", false),
        ("Yes, give me five minutes", true),
        ("Sent the slides to your mail. The second chart is the one the client asked about, check the legend before the meeting.", false),
    ]
}

/// QR drop with the synthetic QR picture (no PNG file in the simulator).
fn show_demo_qr_drop(w: &MainWindow, d: &mut daily::DailyUi, text: &str) {
    d.show_qr_drop(w, text, "");
    let p = w.global::<Pack>();
    p.set_qr_image(synthetic_qr_image());
    p.set_qr_has_image(true);
}

fn demo_meetings() -> Vec<MeetingBrief> {
    let brief = |id: &str, title: &str, date: &str, duration_s: u64| MeetingBrief {
        id: id.into(),
        title: title.into(),
        date: date.into(),
        duration_s,
    };
    vec![
        brief(
            "m-0412",
            "Kitchen renovation kickoff with the contractor and the architect",
            "2026-12-08 14:03",
            2532,
        ),
        brief("m-0411", "Weekly planning", "2026-12-07 09:30", 1105),
        brief("m-0410", "Cabin trip budget", "2026-12-04 18:45", 4380),
        brief("m-0409", "Call with Marta", "2026-12-02 11:10", 48),
        brief(
            "m-0408",
            "School board parents evening",
            "2026-11-27 19:00",
            5460,
        ),
    ]
}

/// A saved summary for the simulator and the screenshots (`id` picks the title from `demo_meetings`).
fn demo_meeting_detail(id: &str) -> MeetingDetail {
    let brief = demo_meetings()
        .into_iter()
        .find(|m| m.id == id)
        .unwrap_or_else(|| demo_meetings().remove(0));
    let lines = |items: &[&str]| items.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    MeetingDetail {
        id: brief.id,
        title: brief.title,
        date: brief.date,
        duration_s: brief.duration_s,
        key_points: lines(&[
            "The old cabinets come out in the first week of January; the new ones arrive around the 20th.",
            "The quote went up by 8 % because the wall behind the sink needs new plumbing and a moisture barrier.",
            "Oak worktop instead of laminate, if the sample looks right in daylight.",
        ]),
        decisions: lines(&[
            "Go ahead with the induction hob and keep the existing oven.",
            "Work starts on Monday, January 4, and the kitchen stays usable on weekends.",
        ]),
        action_items: lines(&[
            "Send the signed quote and the deposit to the contractor by Friday.",
            "Pick up the worktop samples.",
            "Ask the architect for the revised lighting plan, including the under-cabinet strips and the two pendant lamps over the island.",
        ]),
        transcript: "Speaker 1: Thanks for coming by. Shall we start with the schedule, since that decides everything else?\n\
                     Speaker 2: Sure. We can take the old cabinets out in the first week of January. The new ones are promised for around the twentieth.\n\
                     Speaker 3: That leaves two weeks for the plumbing and the wall, which is tight but realistic.\n\
                     Speaker 1: About the wall: is the moisture barrier really necessary?\n\
                     Speaker 2: Behind the sink, yes. That is also why the quote went up by eight percent.\n\
                     Speaker 3: I would rather spend it now than open the wall again in three years.\n\
                     Speaker 1: Agreed. And the worktop? We liked the oak, but I want to see the sample in daylight first.\n\
                     Speaker 2: I will leave two samples with you today. Decide by Friday and I can still order in time."
            .into(),
    }
}

fn demo_wifi() -> WifiSetupInfo {
    WifiSetupInfo {
        active: true,
        ssid: "Homepot-Setup".into(),
        password: "pine-cabin-42".into(),
        url: "http://192.168.4.1:8080".into(),
        qr_path: String::new(),
    }
}

fn demo_challenge(face_progress: f32) -> AlarmChallenge {
    AlarmChallenge {
        question: "17 + 26 = ?".into(),
        choices: vec!["41".into(), "43".into(), "33".into(), "53".into()],
        face_progress,
    }
}

/// Fake data for the home cards (power, system stats, agenda, forecast).
fn apply_demo_home_data(w: &MainWindow) {
    pack::apply_power(w, &demo_power());
    pack::apply_system_stats(w, &demo_stats());
    let (events, tasks) = demo_agenda();
    pack::apply_agenda(w, &events, &tasks);
    weather::apply_forecast(w, &demo_forecast());
    pack::apply_packages(w, &demo_packages());
    pack::apply_trips(w, &demo_trips(), Local::now());
}

fn demo_packages() -> Vec<PackageItem> {
    let item = |id: u64, carrier: &str, label: &str, status: PackageStatus| PackageItem {
        id,
        carrier: carrier.into(),
        tracking: format!("DEMO{id}"),
        label: label.into(),
        status,
        source: "manual".into(),
        updated: Local::now(),
        note: String::new(),
    };
    vec![
        item(1, "DHL", "Raspberry Pi 5", PackageStatus::OutForDelivery),
        item(
            2,
            "Correos",
            "USB-C hub with a very long product name",
            PackageStatus::Exception,
        ),
        item(3, "AliExpress", "LED strip", PackageStatus::InTransit),
        item(4, "Amazon", "Coffee grinder", PackageStatus::Delivered),
        item(5, "NKON", "18650 cells", PackageStatus::Shipped),
    ]
}

fn demo_trips() -> Vec<TripItem> {
    let now = Local::now();
    let trip = |id: u64,
                kind: &str,
                code: &str,
                title: &str,
                o: &str,
                d: &str,
                in_h: i64,
                term: &str,
                gate: &str,
                plat: &str,
                delay: i32,
                status: &str| TripItem {
        id,
        kind: kind.into(),
        code: code.into(),
        title: title.into(),
        origin: o.into(),
        destination: d.into(),
        depart: now + chrono::Duration::hours(in_h),
        terminal: term.into(),
        gate: gate.into(),
        platform: plat.into(),
        delay_min: delay,
        status: status.into(),
        leave_by: now + chrono::Duration::minutes(in_h * 60 - 95),
        source: "manual".into(),
    };
    vec![
        trip(
            1,
            "flight",
            "FR1234",
            "Ryanair FR1234",
            "Madrid",
            "Dublin",
            3,
            "2",
            "B14",
            "",
            25,
            "Delayed 25 min",
        ),
        trip(
            2, "train", "ICE 592", "ICE 592", "Berlin", "Munich", 30, "", "", "7", 0, "On time",
        ),
        trip(
            3,
            "trip",
            "",
            "Weekend in Lisbon",
            "",
            "Lisbon",
            60,
            "",
            "",
            "",
            0,
            "On time",
        ),
    ]
}

/// Cards of the simulator's flashcard quiz.
fn demo_study_cards() -> Vec<StudyCardView> {
    let card = |q: &str, a: &str, n: u32| StudyCardView {
        deck: "Biology: Cells".into(),
        question: q.into(),
        answer: a.into(),
        position: n,
        total: 3,
        ..Default::default()
    };
    vec![
        card(
            "Which organelle produces most of the cell's ATP?",
            "The mitochondrion",
            1,
        ),
        card(
            "What does the cell membrane control?",
            "What enters and leaves the cell",
            2,
        ),
        card(
            "Where does photosynthesis take place?",
            "In the chloroplasts",
            3,
        ),
    ]
}

/// A QR-looking picture (random modules + the three finder squares). It is only a stand-in for
/// the real Wi-Fi QR file and does not scan.
fn synthetic_qr_image() -> Image {
    const N: u32 = 29;
    let mut img = image::RgbaImage::from_pixel(N, N, image::Rgba([255, 255, 255, 255]));
    let mut seed = 0x2545_f491u32;
    for y in 0..N {
        for x in 0..N {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            if seed % 100 < 47 {
                img.put_pixel(x, y, image::Rgba([16, 20, 14, 255]));
            }
        }
    }
    for (ox, oy) in [(0u32, 0u32), (N - 7, 0), (0, N - 7)] {
        for y in 0..8u32 {
            for x in 0..8u32 {
                let (px, py) = (ox + x, oy + y);
                if px >= N || py >= N {
                    continue;
                }
                let (dx, dy) = (x as i32 - 3, y as i32 - 3);
                let ring = dx.abs().max(dy.abs());
                let dark = x < 7 && y < 7 && (ring == 3 || ring <= 1);
                img.put_pixel(
                    px,
                    py,
                    if dark {
                        image::Rgba([16, 20, 14, 255])
                    } else {
                        image::Rgba([255, 255, 255, 255])
                    },
                );
            }
        }
        // Quiet separator on the inner sides of each finder square.
        let (sx, sy) = (
            if ox == 0 { 7 } else { ox - 1 },
            if oy == 0 { 7 } else { oy - 1 },
        );
        for i in 0..8u32 {
            let (ax, ay) = (sx, if oy == 0 { i } else { oy - 1 + i });
            let (bx, by) = (if ox == 0 { i } else { ox - 1 + i }, sy);
            for (qx, qy) in [(ax, ay), (bx, by)] {
                if qx < N && qy < N {
                    img.put_pixel(qx, qy, image::Rgba([255, 255, 255, 255]));
                }
            }
        }
    }
    Image::from_rgba8(SharedPixelBuffer::clone_from_slice(img.as_raw(), N, N))
}

/// Bundled wallpapers double as demo photos for the photo frame and the mirror.
fn demo_photo_paths() -> Vec<String> {
    pack::list_photos(&Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/wallpapers"))
}

/// Interactive standalone UI simulator with zero APIs, mic, or network dependencies.
pub fn run_simulator() -> Result<()> {
    // Same screen rules as the device: HOMEPOT_SCREEN=WxH (default 1280x720).
    let screen = pack::screen_size(None);
    let sim_scale = pack::prepare_display_env(screen);

    struct SimTrack {
        title: &'static str,
        artist: &'static str,
        album: &'static str,
        dur_s: f64,
        cover_buf: SharedPixelBuffer<Rgba8Pixel>,
        mini_buf: SharedPixelBuffer<Rgba8Pixel>,
        pal: palette::CoverPalette,
        lyrics: Vec<LyricLine>,
    }

    struct SimState {
        use_24h: bool,
        night_mode: bool,
        playing: bool,
        track_idx: usize,
        pos_s: f64,
        tracks: Vec<SimTrack>,
        recipe_step: usize,
        recipe_scale: f32,
        timer_secs: Option<u64>,
        timer_total: u64,
        second_timer_secs: Option<u64>,
        toast_gen: u64,
        dictation_words: usize,
        sunrise: Option<f32>,
        face_progress: f32,
        /// Seconds of the fake meeting recording (None = not recording).
        meeting_secs: Option<u64>,
    }

    let make_track = |title, artist, album, dur_s, c_bytes: Vec<u8>, lyrics| -> Result<SimTrack> {
        let (cover_buf, mini_buf, pal) = decode_cover_pair(&c_bytes).context("decode sim cover")?;
        Ok(SimTrack {
            title,
            artist,
            album,
            dur_s,
            cover_buf,
            mini_buf,
            pal,
            lyrics,
        })
    };

    let forest_cover = {
        let mut img = image::RgbaImage::new(160, 160);
        for y in 0..160u32 {
            for x in 0..160u32 {
                let t = y as f32 / 160.0;
                let r = (22.0 + 48.0 * (1.0 - t) + 18.0 * (x as f32 / 160.0)) as u8;
                let g = (74.0 + 95.0 * (1.0 - t * 0.7)) as u8;
                let b = (58.0 + 52.0 * t) as u8;
                img.put_pixel(x, y, image::Rgba([r, g, b, 255]));
            }
        }
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)?;
        png
    };
    let amber_cover = {
        let mut img = image::RgbaImage::new(160, 160);
        for y in 0..160u32 {
            for x in 0..160u32 {
                let fx = (x as f32 - 80.0) / 80.0;
                let fy = (y as f32 - 80.0) / 80.0;
                let d = (fx * fx + fy * fy).sqrt().min(1.0);
                let r = (232.0 - 120.0 * d) as u8;
                let g = (142.0 - 88.0 * d) as u8;
                let b = (54.0 - 25.0 * d) as u8;
                img.put_pixel(x, y, image::Rgba([r, g, b, 255]));
            }
        }
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)?;
        png
    };

    let tracks = vec![
        make_track(
            "Midnight City",
            "M83",
            "Hurry Up, We're Dreaming",
            243.0,
            synthetic_cover_bytes(),
            vec![
                LyricLine {
                    t_s: 0.0,
                    text: "Waiting in a car".into(),
                },
                LyricLine {
                    t_s: 90.0,
                    text: "Waiting for a ride in the dark".into(),
                },
                LyricLine {
                    t_s: 98.0,
                    text: "The night city grows".into(),
                },
                LyricLine {
                    t_s: 106.0,
                    text: "Look and see her eyes, they glow".into(),
                },
            ],
        )?,
        make_track(
            "Pine Cabin Dawn",
            "Nils Frahm",
            "Forest Sessions",
            198.0,
            forest_cover,
            vec![
                LyricLine {
                    t_s: 0.0,
                    text: "Mist over the pines".into(),
                },
                LyricLine {
                    t_s: 30.0,
                    text: "Quiet wooden walls in the morning light".into(),
                },
                LyricLine {
                    t_s: 60.0,
                    text: "Warm embers fading slow".into(),
                },
            ],
        )?,
        make_track(
            "Amber Echoes",
            "Bonobo",
            "Fragments",
            215.0,
            amber_cover,
            Vec::new(),
        )?,
    ];

    let win = MainWindow::new().context("create MainWindow for simulator")?;
    // The window is exactly the device screen: same pixels, same aspect ratio, not resizable.
    win.set_fixed_w(screen.0 as f32 / sim_scale);
    win.set_fixed_h(screen.1 as f32 / sim_scale);
    reset_window_defaults(&win);
    win.set_simulator_mode(true);
    win.set_has_track(true);
    win.set_player_expanded(false);
    size_desktop_window(&win, screen);

    // 24-feature pack with fake data: every card, face and overlay can be opened.
    let pack_state = pack::PackState::new(screen);
    pack::PackState::install(&pack_state, &win);
    {
        let mut ps = pack_state.borrow_mut();
        ps.idle_after = Duration::from_secs(10); // short idle so the photo frame is easy to try
        ps.set_photos(&win, demo_photo_paths());
    }
    apply_demo_home_data(&win);
    // Top-level slides: demo data and simulator stand-ins (kept alive for the whole run).
    let _sim_slides = slides::wire_simulator(&win);
    const DICTATION_DEMO: &str = "Shopping list for Saturday: oat milk, two lemons, fresh thyme, salmon fillets \
        and a loaf of sourdough bread. Remind me to call the plumber about the kitchen tap before noon, and to \
        bring the blue folder to the meeting. Also ask Marta whether the cabin is free on the second weekend of \
        January, because the forecast looks good for skiing.";

    let dish_bytes = synthetic_dish_photo_bytes();
    let dish_buf = decode_recipe_photo(&dish_bytes).context("decode sim dish photo")?;
    let dish_img = Image::from_rgba8_premultiplied(dish_buf);

    const SIM_STEPS: &[(&str, Option<u64>)] = &[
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

    let apply_track = |w: &MainWindow, st: &SimState| {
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
        let (has_l, p, c, n) = active_lyric_triplet(&tr.lyrics, st.pos_s);
        w.set_has_lyrics(has_l);
        w.set_lyric_prev(p.into());
        w.set_lyric_curr(c.into());
        w.set_lyric_next(n.into());
    };

    let apply_recipe = |w: &MainWindow, st: &SimState, dish: &Image| {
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
    };

    let sim = Rc::new(RefCell::new(SimState {
        use_24h: true,
        night_mode: false,
        playing: true,
        track_idx: 0,
        pos_s: 94.0,
        tracks,
        recipe_step: 1,
        recipe_scale: 1.0,
        timer_secs: None,
        timer_total: 272,
        second_timer_secs: None,
        toast_gen: 0,
        dictation_words: 0,
        sunrise: None,
        face_progress: 0.0,
        meeting_secs: None,
    }));

    let trigger_toast = |w: &MainWindow, sim: &Rc<RefCell<SimState>>, msg: &str| {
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
    };

    {
        let s = sim.borrow();
        let (t, a, d) = format_clock(Local::now(), s.use_24h);
        win.set_clock_time(t.into());
        win.set_clock_ampm(a.into());
        win.set_clock_date(d.into());
        apply_track(&win, &s);
    }

    {
        let sim = sim.clone();
        let weak = win.as_weak();
        win.on_toggle_night_mode(move || {
            let Some(w) = weak.upgrade() else { return };
            let mut s = sim.borrow_mut();
            s.night_mode = !s.night_mode;
            w.set_night_mode(s.night_mode);
            apply_track(&w, &s);
        });
    }
    {
        let weak = win.as_weak();
        win.on_expand_player(move || {
            if let Some(w) = weak.upgrade() {
                w.set_player_expanded(true);
            }
        });
    }
    {
        let weak = win.as_weak();
        win.on_minimize_player(move || {
            if let Some(w) = weak.upgrade() {
                w.set_player_expanded(false);
            }
        });
    }
    {
        let sim = sim.clone();
        let weak = win.as_weak();
        win.on_toggle_play(move || {
            let Some(w) = weak.upgrade() else { return };
            let mut s = sim.borrow_mut();
            s.playing = !s.playing;
            apply_track(&w, &s);
        });
    }
    {
        let sim = sim.clone();
        let weak = win.as_weak();
        win.on_next_track(move || {
            let Some(w) = weak.upgrade() else { return };
            let mut s = sim.borrow_mut();
            s.track_idx = (s.track_idx + 1) % s.tracks.len();
            s.pos_s = 0.0;
            s.playing = true;
            apply_track(&w, &s);
        });
    }
    {
        let sim = sim.clone();
        let weak = win.as_weak();
        win.on_prev_track(move || {
            let Some(w) = weak.upgrade() else { return };
            let mut s = sim.borrow_mut();
            s.track_idx = if s.track_idx == 0 {
                s.tracks.len() - 1
            } else {
                s.track_idx - 1
            };
            s.pos_s = 0.0;
            s.playing = true;
            apply_track(&w, &s);
        });
    }
    {
        let sim = sim.clone();
        let weak = win.as_weak();
        win.on_seek_to(move |frac| {
            let Some(w) = weak.upgrade() else { return };
            let mut s = sim.borrow_mut();
            let dur = s.tracks[s.track_idx].dur_s;
            s.pos_s = frac.clamp(0.0, 1.0) as f64 * dur;
            apply_track(&w, &s);
        });
    }
    {
        let sim = sim.clone();
        let weak = win.as_weak();
        win.on_toggle_24h(move || {
            let Some(w) = weak.upgrade() else { return };
            let mut s = sim.borrow_mut();
            s.use_24h = !s.use_24h;
            w.set_setting_24h(s.use_24h);
            let (t, a, d) = format_clock(Local::now(), s.use_24h);
            w.set_clock_time(t.into());
            w.set_clock_ampm(a.into());
            w.set_clock_date(d.into());
        });
    }
    {
        let sim = sim.clone();
        let weak = win.as_weak();
        win.on_toggle_auto_night(move || {
            let Some(w) = weak.upgrade() else { return };
            let next = !w.get_setting_auto_night();
            w.set_setting_auto_night(next);
            trigger_toast(
                &w,
                &sim,
                if next {
                    "Auto night: on"
                } else {
                    "Auto night: manual"
                },
            );
        });
    }
    {
        let sim = sim.clone();
        let weak = win.as_weak();
        win.on_toggle_sound_guard(move || {
            let Some(w) = weak.upgrade() else { return };
            let next = !w.get_setting_sound_guard();
            w.set_setting_sound_guard(next);
            trigger_toast(
                &w,
                &sim,
                if next {
                    "Sound Guard: active"
                } else {
                    "Sound Guard: off"
                },
            );
        });
    }
    {
        let sim = sim.clone();
        let weak = win.as_weak();
        win.on_cycle_display_mode(move || {
            let Some(w) = weak.upgrade() else { return };
            let cur = w.get_setting_display_mode().to_string();
            let next = match cur.as_str() {
                "Off" => "TouchWake",
                "TouchWake" => "AlwaysOn",
                _ => "Off",
            };
            w.set_setting_display_mode(next.into());
            trigger_toast(&w, &sim, &format!("Screen: {next}"));
        });
    }
    {
        let sim = sim.clone();
        let weak = win.as_weak();
        win.on_toggle_vision(move |key| {
            let Some(w) = weak.upgrade() else { return };
            let msg = match key.as_str() {
                "enabled" => {
                    w.set_vision_enabled(!w.get_vision_enabled());
                    format!(
                        "Camera: {}",
                        if w.get_vision_enabled() { "on" } else { "off" }
                    )
                }
                "wake_owner_only" => {
                    w.set_vision_owner_only(!w.get_vision_owner_only());
                    format!(
                        "Face ID lock: {}",
                        if w.get_vision_owner_only() {
                            "owner only"
                        } else {
                            "anyone"
                        }
                    )
                }
                "greet_on_face" => {
                    w.set_vision_greet(!w.get_vision_greet());
                    format!(
                        "Face greeting: {}",
                        if w.get_vision_greet() { "on" } else { "off" }
                    )
                }
                "ambient_dimming" => {
                    w.set_vision_auto_dim(!w.get_vision_auto_dim());
                    format!(
                        "Auto-dim: {}",
                        if w.get_vision_auto_dim() {
                            "camera"
                        } else {
                            "manual"
                        }
                    )
                }
                "away_mode" => {
                    w.set_vision_away(!w.get_vision_away());
                    format!(
                        "Away mode: {}",
                        if w.get_vision_away() { "armed" } else { "off" }
                    )
                }
                _ => "Add users at http://homepot:8080".to_string(),
            };
            trigger_toast(&w, &sim, &msg);
        });
    }
    {
        let sim = sim.clone();
        let weak = win.as_weak();
        win.on_cycle_eq_preset(move || {
            let Some(w) = weak.upgrade() else { return };
            let cur = w.get_setting_eq_preset().to_string();
            let next = match cur.as_str() {
                "Normal" => "Bass",
                "Bass" => "Voice",
                "Voice" => "LateNight",
                _ => "Normal",
            };
            w.set_setting_eq_preset(next.into());
            trigger_toast(&w, &sim, &format!("Audio EQ: {next}"));
        });
    }
    let sim_daily = Rc::new(RefCell::new(daily::DailyUi::default()));
    {
        let sim = sim.clone();
        let weak = win.as_weak();
        let dish = dish_img.clone();
        let sim_pack = pack_state.clone();
        let sim_daily = sim_daily.clone();
        win.on_sim_open_view(move |view| {
            let Some(w) = weak.upgrade() else { return };
            let v = view.as_str();
            w.set_recipe_visible(false);
            w.set_ringing_active(false);
            pack::apply_challenge(&w, None);
            w.set_caption_visible(false);
            w.set_player_expanded(false);
            if v == "recipe" {
                let s = sim.borrow();
                apply_recipe(&w, &s, &dish);
                w.set_recipe_visible(true);
            } else if v == "timers" {
                let mut s = sim.borrow_mut();
                s.timer_secs = Some(272);
                s.timer_total = 440;
                s.second_timer_secs = Some(675);
                w.set_timers_count(2);
                w.set_timer_label("Pasta".into());
                w.set_timer_remaining("04:32".into());
                w.set_timer_progress(0.38);
                w.set_second_timer_label("Sauce".into());
                w.set_second_timer_remaining("11:15".into());
            } else if v == "alarm" {
                w.set_ringing_active(true);
                w.set_ringing_label("Morning Wake-up".into());
            } else if v == "captions" {
                let p = w.global::<Pack>();
                p.set_caption_tutor(false);
                p.set_caption_correction("".into());
                w.set_caption_visible(true);
                w.set_caption_original("Kde je nejbližší vlakové nádraží?".into());
                w.set_caption_translated("Where is the nearest train station?".into());
            } else {
                let p = w.global::<Pack>();
                match v {
                    "wifi" => {
                        pack::apply_wifi(&w, &demo_wifi());
                        p.set_wifi_qr(synthetic_qr_image());
                        p.set_wifi_has_qr(true);
                        // No services here: the card closes by itself after a while.
                        let weak = w.as_weak();
                        slint::Timer::single_shot(Duration::from_secs(8), move || {
                            if let Some(w) = weak.upgrade() {
                                w.global::<Pack>().set_wifi_active(false);
                            }
                        });
                    }
                    "slideshow" => {
                        let mut ps = sim_pack.borrow_mut();
                        ps.set_pref_local(&w, "slideshow", "true");
                        p.set_home_page(0);
                        w.set_timers_count(0);
                        sim.borrow_mut().timer_secs = None;
                        ps.start_slideshow_now(&w);
                    }
                    "mirror" => {
                        let frame = demo_photo_paths().into_iter().next().unwrap_or_default();
                        sim_pack.borrow_mut().set_mirror(&w, true, frame);
                    }
                    "nudge" => {
                        p.set_nudge_text("You have been sitting for an hour. Time for a short stretch and a glass of water.".into());
                    }
                    "tutor" => {
                        p.set_tutor_on(true);
                        p.set_caption_tutor(true);
                        w.set_caption_original("Ich habe gestern ins Kino gegangen.".into());
                        p.set_caption_correction("Ich bin gestern ins Kino gegangen.".into());
                        w.set_caption_translated("I went to the cinema yesterday.".into());
                        w.set_caption_visible(true);
                    }
                    "dictation" => {
                        sim.borrow_mut().dictation_words = 0;
                        p.set_dictation_text("".into());
                        p.set_dictation_active(true);
                    }
                    "challenge" => {
                        sim.borrow_mut().face_progress = 0.0;
                        w.set_ringing_label("Morning Wake-up".into());
                        pack::apply_challenge(&w, Some(&demo_challenge(0.0)));
                        w.set_ringing_active(true);
                    }
                    "touchtest" => sim_pack.borrow_mut().set_touch_test(&w, true),
                    "scan" => {
                        w.set_photo_preview_image(dish.clone());
                        w.set_photo_preview_has_image(true);
                        w.set_photo_preview_open(true);
                    }
                    "sunrise" => {
                        p.set_home_page(0);
                        sim.borrow_mut().sunrise = Some(0.0);
                    }
                    "battery" => {
                        // Flip between a battery and "No battery sensor", and show the System Info tool.
                        let next = if p.get_power_available() { PowerInfo::default() } else { demo_power() };
                        pack::apply_power(&w, &next);
                        let tl = w.global::<Tools>();
                        tl.set_tool("stats".into());
                        tl.set_open(true);
                    }
                    // Meeting recorder: pill (tap it to stop), pill over the player, "Summarizing…"
                    "meeting-rec" | "meeting-player" => {
                        sim.borrow_mut().meeting_secs = Some(252);
                        pack::apply_meeting_state(&w, true, false, 252);
                        w.set_player_expanded(v == "meeting-player" && w.get_has_track());
                    }
                    "meeting-summarizing" => {
                        sim.borrow_mut().meeting_secs = None;
                        pack::apply_meeting_state(&w, false, !p.get_meeting_summarizing(), 0);
                    }
                    "meeting-banner" => {
                        pack::apply_meeting_list(&w, &demo_meetings());
                        let m = demo_meetings().remove(0);
                        sim_pack.borrow_mut().show_meeting_banner(&w, m.id, &m.title);
                    }
                    "meeting-summary" | "meeting-transcript" => {
                        sim_pack.borrow_mut().open_meeting(&w, &demo_meeting_detail("m-0412"));
                        p.set_meeting_tab(if v == "meeting-transcript" { 1 } else { 0 });
                    }
                    "study" => {
                        let mut c = demo_study_cards().remove(0);
                        c.revealed = false;
                        pack::apply_study(&w, Some(&c));
                    }
                    "login-code" => {
                        sim_daily.borrow_mut().show_login(&w, "482913", "noreply@github.com", "GitHub", daily::now_ms() + 45_000, daily::now_ms());
                    }
                    "qr-drop" => show_demo_qr_drop(&w, &mut sim_daily.borrow_mut(), DEMO_QR_LINK),
                    "guest-wifi" => {
                        sim_daily.borrow_mut().show_guest_wifi(&w, "Homepot Guest", "welcome-2026", "");
                        p.set_qr_image(synthetic_qr_image());
                        p.set_qr_has_image(true);
                    }
                    "clipboard" => {
                        sim_daily.borrow_mut().apply_clipboard(&w, &demo_clipboard());
                        p.set_clip_open(true);
                    }
                    "call" => sim_daily.borrow_mut().set_in_call(&w, !p.get_in_call()),
                    "quick-card" => sim_daily.borrow_mut().show_quick_card(&w, "Conversion", &demo_quick_card_lines()),
                    "listen-in" => sim_daily.borrow_mut().set_listen_in(&w, !p.get_listen_in()),
                    "chat" => {
                        let mut d = sim_daily.borrow_mut();
                        for (text, out) in demo_chat() {
                            d.add_chat(&w, text, out, "14:07");
                        }
                        p.set_chat_open(true);
                    }
                    "meeting-empty" => {
                        let d = MeetingDetail { id: "m-empty".into(), title: "Quick sync".into(), date: "2026-12-08 16:20".into(), duration_s: 48, ..Default::default() };
                        sim_pack.borrow_mut().open_meeting(&w, &d);
                    }
                    "meeting-history" | "meeting-history-empty" => {
                        let list = if v == "meeting-history" { demo_meetings() } else { Vec::new() };
                        pack::apply_meeting_list(&w, &list);
                        w.set_settings_tab(5);
                        w.set_settings_open(true);
                    }
                    _ => {}
                }
            }
        });
    }

    // Pack callbacks: same behaviour as on the device, without the services behind them.
    {
        let p = win.global::<Pack>();
        let ps = pack_state.clone();
        p.on_activity(move || {
            if let Ok(mut ps) = ps.try_borrow_mut() {
                ps.note_activity(Instant::now());
            }
        });
        let (ps, weak) = (pack_state.clone(), win.as_weak());
        p.on_set_pref(move |key, value| {
            if let Some(w) = weak.upgrade() {
                ps.borrow_mut().set_pref_local(&w, &key, &value);
            }
        });
        // Travel Mode (its switch is in the Carry panel): the service's answer is the new state and a toast.
        let (weak, sim2) = (win.as_weak(), sim.clone());
        p.on_set_travel(move |on| {
            let Some(w) = weak.upgrade() else { return };
            w.global::<Pack>().set_travel_mode(on);
            trigger_toast(
                &w,
                &sim2,
                if on {
                    "Travel mode on"
                } else {
                    "Travel mode off"
                },
            );
        });
        let (weak, sim2) = (win.as_weak(), sim.clone());
        p.on_sleep_sound_pick(move |kind| {
            let Some(w) = weak.upgrade() else { return };
            w.global::<Pack>().set_sleep_sound(kind.clone());
            let msg = if kind.is_empty() {
                "Sleep sound stopped".to_string()
            } else {
                format!("Sleep sound: {}", kind.replace('_', " "))
            };
            trigger_toast(&w, &sim2, &msg);
        });
        let (ps, weak) = (pack_state.clone(), win.as_weak());
        p.on_set_mirror(move |on| {
            let Some(w) = weak.upgrade() else { return };
            let frame = if on {
                demo_photo_paths().into_iter().next().unwrap_or_default()
            } else {
                String::new()
            };
            ps.borrow_mut().set_mirror(&w, on, frame);
        });
        let weak = win.as_weak();
        p.on_dismiss_nudge(move || {
            if let Some(w) = weak.upgrade() {
                w.global::<Pack>().set_nudge_text("".into());
            }
        });
        let (weak, sim2) = (win.as_weak(), sim.clone());
        p.on_set_tutor(move |on, lang| {
            let Some(w) = weak.upgrade() else { return };
            let p = w.global::<Pack>();
            p.set_tutor_on(on);
            p.set_tutor_lang(lang.clone());
            trigger_toast(
                &w,
                &sim2,
                &format!("Tutor: {} ({lang})", if on { "on" } else { "off" }),
            );
        });
        let (weak, sim2) = (win.as_weak(), sim.clone());
        p.on_start_dictation(move || {
            let Some(w) = weak.upgrade() else { return };
            sim2.borrow_mut().dictation_words = 0;
            let p = w.global::<Pack>();
            p.set_dictation_text("".into());
            p.set_dictation_active(true);
        });
        let (weak, sim2) = (win.as_weak(), sim.clone());
        p.on_dictation_save(move || {
            let Some(w) = weak.upgrade() else { return };
            w.global::<Pack>().set_dictation_active(false);
            trigger_toast(&w, &sim2, "Note saved (simulator)");
        });
        let weak = win.as_weak();
        p.on_dictation_cancel(move || {
            if let Some(w) = weak.upgrade() {
                w.global::<Pack>().set_dictation_active(false);
            }
        });
        let (weak, sim2) = (win.as_weak(), sim.clone());
        p.on_alarm_answer(move |choice| {
            let Some(w) = weak.upgrade() else { return };
            if choice == "43" {
                pack::apply_challenge(&w, None);
                w.set_ringing_active(false);
                trigger_toast(&w, &sim2, "Correct — alarm off");
            } else {
                trigger_toast(&w, &sim2, "Not quite — try again");
            }
        });
        let (ps, weak) = (pack_state.clone(), win.as_weak());
        p.on_touch_tap(move |x, y| {
            if let Some(w) = weak.upgrade() {
                ps.borrow_mut().touch_tap(&w, x, y);
            }
        });
        let (ps, weak) = (pack_state.clone(), win.as_weak());
        p.on_touch_done(move || {
            if let Some(w) = weak.upgrade() {
                ps.borrow_mut().set_touch_test(&w, false);
            }
        });
        // Meeting recorder: Start counts up; Stop "summarizes" for a moment, then the banner arrives.
        let (ps, weak, sim2) = (pack_state.clone(), win.as_weak(), sim.clone());
        p.on_meeting_toggle(move || {
            let Some(w) = weak.upgrade() else { return };
            let was_recording = sim2.borrow_mut().meeting_secs.take().is_some();
            if !was_recording {
                sim2.borrow_mut().meeting_secs = Some(0);
                pack::apply_meeting_state(&w, true, false, 0);
                return;
            }
            pack::apply_meeting_state(&w, false, true, 0);
            let (ps, weak) = (ps.clone(), w.as_weak());
            slint::Timer::single_shot(Duration::from_secs(3), move || {
                let Some(w) = weak.upgrade() else { return };
                if !w.global::<Pack>().get_meeting_recording() {
                    pack::apply_meeting_state(&w, false, false, 0);
                }
                pack::apply_meeting_list(&w, &demo_meetings());
                let m = demo_meetings().remove(0);
                ps.borrow_mut().show_meeting_banner(&w, m.id, &m.title);
            });
        });
        let (ps, weak) = (pack_state.clone(), win.as_weak());
        p.on_meeting_open_summary(move |id| {
            if let Some(w) = weak.upgrade() {
                ps.borrow_mut().open_meeting(&w, &demo_meeting_detail(&id));
            }
        });
        let (ps, weak) = (pack_state.clone(), win.as_weak());
        p.on_meeting_banner_open(move || {
            let Some(w) = weak.upgrade() else { return };
            let id = ps.borrow_mut().hide_meeting_banner(&w);
            if !id.is_empty() {
                ps.borrow_mut().open_meeting(&w, &demo_meeting_detail(&id));
            }
        });
        let (ps, weak) = (pack_state.clone(), win.as_weak());
        p.on_meeting_banner_dismiss(move || {
            if let Some(w) = weak.upgrade() {
                ps.borrow_mut().hide_meeting_banner(&w);
            }
        });
        // Flashcard quiz on demo cards: reveal flips, next shows the following card, close closes.
        let weak = win.as_weak();
        p.on_study_reveal(move || {
            let Some(w) = weak.upgrade() else { return };
            let q = w.global::<Pack>().get_study_question();
            if let Some(mut c) = demo_study_cards()
                .into_iter()
                .find(|c| c.question.as_str() == q.as_str())
            {
                c.revealed = true;
                c.grade = "partial".into();
                c.feedback = "Close. Say it in your own words next time.".into();
                pack::apply_study(&w, Some(&c));
            }
        });
        let weak = win.as_weak();
        p.on_study_next(move || {
            let Some(w) = weak.upgrade() else { return };
            let q = w.global::<Pack>().get_study_question();
            let cards = demo_study_cards();
            let at = cards
                .iter()
                .position(|c| c.question.as_str() == q.as_str())
                .map_or(0, |i| i + 1);
            pack::apply_study(&w, Some(&cards[at % cards.len()]));
        });
        let weak = win.as_weak();
        p.on_study_close(move || {
            if let Some(w) = weak.upgrade() {
                pack::apply_study(&w, None);
            }
        });
        // Daily helpers with local behaviour (no services here)
        let (sd, weak) = (sim_daily.clone(), win.as_weak());
        p.on_login_extend(move || {
            let Some(w) = weak.upgrade() else { return };
            let mut d = sd.borrow_mut();
            if d.flash_extended(&w) {
                d.extend_local(&w, 30, daily::now_ms());
            }
        });
        let (sd, weak) = (sim_daily.clone(), win.as_weak());
        p.on_login_close(move || {
            if let Some(w) = weak.upgrade() {
                sd.borrow_mut().clear_login(&w);
            }
        });
        let (sd, weak) = (sim_daily.clone(), win.as_weak());
        p.on_qr_close(move || {
            if let Some(w) = weak.upgrade() {
                sd.borrow_mut().close_qr(&w);
            }
        });
        let (sd, weak) = (sim_daily.clone(), win.as_weak());
        p.on_clip_qr(move |index| {
            let Some(w) = weak.upgrade() else { return };
            let text = demo_clipboard()
                .get(index.max(0) as usize)
                .cloned()
                .unwrap_or_default();
            show_demo_qr_drop(&w, &mut sd.borrow_mut(), &text);
        });
        let (weak, sim2) = (win.as_weak(), sim.clone());
        p.on_clip_send(move |_| {
            if let Some(w) = weak.upgrade() {
                trigger_toast(&w, &sim2, "Sent to PC (simulator)");
            }
        });
        let weak = win.as_weak();
        let sim2 = sim.clone();
        p.on_call_record(move || {
            let Some(w) = weak.upgrade() else { return };
            sim2.borrow_mut().meeting_secs = Some(0);
            pack::apply_meeting_state(&w, true, false, 0);
        });
        let (sd, weak) = (sim_daily.clone(), win.as_weak());
        p.on_call_end(move || {
            if let Some(w) = weak.upgrade() {
                sd.borrow_mut().set_in_call(&w, false);
            }
        });
        let (sd, weak) = (sim_daily.clone(), win.as_weak());
        p.on_qcard_close(move || {
            if let Some(w) = weak.upgrade() {
                sd.borrow_mut().close_quick_card(&w);
            }
        });
        let (ps, weak, sim2) = (pack_state.clone(), win.as_weak(), sim.clone());
        p.on_meeting_add_reminder(move |index| {
            let Some(w) = weak.upgrade() else { return };
            if ps.borrow_mut().add_meeting_reminder(index).is_some() {
                trigger_toast(&w, &sim2, "Reminder added (simulator)");
            }
        });
    }
    {
        let sim = sim.clone();
        let weak = win.as_weak();
        win.on_photo_action(move |act| {
            let Some(w) = weak.upgrade() else { return };
            w.set_photo_preview_open(false);
            match act.as_str() {
                "scan" => trigger_toast(&w, &sim, "Scanning document (simulator)"),
                "save" => trigger_toast(&w, &sim, "Photo saved"),
                "flashcards" => trigger_toast(&w, &sim, "Making flashcards (simulator)"),
                "ask" | "translate" => trigger_toast(&w, &sim, "Asking Claude (simulator)"),
                _ => {}
            }
        });
    }
    {
        let sim = sim.clone();
        let weak = win.as_weak();
        let dish = dish_img.clone();
        win.on_recipe_goto(move |idx| {
            let Some(w) = weak.upgrade() else { return };
            let mut s = sim.borrow_mut();
            s.recipe_step = (idx.max(0) as usize).min(SIM_STEPS.len() - 1);
            apply_recipe(&w, &s, &dish);
        });
    }
    {
        let weak = win.as_weak();
        win.on_recipe_close(move || {
            if let Some(w) = weak.upgrade() {
                w.set_recipe_visible(false);
            }
        });
    }
    {
        let sim = sim.clone();
        let weak = win.as_weak();
        win.on_recipe_start_timer(move || {
            let Some(w) = weak.upgrade() else { return };
            let secs = {
                let mut s = sim.borrow_mut();
                let step = s.recipe_step.min(SIM_STEPS.len() - 1);
                let dur = SIM_STEPS[step].1.unwrap_or(240);
                s.timer_secs = Some(dur);
                s.timer_total = dur;
                dur
            };
            w.set_recipe_active_timer(format_countdown(secs).into());
            trigger_toast(
                &w,
                &sim,
                &format!("Timer started: {}", format_countdown(secs)),
            );
        });
    }
    {
        let sim = sim.clone();
        let weak = win.as_weak();
        win.on_recipe_speak(move || {
            if let Some(w) = weak.upgrade() {
                trigger_toast(&w, &sim, "Speaking recipe step (simulator)");
            }
        });
    }
    {
        let sim = sim.clone();
        let weak = win.as_weak();
        let dish = dish_img;
        win.on_recipe_scale(move |factor| {
            let Some(w) = weak.upgrade() else { return };
            let mut s = sim.borrow_mut();
            s.recipe_scale = factor;
            apply_recipe(&w, &s, &dish);
        });
    }
    {
        let sim = sim.clone();
        let weak = win.as_weak();
        win.on_recipe_save(move || {
            if let Some(w) = weak.upgrade() {
                trigger_toast(&w, &sim, "Recipe saved locally");
            }
        });
    }
    {
        let sim = sim.clone();
        let weak = win.as_weak();
        win.on_dismiss_ringing(move || {
            if let Some(w) = weak.upgrade() {
                pack::apply_challenge(&w, None);
                w.set_ringing_active(false);
                trigger_toast(&w, &sim, "Alarm dismissed");
            }
        });
    }
    {
        let sim = sim.clone();
        let weak = win.as_weak();
        win.on_snooze_ringing(move || {
            if let Some(w) = weak.upgrade() {
                pack::apply_challenge(&w, None);
                w.set_ringing_active(false);
                trigger_toast(&w, &sim, "Snoozed for 9 minutes");
            }
        });
    }

    let sim_timer = slint::Timer::default();
    {
        let sim = sim.clone();
        let weak = win.as_weak();
        let sim_pack = pack_state.clone();
        let sim_daily = sim_daily.clone();
        sim_timer.start(
            slint::TimerMode::Repeated,
            Duration::from_secs(1),
            move || {
                let Some(w) = weak.upgrade() else { return };
                let mut s = sim.borrow_mut();
                let now = Local::now();
                let (t, a, d) = format_clock(now, s.use_24h);
                pack::apply_clock_parts(&w, now);
                w.set_clock_time(t.into());
                w.set_clock_ampm(a.into());
                w.set_clock_date(d.into());

                // Pack demos: photo frame, live dictation text, face progress, sunrise
                sim_pack.borrow_mut().tick_slideshow(&w, Instant::now());
                sim_daily.borrow_mut().tick(&w, daily::now_ms());
                let p = w.global::<Pack>();
                if p.get_dictation_active() {
                    let words: Vec<&str> = DICTATION_DEMO.split_whitespace().collect();
                    s.dictation_words = (s.dictation_words + 3).min(words.len());
                    p.set_dictation_text(words[..s.dictation_words].join(" ").into());
                }
                if p.get_challenge_active() {
                    s.face_progress = if s.face_progress >= 0.6 {
                        0.0
                    } else {
                        s.face_progress + 0.15
                    };
                    p.set_challenge_face(s.face_progress);
                }
                if let Some(secs) = s.meeting_secs {
                    s.meeting_secs = Some(secs + 1);
                    pack::apply_meeting_state(&w, true, false, secs + 1);
                }
                if let Some(sp) = s.sunrise {
                    let next = sp + 0.08;
                    s.sunrise = if next >= 1.3 { None } else { Some(next) };
                    w.set_sunrise_progress(if next >= 1.3 { 0.0 } else { next.min(1.0) });
                }

                if s.playing {
                    let dur = s.tracks[s.track_idx].dur_s;
                    s.pos_s += 1.0;
                    if s.pos_s >= dur {
                        s.track_idx = (s.track_idx + 1) % s.tracks.len();
                        s.pos_s = 0.0;
                    }
                    apply_track(&w, &s);
                }

                if let Some(rem) = s.timer_secs {
                    let next_rem = rem.saturating_sub(1);
                    s.timer_secs = if next_rem > 0 { Some(next_rem) } else { None };
                    let txt = format_countdown(next_rem);
                    w.set_timer_remaining(txt.clone().into());
                    w.set_recipe_active_timer(if next_rem > 0 { txt.into() } else { "".into() });
                    let prog = 1.0 - (next_rem as f32 / s.timer_total.max(1) as f32);
                    w.set_timer_progress(prog.clamp(0.0, 1.0));
                    if let Some(r2) = s.second_timer_secs {
                        let nr2 = r2.saturating_sub(1);
                        s.second_timer_secs = if nr2 > 0 { Some(nr2) } else { None };
                        w.set_second_timer_remaining(format_countdown(nr2).into());
                    }
                    if next_rem == 0 {
                        w.set_timers_count(0);
                        w.set_ringing_active(true);
                        w.set_ringing_label("Timer finished".into());
                    }
                }
            },
        );
    }

    // Knob stand-in: the quick timer in Timer mode, or the alarm time editor while it is open.
    {
        let sim = sim.clone();
        let weak = win.as_weak();
        let quick = Rc::new(RefCell::new(crate::knob::QuickTimer::default()));
        win.on_sim_knob(move |steps| {
            let Some(w) = weak.upgrade() else { return };
            let t = w.global::<Tools>();
            if t.get_open() && t.get_tool() == "alarms" && t.get_al_edit_open() {
                if steps == 0 {
                    t.invoke_al_save()
                } else {
                    t.invoke_al_step(steps)
                }
                return;
            }
            let now = Instant::now();
            let ctx = crate::knob::KnobCtx {
                mode: crate::knob::KnobMode::Timer,
                quick_min: quick.borrow().current(now),
                ringing: w.get_ringing_active(),
                ..Default::default()
            };
            let p = w.global::<Pack>();
            if steps != 0 {
                let r = crate::knob::rotate(&ctx, steps, 4);
                if let Some(m) = r.quick_min {
                    quick.borrow_mut().set(m, now);
                }
                p.set_hud_text(r.hud.into());
                p.set_hud_visible(true);
                let weak2 = w.as_weak();
                let shown = p.get_hud_text();
                slint::Timer::single_shot(Duration::from_millis(1800), move || {
                    if let Some(w) = weak2.upgrade() {
                        if w.global::<Pack>().get_hud_text() == shown {
                            w.global::<Pack>().set_hud_visible(false);
                        }
                    }
                });
                return;
            }
            match crate::knob::resolve_press(crate::knob::KnobPress::Short, &ctx) {
                crate::knob::KnobAction::StartTimer(m) => {
                    quick.borrow_mut().clear();
                    let secs = u64::from(m) * 60;
                    {
                        let mut s = sim.borrow_mut();
                        if s.timer_secs.is_none() {
                            s.timer_secs = Some(secs);
                            s.timer_total = secs;
                            w.set_timers_count(1);
                            w.set_timer_label("".into());
                            w.set_timer_remaining(format_countdown(secs).into());
                            w.set_timer_progress(0.0);
                        } else {
                            s.second_timer_secs = Some(secs);
                            w.set_timers_count(2);
                            w.set_second_timer_label("Timer 2".into());
                            w.set_second_timer_remaining(format_countdown(secs).into());
                        }
                    }
                    p.set_hud_visible(false);
                    trigger_toast(&w, &sim, &format!("Timer {m} min started"));
                }
                crate::knob::KnobAction::DismissRinging => w.set_ringing_active(false),
                _ => trigger_toast(&w, &sim, "Knob click: play / pause"),
            }
        });
    }
    tools::wire(&win, tools_demo::demo_runner(&win));
    school::wire(&win, tools_demo::school_sender());
    tools_demo::school_start(&win);
    win.show().context("show simulator MainWindow")?;
    slint::run_event_loop().context("run simulator event loop")?;
    pack::PackState::uninstall();
    Ok(())
}

/// Render all showcase screens completely offscreen, once per screen size, into
/// `out_dir/1280x720/`, `out_dir/800x480/` and `out_dir/480x320/`.
pub fn render_screenshots(out_dir: &Path) -> Result<()> {
    let (w0, h0) = pack::SCREENSHOT_SIZES[0];
    let window = ensure_offscreen_platform(w0, h0);
    let w = MainWindow::new().context("create MainWindow for screenshots")?;
    w.set_animations_enabled(false);
    w.show().context("show offscreen MainWindow")?;
    // HOMEPOT_SHOTS=school: only the School & Learning suite, at 1280x720, straight into `out_dir`.
    if std::env::var("HOMEPOT_SHOTS").as_deref() == Ok("school") {
        std::fs::create_dir_all(out_dir)
            .with_context(|| format!("create screenshot dir {}", out_dir.display()))?;
        set_offscreen_size(&window, 1280, 720);
        pack::set_ui_scale(pack::scale_for(720));
        reset_window_defaults(&w);
        return tools_demo::render_school(&window, &w, out_dir);
    }

    for (pw, ph) in pack::SCREENSHOT_SIZES {
        let dir = out_dir.join(format!("{pw}x{ph}"));
        std::fs::create_dir_all(&dir)
            .with_context(|| format!("create screenshot dir {}", dir.display()))?;
        set_offscreen_size(&window, pw, ph);
        pack::set_ui_scale(pack::scale_for(ph));
        render_showcase(&window, &w, &dir, (pw, ph))?;
    }
    Ok(())
}

/// The full player with the demo track (used by several showcase screens).
fn show_demo_player(w: &MainWindow, cover: &Image, cover_pal: palette::CoverPalette) {
    let pal = palette::build_player_palette(Some(cover_pal), false);
    w.set_has_track(true);
    w.set_player_expanded(true);
    w.set_playing(true);
    w.set_track_title("Midnight City".into());
    w.set_track_artist("M83".into());
    w.set_track_album("Hurry Up, We're Dreaming".into());
    w.set_cover_image(cover.clone());
    w.set_has_cover_image(true);
    w.set_track_progress(0.39);
    w.set_track_pos_text("1:34".into());
    w.set_track_rem_text("-2:29".into());
    w.set_track_dur_text("4:03".into());
    w.set_player_bg(pal.bg.to_slint());
    w.set_player_surface(pal.surface.to_slint());
    w.set_player_accent(pal.accent.to_slint());
    w.set_player_text(pal.text.to_slint());
    w.set_player_muted_text(pal.muted_text.to_slint());
}

/// Render every showcase screen at the current offscreen size (`screen` = physical px).
fn render_showcase(
    window: &MinimalSoftwareWindow,
    w: &MainWindow,
    out_dir: &Path,
    screen: (u32, u32),
) -> Result<()> {
    let (pw, ph) = screen;

    let cover_bytes = synthetic_cover_bytes();
    let (cover_buf, mini_cover_buf, cover_pal) =
        decode_cover_pair(&cover_bytes).context("decode synthetic cover")?;
    let cover_img = Image::from_rgba8_premultiplied(cover_buf);
    let mini_cover_img = Image::from_rgba8_premultiplied(mini_cover_buf);
    let (cover_demo, mini_demo) = (cover_img.clone(), mini_cover_img.clone());

    let dish_bytes = synthetic_dish_photo_bytes();
    let dish_buf = decode_recipe_photo(&dish_bytes).context("decode synthetic dish photo")?;
    let dish_img = Image::from_rgba8_premultiplied(dish_buf);
    let dish_demo = dish_img.clone();

    // 1. 01_clock_day.png (clean airy clock + weather)
    reset_window_defaults(w);
    render_to_png(window, &out_dir.join("01_clock_day.png"))?;

    // 1b. 01b_settings.png (opened from top-right gear button)
    reset_window_defaults(w);
    w.set_settings_open(true);
    w.set_simulator_mode(true);
    render_to_png(window, &out_dir.join("01b_settings.png"))?;

    // 1d. 01d_clock_custom_wallpaper.png (a preset picked in the web panel)
    reset_window_defaults(w);
    let preset = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("assets/wallpapers/nepal-himalaya-peaks-photo.jpg");
    if let Some(buf) = std::fs::read(preset)
        .ok()
        .and_then(|b| decode_wallpaper(&b, pw, ph))
    {
        w.set_custom_wallpaper(Image::from_rgb8(buf));
        w.set_has_custom_wallpaper(true);
        render_to_png(window, &out_dir.join("01d_clock_custom_wallpaper.png"))?;
        w.set_has_custom_wallpaper(false);
    }

    // 1c. 01c_settings_face_id.png (Face ID & Camera tab)
    reset_window_defaults(w);
    w.set_settings_open(true);
    w.set_settings_tab(1);
    w.set_vision_owner_only(true);
    w.set_vision_users_count(2);
    render_to_png(window, &out_dir.join("01c_settings_face_id.png"))?;

    // 2. 02_clock_night.png
    reset_window_defaults(w);
    w.set_night_mode(true);
    w.set_clock_time("23:15".into());
    w.set_weather_temp("9°C".into());
    w.set_weather_cond("Clear".into());
    w.set_weather_hilo("H 14° · L 6°".into());
    w.set_weather_icon(1);
    render_to_png(window, &out_dir.join("02_clock_night.png"))?;

    // 3. 03_clock_mini_player.png
    reset_window_defaults(w);
    let pal = palette::build_player_palette(Some(cover_pal), false);
    w.set_has_track(true);
    w.set_player_expanded(false);
    w.set_playing(true);
    w.set_track_title("Midnight City".into());
    w.set_track_artist("M83".into());
    w.set_track_album("Hurry Up, We're Dreaming".into());
    w.set_cover_image(cover_img.clone());
    w.set_mini_cover_image(mini_cover_img);
    w.set_has_cover_image(true);
    w.set_track_progress(0.42);
    w.set_player_accent(pal.accent.to_slint());
    render_to_png(window, &out_dir.join("03_clock_mini_player.png"))?;

    // 4a. 04_player_cover.png (centered 142x142 cover + seek bar + transport controls + lyrics toggle)
    reset_window_defaults(w);
    w.set_has_track(true);
    w.set_player_expanded(true);
    w.set_playing(true);
    w.set_track_title("Midnight City".into());
    w.set_track_artist("M83".into());
    w.set_track_album("Hurry Up, We're Dreaming".into());
    w.set_cover_image(cover_img.clone());
    w.set_has_cover_image(true);
    w.set_track_progress(0.39);
    w.set_track_pos_text("1:34".into());
    w.set_track_rem_text("-2:29".into());
    w.set_track_dur_text("4:03".into());
    w.set_player_bg(pal.bg.to_slint());
    w.set_player_surface(pal.surface.to_slint());
    w.set_player_accent(pal.accent.to_slint());
    w.set_player_text(pal.text.to_slint());
    w.set_player_muted_text(pal.muted_text.to_slint());
    w.set_has_lyrics(true);
    w.set_show_lyrics(false);
    render_to_png(window, &out_dir.join("04_player_cover.png"))?;

    // 4b. 04b_player_lyrics.png (Lyrics On toggled)
    reset_window_defaults(w);
    w.set_has_track(true);
    w.set_player_expanded(true);
    w.set_playing(true);
    w.set_track_title("Midnight City".into());
    w.set_track_artist("M83".into());
    w.set_track_album("Hurry Up, We're Dreaming".into());
    w.set_cover_image(cover_img);
    w.set_has_cover_image(true);
    w.set_track_progress(0.39);
    w.set_track_pos_text("1:34".into());
    w.set_track_rem_text("-2:29".into());
    w.set_track_dur_text("4:03".into());
    w.set_player_bg(pal.bg.to_slint());
    w.set_player_surface(pal.surface.to_slint());
    w.set_player_accent(pal.accent.to_slint());
    w.set_player_text(pal.text.to_slint());
    w.set_player_muted_text(pal.muted_text.to_slint());
    w.set_has_lyrics(true);
    w.set_show_lyrics(true);
    w.set_lyric_prev("Waiting in a car".into());
    w.set_lyric_curr("Waiting for a ride in the dark".into());
    w.set_lyric_next("The night city grows".into());
    render_to_png(window, &out_dir.join("04b_player_lyrics.png"))?;

    // 5. 05_timer_countdown.png (Multi-timer: Pasta + Sauce)
    reset_window_defaults(w);
    w.set_timers_count(2);
    w.set_timer_label("Pasta".into());
    w.set_timer_remaining("04:32".into());
    w.set_timer_progress(0.62);
    w.set_second_timer_label("Sauce".into());
    w.set_second_timer_remaining("11:15".into());
    render_to_png(window, &out_dir.join("05_timer_countdown.png"))?;

    // 6. 06_alarm_ringing.png
    reset_window_defaults(w);
    w.set_clock_time("07:00".into());
    w.set_ringing_active(true);
    w.set_ringing_kind("ALARM".into());
    w.set_ringing_label("Morning Wake-up".into());
    w.set_ringing_music(true);
    render_to_png(window, &out_dir.join("06_alarm_ringing.png"))?;

    let sample_ingredients: Vec<SharedString> = [
        "2 salmon fillets (180 g each)",
        "2 tbsp unsalted butter",
        "3 cloves garlic, minced",
        "1 tsp fresh thyme leaves",
        "1 lemon, zested & halved",
        "1 tbsp extra-virgin olive oil",
        "Flaky sea salt & black pepper",
    ]
    .into_iter()
    .map(SharedString::from)
    .collect();

    // 7a. 07_recipe_view.png
    reset_window_defaults(w);
    w.set_recipe_visible(true);
    w.set_recipe_title("Garlic Butter Salmon".into());
    w.set_recipe_servings("2 serv".into());
    w.set_recipe_total_time("25 min".into());
    w.set_recipe_step(1);
    w.set_recipe_total_steps(5);
    w.set_recipe_step_text(
        "Sear the salmon fillets skin-side down in olive oil for 4 minutes until crisp, then baste with melted garlic butter, lemon zest, and fresh thyme."
            .into(),
    );
    w.set_recipe_step_timer("04:00 timer".into());
    w.set_recipe_active_timer("03:48".into());
    w.set_recipe_has_photo(true);
    w.set_recipe_photo(dish_img.clone());
    w.set_recipe_ingredients(ModelRc::new(VecModel::from(sample_ingredients.clone())));
    render_to_png(window, &out_dir.join("07_recipe_view.png"))?;

    // 7b. 07b_recipe_ingredients.png
    reset_window_defaults(w);
    w.set_recipe_visible(true);
    w.set_recipe_title("Garlic Butter Salmon".into());
    w.set_recipe_servings("2 serv".into());
    w.set_recipe_total_time("25 min".into());
    w.set_recipe_step(1);
    w.set_recipe_total_steps(5);
    w.set_recipe_step_text(
        "Sear the salmon fillets skin-side down in olive oil for 4 minutes until crisp, then baste with melted garlic butter, lemon zest, and fresh thyme."
            .into(),
    );
    w.set_recipe_step_timer("04:00 timer".into());
    w.set_recipe_active_timer("03:48".into());
    w.set_recipe_has_photo(true);
    w.set_recipe_photo(dish_img);
    w.set_recipe_ingredients(ModelRc::new(VecModel::from(sample_ingredients)));
    w.set_recipe_ingredients_open(true);
    w.set_recipe_scale_factor(1.0);
    render_to_png(window, &out_dir.join("07b_recipe_ingredients.png"))?;

    // 8. 08_voice_listening_speaking.png
    reset_window_defaults(w);
    w.set_voice_state(3);
    w.set_voice_heard_text("What's the weather like today?".into());
    w.set_voice_answer_text(
        "It's 14 degrees and partly cloudy in Prague, with a high of 16.".into(),
    );
    render_to_png(window, &out_dir.join("08_voice_listening_speaking.png"))?;

    // 9. 09_translator_captions.png
    reset_window_defaults(w);
    w.set_caption_visible(true);
    w.set_caption_original("Kde je nejbližší vlakové nádraží?".into());
    w.set_caption_translated("Where is the nearest train station?".into());
    render_to_png(window, &out_dir.join("09_translator_captions.png"))?;

    // 10. 10_screen_mode_toast.png
    reset_window_defaults(w);
    w.set_toast_visible(true);
    w.set_toast_text("Screen: always on".into());
    render_to_png(window, &out_dir.join("10_screen_mode_toast.png"))?;

    // ---- 24-feature pack ----
    let p = w.global::<Pack>();
    let shot = |name: &str| render_to_png(window, &out_dir.join(name));

    // #7 Clock faces (modern is 01_clock_day)
    for (name, face) in [("12_face_analog.png", "analog")] {
        reset_window_defaults(w);
        p.set_clock_face(face.into());
        p.set_clock_h(10);
        p.set_clock_m(9);
        p.set_clock_s(36);
        w.set_clock_time("10:09".into());
        pack::apply_power(w, &demo_power());
        shot(name)?;
    }
    // Faces with the mini player bar (least room) and in night mode
    reset_window_defaults(w);
    p.set_clock_face("analog".into());
    w.set_has_track(true);
    w.set_track_title("Midnight City".into());
    w.set_track_artist("M83".into());
    w.set_mini_cover_image(mini_demo.clone());
    w.set_has_cover_image(true);
    w.set_track_progress(0.42);
    shot("12b_face_analog_mini_player.png")?;

    // #9 Home cards
    reset_window_defaults(w);
    apply_demo_home_data(w);
    w.set_has_track(true);
    w.set_playing(true);
    w.set_track_title("Midnight City".into());
    w.set_track_artist("M83".into());
    w.set_track_album("Hurry Up, We're Dreaming".into());
    w.set_cover_image(cover_demo.clone());
    w.set_mini_cover_image(mini_demo.clone());
    w.set_has_cover_image(true);
    w.set_track_progress(0.42);
    p.set_home_page(2);
    shot("15_card_now_playing.png")?;
    pack::apply_packages(w, &demo_packages());
    pack::apply_trips(w, &demo_trips(), Local::now());
    p.set_home_page(1);
    shot("16_card_today.png")?;
    w.set_has_track(false);
    shot("16c_card_today_no_player.png")?;
    // System Info is a tool of the Tools / Info slide.
    let tl = w.global::<Tools>();
    tl.set_tool("stats".into());
    tl.set_open(true);
    shot("18_tool_stats.png")?;
    tl.set_open(false);
    tl.set_tool("".into());

    // Empty states: nothing playing, an empty day, no battery sensor
    reset_window_defaults(w);
    p.set_home_page(2);
    shot("15b_card_now_playing_empty.png")?;
    p.set_home_page(1);
    shot("16b_card_today_empty.png")?;
    pack::apply_system_stats(w, &demo_stats());
    tl.set_tool("stats".into());
    tl.set_open(true);
    shot("18b_tool_stats_no_battery.png")?;
    tl.set_open(false);
    tl.set_tool("".into());

    // Flashcard quiz overlay
    reset_window_defaults(w);
    let mut card = demo_study_cards().remove(0);
    pack::apply_study(w, Some(&card));
    shot("21_study_question.png")?;
    card.revealed = true;
    card.grade = "partial".into();
    card.feedback = "Close. Say it in your own words next time.".into();
    pack::apply_study(w, Some(&card));
    shot("22_study_answer.png")?;
    pack::apply_study(w, None);

    // #5 Power readout + the status row (worst case: every pill at once)
    reset_window_defaults(w);
    pack::apply_power(w, &demo_power());
    shot("19_power_readout.png")?;
    w.set_muted(true);
    w.set_offline(true);
    w.set_bt_device("AirPods Pro".into());
    shot("19b_status_row_crowded.png")?;
    // Timer countdown keeps a compact clock next to the pills
    reset_window_defaults(w);
    pack::apply_power(
        w,
        &PowerInfo {
            charging: true,
            runtime_min: None,
            ..demo_power()
        },
    );
    w.set_timers_count(1);
    w.set_timer_label("Pasta".into());
    w.set_timer_remaining("04:32".into());
    w.set_timer_progress(0.62);
    shot("19c_timer_with_power.png")?;

    // #1 Wi-Fi setup card
    reset_window_defaults(w);
    pack::apply_wifi(w, &demo_wifi());
    p.set_wifi_qr(synthetic_qr_image());
    p.set_wifi_has_qr(true);
    shot("20_wifi_setup.png")?;
    p.set_wifi_has_qr(false);
    shot("20b_wifi_setup_no_qr.png")?;

    // Settings pages: Display (#7 #8 #6 #12), Modes (#4 #17 #18 #13 #22), Demo views
    reset_window_defaults(w);
    w.set_settings_open(true);
    w.set_settings_tab(2);
    p.set_clock_face("analog".into());
    p.set_slideshow(true);
    shot("21_settings_display.png")?;
    reset_window_defaults(w);
    w.set_settings_open(true);
    w.set_settings_tab(3);
    p.set_sleep_sound("brown_noise".into());
    p.set_tutor_on(true);
    p.set_tutor_lang("German".into());
    p.set_anti_oversleep(true);
    shot("22_settings_modes.png")?;
    reset_window_defaults(w);
    w.set_settings_open(true);
    w.set_simulator_mode(true);
    w.set_settings_tab(4);
    shot("22b_settings_demo_views.png")?;

    // #8 Photo frame slideshow and #12 smart mirror (bundled wallpapers stand in for photos / camera)
    let photos = demo_photo_paths();
    let photo = |idx: usize, mirror: bool| {
        photos
            .get(idx % photos.len().max(1))
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|bytes| pack::decode_cover_crop(&bytes, pw, ph, mirror))
            .map(Image::from_rgb8)
    };
    reset_window_defaults(w);
    if let Some(img) = photo(7, false) {
        p.set_slide_a(img);
        p.set_slideshow_active(true);
        shot("24_slideshow.png")?;
        p.set_slideshow_active(false);
        p.set_slide_a(Image::default());
    } else {
        tracing::warn!("no demo photos found: skipping 24_slideshow.png");
    }
    reset_window_defaults(w);
    p.set_mirror_on(true);
    shot("25b_mirror_starting.png")?;
    if let Some(img) = photo(1, true) {
        p.set_mirror_frame(img);
        p.set_mirror_has_frame(true);
        shot("25_mirror.png")?;
        p.set_mirror_frame(Image::default());
    }

    // #13 Health coach banner (home and over the player, where it must not cover the buttons)
    reset_window_defaults(w);
    p.set_nudge_text(
        "You have been sitting for an hour. Time for a short stretch and a glass of water.".into(),
    );
    shot("26_health_banner.png")?;
    show_demo_player(w, &cover_demo, cover_pal);
    p.set_nudge_text("Time for a glass of water.".into());
    shot("26b_health_banner_player.png")?;

    // #17 Tutor captions (three lines)
    reset_window_defaults(w);
    p.set_tutor_on(true);
    p.set_tutor_lang("German".into());
    p.set_caption_tutor(true);
    w.set_caption_visible(true);
    w.set_caption_original("Ich habe gestern ins Kino gegangen.".into());
    p.set_caption_correction("Ich bin gestern ins Kino gegangen.".into());
    w.set_caption_translated("I went to the cinema yesterday.".into());
    shot("27_tutor_captions.png")?;

    // #18 Dictation notepad (empty and long text)
    reset_window_defaults(w);
    p.set_dictation_active(true);
    shot("28b_dictation_empty.png")?;
    p.set_dictation_text(
        "Shopping list for Saturday: oat milk, two lemons, fresh thyme, salmon fillets and a loaf of sourdough bread. \
         Remind me to call the plumber about the kitchen tap before noon, and to bring the blue folder to the meeting. \
         Also ask Marta whether the cabin is free on the second weekend of January, because the forecast looks good for skiing. \
         Finally, note that the bike needs new brake pads before spring."
            .into(),
    );
    shot("28_dictation.png")?;
    // Longer than the pad: it must stay scrolled to the newest words
    let long_note = format!(
        "{} {}",
        p.get_dictation_text().repeat(2),
        "And that is the end of the note."
    );
    p.set_dictation_text(long_note.into());
    shot("28c_dictation_long_scrolled.png")?;

    // #22 Anti-oversleep challenge on the ringing screen
    reset_window_defaults(w);
    w.set_clock_time("07:00".into());
    w.set_ringing_active(true);
    w.set_ringing_kind("ALARM".into());
    w.set_ringing_label("Morning Wake-up".into());
    pack::apply_challenge(w, Some(&demo_challenge(0.45)));
    shot("29_alarm_challenge.png")?;

    // #25 Touch test (two targets hit, a few tap markers)
    reset_window_defaults(w);
    p.set_touch_test(true);
    p.set_touch_step(2);
    p.set_touch_marks(ModelRc::new(VecModel::from(vec![
        TouchMark { x: 0.085, y: 0.13 },
        TouchMark { x: 0.91, y: 0.115 },
        TouchMark { x: 0.62, y: 0.71 },
    ])));
    p.set_touch_last("Last tap  x 0.620  ·  y 0.710  ·  missed the target".into());
    shot("30_touch_test.png")?;

    // #11 Photo preview with the Scan button
    reset_window_defaults(w);
    w.set_photo_preview_image(dish_demo.clone());
    w.set_photo_preview_has_image(true);
    w.set_photo_preview_open(true);
    shot("31_photo_preview_scan.png")?;

    // #4 Sunrise glow before an alarm (early and nearly full)
    reset_window_defaults(w);
    w.set_clock_time("06:48".into());
    w.set_sunrise_progress(0.35);
    shot("32_sunrise_early.png")?;
    w.set_sunrise_progress(0.95);
    shot("32b_sunrise_full.png")?;

    // Meeting recorder: REC pill on the clock, on a card with every other pill, over the player
    reset_window_defaults(w);
    pack::apply_meeting_state(w, true, false, 252);
    shot("33_meeting_rec_clock.png")?;
    apply_demo_home_data(w);
    p.set_home_page(1);
    w.set_muted(true);
    w.set_offline(true);
    w.set_bt_device("AirPods Pro".into());
    pack::apply_meeting_state(w, true, false, 3725);
    shot("33b_meeting_rec_card_all_pills.png")?;
    w.set_offline(false);
    shot("33i_meeting_rec_card_three_pills.png")?;
    reset_window_defaults(w);
    show_demo_player(w, &cover_demo, cover_pal);
    pack::apply_meeting_state(w, true, false, 252);
    shot("33c_meeting_rec_player.png")?;
    w.set_has_lyrics(true);
    w.set_show_lyrics(true);
    w.set_lyric_prev("Waiting in a car".into());
    w.set_lyric_curr("Waiting for a ride in the dark".into());
    w.set_lyric_next("The night city grows".into());
    shot("33d_meeting_rec_player_lyrics.png")?;
    w.set_show_lyrics(false);
    reset_window_defaults(w);
    pack::apply_meeting_state(w, false, true, 0);
    shot("33e_meeting_summarizing.png")?;
    show_demo_player(w, &cover_demo, cover_pal);
    shot("33f_meeting_summarizing_player.png")?;
    reset_window_defaults(w);
    w.set_night_mode(true);
    pack::apply_meeting_state(w, true, false, 252);
    shot("33g_meeting_rec_night.png")?;

    // "Summary Ready" banner (short and very long title; over the player)
    reset_window_defaults(w);
    p.set_meeting_banner_title("Weekly planning".into());
    p.set_meeting_banner(true);
    shot("34_meeting_banner.png")?;
    p.set_meeting_banner_title(demo_meetings()[0].title.as_str().into());
    shot("34b_meeting_banner_long_title.png")?;
    show_demo_player(w, &cover_demo, cover_pal);
    shot("34c_meeting_banner_player.png")?;

    // Summary overlay: long content, action items (one "Added"), transcript, empty sections
    reset_window_defaults(w);
    let detail = demo_meeting_detail("m-0412");
    let actions = |d: &MeetingDetail, added: usize| {
        ModelRc::new(VecModel::from(pack::meeting_actions(d, |i| i == added)))
    };
    pack::apply_meeting_detail(w, &detail, actions(&detail, usize::MAX));
    shot("35_meeting_summary.png")?;
    let short = MeetingDetail {
        title: "Weekly planning".into(),
        date: "2026-12-07 09:30".into(),
        duration_s: 1105,
        key_points: vec!["The newsletter moves to Thursday.".into()],
        decisions: Vec::new(),
        ..detail.clone()
    };
    pack::apply_meeting_detail(w, &short, actions(&short, 0));
    shot("35b_meeting_summary_actions.png")?;
    pack::apply_meeting_detail(w, &detail, actions(&detail, usize::MAX));
    p.set_meeting_tab(1);
    shot("35c_meeting_transcript.png")?;
    let empty = MeetingDetail {
        id: "m-empty".into(),
        title: "Quick sync".into(),
        date: "2026-12-08 16:20".into(),
        duration_s: 48,
        ..Default::default()
    };
    pack::apply_meeting_detail(w, &empty, actions(&empty, usize::MAX));
    shot("35d_meeting_summary_empty.png")?;
    p.set_meeting_tab(1);
    shot("35e_meeting_transcript_empty.png")?;
    w.set_night_mode(true);
    pack::apply_meeting_detail(w, &short, actions(&short, 0));
    shot("35f_meeting_summary_night.png")?;

    // "Summarized" history in Settings (filled, while recording, empty)
    reset_window_defaults(w);
    w.set_settings_open(true);
    w.set_simulator_mode(true);
    w.set_settings_tab(5);
    pack::apply_meeting_list(w, &demo_meetings());
    shot("36_meeting_history.png")?;
    pack::apply_meeting_state(w, true, false, 252);
    shot("36b_meeting_history_recording.png")?;
    reset_window_defaults(w);
    w.set_settings_open(true);
    w.set_settings_tab(5);
    shot("36c_meeting_history_empty.png")?;
    w.set_simulator_mode(true);
    w.set_settings_tab(4);
    shot("36d_settings_demo_tab.png")?;
    w.set_simulator_mode(false);

    // ---- Pi 5 hardware layer: knob HUD pill, distance-aware clock, travel switch, radar on the stats card ----
    reset_window_defaults(w);
    p.set_hud_text("Volume 58%".into());
    p.set_hud_visible(true);
    shot("37_knob_hud_volume.png")?;
    p.set_hud_text("Knob: Timeline Scrub".into());
    shot("37b_knob_hud_mode.png")?;
    // Status lane: the HUD and a toast side by side, under the Listening badge
    p.set_hud_text("Volume 58%".into());
    p.set_listen_in(true);
    w.set_toast_text("Screen: always on".into());
    w.set_toast_visible(true);
    shot("37e_status_lane_hud_toast.png")?;
    w.set_toast_visible(false);
    p.set_listen_in(false);
    p.set_hud_visible(false);
    p.set_glance_mode(true);
    shot("37c_clock_glance_mode.png")?;
    p.set_glance_mode(false);
    w.set_settings_open(true);
    w.set_settings_tab(0);
    // Settings: the default Carry profile (it replaced the Travel Mode chip; Travel Mode is in the Carry panel).
    p.set_carry_profile("carry".into());
    shot("37d_settings_default_carry_profile.png")?;
    w.set_night_mode(true);
    shot("37d_settings_default_carry_profile_night.png")?;
    w.set_night_mode(false);
    p.set_carry_profile("school".into());
    w.set_settings_open(false);

    // ---- Alarms on screen, knob quick timer, Do Not Disturb ----
    reset_window_defaults(w);
    p.set_next_alarm("06:45".into());
    shot("38_clock_next_alarm.png")?;
    w.set_night_mode(true);
    shot("38b_clock_next_alarm_night.png")?;
    w.set_night_mode(false);
    w.set_has_track(true);
    w.set_track_title("Midnight City".into());
    w.set_track_artist("M83".into());
    w.set_mini_cover_image(mini_demo.clone());
    w.set_has_cover_image(true);
    w.set_track_progress(0.42);
    shot("38c_clock_next_alarm_mini_player.png")?;
    w.set_has_track(false);
    p.set_dnd(true);
    shot("38d_clock_dnd_next_alarm.png")?;
    w.set_night_mode(true);
    p.set_next_alarm("6:45 AM".into());
    shot("38e_clock_dnd_night_12h.png")?;
    w.set_night_mode(false);
    p.set_next_alarm("06:45".into());
    // Every pill at once: the row must still clear the night and gear buttons.
    pack::apply_power(w, &demo_power());
    w.set_offline(true);
    w.set_muted(true);
    w.set_bt_device("AirPods Pro".into());
    shot("38f_clock_dnd_alarm_crowded.png")?;
    w.set_offline(false);
    w.set_muted(false);
    w.set_bt_device("".into());
    reset_window_defaults(w);
    p.set_hud_text("Timer 12 min · click to start".into());
    p.set_hud_visible(true);
    shot("38g_knob_hud_timer.png")?;
    p.set_hud_visible(false);
    w.set_settings_open(true);
    w.set_settings_tab(3);
    p.set_dnd(true);
    p.set_sleep_minutes(30);
    p.set_sleep_sound("rain".into());
    shot("38h_settings_modes_dnd_sleep_timer.png")?;
    w.set_night_mode(true);
    shot("38i_settings_modes_night.png")?;
    w.set_settings_open(false);
    reset_window_defaults(w);

    render_slides(window, w, out_dir, screen, &mini_demo)?;
    render_daily(
        window,
        w,
        out_dir,
        screen,
        &mini_demo,
        &cover_demo,
        cover_pal,
    )?;
    tools_demo::render_tools(window, w, out_dir)?;
    tools_demo::render_school(window, w, out_dir)
}

/// The daily helper views (50..58): login code banner, QR drop, guest Wi-Fi, clipboard, call sign,
/// quick card, sunrise, listen-in badge and the PC chat panel.
fn render_daily(
    window: &MinimalSoftwareWindow,
    w: &MainWindow,
    out_dir: &Path,
    screen: (u32, u32),
    mini_cover: &Image,
    cover: &Image,
    cover_pal: palette::CoverPalette,
) -> Result<()> {
    use slint::platform::{PointerEventButton, WindowEvent};
    let shot = |name: &str| render_to_png(window, &out_dir.join(name));
    let p = w.global::<Pack>();
    let logical_w = screen.0 as f32 / pack::scale_for(screen.1);
    let tap = |x: f32, y: f32| {
        let pos = slint::LogicalPosition::new(x, y);
        let win = w.window();
        win.dispatch_event(WindowEvent::PointerPressed {
            position: pos,
            button: PointerEventButton::Left,
        });
        win.dispatch_event(WindowEvent::PointerReleased {
            position: pos,
            button: PointerEventButton::Left,
        });
        win.dispatch_event(WindowEvent::PointerExited);
    };
    let mut d = daily::DailyUi::default();
    let demo_player = |on: bool| {
        w.set_has_track(on);
        w.set_player_expanded(false);
        w.set_playing(true);
        w.set_track_title("Midnight City".into());
        w.set_track_artist("M83".into());
        w.set_mini_cover_image(mini_cover.clone());
        w.set_has_cover_image(true);
        w.set_track_progress(0.42);
    };
    let now = daily::now_ms();

    // Login code banner: fresh, just extended, nearly over, over the player
    reset_window_defaults(w);
    apply_demo_home_data(w);
    d.show_login(
        w,
        "482913",
        "noreply@github.com",
        "GitHub",
        now + 52_000,
        now,
    );
    shot("50_login_code.png")?;
    p.set_login_extended(true);
    shot("50b_login_code_extended.png")?;
    p.set_login_extended(false);
    d.show_login(
        w,
        "482913",
        "noreply@github.com",
        "GitHub",
        now + 6_000,
        now,
    );
    p.set_login_frac(0.1);
    shot("50c_login_code_low.png")?;
    reset_window_defaults(w);
    demo_player(true);
    d.show_login(
        w,
        "48291305",
        "",
        "A very long service name that has to be cut short somewhere",
        now + 28_000,
        now,
    );
    shot("50d_login_code_8_digits_player.png")?;
    d.clear_login(w);

    // QR drop (link), long text, guest Wi-Fi
    reset_window_defaults(w);
    show_demo_qr_drop(w, &mut d, DEMO_QR_LINK);
    shot("51_qr_drop.png")?;
    show_demo_qr_drop(w, &mut d, "Meeting notes: the quarterly planning moves to Thursday 14:30 in room B2, bring the updated budget sheet and the printed roadmap for the review.");
    shot("51b_qr_drop_long_text.png")?;
    d.show_guest_wifi(w, "Homepot Guest", "welcome-2026", "");
    p.set_qr_image(synthetic_qr_image());
    p.set_qr_has_image(true);
    shot("51c_guest_wifi.png")?;
    d.show_guest_wifi(
        w,
        "The Very Long Guest Network Name 5G",
        "correct-horse-battery-staple-2026",
        "",
    );
    p.set_qr_has_image(false);
    shot("51d_guest_wifi_no_qr_long.png")?;
    d.close_qr(w);

    // Clipboard history, action sheet, empty
    reset_window_defaults(w);
    let mut clip = demo_clipboard();
    clip.extend(demo_clipboard());
    d.apply_clipboard(w, &clip);
    p.set_clip_open(true);
    shot("52_clipboard.png")?;
    tap(logical_w * 0.25, 70.0);
    shot("52b_clipboard_actions.png")?;
    p.set_clip_open(false);
    d.apply_clipboard(w, &[]);
    p.set_clip_open(true);
    shot("52c_clipboard_empty.png")?;
    p.set_clip_open(false);

    // On a call: plain, with the mini player bar, recording, full player open, night
    reset_window_defaults(w);
    d.set_in_call(w, true);
    shot("53_call_sign.png")?;
    demo_player(true);
    shot("53b_call_sign_player_bar.png")?;
    pack::apply_meeting_state(w, true, false, 95);
    shot("53c_call_sign_recording.png")?;
    pack::apply_meeting_state(w, false, false, 0);
    w.set_night_mode(true);
    shot("53d_call_sign_night.png")?;
    w.set_night_mode(false);
    show_demo_player(w, cover, cover_pal);
    shot("53e_call_pill_full_player.png")?;
    d.set_in_call(w, false);

    // Quick card
    reset_window_defaults(w);
    apply_demo_home_data(w);
    d.show_quick_card(w, "Conversion", &demo_quick_card_lines());
    shot("54_quick_card.png")?;
    d.show_quick_card(w, "Time in Tokyo", &["22:42".to_string()]);
    shot("54b_quick_card_one_line.png")?;
    d.close_quick_card(w);

    // Sunrise glow behind the clock (early and nearly full)
    reset_window_defaults(w);
    apply_demo_home_data(w);
    w.set_sunrise_progress(0.3);
    d.apply_sunrise(w, 0.35, [255, 150, 60]);
    shot("55_sunrise_early.png")?;
    w.set_sunrise_progress(1.0);
    d.apply_sunrise(w, 1.0, [255, 205, 120]);
    shot("55b_sunrise_full.png")?;
    w.set_sunrise_progress(0.0);

    // Listen-in badge: on the clock, over a banner and over the call sign
    reset_window_defaults(w);
    apply_demo_home_data(w);
    d.set_listen_in(w, true);
    shot("56_listen_in.png")?;
    p.set_meeting_banner_title("Weekly planning".into());
    p.set_meeting_banner(true);
    shot("56b_listen_in_banner.png")?;
    p.set_meeting_banner(false);
    d.set_in_call(w, true);
    shot("56c_listen_in_call.png")?;
    d.set_in_call(w, false);
    d.set_listen_in(w, false);

    // PC chat: panel, and the entry buttons on the PC / notification slides
    reset_window_defaults(w);
    for (text, out) in demo_chat() {
        d.add_chat(w, text, out, "14:07");
    }
    p.set_chat_open(true);
    shot("57_chat.png")?;
    p.set_chat_open(false);
    p.set_chat(ModelRc::default());
    p.set_chat_open(true);
    shot("57b_chat_empty.png")?;
    p.set_chat_open(false);
    reset_window_defaults(w);
    apply_demo_home_data(w);
    let mut sui = slides::SlidesUi::default();
    slides::apply_demo(w, &mut sui);
    p.set_slide(slides::SLIDE_PC);
    shot("58_pc_slide_chat_button.png")?;
    p.set_slide(slides::SLIDE_NOTIFICATIONS);
    shot("58b_notifications_clipboard_button.png")?;
    p.set_notes(ModelRc::default());
    shot("58c_notifications_empty_clipboard_button.png")?;
    reset_window_defaults(w);
    Ok(())
}

/// The top-level carousel slides (40..46) with demo data, plus the states behind a tap.
fn render_slides(
    window: &MinimalSoftwareWindow,
    w: &MainWindow,
    out_dir: &Path,
    screen: (u32, u32),
    mini_cover: &Image,
) -> Result<()> {
    use slint::platform::{PointerEventButton, WindowEvent};
    let shot = |name: &str| render_to_png(window, &out_dir.join(name));
    let p = w.global::<Pack>();
    let logical_w = screen.0 as f32 / pack::scale_for(screen.1);
    let tap = |x: f32, y: f32| {
        let pos = slint::LogicalPosition::new(x, y);
        let win = w.window();
        win.dispatch_event(WindowEvent::PointerPressed {
            position: pos,
            button: PointerEventButton::Left,
        });
        win.dispatch_event(WindowEvent::PointerReleased {
            position: pos,
            button: PointerEventButton::Left,
        });
        win.dispatch_event(WindowEvent::PointerExited);
    };

    reset_window_defaults(w);
    apply_demo_home_data(w);
    let mut sui = slides::SlidesUi::default();
    slides::apply_demo(w, &mut sui);
    slides::apply_demo_weather(w, 2, false);
    w.set_weather_city("Prague".into());

    // Home slide: clock, glance line (next event, parcel) and the playback bar
    w.set_has_track(true);
    w.set_player_expanded(false);
    w.set_playing(true);
    w.set_track_title("Midnight City".into());
    w.set_track_artist("M83".into());
    w.set_mini_cover_image(mini_cover.clone());
    w.set_has_cover_image(true);
    w.set_track_progress(0.42);
    shot("40_slide_home.png")?;
    w.set_has_track(false);
    shot("40b_slide_home_no_player.png")?;

    p.set_slide(slides::SLIDE_PC);
    shot("41_slide_pc.png")?;
    let now = Local::now();
    sui.on_telemetry(w, None, None, 0, 0, 0, 0, false, now);
    shot("41b_slide_pc_offline.png")?;
    slides::apply_demo(w, &mut sui);

    p.set_slide(slides::SLIDE_NOTIFICATIONS);
    shot("42_slide_notifications.png")?;
    slides::apply_notes(w, &[], now);
    shot("42b_slide_notifications_empty.png")?;

    p.set_slide(slides::SLIDE_WEATHER);
    for (name, scene, night) in [
        ("43_weather_rain.png", 5, false),
        ("43b_weather_clear_night.png", 1, true),
        ("43c_weather_snow.png", 6, false),
        ("43d_weather_clear_day.png", 0, false),
        ("43e_weather_fog.png", 4, false),
        ("43f_weather_storm_night.png", 7, true),
        ("43g_weather_partly_cloudy.png", 2, false),
        ("43h_weather_overcast.png", 3, false),
    ] {
        slides::apply_demo_weather(w, scene, night);
        shot(name)?;
    }
    w.set_night_mode(true);
    slides::apply_demo_weather(w, 5, true);
    shot("43i_weather_rain_night_mode.png")?;
    w.set_night_mode(false);
    // The last fetch failed: the numbers are from an earlier one.
    slides::apply_demo_weather(w, 6, false);
    p.set_wx_note("Offline · from 06:00".into());
    shot("43j_weather_snow_offline.png")?;

    // Cheat sheets and markets: tools opened from the Tools / Info slide.
    p.set_slide(slides::SLIDE_TOOLS);
    shot("47_slide_tools.png")?;
    let tl = w.global::<Tools>();
    let show_tool = |id: &str| {
        tl.set_tool("".into());
        tl.set_tool(id.into());
        tl.set_open(!id.is_empty());
    };
    show_tool("cheats");
    shot("44_cheatsheet_pinout.png")?;
    slides::apply_sheet_view(w, &slides::demo_sheet_view("desktop-mode-keys.md"));
    shot("44b_cheatsheet_keys.png")?;
    slides::apply_sheet_view(
        w,
        &crate::services::slides::CheatsheetView {
            name: "breadboard-wiring.png".into(),
            title: "breadboard wiring".into(),
            kind: "image".into(),
            ..Default::default()
        },
    );
    slides::apply_sheet_image(w, Some(slides::demo_sheet_image()));
    shot("44c_cheatsheet_image.png")?;
    slides::apply_sheets(w, &[]);
    slides::clear_sheet(w);
    shot("44d_cheatsheets_empty.png")?;
    show_tool("");

    p.set_slide(slides::SLIDE_DECK);
    shot("45_deck.png")?;
    // Restart PC (3rd tile): asks first
    let tile_w = (logical_w - 28.0 - 3.0 * 8.0) / 4.0;
    tap(14.0 + 2.0 * (tile_w + 8.0) + tile_w / 2.0, 110.0);
    shot("45b_deck_restart_confirm.png")?;

    p.set_slide(slides::SLIDE_TOOLS);
    show_tool("markets");
    shot("46_markets.png")?;
    // Tap a watchlist row: remove confirm
    let list_x = 14.0 + (176.0f32).min(logical_w * 0.33) + 8.0;
    tap(list_x + 40.0, 54.0 + 60.0);
    shot("46c_markets_remove_confirm.png")?;
    show_tool("markets");
    // "Add": the mini keyboard with a ticker typed
    tap(logical_w - 16.0 - 22.0, 29.0);
    for k in ["T", "S", "L", "A"] {
        sui.ticker_key(w, k);
    }
    shot("46b_markets_keyboard.png")?;
    tap(logical_w - 120.0, 30.0); // Cancel
    let mut stale = slides::demo_markets(Local::now() - chrono::Duration::minutes(40));
    stale.stale = true;
    slides::apply_markets(w, &stale, Local::now());
    show_tool("markets");
    shot("46d_markets_offline.png")?;
    sui.ticker_key(w, "clear");
    show_tool("");
    p.set_slide(0);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn wallpaper_is_cropped_to_cover_the_screen() {
        // A wide and a tall source both come out at exactly the screen size.
        for (sw, sh) in [(800u32, 480u32), (300, 900), (480, 320)] {
            let src = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
                sw,
                sh,
                image::Rgb([40, 90, 60]),
            ));
            let mut png = std::io::Cursor::new(Vec::new());
            src.write_to(&mut png, image::ImageFormat::Png).unwrap();
            let buf = decode_wallpaper(png.get_ref(), 480, 320).expect("decodes");
            assert_eq!((buf.width(), buf.height()), (480, 320));
            assert_eq!(
                buf.as_slice()[0],
                slint::Rgb8Pixel {
                    r: 40,
                    g: 90,
                    b: 60
                }
            );
        }
        assert!(decode_wallpaper(b"not an image", 480, 320).is_none());
    }

    #[test]
    fn clock_formatting_24h_and_12h() {
        let dt = Local.with_ymd_and_hms(2026, 12, 7, 15, 5, 0).unwrap();
        let (t24, a24, d24) = format_clock(dt, true);
        assert_eq!(t24, "15:05");
        assert_eq!(a24, "");
        assert_eq!(d24, "Monday, Dec 7");

        let (t12, a12, _) = format_clock(dt, false);
        assert_eq!(t12, "3:05");
        assert_eq!(a12, "PM");
    }

    #[test]
    fn duration_and_countdown_formatting() {
        assert_eq!(format_duration(94.0), "1:34");
        assert_eq!(format_duration(3661.0), "1:01:01");
        assert_eq!(format_countdown(272), "04:32");
        assert_eq!(format_countdown(3723), "01:02:03");
        assert_eq!(format_step_timer(240), "04:00 timer");
    }

    #[test]
    fn synced_lyric_selection() {
        let lines = vec![
            LyricLine {
                t_s: 10.0,
                text: "First line".into(),
            },
            LyricLine {
                t_s: 20.0,
                text: "Second line".into(),
            },
            LyricLine {
                t_s: 30.0,
                text: "Third line".into(),
            },
        ];
        assert_eq!(
            active_lyric_triplet(&lines, 5.0),
            (true, "".into(), "♪".into(), "First line".into())
        );
        assert_eq!(
            active_lyric_triplet(&lines, 20.5),
            (
                true,
                "First line".into(),
                "Second line".into(),
                "Third line".into()
            )
        );
        assert_eq!(
            active_lyric_triplet(&lines, 35.0),
            (true, "Second line".into(), "Third line".into(), "".into())
        );
    }

    #[test]
    fn synthetic_cover_decodes_and_extracts_palette() {
        let bytes = synthetic_cover_bytes();
        let (buf, pal) = decode_cover_image(&bytes, COVER_SIZE_PX, COVER_RADIUS_PX).unwrap();
        assert_eq!((buf.width(), buf.height()), (COVER_SIZE_PX, COVER_SIZE_PX));
        assert_eq!(buf.as_slice()[0].a, 0);
        let mid = (COVER_SIZE_PX / 2) as usize;
        assert_eq!(buf.as_slice()[mid * COVER_SIZE_PX as usize + mid].a, 255);
        assert_ne!(pal, palette::CoverPalette::FALLBACK);

        let (full, mini, pal2) = decode_cover_pair(&bytes).unwrap();
        assert_eq!(
            (full.width(), full.height()),
            (COVER_SIZE_PX, COVER_SIZE_PX)
        );
        assert_eq!(
            (mini.width(), mini.height()),
            (MINI_COVER_SIZE_PX, MINI_COVER_SIZE_PX)
        );
        assert_eq!(mini.as_slice()[0].a, 0);
        assert_eq!(pal, pal2);
    }

    #[test]
    fn dish_photo_decodes_within_bounds() {
        let bytes = synthetic_dish_photo_bytes();
        let buf = decode_recipe_photo(&bytes).unwrap();
        assert!(buf.width() <= RECIPE_PHOTO_MAX_W);
        assert!(buf.height() <= RECIPE_PHOTO_MAX_H);
        assert_eq!(buf.as_slice()[0].a, 0);
    }

    #[tokio::test]
    async fn ui_events_and_callbacks_wire_correctly() {
        use slint::Model;

        let _window = ensure_offscreen_platform(480, 320);
        let win = MainWindow::new().unwrap();
        let bus = Bus::new();
        let mut cmd_rx = bus.subscribe_commands();
        let (settings_tx, _settings_rx) = watch::channel(UiSettings::default());

        let state = Rc::new(RefCell::new(UiState {
            bus: bus.clone(),
            rt: tokio::runtime::Handle::current(),
            http: reqwest::Client::new(),
            settings: UiSettings::default(),
            settings_tx,
            night_mode: false,
            sunrise_progress: 0.0,
            backlight: backlight::BacklightController::with_sysfs(0.85, None, Instant::now()),
            track: None,
            cover_url: String::new(),
            cover_gen: 0,
            cover_palette: None,
            lyrics: Vec::new(),
            pos_s: 0.0,
            dur_s: 0.0,
            timers: Vec::new(),
            recipe: None,
            recipe_step: 0,
            recipe_image_url: String::new(),
            recipe_photo_gen: 0,
            toast_gen: 0,
            last_time_str: String::new(),
            last_ampm_str: String::new(),
            last_date_str: String::new(),
            pack: pack::PackState::new((480, 320)),
            slides: slides::SlidesUi::default(),
            daily: daily::DailyUi::default(),
            tools: tools::ToolsUi::default(),
        }));
        pack::PackState::install(&state.borrow().pack, &win);
        wire_callbacks(&state, &win);

        // New clock/home events
        {
            let mut st = state.borrow_mut();
            st.handle_event(&win, Event::Offline(true));
            assert!(win.get_offline());
            st.handle_event(&win, Event::MorningBadge("Package arrives today".into()));
            assert_eq!(win.get_morning_badge(), "Package arrives today");
            st.handle_event(&win, Event::SunriseProgress(0.6));
            assert!((win.get_sunrise_progress() - 0.6).abs() < 1e-4);
        }

        // Pi 5 hardware layer events
        {
            let mut st = state.borrow_mut();
            st.handle_event(
                &win,
                Event::KnobHud {
                    mode: "Volume".into(),
                    text: "Volume 58%".into(),
                },
            );
            let pk = win.global::<Pack>();
            assert!(pk.get_hud_visible());
            assert_eq!(pk.get_hud_text(), "Volume 58%");
            st.handle_event(
                &win,
                Event::DistanceUi {
                    glance: true,
                    touch: false,
                },
            );
            assert!(pk.get_glance_mode() && !pk.get_touch_mode());
            st.handle_event(&win, Event::TravelMode(true));
            assert!(pk.get_travel_mode());
            st.handle_event(
                &win,
                Event::RadarPresence {
                    present: true,
                    target: crate::bus::TargetKind::Dog,
                    distance_cm: 90,
                    moving: None,
                    stationary: None,
                    confidence: 0.8,
                },
            );
            assert_eq!(pk.get_radar_text(), "dog 90 cm");
        }
        // The Travel Mode switch (Carry panel) sends the command.
        while cmd_rx.try_recv().is_ok() {}
        win.global::<Pack>().invoke_set_travel(true);
        assert_eq!(cmd_rx.try_recv().ok(), Some(Command::SetTravelMode(true)));

        // Multi-timers sorted by ends_at + recipe_active_timer
        let now = Local::now();
        {
            let mut st = state.borrow_mut();
            st.handle_event(
                &win,
                Event::Timers(vec![
                    Timer {
                        id: 2,
                        label: "Sauce".into(),
                        ends_at: now + chrono::Duration::seconds(600),
                        total_s: 900,
                    },
                    Timer {
                        id: 1,
                        label: "Pasta".into(),
                        ends_at: now + chrono::Duration::seconds(120),
                        total_s: 300,
                    },
                ]),
            );
            assert_eq!(win.get_timers_count(), 2);
            assert_eq!(win.get_timer_label(), "Pasta");
            assert_eq!(win.get_second_timer_label(), "Sauce");
            assert!(!win.get_recipe_active_timer().is_empty());
        }

        // Recipe ingredients & callbacks
        {
            let mut st = state.borrow_mut();
            st.handle_event(
                &win,
                Event::Recipe(Some(Recipe {
                    title: "Salmon".into(),
                    source: "test".into(),
                    image_url: String::new(),
                    servings: "2 serv".into(),
                    total_time: "20 min".into(),
                    ingredients: vec!["2 fillets".into(), "1 tbsp butter".into()],
                    steps: vec![crate::bus::RecipeStep {
                        text: "Sear".into(),
                        timer_s: Some(240),
                    }],
                })),
            );
            assert!(win.get_recipe_visible());
            assert_eq!(win.get_recipe_ingredients().row_count(), 2);
            assert_eq!(win.get_recipe_step_timer(), "04:00 timer");
        }

        // Player & Recipe touch callbacks emit expected Bus Commands
        win.invoke_prev_track();
        win.invoke_toggle_play();
        win.invoke_next_track();
        win.invoke_recipe_start_timer();
        win.invoke_recipe_speak();
        win.invoke_recipe_scale(2.0);
        win.invoke_recipe_toggle_units();
        win.invoke_recipe_save();

        let mut received = Vec::new();
        while let Ok(cmd) = cmd_rx.try_recv() {
            received.push(cmd);
        }
        assert_eq!(
            received,
            vec![
                Command::MusicPrev,
                Command::MusicTogglePlay,
                Command::MusicNext,
                Command::RecipeStartStepTimer,
                Command::RecipeSpeakStep,
                Command::RecipeScale(2.0),
                Command::RecipeToggleUnits,
                Command::RecipeSave,
            ]
        );

        // ---- 24-feature pack: events reach the Pack global ----
        let pk = win.global::<Pack>();
        {
            let mut st = state.borrow_mut();
            st.handle_event(
                &win,
                Event::UiPrefs(UiPrefs {
                    clock_face: "analog".into(),
                    slideshow: true,
                    slideshow_interval_s: 9,
                    health_coach: true,
                    anti_oversleep: true,
                    auto_location: true,
                    dnd: true,
                    sleep_minutes: 45,
                    sleep_sound: "ocean".into(),
                    bedtime: true,
                    carry_profile: "carry".into(),
                }),
            );
            assert!(
                pk.get_dnd() && pk.get_bedtime(),
                "the DND pill and the Bedtime tile follow the prefs"
            );
            assert_eq!(
                pk.get_carry_profile(),
                "carry",
                "the Carry switch and the Settings chip follow the prefs"
            );
            assert_eq!(pk.get_sleep_minutes(), 45);
            assert_eq!(pk.get_clock_face(), "analog");
            assert!(
                pk.get_slideshow()
                    && pk.get_health_coach()
                    && pk.get_anti_oversleep()
                    && pk.get_auto_location()
            );
            // An unknown face from a newer service falls back to the default look.
            st.handle_event(
                &win,
                Event::UiPrefs(UiPrefs {
                    clock_face: "sundial".into(),
                    ..UiPrefs::default()
                }),
            );
            assert_eq!(pk.get_clock_face(), "modern");
            // A face that was removed (an old prefs file) also falls back to Modern.
            st.handle_event(
                &win,
                Event::UiPrefs(UiPrefs {
                    clock_face: "flip".into(),
                    ..UiPrefs::default()
                }),
            );
            assert_eq!(pk.get_carry_profile(), "school");
            st.handle_event(
                &win,
                Event::UiPrefs(UiPrefs {
                    carry_profile: "teleport".into(),
                    ..UiPrefs::default()
                }),
            );
            assert_eq!(
                pk.get_carry_profile(),
                "school",
                "an unknown profile falls back to School"
            );
            assert_eq!(pk.get_clock_face(), "modern");
            assert!(!pk.get_slideshow());

            st.handle_event(&win, Event::Power(demo_power()));
            assert!(pk.get_power_available());
            assert_eq!(pk.get_power_percent(), 82);
            assert_eq!(pk.get_power_text(), "7.4 W · 3:12 left");
            assert_eq!(pk.get_stats_battery().row_count(), 6);
            st.handle_event(&win, Event::Power(PowerInfo::default()));
            assert!(!pk.get_power_available());
            assert_eq!(pk.get_stats_battery().row_count(), 0);
            st.handle_event(&win, Event::SystemStats(demo_stats()));
            assert_eq!(pk.get_stats_system().row_count(), 7);
            assert_eq!(
                pk.get_stats_system().row_data(6).unwrap().value,
                "192.168.1.42"
            );

            let (events, tasks) = demo_agenda();
            st.handle_event(&win, Event::Agenda { events, tasks });
            assert_eq!(pk.get_agenda_events().row_count(), 4);
            assert_eq!(pk.get_agenda_events().row_data(0).unwrap().label, "09:30");
            assert_eq!(pk.get_agenda_tasks().row_count(), 3);

            // Wi-Fi card: a missing QR file must not break the card.
            st.handle_event(
                &win,
                Event::WifiSetup(WifiSetupInfo {
                    qr_path: "/nonexistent/qr.png".into(),
                    ..demo_wifi()
                }),
            );
            assert!(pk.get_wifi_active());
            assert!(!pk.get_wifi_has_qr());
            assert_eq!(pk.get_wifi_ssid(), "Homepot-Setup");
            st.handle_event(&win, Event::WifiSetup(WifiSetupInfo::default()));
            assert!(!pk.get_wifi_active());

            st.handle_event(&win, Event::SleepSound("rain".into()));
            assert_eq!(pk.get_sleep_sound(), "rain");
            st.handle_event(&win, Event::HealthNudge("Time to stretch".into()));
            assert_eq!(pk.get_nudge_text(), "Time to stretch");

            st.handle_event(
                &win,
                Event::Tutor {
                    on: true,
                    lang: "German".into(),
                },
            );
            assert!(pk.get_tutor_on());
            assert_eq!(pk.get_tutor_lang(), "German");
            st.handle_event(
                &win,
                Event::TutorCaption {
                    heard: "Ich habe gegangen".into(),
                    correction: "Ich bin gegangen".into(),
                    translation: "I went".into(),
                },
            );
            assert!(win.get_caption_visible() && pk.get_caption_tutor());
            assert_eq!(win.get_caption_original(), "Ich habe gegangen");
            assert_eq!(pk.get_caption_correction(), "Ich bin gegangen");
            assert_eq!(win.get_caption_translated(), "I went");
            // The plain two-line translator caption still works and drops the tutor line.
            st.handle_event(
                &win,
                Event::Caption {
                    original: "Ahoj".into(),
                    translated: "Hello".into(),
                },
            );
            assert!(win.get_caption_visible() && !pk.get_caption_tutor());
            assert_eq!(pk.get_caption_correction(), "");
            st.handle_event(
                &win,
                Event::Caption {
                    original: String::new(),
                    translated: String::new(),
                },
            );
            assert!(!win.get_caption_visible());

            st.handle_event(
                &win,
                Event::Dictation {
                    active: true,
                    text: "Buy milk".into(),
                },
            );
            assert!(pk.get_dictation_active());
            assert_eq!(pk.get_dictation_text(), "Buy milk");
            st.handle_event(
                &win,
                Event::Dictation {
                    active: false,
                    text: String::new(),
                },
            );
            assert!(!pk.get_dictation_active());

            st.handle_event(&win, Event::AlarmChallenge(Some(demo_challenge(0.5))));
            assert!(pk.get_challenge_active());
            assert_eq!(pk.get_challenge_question(), "17 + 26 = ?");
            assert_eq!(pk.get_challenge_choices().row_count(), 4);
            assert!((pk.get_challenge_face() - 0.5).abs() < 1e-4);
            st.handle_event(&win, Event::AlarmChallenge(None));
            assert!(!pk.get_challenge_active());

            // Mirror with a frame file that does not exist yet: view opens, no frame, no panic.
            st.handle_event(
                &win,
                Event::Mirror {
                    on: true,
                    frame_path: "/nonexistent/mirror.jpg".into(),
                },
            );
            assert!(pk.get_mirror_on() && !pk.get_mirror_has_frame());
            assert!(!win.get_home_clean());
            st.handle_event(
                &win,
                Event::Mirror {
                    on: false,
                    frame_path: String::new(),
                },
            );
            assert!(!pk.get_mirror_on());

            st.handle_event(&win, Event::TouchTest(true));
            assert!(pk.get_touch_test());
            assert!(!win.get_home_clean());
            st.handle_event(&win, Event::TouchTest(false));
            assert!(!pk.get_touch_test());
            st.handle_event(&win, Event::FramePhotos(vec!["/nonexistent/a.jpg".into()]));
        }

        // Photo frame: starts only on the plain home screen with the preference on; anything else stops it.
        // The recipe from above is closed and its timers are done, as a user would before the home screen is plain again.
        {
            let mut st = state.borrow_mut();
            st.handle_event(&win, Event::Recipe(None));
            st.handle_event(&win, Event::Timers(vec![]));
            assert!(!win.get_recipe_visible() && win.get_timers_count() == 0);
        }
        {
            let st = state.borrow();
            let mut ps = st.pack.borrow_mut();
            ps.set_pref_local(&win, "slideshow", "true");
            ps.set_photos(
                &win,
                vec!["/nonexistent/a.jpg".into(), "/nonexistent/b.jpg".into()],
            );
            assert!(win.get_home_clean());
            let photo = SharedPixelBuffer::<Rgb8Pixel>::new(8, 8);
            let gen_id = ps.slide_gen();
            ps.slide_loaded(&win, gen_id, "/nonexistent/a.jpg", Some(photo.clone()));
            assert!(pk.get_slideshow_active() && !pk.get_slide_front_b());
            ps.slide_loaded(&win, gen_id, "/nonexistent/b.jpg", Some(photo));
            assert!(pk.get_slide_front_b());
            ps.tick_slideshow(&win, Instant::now());
            assert!(pk.get_slideshow_active());
            win.set_settings_open(true);
            ps.tick_slideshow(&win, Instant::now());
            assert!(!pk.get_slideshow_active());
            win.set_settings_open(false);
            ps.set_pref_local(&win, "slideshow", "false");
        }

        // ---- Deliveries card, Travel Board card, flashcard quiz ----
        {
            while cmd_rx.try_recv().is_ok() {}
            let rows_of = |n| {
                (0..n)
                    .map(|i| pk.get_parcels().row_data(i).unwrap())
                    .collect::<Vec<_>>()
            };
            state
                .borrow_mut()
                .handle_event(&win, Event::PackagesUpdated(demo_packages()));
            assert_eq!(
                pk.get_parcels().row_count(),
                pack::PARCEL_ROWS,
                "only the rows that fit"
            );
            assert_eq!(
                pk.get_parcels_headline(),
                "Raspberry Pi 5 \u{2014} Out for Delivery Today"
            );
            assert_eq!(pk.get_parcels_note(), "4 active");
            let rows = rows_of(3);
            assert_eq!(
                (rows[0].status.as_str(), rows[0].tone),
                ("Out for Delivery Today", 1)
            );
            assert_eq!(rows[1].tone, 3);
            assert_eq!(rows[2].tone, 0);
            state
                .borrow_mut()
                .handle_event(&win, Event::PackagesUpdated(Vec::new()));
            assert_eq!(pk.get_parcels().row_count(), 0);
            assert_eq!(pk.get_parcels_headline(), "");

            state
                .borrow_mut()
                .handle_event(&win, Event::TravelUpdated(demo_trips()));
            let trips = pk.get_trips();
            assert_eq!(trips.row_count(), 3);
            let t0 = trips.row_data(0).unwrap();
            assert_eq!(
                (t0.title.as_str(), t0.detail.as_str(), t0.status.as_str()),
                ("FR1234", "T2 \u{b7} Gate B14", "Delayed 25 min")
            );
            assert!(
                t0.late
                    && t0.route.as_str() == "Madrid \u{2192} Dublin"
                    && t0.countdown.starts_with("Leave")
            );
            let t1 = trips.row_data(1).unwrap();
            assert_eq!(t1.detail, "Platform 7");
            assert!(!t1.late);
            let t2 = trips.row_data(2).unwrap();
            assert_eq!(
                (t2.title.as_str(), t2.route.as_str(), t2.detail.as_str()),
                ("Weekend in Lisbon", "Lisbon", "")
            );

            let mut card = demo_study_cards().remove(0);
            assert!(!pk.get_study_open());
            state
                .borrow_mut()
                .handle_event(&win, Event::StudyCard(Some(card.clone())));
            assert!(pk.get_study_open() && !pk.get_study_revealed());
            assert_eq!(pk.get_study_position(), "1 / 3");
            assert!(
                !win.get_home_clean(),
                "the photo frame must not start under the quiz"
            );
            card.revealed = true;
            card.grade = "correct".into();
            state
                .borrow_mut()
                .handle_event(&win, Event::StudyCard(Some(card)));
            assert!(pk.get_study_revealed());
            assert_eq!(pk.get_study_grade(), "correct");
            pk.invoke_study_reveal();
            pk.invoke_study_next();
            pk.invoke_study_close();
            state
                .borrow_mut()
                .handle_event(&win, Event::StudyCard(None));
            assert!(!pk.get_study_open());
            assert!(win.get_home_clean());

            state.borrow_mut().handle_event(
                &win,
                Event::PhotoPreview {
                    path: "/nonexistent/cards.jpg".into(),
                },
            );
            win.invoke_photo_action("flashcards".into());
            assert!(!win.get_photo_preview_open());
            let mut got = Vec::new();
            while let Ok(c) = cmd_rx.try_recv() {
                got.push(c);
            }
            assert_eq!(
                got,
                vec![
                    Command::StudyReveal,
                    Command::StudyNext,
                    Command::StudyClose,
                    Command::MakeFlashcards {
                        path: "/nonexistent/cards.jpg".into()
                    },
                ]
            );
        }

        // ---- 24-feature pack: touches send exactly the agreed commands ----
        while cmd_rx.try_recv().is_ok() {}
        state
            .borrow_mut()
            .handle_event(&win, Event::TouchTest(true));
        state.borrow_mut().handle_event(
            &win,
            Event::PhotoPreview {
                path: "/nonexistent/photo.jpg".into(),
            },
        );
        assert!(win.get_photo_preview_open());
        win.invoke_photo_action("scan".into());
        assert!(!win.get_photo_preview_open());
        pk.invoke_set_pref("clock_face".into(), "analog".into());
        assert_eq!(pk.get_clock_face(), "analog");
        pk.invoke_set_pref("clock_face".into(), "neon".into()); // removed face: rejected, nothing is sent
        assert_eq!(pk.get_clock_face(), "analog");
        pk.invoke_set_pref("clock_face".into(), "sundial".into()); // rejected: nothing is sent
        pk.invoke_set_pref("auto_location".into(), "true".into());
        // Settings: the default Carry profile (shown at once, saved by the prefs service); Travel is no profile.
        pk.invoke_set_pref("carry_profile".into(), "carry".into());
        assert_eq!(pk.get_carry_profile(), "carry");
        pk.invoke_set_pref("carry_profile".into(), "travel".into()); // rejected: nothing is sent
        assert_eq!(pk.get_carry_profile(), "carry");
        pk.invoke_sleep_sound_pick("ocean".into());
        assert_eq!(pk.get_sleep_sound(), "ocean");
        pk.invoke_sleep_sound_pick("".into());
        pk.invoke_set_mirror(true);
        pk.invoke_set_mirror(false);
        pk.invoke_dismiss_nudge();
        assert_eq!(pk.get_nudge_text(), "");
        pk.invoke_set_tutor(true, "Czech".into());
        assert_eq!(pk.get_tutor_lang(), "Czech");
        pk.invoke_start_dictation();
        pk.invoke_dictation_save();
        pk.invoke_dictation_cancel();
        pk.invoke_alarm_answer("43".into());
        pk.invoke_touch_tap(0.08, 0.12); // first target (top-left)
        assert_eq!(pk.get_touch_step(), 1);
        pk.invoke_touch_tap(0.5, 0.5); // not the second target
        assert_eq!(pk.get_touch_step(), 1);
        assert_eq!(pk.get_touch_marks().row_count(), 2);
        pk.invoke_touch_done();
        assert!(!pk.get_touch_test());

        let mut received = Vec::new();
        while let Ok(cmd) = cmd_rx.try_recv() {
            received.push(cmd);
        }
        let pref = |key: &str, value: &str| Command::SetUiPref {
            key: key.into(),
            value: value.into(),
        };
        assert_eq!(
            received,
            vec![
                Command::ScanDocument {
                    path: "/nonexistent/photo.jpg".into()
                },
                pref("clock_face", "analog"),
                pref("auto_location", "true"),
                pref("carry_profile", "carry"),
                Command::SleepSound {
                    kind: "ocean".into(),
                    minutes: 0
                },
                Command::SleepSound {
                    kind: String::new(),
                    minutes: 0
                },
                Command::SetMirror(true),
                Command::SetMirror(false),
                Command::DismissNudge,
                Command::SetTutor {
                    on: true,
                    lang: "Czech".into()
                },
                Command::StartDictation,
                Command::DictationSave,
                Command::DictationCancel,
                Command::AlarmAnswer("43".into()),
                Command::TouchTestTap { x: 0.08, y: 0.12 },
                Command::TouchTestTap { x: 0.5, y: 0.5 },
                Command::TouchTestDone,
            ]
        );

        // ---- meeting recorder: events fill the pill, the banner, the list and the overlay ----
        {
            let mut st = state.borrow_mut();
            st.handle_event(
                &win,
                Event::MeetingState {
                    recording: true,
                    summarizing: false,
                    elapsed_s: 252,
                },
            );
            assert!(pk.get_meeting_recording() && !pk.get_meeting_summarizing());
            assert_eq!(pk.get_meeting_elapsed(), "04:12");
            assert!(!pk.get_meeting_elapsed_long());
            assert!(
                !win.get_home_clean(),
                "the photo frame must not cover the recording pill"
            );
            st.handle_event(
                &win,
                Event::MeetingState {
                    recording: true,
                    summarizing: false,
                    elapsed_s: 3725,
                },
            );
            assert_eq!(pk.get_meeting_elapsed(), "01:02:05");
            assert!(pk.get_meeting_elapsed_long());
            st.handle_event(
                &win,
                Event::MeetingState {
                    recording: false,
                    summarizing: true,
                    elapsed_s: 0,
                },
            );
            assert!(!pk.get_meeting_recording() && pk.get_meeting_summarizing());
            st.handle_event(
                &win,
                Event::MeetingState {
                    recording: false,
                    summarizing: false,
                    elapsed_s: 0,
                },
            );
            assert!(!pk.get_meeting_recording() && !pk.get_meeting_summarizing());

            st.handle_event(&win, Event::MeetingsUpdated);
            assert_eq!(pk.get_meetings().row_count(), 0);
            st.handle_event(&win, Event::MeetingList(demo_meetings()));
            let rows = pk.get_meetings();
            assert_eq!(rows.row_count(), 5);
            let first = rows.row_data(0).unwrap();
            assert_eq!(
                (
                    first.id.as_str(),
                    first.date.as_str(),
                    first.duration.as_str()
                ),
                ("m-0412", "2026-12-08 14:03", "42 min")
            );
            assert_eq!(rows.row_data(3).unwrap().duration, "48 s");
            assert_eq!(rows.row_data(4).unwrap().duration, "1 h 31 min");

            // The banner wakes a sleeping screen and hides itself (15 s on the device, 40 ms here).
            let mode = st.backlight.mode();
            st.backlight
                .set_mode(crate::bus::DisplayMode::TouchWake, Instant::now());
            assert!(st
                .backlight
                .tick(Instant::now() + Duration::from_secs(24 * 3600)));
            st.sync_screen_off(&win);
            assert!(win.get_screen_off());
            st.pack.borrow_mut().meeting_banner_time = Duration::from_millis(40);
            st.handle_event(
                &win,
                Event::MeetingSummaryReady {
                    id: "m-0411".into(),
                    title: "Weekly planning".into(),
                    duration_s: 1105,
                },
            );
            assert!(!win.get_screen_off(), "Summary Ready wakes the screen");
            assert!(pk.get_meeting_banner());
            assert_eq!(pk.get_meeting_banner_title(), "Weekly planning");
            st.backlight.set_mode(mode, Instant::now());
            st.sync_screen_off(&win);
        }
        std::thread::sleep(Duration::from_millis(80));
        slint::platform::update_timers_and_animations();
        assert!(!pk.get_meeting_banner(), "the banner dismisses itself");
        state.borrow().pack.borrow_mut().meeting_banner_time = pack::MEETING_BANNER_TIME;
        assert_eq!(pack::MEETING_BANNER_TIME, Duration::from_secs(15));

        // ---- meeting recorder: each callback sends exactly its command ----
        while cmd_rx.try_recv().is_ok() {}
        let drain = |rx: &mut broadcast::Receiver<Command>| {
            let mut got = Vec::new();
            while let Ok(cmd) = rx.try_recv() {
                got.push(cmd);
            }
            got
        };
        pk.invoke_meeting_toggle();
        assert_eq!(drain(&mut cmd_rx), vec![Command::ToggleMeetingRecording]);
        pk.invoke_meeting_open_summary("m-0410".into());
        pk.invoke_meeting_open_summary("".into()); // no id: nothing is sent
        assert_eq!(
            drain(&mut cmd_rx),
            vec![Command::OpenMeetingSummary("m-0410".into())]
        );
        pk.invoke_meeting_banner_open(); // no banner on screen: nothing to open
        pk.invoke_meeting_add_reminder(0); // no summary open: nothing to add
        assert_eq!(drain(&mut cmd_rx), vec![]);

        state.borrow_mut().handle_event(
            &win,
            Event::MeetingSummaryReady {
                id: "m-0412".into(),
                title: "Kitchen".into(),
                duration_s: 2532,
            },
        );
        pk.invoke_meeting_banner_dismiss();
        assert!(!pk.get_meeting_banner());
        pk.invoke_meeting_banner_open(); // dismissed: the tap target is gone
        assert_eq!(drain(&mut cmd_rx), vec![]);
        state.borrow_mut().handle_event(
            &win,
            Event::MeetingSummaryReady {
                id: "m-0412".into(),
                title: "Kitchen".into(),
                duration_s: 2532,
            },
        );
        pk.invoke_meeting_banner_open();
        assert!(
            !pk.get_meeting_banner(),
            "opening the summary hides the banner"
        );
        assert_eq!(
            drain(&mut cmd_rx),
            vec![Command::OpenMeetingSummary("m-0412".into())]
        );

        // The services answer with the detail: overlay on the Summary tab
        assert!(!pk.get_meeting_open());
        pk.set_meeting_tab(1);
        let detail = demo_meeting_detail("m-0412");
        state
            .borrow_mut()
            .handle_event(&win, Event::MeetingDetail(detail.clone()));
        assert!(pk.get_meeting_open());
        assert_eq!(pk.get_meeting_tab(), 0);
        assert_eq!(pk.get_meeting_title(), detail.title.as_str());
        assert_eq!(pk.get_meeting_date(), "2026-12-08 14:03");
        assert_eq!(pk.get_meeting_duration(), "42 min");
        assert_eq!(pk.get_meeting_key_points().row_count(), 3);
        assert_eq!(pk.get_meeting_decisions().row_count(), 2);
        assert_eq!(pk.get_meeting_actions().row_count(), 3);
        assert!(pk.get_meeting_transcript().starts_with("Speaker 1: Thanks"));
        assert!(pk.get_meeting_transcript().contains("else?\n\nSpeaker 2:"));
        assert!(!win.get_home_clean());

        // "+ Reminder" sends id + index once, then the row reads "Added"
        pk.invoke_meeting_add_reminder(2);
        pk.invoke_meeting_add_reminder(2);
        pk.invoke_meeting_add_reminder(7);
        pk.invoke_meeting_add_reminder(-1);
        assert_eq!(
            drain(&mut cmd_rx),
            vec![Command::MeetingAddReminder {
                id: "m-0412".into(),
                index: 2
            }]
        );
        let added: Vec<bool> = pk.get_meeting_actions().iter().map(|a| a.added).collect();
        assert_eq!(added, vec![false, false, true]);
        // Another meeting starts clean; reopening the first one still shows "Added"
        let other = MeetingDetail {
            id: "m-0411".into(),
            ..detail.clone()
        };
        state
            .borrow_mut()
            .handle_event(&win, Event::MeetingDetail(other));
        assert!(pk.get_meeting_actions().iter().all(|a| !a.added));
        state
            .borrow_mut()
            .handle_event(&win, Event::MeetingDetail(detail.clone()));
        assert!(pk.get_meeting_actions().row_data(2).unwrap().added);
        // Empty summary: empty sections, overlay still opens
        state.borrow_mut().handle_event(
            &win,
            Event::MeetingDetail(MeetingDetail {
                id: "m-x".into(),
                ..Default::default()
            }),
        );
        assert_eq!(pk.get_meeting_title(), "Untitled meeting");
        assert_eq!(
            pk.get_meeting_key_points().row_count() + pk.get_meeting_actions().row_count(),
            0
        );
        pk.set_meeting_open(false);
        assert_eq!(drain(&mut cmd_rx), vec![]);

        // ---- real pointer input: swipe the home cards, tap, bottom-edge swipe-up for settings ----
        use slint::platform::{PointerEventButton, WindowEvent};
        win.show().unwrap();
        let drag = |from: (f32, f32), to: (f32, f32)| {
            let at = |t: f32| {
                slint::LogicalPosition::new(
                    from.0 + (to.0 - from.0) * t,
                    from.1 + (to.1 - from.1) * t,
                )
            };
            let window = win.window();
            window.dispatch_event(WindowEvent::PointerPressed {
                position: at(0.0),
                button: PointerEventButton::Left,
            });
            for i in 1..=8 {
                window.dispatch_event(WindowEvent::PointerMoved {
                    position: at(i as f32 / 8.0),
                });
            }
            window.dispatch_event(WindowEvent::PointerReleased {
                position: at(1.0),
                button: PointerEventButton::Left,
            });
            window.dispatch_event(WindowEvent::PointerExited);
        };
        assert!(win.get_home_clean());
        assert_eq!(pk.get_home_page(), 0);
        // Home cards: vertical swipes inside the Home slide
        drag((240.0, 250.0), (240.0, 90.0));
        assert_eq!(pk.get_home_page(), 1, "swipe up shows the Today card");
        drag((240.0, 250.0), (240.0, 90.0));
        assert_eq!(pk.get_home_page(), 2, "then the Now Playing card");
        drag((240.0, 250.0), (240.0, 90.0));
        assert_eq!(pk.get_home_page(), 2, "the last card does not wrap");
        drag((240.0, 90.0), (240.0, 250.0));
        assert_eq!(pk.get_home_page(), 1, "swipe down goes back");
        drag((240.0, 150.0), (240.0, 165.0));
        assert_eq!(pk.get_home_page(), 1, "a short drag is not a swipe");
        assert_eq!(pk.get_slide(), 0, "vertical swipes never move the carousel");
        pk.set_home_page(0);

        // Carousel: horizontal swipes move between the 6 slides, without wrapping
        while cmd_rx.try_recv().is_ok() {}
        drag((120.0, 150.0), (380.0, 150.0));
        assert_eq!(
            pk.get_slide(),
            slides::SLIDE_TOOLS,
            "the slides loop: left of Home is the last slide"
        );
        drag((380.0, 150.0), (120.0, 150.0));
        assert_eq!(pk.get_slide(), 0, "and after the last slide comes Home");
        while cmd_rx.try_recv().is_ok() {}
        drag((380.0, 150.0), (120.0, 150.0));
        assert_eq!(
            pk.get_slide(),
            1,
            "swipe left shows the Notifications slide"
        );
        assert_eq!(
            pk.get_home_page(),
            0,
            "horizontal swipes leave the home cards alone"
        );
        assert_eq!(drain(&mut cmd_rx), vec![Command::SlideShown(1)]);
        for _ in 0..4 {
            drag((380.0, 150.0), (120.0, 150.0));
        }
        assert_eq!(
            pk.get_slide(),
            slides::SLIDE_TOOLS,
            "Tools / Info is the last slide"
        );
        drag((120.0, 150.0), (380.0, 150.0));
        assert_eq!(pk.get_slide(), 4, "swipe right goes back");
        drag((200.0, 150.0), (215.0, 150.0));
        assert_eq!(pk.get_slide(), 4, "a short drag is not a swipe");
        // An open overlay freezes the carousel
        win.set_settings_open(true);
        drag((120.0, 150.0), (380.0, 150.0));
        assert_eq!(pk.get_slide(), 4, "no slide change under an overlay");
        win.set_settings_open(false);
        pk.set_slide(0);
        assert!(win.get_home_clean());

        // ---- slide data from bus events ----
        while cmd_rx.try_recv().is_ok() {}
        {
            let mut st = state.borrow_mut();
            st.handle_event(
                &win,
                Event::PcTelemetry {
                    cpu_temp_c: Some(55.0),
                    gpu_temp_c: None,
                    ram_used_mb: 8192,
                    ram_total_mb: 32768,
                    vram_used_mb: 6144,
                    vram_total_mb: 16384,
                    online: true,
                },
            );
            st.handle_event(
                &win,
                Event::PcJobDone {
                    command: "cargo  build".into(),
                    exit_code: 0,
                    duration_ms: 252_000,
                },
            );
            st.handle_event(
                &win,
                Event::PcJobDone {
                    command: "pytest".into(),
                    exit_code: 2,
                    duration_ms: 900,
                },
            );
        }
        assert!(pk.get_pc_online());
        assert_eq!((pk.get_pc_cpu_temp(), pk.get_pc_gpu_temp()), (55.0, -1.0));
        assert_eq!(pk.get_pc_ram_text(), "8.0 / 32 GB");
        assert_eq!(pk.get_pc_vram_text(), "6.0 / 16 GB");
        assert_eq!(pk.get_pc_vram_frac(), 0.375);
        let jobs: Vec<(String, bool, String)> = pk
            .get_pc_jobs()
            .iter()
            .map(|j| (j.command.to_string(), j.ok, j.duration.to_string()))
            .collect();
        assert_eq!(
            jobs,
            vec![
                ("pytest".into(), false, "900 ms".into()),
                ("cargo build".into(), true, "4m 12s".into())
            ]
        );
        state.borrow_mut().handle_event(
            &win,
            Event::PcTelemetry {
                cpu_temp_c: None,
                gpu_temp_c: None,
                ram_used_mb: 0,
                ram_total_mb: 0,
                vram_used_mb: 0,
                vram_total_mb: 0,
                online: false,
            },
        );
        assert!(!pk.get_pc_online());
        assert!(pk.get_pc_seen().starts_with("Last seen "));
        assert_eq!(pk.get_pc_cpu_temp(), 55.0, "offline keeps the last numbers");

        let feed = slides::demo_feed(Local::now());
        state
            .borrow_mut()
            .handle_event(&win, Event::NotificationsUpdated(feed.clone()));
        assert_eq!(pk.get_notes().row_count(), feed.len());
        assert_eq!(pk.get_notes().row_data(0).unwrap().kind, "urgent");
        pk.invoke_notes_clear();
        assert_eq!(drain(&mut cmd_rx), vec![Command::NotificationsClear]);

        state
            .borrow_mut()
            .handle_event(&win, Event::CheatsheetsUpdated(slides::demo_sheets()));
        assert_eq!(pk.get_sheets().row_count(), 4);
        assert_eq!(
            drain(&mut cmd_rx),
            vec![Command::OpenCheatsheet("desktop-mode-keys.md".into())],
            "first sheet opens"
        );
        state.borrow_mut().handle_event(
            &win,
            Event::CheatsheetOpened(slides::demo_sheet_view("desktop-mode-keys.md")),
        );
        assert_eq!(pk.get_sheet_name(), "desktop-mode-keys.md");
        assert!(pk.get_sheet_blocks().row_count() > 5);
        state
            .borrow_mut()
            .handle_event(&win, Event::CheatsheetsUpdated(Vec::new()));
        assert_eq!(pk.get_sheet_name(), "", "a removed sheet leaves the viewer");

        state.borrow_mut().handle_event(
            &win,
            Event::DeckUpdated(crate::services::slides::default_deck()),
        );
        let deck: Vec<(String, bool)> = pk
            .get_deck()
            .iter()
            .map(|t| (t.id.to_string(), t.confirm))
            .collect();
        assert!(deck.contains(&("restart".into(), true)) && deck.contains(&("lock".into(), false)));
        pk.invoke_deck_tap("lock".into());
        assert_eq!(
            drain(&mut cmd_rx),
            vec![Command::DeckAction {
                tile_id: "lock".into()
            }]
        );

        state.borrow_mut().handle_event(
            &win,
            Event::MarketsUpdated(slides::demo_markets(Local::now())),
        );
        assert_eq!(
            (pk.get_fx().row_count(), pk.get_stocks().row_count()),
            (2, 6)
        );
        for k in ["t", "s", "l", "a", "a", "back", "!"] {
            pk.invoke_ticker_key(k.into());
        }
        assert_eq!(pk.get_ticker_draft(), "TSLA");
        pk.invoke_watch_add();
        assert_eq!(pk.get_ticker_draft(), "");
        pk.invoke_watch_remove("AAPL".into());
        assert_eq!(
            drain(&mut cmd_rx),
            vec![
                Command::WatchlistAdd("TSLA".into()),
                Command::WatchlistRemove("AAPL".into())
            ]
        );
        pk.invoke_watch_add();
        assert_eq!(drain(&mut cmd_rx), vec![], "an empty draft adds nothing");
        assert_eq!(win.get_toast_text(), "That is not a ticker");
        win.set_toast_visible(false);
        // Let the carousel slide back to Home before the taps below.
        std::thread::sleep(Duration::from_millis(600));
        slint::platform::update_timers_and_animations();
        pk.set_home_page(0);

        while cmd_rx.try_recv().is_ok() {}
        drag((240.0, 150.0), (240.0, 150.0));
        // (The carousel reports its return to Home lazily, so SlideShown(0) may come along.)
        let got: Vec<Command> = drain(&mut cmd_rx)
            .into_iter()
            .filter(|c| *c != Command::SlideShown(0))
            .collect();
        assert_eq!(
            got,
            vec![Command::Touched],
            "a tap on the home screen still wakes the screen"
        );

        assert!(!win.get_settings_open());
        drag((240.0, 314.0), (240.0, 270.0));
        assert!(
            win.get_settings_open(),
            "bottom-edge swipe-up still opens settings"
        );
        win.set_settings_open(false);

        // ---- real taps on the meeting pill, the banner and its close button ----
        let tap = |x: f32, y: f32| drag((x, y), (x, y));
        // Let a slide-in animation finish, so the view is where the finger expects it.
        let settle = || {
            std::thread::sleep(Duration::from_millis(450));
            slint::platform::update_timers_and_animations();
        };
        state.borrow_mut().handle_event(
            &win,
            Event::MeetingState {
                recording: true,
                summarizing: false,
                elapsed_s: 252,
            },
        );
        while cmd_rx.try_recv().is_ok() {}
        tap(240.0, 29.0);
        assert_eq!(
            drain(&mut cmd_rx),
            vec![Command::ToggleMeetingRecording],
            "one tap on the REC pill"
        );
        tap(240.0, 44.0); // below the 22 px pill, still inside its 36 px touch target
        assert_eq!(drain(&mut cmd_rx), vec![Command::ToggleMeetingRecording]);
        state.borrow_mut().handle_event(
            &win,
            Event::MeetingState {
                recording: false,
                summarizing: true,
                elapsed_s: 0,
            },
        );
        tap(240.0, 29.0);
        assert_eq!(
            drain(&mut cmd_rx),
            vec![Command::Touched],
            "the Summarizing pill is not a button"
        );
        state.borrow_mut().handle_event(
            &win,
            Event::MeetingState {
                recording: false,
                summarizing: false,
                elapsed_s: 0,
            },
        );

        let ready = || Event::MeetingSummaryReady {
            id: "m-0411".into(),
            title: "Weekly planning".into(),
            duration_s: 1105,
        };
        state.borrow_mut().handle_event(&win, ready());
        settle();
        tap(452.0, 30.0); // the banner's close button
        assert!(!pk.get_meeting_banner());
        assert_eq!(drain(&mut cmd_rx), vec![]);
        state.borrow_mut().handle_event(&win, ready());
        settle();
        tap(200.0, 30.0);
        assert!(!pk.get_meeting_banner());
        assert_eq!(
            drain(&mut cmd_rx),
            vec![Command::OpenMeetingSummary("m-0411".into())]
        );

        // Summary overlay: tab toggle, "+ Reminder" on the first action item, Close
        let short = MeetingDetail {
            key_points: Vec::new(),
            decisions: Vec::new(),
            ..demo_meeting_detail("m-0411")
        };
        state
            .borrow_mut()
            .handle_event(&win, Event::MeetingDetail(short));
        settle();
        tap(360.0, 80.0);
        assert_eq!(pk.get_meeting_tab(), 1, "Transcript tab");
        tap(120.0, 80.0);
        assert_eq!(pk.get_meeting_tab(), 0, "Summary tab");
        assert_eq!(pk.get_meeting_actions().row_count(), 3);
        tap(410.0, 260.0);
        assert_eq!(
            drain(&mut cmd_rx),
            vec![Command::MeetingAddReminder {
                id: "m-0411".into(),
                index: 0
            }]
        );
        tap(410.0, 260.0); // "Added" is disabled
        assert_eq!(drain(&mut cmd_rx), vec![]);
        tap(445.0, 33.0);
        assert!(!pk.get_meeting_open(), "Close hides the overlay");

        // "Summarized" list in Settings: Start recording button and a row
        state
            .borrow_mut()
            .handle_event(&win, Event::MeetingList(demo_meetings()));
        win.set_settings_tab(5);
        win.set_settings_open(true);
        settle();
        tap(400.0, 135.0);
        assert_eq!(drain(&mut cmd_rx), vec![Command::ToggleMeetingRecording]);
        tap(200.0, 232.0); // second row
        assert_eq!(
            drain(&mut cmd_rx),
            vec![Command::OpenMeetingSummary("m-0411".into())]
        );
        win.set_settings_open(false);

        // ---- daily helpers: login code, QR, clipboard, call sign, quick card, sunrise, listen-in, chat ----
        {
            use slint::Model;
            win.set_has_track(false);
            win.set_player_expanded(false);
            win.set_settings_open(false);
            win.set_recipe_visible(false);
            pk.set_slide(0);
            settle();
            while cmd_rx.try_recv().is_ok() {}
            let clean = win.get_home_clean();
            assert!(clean, "baseline: plain home screen");

            // Login code: opens grouped, counts down, extends on tap, clears, expires
            let now = daily::now_ms();
            state.borrow_mut().handle_event(
                &win,
                Event::LoginCode {
                    code: "482913".into(),
                    sender: "noreply@github.com".into(),
                    service: "GitHub".into(),
                    expires_at_ms: now + 30_000,
                },
            );
            settle();
            assert!(pk.get_login_active());
            assert_eq!(pk.get_login_code(), "482 913");
            assert_eq!(pk.get_login_service(), "GitHub · noreply@github.com");
            assert!((29..=30).contains(&pk.get_login_secs()));
            assert!(pk.get_login_frac() > 0.95);
            assert!(
                !win.get_home_clean(),
                "home-clean is false while the login banner is up"
            );
            state.borrow_mut().daily.tick(&win, now + 12_500);
            assert_eq!(pk.get_login_secs(), 18, "17.5 s left rounds up");
            assert!(
                (pk.get_login_frac() - 0.583).abs() < 0.02,
                "got {}",
                pk.get_login_frac()
            );
            tap(240.0, 160.0);
            assert_eq!(
                drain(&mut cmd_rx),
                vec![Command::LoginCodeExtend],
                "a tap anywhere on the banner extends"
            );
            assert!(pk.get_login_extended(), "+30 s confirmation");
            // The new expiry arrives as a fresh LoginCode: the bar refills against the larger total.
            state.borrow_mut().handle_event(
                &win,
                Event::LoginCode {
                    code: "482913".into(),
                    sender: "noreply@github.com".into(),
                    service: "GitHub".into(),
                    expires_at_ms: now + 60_000,
                },
            );
            assert!(pk.get_login_active() && pk.get_login_frac() > 0.95);
            assert!(pk.get_login_secs() >= 59);
            state.borrow_mut().daily.tick(&win, now + 60_001);
            assert!(!pk.get_login_active(), "expiry removes the banner");
            assert!(win.get_home_clean());
            state.borrow_mut().handle_event(
                &win,
                Event::LoginCode {
                    code: "1234".into(),
                    sender: String::new(),
                    service: String::new(),
                    expires_at_ms: now + 20_000,
                },
            );
            assert_eq!(pk.get_login_code(), "1234");
            assert_eq!(pk.get_login_service(), "Verification code");
            state
                .borrow_mut()
                .handle_event(&win, Event::LoginCodeCleared);
            assert!(!pk.get_login_active());
            state.borrow_mut().handle_event(
                &win,
                Event::LoginCode {
                    code: "999999".into(),
                    sender: String::new(),
                    service: "Bank".into(),
                    expires_at_ms: now.saturating_sub(1),
                },
            );
            assert!(!pk.get_login_active(), "an expired code is never shown");
            state.borrow_mut().handle_event(
                &win,
                Event::LoginCode {
                    code: "999999".into(),
                    sender: String::new(),
                    service: "Bank".into(),
                    expires_at_ms: daily::now_ms() + 20_000,
                },
            );
            settle();
            tap(436.0, 48.0); // close button, not an extend
            assert!(!pk.get_login_active());
            assert_eq!(drain(&mut cmd_rx), vec![]);
            // It wakes a sleeping screen.
            {
                let mut st = state.borrow_mut();
                let mode = st.backlight.mode();
                st.backlight
                    .set_mode(crate::bus::DisplayMode::TouchWake, Instant::now());
                assert!(st
                    .backlight
                    .tick(Instant::now() + Duration::from_secs(24 * 3600)));
                st.sync_screen_off(&win);
                assert!(win.get_screen_off());
                st.handle_event(
                    &win,
                    Event::LoginCode {
                        code: "555666".into(),
                        sender: String::new(),
                        service: String::new(),
                        expires_at_ms: daily::now_ms() + 20_000,
                    },
                );
                assert!(!win.get_screen_off(), "a login code wakes the screen");
                st.handle_event(&win, Event::LoginCodeCleared);
                st.backlight.set_mode(mode, Instant::now());
                st.sync_screen_off(&win);
            }

            // QR drop: opens with the text, picture arrives from the worker, stale pictures are dropped, close
            let dir = std::env::temp_dir().join(format!("dexa-qr-ui-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let png = dir.join("drop.png");
            image::RgbaImage::from_pixel(21, 21, image::Rgba([0, 0, 0, 255]))
                .save(&png)
                .unwrap();
            let png = png.to_string_lossy().to_string();
            state.borrow_mut().handle_event(
                &win,
                Event::QrDrop {
                    id: 1,
                    text: "https://example.com/a".into(),
                    qr_png_path: png.clone(),
                },
            );
            let first_gen = daily::qr_generation();
            assert!(pk.get_qr_open() && !pk.get_qr_wifi());
            assert_eq!(pk.get_qr_text(), "https://example.com/a");
            assert!(pk.get_qr_loading() && !pk.get_qr_has_image());
            assert!(!win.get_home_clean());
            state.borrow_mut().handle_event(
                &win,
                Event::QrDrop {
                    id: 2,
                    text: "second".into(),
                    qr_png_path: png.clone(),
                },
            );
            daily::qr_loaded(&win, first_gen, daily::decode_qr(&png, 64));
            assert!(
                !pk.get_qr_has_image(),
                "the picture of the older drop is dropped"
            );
            daily::qr_loaded(&win, daily::qr_generation(), daily::decode_qr(&png, 64));
            assert!(pk.get_qr_has_image() && !pk.get_qr_loading());
            assert_eq!(pk.get_qr_text(), "second");
            settle();
            tap(448.0, 30.0);
            assert!(!pk.get_qr_open(), "close button");
            assert!(win.get_home_clean());
            state.borrow_mut().handle_event(
                &win,
                Event::GuestWifi {
                    ssid: "Homepot Guest".into(),
                    password: "welcome-2026".into(),
                    qr_png_path: String::new(),
                },
            );
            assert!(
                pk.get_qr_open()
                    && pk.get_qr_wifi()
                    && !pk.get_qr_loading()
                    && !pk.get_qr_has_image()
            );
            assert_eq!(
                (pk.get_qr_ssid().as_str(), pk.get_qr_password().as_str()),
                ("Homepot Guest", "welcome-2026")
            );
            pk.invoke_qr_close();
            assert!(!pk.get_qr_open());

            // Clipboard history: last 20, tap an entry for its two actions
            let entries: Vec<String> = (0..25).map(|i| format!("entry {i}")).collect();
            state
                .borrow_mut()
                .handle_event(&win, Event::ClipboardHistory(entries));
            assert_eq!(pk.get_clip_items().row_count(), 20);
            assert_eq!(pk.get_clip_items().row_data(0).unwrap(), "entry 0");
            pk.set_clip_open(true);
            settle();
            assert!(!win.get_home_clean());
            tap(100.0, 80.0);
            tap(130.0, 190.0);
            assert_eq!(
                drain(&mut cmd_rx),
                vec![Command::QrFromClipboard { index: 0 }]
            );
            tap(300.0, 80.0);
            tap(350.0, 190.0);
            assert_eq!(
                drain(&mut cmd_rx),
                vec![Command::ClipboardSendBack { index: 1 }]
            );
            assert!(win.get_toast_text().contains("Sent to PC"));
            pk.set_clip_open(false);
            // Reached from the PC slide header (next to Chat); the notifications slide no longer has it
            pk.set_slide(slides::SLIDE_NOTIFICATIONS);
            settle();
            tap(420.0, 30.0);
            assert!(
                !pk.get_clip_open(),
                "no Clipboard button on the notifications slide"
            );
            pk.set_pc_online(false);
            pk.set_pc_seen("".into());
            pk.set_slide(slides::SLIDE_PC);
            settle();
            tap(322.0, 30.0);
            assert!(pk.get_clip_open(), "Clipboard button on the PC slide");
            assert!(!pk.get_chat_open());
            pk.set_clip_open(false);
            pk.set_slide(0);
            settle();

            // On a call: sign, two buttons, the mini player bar stays usable
            win.set_has_track(true);
            win.set_track_title("Midnight City".into());
            state.borrow_mut().handle_event(&win, Event::InCall(true));
            settle();
            assert!(pk.get_in_call() && win.get_call_sign_shown());
            assert!(!win.get_home_clean());
            assert_eq!(
                win.get_call_sign_height() as i32,
                320 - 62,
                "the bar strip stays free"
            );
            while cmd_rx.try_recv().is_ok() {}
            tap(150.0, 220.0);
            assert_eq!(drain(&mut cmd_rx), vec![Command::RecordMeetingFromCall]);
            tap(390.0, 220.0);
            assert_eq!(drain(&mut cmd_rx), vec![Command::SetInCall(false)]);
            tap(240.0, 285.0); // the mini player bar under the sign
            assert_eq!(
                drain(&mut cmd_rx),
                vec![Command::ExpandPlayer],
                "now playing still opens during a call"
            );
            assert!(
                win.get_player_expanded() && !win.get_call_sign_shown(),
                "the sign gives way to the full player"
            );
            win.set_player_expanded(false);
            state.borrow_mut().handle_event(&win, Event::InCall(false));
            assert!(!pk.get_in_call() && !win.get_call_sign_shown());
            win.set_has_track(false);
            settle();
            assert!(win.get_home_clean());

            // Quick card: shows up to 5 lines, dismisses itself, or on tap
            state.borrow_mut().daily.qcard_time = Duration::from_millis(40);
            let lines: Vec<String> = (1..=7).map(|i| format!("line {i}")).collect();
            state.borrow_mut().handle_event(
                &win,
                Event::QuickCard {
                    title: "Conversion".into(),
                    lines,
                },
            );
            assert!(pk.get_qcard_open());
            assert_eq!(pk.get_qcard_title(), "Conversion");
            assert_eq!(pk.get_qcard_lines().row_count(), 5);
            assert!(!win.get_home_clean());
        }
        std::thread::sleep(Duration::from_millis(80));
        slint::platform::update_timers_and_animations();
        {
            assert!(!pk.get_qcard_open(), "the quick card dismisses itself");
            state.borrow_mut().daily.qcard_time = daily::QUICK_CARD_TIME;
            assert_eq!(daily::QUICK_CARD_TIME, Duration::from_secs(12));
            state.borrow_mut().handle_event(
                &win,
                Event::QuickCard {
                    title: "Time".into(),
                    lines: vec!["22:42".into()],
                },
            );
            settle();
            tap(240.0, 30.0);
            assert!(!pk.get_qcard_open(), "tap dismisses");
            assert!(win.get_home_clean());

            // Sunrise merges with SunriseProgress
            state.borrow_mut().handle_event(
                &win,
                Event::Sunrise {
                    progress: 0.4,
                    brightness: 0.5,
                    rgb: [255, 150, 60],
                },
            );
            assert!((win.get_sunrise_progress() - 0.4).abs() < 1e-4);
            assert!((pk.get_sunrise_brightness() - 0.5).abs() < 1e-4);
            assert_eq!(
                pk.get_sunrise_color(),
                slint::Color::from_rgb_u8(255, 150, 60)
            );
            state.borrow_mut().handle_event(
                &win,
                Event::Sunrise {
                    progress: 0.0,
                    brightness: 0.0,
                    rgb: [0, 0, 0],
                },
            );
            assert_eq!(
                win.get_sunrise_progress(),
                0.0,
                "the glow ends with progress 0"
            );

            // Listen-in badge: on until ListenIn(false), nothing on screen closes it
            state.borrow_mut().handle_event(&win, Event::ListenIn(true));
            assert!(pk.get_listen_in());
            for (x, y) in [(240.0, 4.0), (240.0, 16.0), (225.0, 16.0), (255.0, 20.0)] {
                tap(x, y);
            }
            pk.invoke_login_close();
            pk.invoke_qr_close();
            pk.invoke_qcard_close();
            win.set_settings_open(true);
            settle();
            win.set_settings_open(false);
            assert!(pk.get_listen_in(), "the UI has no way to dismiss the badge");
            state.borrow_mut().handle_event(&win, Event::InCall(true));
            assert!(pk.get_listen_in());
            state.borrow_mut().handle_event(&win, Event::InCall(false));
            state
                .borrow_mut()
                .handle_event(&win, Event::ListenIn(false));
            assert!(!pk.get_listen_in());

            // PC chat: toast, newest first, last 20 kept
            for i in 0..22 {
                state.borrow_mut().handle_event(
                    &win,
                    Event::PcChat {
                        text: format!("message {i}"),
                    },
                );
            }
            assert!(win.get_toast_text().starts_with("PC: message 21"));
            let rows = pk.get_chat();
            assert_eq!(rows.row_count(), 20);
            assert_eq!(rows.row_data(0).unwrap().text, "message 21");
            assert_eq!(rows.row_data(19).unwrap().text, "message 2");
            assert!(!rows.row_data(0).unwrap().outgoing);
            // Reached from the PC slide
            pk.set_pc_online(false);
            pk.set_pc_seen("".into());
            pk.set_slide(slides::SLIDE_PC);
            settle();
            tap(350.0, 30.0);
            assert!(pk.get_chat_open(), "Chat button on the PC slide");
            assert!(!win.get_home_clean());
            pk.set_chat_open(false);
            pk.set_slide(0);
            state.borrow_mut().handle_event(
                &win,
                Event::PcDrop {
                    kind: "link".into(),
                    content: "https://example.com".into(),
                },
            );
            assert!(win.get_toast_text().contains("link"));
            settle();
            assert!(win.get_home_clean());
            while cmd_rx.try_recv().is_ok() {}
        }

        // School & Learning suite: bus events reach `ui/school.rs`, its callbacks reach the bus.
        {
            let sc = win.global::<School>();
            state
                .borrow_mut()
                .handle_event(&win, Event::PowerCountdown(Some(2)));
            assert_eq!(sc.get_countdown(), 2);
            state
                .borrow_mut()
                .handle_event(&win, Event::PowerCountdown(None));
            assert_eq!(sc.get_countdown(), -1);
            state
                .borrow_mut()
                .handle_event(&win, Event::CarDashboard(true));
            assert!(sc.get_car_open());
            state
                .borrow_mut()
                .handle_event(&win, Event::CarDashboard(false));
            while cmd_rx.try_recv().is_ok() {}
            sc.invoke_lecture_confused();
            sc.invoke_set_carry("school".into());
            assert_eq!(cmd_rx.try_recv().ok(), Some(Command::LectureConfused));
            assert_eq!(
                cmd_rx.try_recv().ok(),
                Some(Command::SetCarryMode("school".into()))
            );
        }

        win.set_settings_open(false);
        pack::PackState::uninstall();

        // The other window test shares this thread (see its doc comment).
        drop(win);
        super::tools::tests::tools_lock_and_settings_behave().await;
        super::school::tests::school_suite_behaves();
    }
}
