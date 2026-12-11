//! Plain data items carried by events and commands: tracks, timers, recipes, agenda and alarm rows.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub cover_url: String, // http(s) URL or file path; "" = none
    pub duration_s: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Timer {
    pub id: u64,
    pub label: String, // "" for an unnamed timer
    pub ends_at: chrono::DateTime<chrono::Local>,
    pub total_s: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Ringing {
    Timer { id: u64, label: String },
    Alarm { id: u64, label: String },
    Reminder { id: u64, text: String },
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RecipeStep {
    pub text: String,
    pub timer_s: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Recipe {
    pub title: String,
    pub source: String, // site name
    pub image_url: String,
    pub servings: String,
    pub total_time: String,
    pub ingredients: Vec<String>,
    pub steps: Vec<RecipeStep>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AgendaItem {
    /// "09:30" or "All day".
    pub time: String,
    pub title: String,
}

/// One saved alarm as the screen shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlarmView {
    pub id: u64,
    pub hour: u8,
    pub minute: u8,
    pub label: String,
    pub repeat_daily: bool,
    pub enabled: bool,
}
