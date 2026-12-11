//! Meeting recorder UI: recording state, history list, summary overlay and the "Summary Ready" banner.

use slint::ComponentHandle;
use slint::Model;
use std::time::Duration;

use slint::{ModelRc, SharedString, VecModel};

use crate::bus::{MeetingBrief, MeetingDetail};
use crate::ui::{MainWindow, MeetingAction, MeetingRow, Pack};

use super::state::PackState;

/// How long the "Summary Ready" banner stays before it hides itself.
pub const MEETING_BANNER_TIME: Duration = Duration::from_secs(15);
const UNTITLED_MEETING: &str = "Untitled meeting";

/// Length of a meeting for the list and the summary header: "45 s", "42 min", "1 h 05 min".
pub fn format_meeting_duration(secs: u64) -> String {
    let (h, m) = (secs / 3600, (secs % 3600) / 60);
    if h > 0 {
        format!("{h} h {m:02} min")
    } else if m > 0 {
        format!("{m} min")
    } else {
        format!("{secs} s")
    }
}

/// Status pill: `REC 04:12` while recording (`01:02:03` past an hour), "Summarizing…" after it.
pub fn apply_meeting_state(w: &MainWindow, recording: bool, summarizing: bool, elapsed_s: u64) {
    let pack = w.global::<Pack>();
    pack.set_meeting_elapsed(crate::ui::format_countdown(elapsed_s).into());
    pack.set_meeting_elapsed_long(elapsed_s >= 3600);
    pack.set_meeting_recording(recording);
    pack.set_meeting_summarizing(summarizing);
}

fn meeting_title(title: &str) -> SharedString {
    let title = title.trim();
    if title.is_empty() {
        UNTITLED_MEETING.into()
    } else {
        title.into()
    }
}

/// The "Summarized" history (newest first, as sent).
pub fn apply_meeting_list(w: &MainWindow, meetings: &[MeetingBrief]) {
    let rows: Vec<MeetingRow> = meetings
        .iter()
        .map(|m| MeetingRow {
            id: m.id.as_str().into(),
            title: meeting_title(&m.title),
            date: m.date.as_str().into(),
            duration: format_meeting_duration(m.duration_s).into(),
        })
        .collect();
    w.global::<Pack>()
        .set_meetings(ModelRc::new(VecModel::from(rows)));
}

fn string_model(items: &[String]) -> ModelRc<SharedString> {
    let rows: Vec<SharedString> = items
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(SharedString::from)
        .collect();
    ModelRc::new(VecModel::from(rows))
}

/// Fill the summary overlay (Summary tab first) and show it. `actions` already carries the
/// "Added" marks. Action items keep their positions: their index is what `MeetingAddReminder` sends.
pub fn apply_meeting_detail(w: &MainWindow, d: &MeetingDetail, actions: ModelRc<MeetingAction>) {
    let pack = w.global::<Pack>();
    pack.set_meeting_title(meeting_title(&d.title));
    pack.set_meeting_date(d.date.as_str().into());
    pack.set_meeting_duration(format_meeting_duration(d.duration_s).into());
    pack.set_meeting_key_points(string_model(&d.key_points));
    pack.set_meeting_decisions(string_model(&d.decisions));
    pack.set_meeting_actions(actions);
    // One paragraph per speaker line, with air between them.
    let transcript: Vec<&str> = d
        .transcript
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    pack.set_meeting_transcript(transcript.join("\n\n").into());
    pack.set_meeting_tab(0);
    pack.set_meeting_rev(pack.get_meeting_rev().wrapping_add(1));
    pack.set_meeting_open(true);
}

/// Action item rows; `added(index)` marks the ones whose reminder was already created.
pub fn meeting_actions(d: &MeetingDetail, added: impl Fn(usize) -> bool) -> Vec<MeetingAction> {
    d.action_items
        .iter()
        .enumerate()
        .map(|(i, text)| MeetingAction {
            text: text.trim().into(),
            added: added(i),
        })
        .collect()
}

impl PackState {
    // ---- meeting recorder ----

    /// Show "Summary Ready: <title> — Tap to View"; it hides itself after `meeting_banner_time`.
    pub fn show_meeting_banner(&mut self, w: &MainWindow, id: String, title: &str) {
        self.meeting_banner_id = id;
        let pack = w.global::<Pack>();
        pack.set_meeting_banner_title(meeting_title(title));
        pack.set_meeting_banner(true);
        let weak = w.as_weak();
        // Restarting the timer drops the previous banner's deadline.
        self.meeting_banner_timer.start(
            slint::TimerMode::SingleShot,
            self.meeting_banner_time,
            move || {
                if let Some(win) = weak.upgrade() {
                    win.global::<Pack>().set_meeting_banner(false);
                }
            },
        );
    }

    /// Hide the banner. Returns the id of the meeting it announced ("" when none was showing).
    pub fn hide_meeting_banner(&mut self, w: &MainWindow) -> String {
        self.meeting_banner_timer.stop();
        let pack = w.global::<Pack>();
        let was_shown = pack.get_meeting_banner();
        pack.set_meeting_banner(false);
        let id = std::mem::take(&mut self.meeting_banner_id);
        if was_shown {
            id
        } else {
            String::new()
        }
    }

    /// Show a meeting in the summary overlay.
    pub fn open_meeting(&mut self, w: &MainWindow, d: &MeetingDetail) {
        if self.meeting_banner_id == d.id {
            self.hide_meeting_banner(w);
        }
        if self.meeting_id != d.id {
            self.show_meeting_qa(w, &d.id);
        }
        self.meeting_id = d.id.clone();
        let added = &self.meeting_added;
        self.meeting_actions
            .set_vec(meeting_actions(d, |i| added.contains(&(d.id.clone(), i))));
        apply_meeting_detail(w, d, ModelRc::from(self.meeting_actions.clone()));
    }

    /// "+ Reminder" on action item `index` of the open summary: the row turns into "Added".
    /// Returns what to send (`None` for a row that does not exist or was added before).
    pub fn add_meeting_reminder(&mut self, index: i32) -> Option<(String, usize)> {
        let index = usize::try_from(index).ok()?;
        let mut row = self.meeting_actions.row_data(index)?;
        if row.added || self.meeting_id.is_empty() {
            return None;
        }
        row.added = true;
        self.meeting_actions.set_row_data(index, row);
        self.meeting_added.insert((self.meeting_id.clone(), index));
        Some((self.meeting_id.clone(), index))
    }
}
