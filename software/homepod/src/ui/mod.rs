//! The Slint user interface: window controller, event and callback wiring, simulator and screenshots.

pub mod backlight;
pub mod daily;
pub mod pack;
pub mod palette;
pub mod school;
pub mod slides;
pub mod startup;
pub mod tools;
pub mod tools_demo;
pub mod weather;

mod callbacks;
mod callbacks_pack;
mod controller;
mod demo_data;
mod events;
mod format;
#[cfg(test)]
mod golden;
mod images;
mod offscreen;
mod run;
mod screenshots;
mod screenshots_daily;
mod simulator;
#[cfg(test)]
mod tests;

// Items shared between the sibling files below.
use self::{
    callbacks::*, callbacks_pack::*, demo_data::*, images::*, offscreen::*, run::*, screenshots::*,
    screenshots_daily::*,
};

pub use format::{
    format_clock, format_countdown, format_duration, format_remaining, format_step_timer,
};
pub use images::{decode_cover_pair, decode_recipe_photo, decode_wallpaper};
pub use run::run;
pub use screenshots::render_screenshots;
pub use simulator::run_simulator;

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
    AgendaItem, Bus, Command, Event, MeetingBrief, MeetingDetail, PackageItem, PackageStatus,
    PowerInfo, Recipe, Ringing, StudyCardView, SystemStats, Timer, Track, TripItem, UiPrefs,
    UiSettings, VoiceState, WifiSetupInfo,
};
use crate::config::{self, Config};

slint::include_modules!();

/// Settings tab ids (`MainWindow.settings-tab`), in the order of `Pack.settings-tabs`.
pub const SETTINGS_TAB_GENERAL: i32 = 0;
pub const SETTINGS_TAB_DISPLAY: i32 = 1;
pub const SETTINGS_TAB_SOUND: i32 = 2;
pub const SETTINGS_TAB_CAMERA: i32 = 3;
pub const SETTINGS_TAB_PRIVACY: i32 = 4;
/// The simulator's view switcher (only shown with `--simulator`).
pub const SETTINGS_TAB_DEMO: i32 = 5;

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

thread_local! {
    static LAST_PHOTO_PATH: RefCell<String> = const { RefCell::new(String::new()) };
}

thread_local! {
    static CURRENT_TOAST_GEN: RefCell<u64> = const { RefCell::new(0) };
    static HUD_GEN: RefCell<u64> = const { RefCell::new(0) };
    static UI_STATE_REF: RefCell<Option<Rc<RefCell<UiState>>>> = const { RefCell::new(None) };
}
