//! UI side of the top-level slides: fills the `Pack` slide properties from bus events and keeps the
//! small UI-only state (finished PC jobs, the load history, the ticker being typed).
//! No bus or tokio here, so the real UI, the simulator, the screenshots and the tests share it.

mod deck;
mod demo;
mod demo_weather;
mod format;
mod markets;
mod sheets;
mod state;
#[cfg(test)]
mod tests;

pub use deck::apply_deck;
pub use demo::{apply_demo, demo_markets, demo_sheet_image, demo_sheet_view};
#[cfg(test)]
pub use demo::{demo_feed, demo_sheets};
pub use demo_weather::{apply_demo_weather, wire_simulator};
pub use format::format_when;
pub use markets::apply_markets;
pub use sheets::{
    apply_notes, apply_sheet_image, apply_sheet_view, apply_sheets, clear_sheet, decode_sheet_image,
};
pub use state::SlidesUi;

/// Slide indices (see `Pack.slide`).
pub const SLIDE_HOME: i32 = 0;
pub const SLIDE_NOTIFICATIONS: i32 = 1;
pub const SLIDE_WEATHER: i32 = 2;
pub const SLIDE_PC: i32 = 3;
pub const SLIDE_DECK: i32 = 4;
/// The Tools / Info launcher; cheat sheets and markets are tools opened from it.
pub const SLIDE_TOOLS: i32 = 5;

/// Finished PC jobs kept for the PC slide.
pub const MAX_JOBS: usize = 12;
