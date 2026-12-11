//! Resume marks: where a movie or episode was left off.

use super::*;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Mark {
    pub position_s: f64,
    pub duration_s: f64,
    pub watched: bool,
}

/// Update a mark from a playback position: near the end (last 5 %, or the last 90 s) = watched, position cleared.
pub fn update_mark(mark: &mut Mark, position_s: f64, duration_s: f64) {
    if duration_s > 0.0 {
        mark.duration_s = duration_s;
    }
    let d = mark.duration_s;
    if d > 60.0 && (position_s >= d * 0.95 || position_s >= d - 90.0) {
        mark.watched = true;
        mark.position_s = 0.0;
    } else if position_s >= 5.0 {
        mark.position_s = position_s;
    }
}

/// Where to resume: only when it is worth it (past 10 s and not watched).
pub fn resume_point(mark: Option<&Mark>) -> f64 {
    mark.filter(|m| !m.watched && m.position_s > 10.0)
        .map_or(0.0, |m| (m.position_s - 3.0).max(0.0))
}
