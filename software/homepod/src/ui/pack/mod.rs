//! UI side of the 24-feature pack: screen size / scale, on-device preferences, power and system
//! read-outs, home cards, photo-frame slideshow, mirror feed and
//! the touch test. Everything here talks to the Slint `Pack` global (see `ui/pack.slint`).
//!
//! `PackState` has no bus or tokio dependency, so the real UI, the simulator and the tests share it.

mod ask;
mod cards;
mod images;
mod meetings;
mod mirror;
mod prefs;
mod readouts;
mod screen;
mod slideshow;
mod state;
mod study;
#[cfg(test)]
mod tests;
mod touch;
mod wifi;

pub use cards::{apply_agenda, apply_packages, apply_trips};
pub use images::decode_cover_crop;
pub use meetings::{
    apply_meeting_detail, apply_meeting_list, apply_meeting_state, meeting_actions,
};
pub use prefs::{apply_prefs, SLEEP_SOUNDS};
pub use readouts::{apply_clock_parts, apply_power, apply_system_stats, radar_text};
pub use screen::{
    logical_window_size, prepare_display_env, px, scale_for, screen_size, set_ui_scale, ui_scale,
    DisplayConfig, DEFAULT_SCREEN, SCREENSHOT_SIZES,
};
pub use slideshow::list_photos;
pub use state::PackState;
pub use study::apply_study;

#[cfg(test)]
pub use cards::PARCEL_ROWS;
#[cfg(test)]
pub use images::load_image_file;
#[cfg(test)]
pub use meetings::{format_meeting_duration, MEETING_BANNER_TIME};
#[cfg(test)]
pub use prefs::pref_with;
#[cfg(test)]
pub use readouts::{battery_rows, format_disk, power_text, system_rows};
#[cfg(test)]
pub use screen::{parse_screen, LOGICAL_HEIGHT};
#[cfg(test)]
pub use touch::{touch_offset, TOUCH_HIT_RADIUS};
pub use wifi::apply_wifi;
