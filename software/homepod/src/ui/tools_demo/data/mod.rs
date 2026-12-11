//! Demo events and views for each tool (terminal, tunnels, movies, USB, hotspot, mixer ...).

mod cinema;
mod panels;
mod terminal;
mod tunnels;
mod usb;

use super::*;

pub fn all_areas() -> Vec<String> {
    [
        "meetings",
        "receipts",
        "emails",
        "desktop",
        "tunnels",
        "macros",
        "terminal",
        "pc_screenshots",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

pub fn base_events() -> Vec<Event> {
    vec![
        Event::Alarms(demo_alarms()),
        Event::Tunnels(tunnels()),
        Event::CinemaLibrary(cinema_library()),
        Event::UsbDrives(usb_drives()),
        Event::HotspotState(hotspot(true)),
        Event::Mixer(mixer(true)),
        Event::LibraryState(library()),
        Event::SummaryLanguage {
            default: "EN".into(),
        },
        Event::OfflineAi(offline_ai("2b", false, false, true)),
    ]
}

pub use cinema::*;
pub use panels::*;
pub use terminal::*;
pub use tunnels::*;
pub use usb::*;
