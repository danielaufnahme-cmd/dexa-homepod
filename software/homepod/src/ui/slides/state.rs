//! `SlidesUi`: the small UI-only state of the slides (finished PC jobs, load history, ticker draft).

use super::MAX_JOBS;
use slint::ComponentHandle;
use std::collections::VecDeque;

use chrono::{DateTime, Local};

use crate::services::slides::normalize_ticker;
use crate::ui::{MainWindow, Pack, PcJobRow};

use super::format::{format_job_duration, format_when, model};

#[derive(Debug, Default)]
pub struct SlidesUi {
    pub(super) jobs: VecDeque<PcJobRow>,
    pub(super) last_seen: Option<DateTime<Local>>,
    pub(super) online: bool,
    pub(super) draft: String,
    /// The sheet the viewer shows (so a list refresh can tell whether it is gone).
    pub open_sheet: String,
    pub sheet_gen: u64,
}

impl SlidesUi {
    /// `Event::PcTelemetry`.
    #[allow(clippy::too_many_arguments)]
    pub fn on_telemetry(
        &mut self,
        w: &MainWindow,
        cpu: Option<f32>,
        gpu: Option<f32>,
        ram_used_mb: u64,
        ram_total_mb: u64,
        vram_used_mb: u64,
        vram_total_mb: u64,
        online: bool,
        now: DateTime<Local>,
    ) {
        let pack = w.global::<Pack>();
        if online {
            self.last_seen = Some(now);
            pack.set_pc_cpu_temp(cpu.unwrap_or(-1.0));
            pack.set_pc_gpu_temp(gpu.unwrap_or(-1.0));
            let frac = if ram_total_mb > 0 {
                ram_used_mb as f32 / ram_total_mb as f32
            } else {
                0.0
            };
            pack.set_pc_ram_frac(frac.clamp(0.0, 1.0));
            pack.set_pc_ram_text(if ram_total_mb > 0 {
                format!(
                    "{:.1} / {:.0} GB",
                    ram_used_mb as f64 / 1024.0,
                    ram_total_mb as f64 / 1024.0
                )
                .into()
            } else {
                "".into()
            });
            let vfrac = if vram_total_mb > 0 {
                vram_used_mb as f32 / vram_total_mb as f32
            } else {
                0.0
            };
            pack.set_pc_vram_frac(vfrac.clamp(0.0, 1.0));
            pack.set_pc_vram_text(if vram_total_mb > 0 {
                format!(
                    "{:.1} / {:.0} GB",
                    vram_used_mb as f64 / 1024.0,
                    vram_total_mb as f64 / 1024.0
                )
                .into()
            } else {
                "".into()
            });
        }
        self.online = online;
        pack.set_pc_online(online);
        pack.set_pc_seen(self.seen_text(now).into());
    }

    /// No telemetry for a while: treat the PC as offline (the link may have died silently).
    pub fn check_stale(&mut self, w: &MainWindow, now: DateTime<Local>, after_s: i64) {
        if self.online
            && self
                .last_seen
                .is_some_and(|t| (now - t).num_seconds() > after_s)
        {
            self.on_telemetry(w, None, None, 0, 0, 0, 0, false, now);
        }
    }

    fn seen_text(&self, now: DateTime<Local>) -> String {
        match self.last_seen {
            Some(t) => format!("Last seen {}", format_when(t, now)),
            None => String::new(),
        }
    }

    /// `Event::PcJobDone`: newest first, at most `MAX_JOBS`.
    pub fn on_job_done(
        &mut self,
        w: &MainWindow,
        command: &str,
        exit_code: i32,
        duration_ms: u64,
        now: DateTime<Local>,
    ) {
        let command = command.split_whitespace().collect::<Vec<_>>().join(" ");
        self.jobs.push_front(PcJobRow {
            command: if command.is_empty() {
                "(command)".into()
            } else {
                command.into()
            },
            ok: exit_code == 0,
            code: exit_code,
            duration: format_job_duration(duration_ms).into(),
            time: now.format("%H:%M").to_string().into(),
        });
        self.jobs.truncate(MAX_JOBS);
        w.global::<Pack>()
            .set_pc_jobs(model(self.jobs.iter().cloned().collect()));
    }

    /// Mini keyboard on the markets slide: a character, "back" or "clear".
    pub fn ticker_key(&mut self, w: &MainWindow, key: &str) {
        match key {
            "back" => {
                self.draft.pop();
            }
            "clear" => self.draft.clear(),
            k => {
                for c in k.chars() {
                    let c = c.to_ascii_uppercase();
                    if self.draft.len() < 12
                        && (c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '^' | '='))
                    {
                        self.draft.push(c);
                    }
                }
            }
        }
        w.global::<Pack>()
            .set_ticker_draft(self.draft.clone().into());
    }

    /// The typed ticker if it is valid (the field is cleared either way).
    pub fn take_draft(&mut self, w: &MainWindow) -> Option<String> {
        let t = normalize_ticker(&self.draft);
        self.draft.clear();
        w.global::<Pack>().set_ticker_draft("".into());
        t
    }
}
