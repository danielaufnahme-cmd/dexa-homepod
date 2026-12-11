//! Short human texts for PC job results and durations.

pub(super) fn result_text(ok: bool, message: &str) -> String {
    let m: String = message.chars().take(80).collect();
    match (ok, m.is_empty()) {
        (true, true) => "done".into(),
        (true, false) => m,
        (false, true) => "failed".into(),
        (false, false) => format!("failed: {m}"),
    }
}

pub(super) fn fmt_duration(ms: u64) -> String {
    let s = ms / 1000;
    if s >= 3600 {
        format!("{}h {}m", s / 3600, s % 3600 / 60)
    } else if s >= 60 {
        format!("{}m {}s", s / 60, s % 60)
    } else {
        format!("{s}s")
    }
}

// ------------------------------------------------------------------- HTTP
