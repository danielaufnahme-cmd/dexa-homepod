//! Alarm wake-up maths: the gentle volume ramp, the sunrise glow and the next alarm time.

use chrono::{DateTime, Local, TimeZone, Timelike};

use super::AlarmItem;
use crate::bus::AlarmView;

/// Sunrise glow window before an alarm; also the default for new alarms.
pub(super) const SUNRISE_WINDOW_SECS: i64 = 600;

/// Length of the gentle volume ramp of an alarm.
pub const RAMP_SECS: u32 = 90;
/// The ramp starts at this part of the set volume.
pub const RAMP_START: f32 = 0.08;

/// Volume `elapsed_s` seconds into the gentle ramp: a smooth rise from `start` to `target`, never louder than `target`
/// (and never below the quieter of the two). Pure.
pub fn ramp_volume(elapsed_s: f32, ramp_s: f32, start: f32, target: f32) -> f32 {
    let (lo, hi) = (start.min(target), target);
    if ramp_s <= 0.0 || elapsed_s >= ramp_s {
        return hi.clamp(0.0, 1.0);
    }
    let t = (elapsed_s / ramp_s).clamp(0.0, 1.0);
    let smooth = t * t * (3.0 - 2.0 * t);
    (lo + (hi - lo) * smooth).clamp(lo, hi).clamp(0.0, 1.0)
}

/// What the screen shows at sunrise `progress` (0..=1): brightness 5 % -> 100 % and a colour from deep orange to warm white.
pub fn sunrise_look(progress: f32) -> (f32, [u8; 3]) {
    let p = progress.clamp(0.0, 1.0);
    let lerp = |a: f32, b: f32| (a + (b - a) * p).round() as u8;
    (
        0.05 + 0.95 * p,
        [lerp(150.0, 255.0), lerp(40.0, 214.0), lerp(10.0, 160.0)],
    )
}

/// When the next switched-on alarm rings after `now` (today if its minute is still ahead, else tomorrow).
pub fn next_alarm_at(
    alarms: &[AlarmView],
    now: DateTime<Local>,
) -> Option<(DateTime<Local>, AlarmView)> {
    let today = now.date_naive();
    alarms
        .iter()
        .filter(|a| a.enabled)
        .filter_map(|a| {
            let ahead = (u32::from(a.hour), u32::from(a.minute)) > (now.hour(), now.minute());
            let day = if ahead { today } else { today.succ_opt()? };
            let at = Local
                .from_local_datetime(&day.and_hms_opt(u32::from(a.hour), u32::from(a.minute), 0)?)
                .earliest()?;
            Some((at, a.clone()))
        })
        .min_by_key(|(at, _)| *at)
}

/// Compute sunrise wake-up progress (0.0..=1.0) within 10 minutes (600s) before the next enabled alarm.
pub fn compute_sunrise_progress(alarms: &[AlarmItem], now: DateTime<Local>) -> f32 {
    let today = now.date_naive();
    let tomorrow = today + chrono::Duration::days(1);
    let mut best = 0.0_f32;

    for alarm in alarms {
        if !alarm.enabled || alarm.sunrise_minutes == 0 {
            continue;
        }
        let window = i64::from(alarm.sunrise_minutes) * 60;
        let dates = if alarm.last_fired_date == Some(today) {
            [Some(tomorrow), None]
        } else {
            [Some(today), Some(tomorrow)]
        };
        for d in dates.into_iter().flatten() {
            let Some(ndt) = d.and_hms_opt(alarm.hour as u32, alarm.minute as u32, 0) else {
                continue;
            };
            let Some(alarm_dt) = Local.from_local_datetime(&ndt).earliest() else {
                continue;
            };
            let secs_until = (alarm_dt - now).num_seconds();
            if (0..=window).contains(&secs_until) {
                let prog = ((window - secs_until) as f32 / window as f32).clamp(0.0, 1.0);
                if prog > best {
                    best = prog;
                }
            }
        }
    }
    best
}
