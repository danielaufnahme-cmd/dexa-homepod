//! The one interface between the parts of HomePod.
//!
//! * `Event`   - something happened (core/services to everyone, mostly the UI). Broadcast.
//! * `Command` - please do something (UI / buttons / assistant tools to the owner). Broadcast; the owner acts.
//!
//! New variants are only ever appended at the end of an enum (never renamed or removed).

mod cards;
mod command;
mod event;
mod hub;
mod items;
mod pin;
mod settings;
mod state;
#[cfg(test)]
mod tests;

pub use cards::{
    MeetingBrief, MeetingDetail, PackageItem, PackageStatus, RadarTarget, StudyCardView,
    TargetKind, TripItem,
};
pub use command::Command;
pub use event::Event;
pub use hub::Bus;
#[cfg(test)]
pub use items::RecipeStep;
pub use items::{AgendaItem, AlarmView, Recipe, Ringing, Timer, Track};
pub use settings::{PowerInfo, SystemStats, UiPrefs, UiSettings, WifiSetupInfo};
pub use state::{Button, DisplayMode, Press, VoiceState};
