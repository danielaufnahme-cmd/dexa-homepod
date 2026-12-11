//! Alarms screen: rows, next-alarm text and the time editor.

use super::*;

pub(super) fn alarm_id(id: &str) -> Option<u64> {
    id.trim().parse().ok()
}

/// `(time, am/pm)` of an alarm for the clock setting: `("07:05", "")` or `("7:05", "AM")`.
pub fn alarm_time_parts(hour: u8, minute: u8, use_24h: bool) -> (String, String) {
    if use_24h {
        (format!("{hour:02}:{minute:02}"), String::new())
    } else {
        let h12 = (hour + 11) % 12 + 1;
        (
            format!("{h12}:{minute:02}"),
            if hour < 12 { "AM" } else { "PM" }.into(),
        )
    }
}

/// The quiet clock indicator: the time of the next switched-on alarm ("" = none).
pub fn next_alarm_text(
    alarms: &[AlarmView],
    now: chrono::DateTime<chrono::Local>,
    use_24h: bool,
) -> String {
    match crate::services::timers::next_alarm_at(alarms, now) {
        Some((_, a)) => {
            let (t, ampm) = alarm_time_parts(a.hour, a.minute, use_24h);
            if ampm.is_empty() {
                t
            } else {
                format!("{t} {ampm}")
            }
        }
        None => String::new(),
    }
}

/// Minute of the day after a step of the time editor, wrapping around midnight. A ±5 touch step lands on a
/// multiple of five (07:03 + 5 = 07:05); the knob's ±1 and the ±60 hour steps keep the minutes as they are.
pub fn step_minute_of_day(current: i32, delta: i32) -> i32 {
    let day = 24 * 60;
    let cur = current.rem_euclid(day);
    let next = if delta.abs() == 5 && cur % 5 != 0 {
        if delta > 0 {
            (cur / 5 + 1) * 5
        } else {
            (cur / 5) * 5
        }
    } else {
        cur + delta
    };
    next.rem_euclid(day)
}

impl ToolsUi {
    /// The rows of the Alarms screen and the next-alarm indicator of the clock.
    pub fn fill_alarms(&mut self, w: &MainWindow) {
        let h24 = w.get_setting_24h();
        let t = w.global::<Tools>();
        t.set_al_24h(h24);
        let rows: Vec<AlarmRowUi> = self
            .alarms
            .iter()
            .map(|a| {
                let (time, ampm) = alarm_time_parts(a.hour, a.minute, h24);
                let repeat = if a.repeat_daily { "Every day" } else { "Once" };
                let sub = if a.label.trim().is_empty() {
                    repeat.to_string()
                } else {
                    format!("{repeat} · {}", a.label.trim())
                };
                AlarmRowUi {
                    id: ss(a.id.to_string()),
                    time: ss(time),
                    ampm: ss(ampm),
                    sub: ss(sub),
                    enabled: a.enabled,
                }
            })
            .collect();
        t.set_alarms(model(rows));
        self.refresh_next_alarm(w);
    }

    /// Called every minute too: which alarm is next changes as the clock passes them.
    pub fn refresh_next_alarm(&self, w: &MainWindow) {
        let text = next_alarm_text(&self.alarms, chrono::Local::now(), w.get_setting_24h());
        let pack = w.global::<Pack>();
        if pack.get_next_alarm() != text.as_str() {
            pack.set_next_alarm(ss(text));
        }
    }

    pub(super) fn open_time_editor(&mut self, w: &MainWindow, id: &str, minute_of_day: i32) {
        let t = w.global::<Tools>();
        t.set_al_confirm("".into());
        t.set_al_24h(w.get_setting_24h());
        t.set_al_edit_id(ss(id));
        t.set_al_edit_min(minute_of_day.rem_euclid(24 * 60));
        t.set_al_edit_open(true);
        crate::knob::set_time_edit(true);
    }

    pub fn close_time_editor(&mut self, w: &MainWindow) {
        w.global::<Tools>().set_al_edit_open(false);
        crate::knob::set_time_edit(false);
    }

    /// The editor really is on screen (the knob capture heals itself if it is not).
    pub(super) fn time_editor_shown(w: &MainWindow) -> bool {
        let t = w.global::<Tools>();
        t.get_open() && t.get_tool() == "alarms" && t.get_al_edit_open()
    }

    pub fn al_new(&mut self, w: &MainWindow) -> Out {
        self.open_time_editor(w, "", 7 * 60);
        Out::default()
    }

    pub fn al_edit(&mut self, w: &MainWindow, id: &str) -> Out {
        let Some(a) = alarm_id(id).and_then(|id| self.alarms.iter().find(|a| a.id == id)) else {
            return Out::default();
        };
        let m = i32::from(a.hour) * 60 + i32::from(a.minute);
        self.open_time_editor(w, id, m);
        Out::default()
    }

    pub fn al_step(&mut self, w: &MainWindow, delta: i32) -> Out {
        let t = w.global::<Tools>();
        t.set_al_edit_min(step_minute_of_day(t.get_al_edit_min(), delta));
        Out::default()
    }

    /// The knob turned while the editor is open: one minute per detent.
    pub fn al_dial(&mut self, w: &MainWindow, steps: i32) -> Out {
        if !Self::time_editor_shown(w) {
            crate::knob::set_time_edit(false);
            return Out::default();
        }
        self.al_step(w, steps)
    }

    /// The knob click while the editor is open.
    pub fn al_dial_press(&mut self, w: &MainWindow) -> Out {
        if !Self::time_editor_shown(w) {
            crate::knob::set_time_edit(false);
            return Out::default();
        }
        self.al_save(w)
    }

    pub fn al_save(&mut self, w: &MainWindow) -> Out {
        let t = w.global::<Tools>();
        let m = t.get_al_edit_min().rem_euclid(24 * 60);
        let (hour, minute) = ((m / 60) as u8, (m % 60) as u8);
        let id = t.get_al_edit_id().to_string();
        self.close_time_editor(w);
        let cmd = match alarm_id(&id) {
            Some(id) => Command::AlarmSetTime { id, hour, minute },
            None => Command::AlarmAdd { hour, minute },
        };
        let (time, ampm) = alarm_time_parts(hour, minute, w.get_setting_24h());
        let mut out = Out::toast(format!(
            "Alarm set for {time}{}",
            if ampm.is_empty() {
                String::new()
            } else {
                format!(" {ampm}")
            }
        ));
        out.push(cmd);
        out
    }

    /// First tap asks, the second deletes; "" = keep.
    pub fn al_delete(&mut self, w: &MainWindow, id: &str) -> Out {
        let t = w.global::<Tools>();
        if id.is_empty() {
            t.set_al_confirm("".into());
            return Out::default();
        }
        if t.get_al_confirm() != id {
            t.set_al_confirm(ss(id));
            return Out::default();
        }
        t.set_al_confirm("".into());
        alarm_id(id)
            .map(|id| Out::cmd(Command::AlarmDelete(id)))
            .unwrap_or_default()
    }

    /// The Bedtime button and tile: start the routine, or end it when it is on.
    pub fn bedtime(&mut self, w: &MainWindow) -> Out {
        Out::cmd(Command::Bedtime(!w.global::<Pack>().get_bedtime()))
    }
}
