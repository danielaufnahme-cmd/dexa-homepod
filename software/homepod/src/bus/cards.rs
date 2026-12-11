//! Payloads for the radar, parcel, trip, study-card and meeting screens.

use serde::{Deserialize, Serialize};

/// What the radar (and the camera, when it was asked) thinks is in the room.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum TargetKind {
    #[default]
    Empty,
    Person,
    Dog,
    Cat,
    Other,
    /// Something is there but the room is too dark for the camera to say what.
    UnknownDark,
}

/// One radar target: distance and signal energy (LD2410C gate energy, 0..=100).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RadarTarget {
    pub distance_cm: u16,
    pub energy: u8,
}

/// #U2 Where a parcel is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum PackageStatus {
    #[default]
    Unknown,
    Ordered,
    Shipped,
    InTransit,
    OutForDelivery,
    Delivered,
    Exception,
}

impl PackageStatus {
    /// Text for the screen and the panel.
    pub fn text(self) -> &'static str {
        match self {
            Self::Unknown => "Tracking",
            Self::Ordered => "Ordered",
            Self::Shipped => "Shipped",
            Self::InTransit => "In Transit",
            Self::OutForDelivery => "Out for Delivery Today",
            Self::Delivered => "Delivered",
            Self::Exception => "Delivery Problem",
        }
    }
}

/// #U2 One tracked parcel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PackageItem {
    pub id: u64,
    /// "AliExpress" | "Amazon" | "Correos" | "DHL" | "UPS" | "NKON" | "GLS" | anything typed by hand.
    pub carrier: String,
    pub tracking: String,
    /// What is inside, e.g. "Raspberry Pi 5".
    pub label: String,
    pub status: PackageStatus,
    /// "email" | "manual"
    pub source: String,
    pub updated: chrono::DateTime<chrono::Local>,
    /// Last tracking remark ("Live tracking unavailable", …); "" = none.
    #[serde(default)]
    pub note: String,
}

/// #U4 One tracked flight, train or other trip.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TripItem {
    pub id: u64,
    /// "flight" | "train" | "trip"
    pub kind: String,
    /// "FR1234", "ICE 592"; "" for a plain trip.
    pub code: String,
    pub title: String,
    pub origin: String,
    pub destination: String,
    /// Scheduled departure (without the delay).
    pub depart: chrono::DateTime<chrono::Local>,
    pub terminal: String,
    pub gate: String,
    pub platform: String,
    pub delay_min: i32,
    /// "On time" | "Delayed 25 min" | "Cancelled" | "Departed"
    pub status: String,
    /// When to leave home: departure + delay - check-in buffer - the way there (with traffic).
    pub leave_by: chrono::DateTime<chrono::Local>,
    /// "calendar" | "manual"
    pub source: String,
}

/// #U10 The flashcard shown by the quiz overlay.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct StudyCardView {
    pub deck: String,
    pub question: String,
    pub answer: String,
    /// The card is flipped: answer and feedback are visible.
    pub revealed: bool,
    pub feedback: String,
    /// "" (not answered) | "correct" | "partial" | "wrong"
    pub grade: String,
    /// 1-based position in this quiz round, and its length.
    pub position: u32,
    pub total: u32,
}

/// One row of the "Summarized" list.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MeetingBrief {
    pub id: String,
    pub title: String,
    /// "2026-12-08 14:03"
    pub date: String,
    pub duration_s: u64,
}

/// A full meeting summary for the overlay.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MeetingDetail {
    pub id: String,
    pub title: String,
    pub date: String,
    pub duration_s: u64,
    pub key_points: Vec<String>,
    pub decisions: Vec<String>,
    pub action_items: Vec<String>,
    /// Speaker-tagged transcript, one "Speaker 1: …" paragraph per line.
    pub transcript: String,
}
