//! Data shared by the School & Learning suite: school mode, the carry modes, the class lecture recorder and the Study Hub
//! (`Event::School`, `Carry`, `TripCard`, `Lecture`, `StudyOverview`, `StudyHub`). Plain serde structs so the touchscreen and
//! the web panel can both use them. Also the one place that asks the language model for this suite ([`ask_llm`]):
//! Claude Sonnet 5.5 in the cloud, the local 2B / 3B model when the cloud cannot be reached.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use super::ServiceState;
use crate::voice::{claude, VoiceConfig};

/// Every cloud call of the suite uses this model.
pub const SCHOOL_MODEL: &str = "claude-sonnet-5-5";

// ---- school mode ---------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SchoolView {
    /// School mode is on right now (by hand or by the weekday schedule).
    pub school_mode: bool,
    pub manual: bool,
    pub scheduled: bool,
    /// The explicit "sound is allowed at school" setting.
    pub allow_sound: bool,
    /// No sound may leave the speaker right now (school mode or a class recording, and sound not allowed).
    pub audio_muted: bool,
}

// ---- carry modes ---------------------------------------------------------------------------------------------------

/// `mode`: "off", "school" (School Carry Mode) or "carry" (general Carry Mode).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CarryView {
    pub mode: String,
    pub on_battery: bool,
    pub battery_pct: f32,
    pub draw_w: f32,
    /// Minutes left at the present draw (0 = unknown).
    pub runtime_min: u32,
    /// e.g. "5 h 20 min (screen-off audio)".
    pub runtime_label: String,
    pub temp_c: f32,
    /// 62 °C or more: a warning is on screen.
    pub thermal_warn: bool,
    /// "Pre-trip 100 % charge" is armed; `charge_limit_pct` is 100 then, else 80.
    pub pretrip_charge: bool,
    pub charge_limit_pct: u32,
    /// Power-bank widget: USB-A ports powered, watts going out, cut by the 20 % rule.
    pub usb_on: bool,
    pub usb_watts: f32,
    pub usb_cut: bool,
    pub sun_boost: bool,
    pub offline_first: bool,
    pub screen_off_audio: bool,
    /// An iPhone shares its connection over USB.
    pub tethered: bool,
    /// Hotel Ethernet is shared as private Wi-Fi.
    pub hotel_router: bool,
    /// Sign-in page of a captive portal ("" = none found).
    pub captive_url: String,
    pub privacy_lock: bool,
    pub hdmi_connected: bool,
    /// "" (not chosen), "cinema" or "desktop".
    pub monitor_choice: String,
    /// School carry: low-power Wi-Fi stays on.
    pub keep_wifi: bool,
    /// One line for the tile ("" = nothing to say).
    pub note: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Phrase {
    pub en: String,
    pub es: String,
    pub de: String,
    pub cs: String,
}

/// Offline trip & emergency card.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TripCard {
    pub hotel_name: String,
    pub hotel_address: String,
    /// Saved flight / train lines.
    pub bookings: Vec<String>,
    /// (label, number)
    pub emergency: Vec<(String, String)>,
    pub phrases: Vec<Phrase>,
}

// ---- lectures & exams ----------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LectureView {
    pub recording: bool,
    /// Chunks are still being transcribed or the notes are being written.
    pub processing: bool,
    pub elapsed_s: u64,
    pub subject: String,
    /// "❓ Confused Here" markers dropped so far.
    pub markers: u32,
    pub chunks_done: u32,
    pub chunks_total: u32,
}

/// One calendar exam with the lectures linked to it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ExamBundle {
    pub uid: String,
    pub title: String,
    pub subject: String,
    /// `YYYY-MM-DD`
    pub date: String,
    pub days_left: i64,
    pub lectures: u32,
    /// A prep pack is due: 7, 3 or 1 (0 = none).
    pub prep_stage: u8,
    /// "Physics Exam in 5 days — 4 classes linked"
    pub label: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NoteBrief {
    /// Path below the study folder: `Physics/2026-12-09_kirchhoff.md`.
    pub path: String,
    pub subject: String,
    pub date: String,
    pub topic: String,
    pub exam_hints: u32,
}

/// A test or homework the teacher announced: waits for the 1-tap "Add to Calendar?".
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CalendarProposal {
    pub id: String,
    pub title: String,
    /// `YYYY-MM-DD`, "" when the teacher gave no date.
    pub date: String,
    /// "test", "quiz" or "homework".
    pub kind: String,
    pub subject: String,
}

/// Everything the Study Hub front page shows.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct StudyOverview {
    pub bundles: Vec<ExamBundle>,
    pub notes: Vec<NoteBrief>,
    pub proposals: Vec<CalendarProposal>,
    pub subjects: Vec<String>,
    /// Study minutes per subject this week (radar verified).
    pub balance: Vec<(String, u32)>,
}

/// What the typed question is answered against: the class that is running or the subject picked in the Study Hub.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ClassContext {
    pub subject: String,
    /// A class recording is running right now.
    pub live: bool,
    /// Rolling window of the newest transcript chunks, oldest first.
    pub transcript: Vec<String>,
    /// Recent Cornell notes of the subject (short excerpts).
    pub notes: Vec<String>,
    /// Upcoming calendar exams of the subject: "Physics exam 2026-12-14: Kirchhoff, RC circuits".
    pub exam_topics: Vec<String>,
}

// ---- study hub -----------------------------------------------------------------------------------------------------

/// One piece of a Study Hub screen. `kind`: "text", "heading", "formula", "callout", "exam" (🔥), "confused" (❓),
/// "question", "option", "good", "bad", "row" (a table row, cells separated by a tab).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct HubBlock {
    pub kind: String,
    pub text: String,
}

impl HubBlock {
    pub fn new(kind: &str, text: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            text: text.into(),
        }
    }
}

/// A tappable follow-up. The `id` comes back in `Command::HubChip`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct HubChip {
    pub id: String,
    pub label: String,
}

impl HubChip {
    pub fn new(id: &str, label: &str) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
        }
    }
}

/// The one screen every Study Hub tool draws on (also "Ask Dexa" and an opened Cornell note).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct HubScreen {
    /// false = close the screen.
    pub open: bool,
    /// Tool id ("ask", "note", "feynman", "mistakes", "mock", "socratic", "oral", "planner", "recap", "notebook", "diagram",
    /// "reader", "essay", "cite", "balance", "drill", "reference", "algo", "vocab", "rsvp", "prep", "cheatsheet", "search").
    pub tool: String,
    pub title: String,
    pub subtitle: String,
    pub blocks: Vec<HubBlock>,
    pub chips: Vec<HubChip>,
    /// The text field and the keyboard are offered.
    pub input: bool,
    pub input_hint: String,
    /// A camera button is offered (`Command::HubPhoto`).
    pub camera: bool,
    /// Waiting for the model.
    pub busy: bool,
    /// One big line in the middle (speed reader phrase, drill question).
    pub big_text: String,
    /// 0..=1, negative = no bar.
    pub progress: f32,
    /// Seconds left on the tool's clock (0 = no clock).
    pub timer_s: u32,
    /// "7 / 10", "320 WPM" ("" = nothing).
    pub score: String,
    /// The knob does something here ("" = it scrolls): "wpm", "pick".
    pub knob: String,
}

/// A tile of the Study Hub launcher.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct HubTile {
    pub id: String,
    pub label: String,
    pub hint: String,
}

// ---- the language model --------------------------------------------------------------------------------------------

fn school_voice_config() -> VoiceConfig {
    VoiceConfig {
        claude_model: SCHOOL_MODEL.into(),
        ..Default::default()
    }
}

/// An answer and whether the local model wrote it.
#[derive(Debug, Clone, PartialEq)]
pub struct LlmAnswer {
    pub text: String,
    pub offline: bool,
}

/// Cut a prompt for the small local model: its context is a few thousand tokens. Keeps the end (the question).
pub fn offline_prompt(system: &str, user: &str, max_chars: usize) -> String {
    let user: String = if user.chars().count() > max_chars {
        let skip = user.chars().count() - max_chars;
        user.chars().skip(skip).collect()
    } else {
        user.to_owned()
    };
    format!("{system}\n\n{user}")
}

/// One text question: Claude Sonnet 5.5, else the local 2B / 3B model. In "offline first" (Carry Mode on the road) or
/// with the internet known to be down the cloud is not tried at all.
pub async fn ask_llm(
    st: &Arc<ServiceState>,
    system: &str,
    user: &str,
    max_tokens: u32,
) -> Result<LlmAnswer> {
    let skip_cloud = crate::services::carry::offline_first() || crate::voice::is_offline();
    let cloud_err = if skip_cloud {
        anyhow::anyhow!("offline")
    } else {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(90))
            .build()?;
        match claude::simple_text(
            &http,
            &st.config,
            &school_voice_config(),
            system,
            user,
            max_tokens,
        )
        .await
        {
            Ok(text) if !text.trim().is_empty() => {
                return Ok(LlmAnswer {
                    text,
                    offline: false,
                })
            }
            Ok(_) => anyhow::anyhow!("empty answer"),
            Err(e) => e,
        }
    };
    let local = crate::services::offline_ai::global()
        .filter(|ai| ai.ready())
        .with_context(|| {
            format!("No answer: the cloud failed ({cloud_err}) and no local model is ready")
        })?;
    let text = local.ask(&offline_prompt(system, user, 6000)).await?;
    Ok(LlmAnswer {
        text,
        offline: true,
    })
}

/// One question about a picture (JPEG / PNG bytes). Vision has no local fallback.
pub async fn ask_llm_vision(
    st: &Arc<ServiceState>,
    image: &[u8],
    system: &str,
    prompt: &str,
    max_tokens: u32,
) -> Result<String> {
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(120))
        .build()?;
    claude::vision_text(
        &http,
        &st.config,
        &school_voice_config(),
        image,
        system,
        prompt,
        max_tokens,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_suite_uses_sonnet_5_5() {
        assert_eq!(SCHOOL_MODEL, "claude-sonnet-5-5");
        assert_eq!(school_voice_config().claude_model, "claude-sonnet-5-5");
    }

    #[test]
    fn the_local_prompt_keeps_the_question_at_the_end() {
        let long = format!("{}QUESTION", "x".repeat(10_000));
        let p = offline_prompt("SYS", &long, 100);
        assert!(p.starts_with("SYS\n\n"));
        assert!(p.ends_with("QUESTION"));
        assert!(p.len() < 200);
    }
}
