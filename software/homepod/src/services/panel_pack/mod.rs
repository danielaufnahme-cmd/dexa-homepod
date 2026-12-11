//! The feature-pack tabs of the web panel, one file per tab under `html/` (sections) and `js/` (scripts).
//! The files are plain slices of the former single `panel_pack.html` / `panel_pack.js`, joined in file-name order at
//! compile time, so the served page is byte-identical to the single-file version.

/// The tab sections (and their CSS) put in place of `<!--PACK_SECTIONS-->` in the panel page.
pub const HTML: &str = concat!(
    include_str!("html/00_styles.html"),
    include_str!("html/10_music.html"),
    include_str!("html/11_clock_frame.html"),
    include_str!("html/12_power.html"),
    include_str!("html/13_radar.html"),
    include_str!("html/14_camera.html"),
    include_str!("html/15_voice.html"),
    include_str!("html/16_alerts.html"),
    include_str!("html/17_hardware.html"),
    include_str!("html/18_meetings.html"),
    include_str!("html/19_deliveries.html"),
    include_str!("html/20_travel.html"),
    include_str!("html/21_study_flashcards.html"),
    include_str!("html/22_health.html"),
    include_str!("html/23_backup.html"),
    include_str!("html/24_network.html"),
    include_str!("html/25_daily.html"),
    include_str!("html/26_library_ai.html"),
    include_str!("html/27_tools.html"),
    include_str!("html/28_school.html"),
);

/// The tab scripts put in place of `/*PACK_JS*/` in the panel page.
pub const JS: &str = concat!(
    include_str!("js/00_core.js"),
    include_str!("js/10_clock_frame.js"),
    include_str!("js/11_music_cache_sleep.js"),
    include_str!("js/12_power.js"),
    include_str!("js/13_camera.js"),
    include_str!("js/14_voice.js"),
    include_str!("js/15_alerts.js"),
    include_str!("js/16_remote_dj.js"),
    include_str!("js/17_hardware.js"),
    include_str!("js/18_meetings.js"),
    include_str!("js/19_helpers_reminders.js"),
    include_str!("js/20_deliveries.js"),
    include_str!("js/21_travel.js"),
    include_str!("js/22_study_flashcards.js"),
    include_str!("js/23_backup_health.js"),
    include_str!("js/24_radar.js"),
    include_str!("js/25_network.js"),
    include_str!("js/26_slides.js"),
    include_str!("js/27_daily.js"),
    include_str!("js/28_library_ai.js"),
    include_str!("js/29_tools.js"),
    include_str!("js/30_school.js"),
    include_str!("js/31_tab_bar_scroll.js"),
);

#[cfg(test)]
mod tests;
