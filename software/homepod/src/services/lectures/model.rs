//! Lecture settings, public data types and the data stored per recording.

use super::*;

/// `[lectures]`
#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(default)]
pub struct LecturesConfig {
    /// Length of one audio chunk, clamped to 45..=60.
    pub chunk_seconds: u32,
    /// How many of the newest transcript chunks a typed question sees while class runs.
    pub transcript_window: usize,
    /// Seconds before and after a "Confused Here" marker that go to the model.
    pub confused_radius_s: u64,
    /// How often the calendar is read for exams (minutes).
    pub calendar_poll_minutes: u64,
}

impl Default for LecturesConfig {
    fn default() -> Self {
        Self {
            chunk_seconds: 50,
            transcript_window: 6,
            confused_radius_s: 90,
            calendar_poll_minutes: 15,
        }
    }
}

impl LecturesConfig {
    pub fn chunk_s(&self) -> u32 {
        self.chunk_seconds.clamp(45, 60)
    }
}

/// Reads only the `timetable` of `[school]` (the school suite owns the rest of that section).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct SchoolTimetableHolder {
    /// `mon = ["08:00-08:45 Math", "08:55-09:40 Physics"]`
    pub timetable: BTreeMap<String, Vec<String>>,
}

// ------------------------------------------------------------------ public data

/// A note found by "Ask My Classes".
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SearchHit {
    pub note: NoteBrief,
    pub snippet: String,
    pub score: u32,
}

/// Everything linked to one calendar exam.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BundleMaterial {
    pub bundle: ExamBundle,
    /// (note, its Markdown)
    pub notes: Vec<(NoteBrief, String)>,
    pub exam_hints: Vec<String>,
    pub formulas: Vec<String>,
}

// ------------------------------------------------------------------ stored data

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct PhotoRec {
    pub(super) file: String,
    pub(super) taken_unix: i64,
}

/// `lectures/<id>/meta.json`: one class from the first chunk to the finished note.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct SessionMeta {
    pub(super) id: String,
    /// The subject given by hand ("" = find it).
    pub(super) subject: String,
    pub(super) started_unix: i64,
    pub(super) duration_s: u64,
    /// "recording", "importing", "stopped", "done"
    pub(super) status: String,
    /// "live", "matrix", "file", "youtube"
    pub(super) source: String,
    pub(super) chunk_s: u32,
    /// The chunks were cleaned by ffmpeg already (imports).
    pub(super) dsp_done: bool,
    pub(super) markers: Vec<u64>,
    pub(super) photos: Vec<PhotoRec>,
    pub(super) attempts: u32,
    /// Path of the finished note below the study folder.
    pub(super) note: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct State {
    pub(super) exams: Vec<ExamRec>,
    pub(super) stages_done: BTreeMap<String, Vec<u8>>,
    /// Stage of a prep pack that is due and not opened yet.
    pub(super) stage_due: BTreeMap<String, u8>,
    pub(super) proposals: Vec<CalendarProposal>,
    pub(super) last_subject: String,
}

pub(super) struct Live {
    pub(super) id: String,
    pub(super) subject: String,
    pub(super) started: Instant,
    pub(super) markers: Vec<u64>,
    /// Finished chunk texts of the running class, oldest first.
    pub(super) texts: Vec<String>,
    pub(super) stop: Arc<AtomicBool>,
}
