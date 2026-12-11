//! Voice tool: set, list and cancel timers, alarms and reminders.

use chrono::{DateTime, Local};
use serde_json::{json, Value};

use crate::services;
use crate::tools::async_trait_shim::BoxFuture;
use crate::tools::{Tool, ToolCtx};

pub struct TimerAlarmReminderTool;
impl Tool for TimerAlarmReminderTool {
    fn spec(&self) -> Value {
        json!({
            "name": "timer_alarm_reminder",
            "description": "Manage countdown timers, alarms (including music wake-up alarms with optional morning briefing), reminders, snooze, and dismiss. Reminders fire at a time, or when Face ID next sees a person ('remind me when I'm back', 'tell Ana when she comes in'), or the next morning when they are first seen.",
            "input_schema": {
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["set_timer", "cancel_timer", "set_alarm", "cancel_alarm", "set_reminder", "list", "dismiss", "snooze"]
                    },
                    "duration_seconds": { "type": "integer", "minimum": 1, "description": "Timer length in seconds" },
                    "label": { "type": "string", "description": "Timer/alarm label or reminder text" },
                    "hour": { "type": "integer", "minimum": 0, "maximum": 23, "description": "Alarm hour (0-23)" },
                    "minute": { "type": "integer", "minimum": 0, "maximum": 59, "description": "Alarm minute (0-59)" },
                    "briefing": { "type": "boolean", "description": "Speak morning briefing when alarm rings" },
                    "repeat_daily": { "type": "boolean", "description": "Repeat alarm every day" },
                    "in_minutes": { "type": "integer", "minimum": 1, "description": "Reminder delay in minutes from now" },
                    "at_iso": { "type": "string", "description": "Reminder timestamp (RFC3339 or YYYY-MM-DDTHH:MM)" },
                    "trigger": { "type": "string", "enum": ["time", "next_seen", "next_morning"], "description": "What fires a reminder: 'time' (default; needs in_minutes or at_iso), 'next_seen' (the next time the camera recognizes the person), 'next_morning' (the first time they are seen on or after start_hour)" },
                    "person": { "type": "string", "description": "Face ID user the reminder is for (next_seen / next_morning). Leave out for any enrolled user." },
                    "start_hour": { "type": "integer", "minimum": 0, "maximum": 23, "description": "Earliest hour for next_morning (default 6)" },
                    "id": { "type": "integer", "description": "Timer or alarm ID to cancel" }
                },
                "required": ["action"]
            }
        })
    }

    fn call(&self, ctx: ToolCtx, input: Value) -> BoxFuture<'static, anyhow::Result<String>> {
        Box::pin(async move {
            let state = services::state_or_init(&ctx);
            let action = input.get("action").and_then(Value::as_str).unwrap_or("");
            match action {
                "set_timer" => {
                    let secs = input
                        .get("duration_seconds")
                        .and_then(Value::as_u64)
                        .ok_or_else(|| anyhow::anyhow!("duration_seconds is required"))?;
                    let label = input.get("label").and_then(Value::as_str).unwrap_or("");
                    let t = state.timers.add_timer(secs, label)?;
                    Ok(format!(
                        "Timer #{} set for {}s{}.",
                        t.id,
                        t.total_s,
                        if t.label.is_empty() {
                            String::new()
                        } else {
                            format!(" ({})", t.label)
                        }
                    ))
                }
                "cancel_timer" => {
                    let id = input
                        .get("id")
                        .and_then(Value::as_u64)
                        .ok_or_else(|| anyhow::anyhow!("id is required"))?;
                    if state.timers.cancel_timer(id)? {
                        Ok(format!("Cancelled timer #{id}."))
                    } else {
                        Ok(format!("No active timer with id #{id}."))
                    }
                }
                "set_alarm" => {
                    let hour = input
                        .get("hour")
                        .and_then(Value::as_u64)
                        .ok_or_else(|| anyhow::anyhow!("hour is required"))?
                        as u8;
                    let minute = input.get("minute").and_then(Value::as_u64).unwrap_or(0) as u8;
                    let label = input.get("label").and_then(Value::as_str).unwrap_or("");
                    let briefing = input
                        .get("briefing")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let repeat_daily = input
                        .get("repeat_daily")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let a = state
                        .timers
                        .add_alarm(hour, minute, label, briefing, repeat_daily)?;
                    Ok(format!(
                        "Alarm #{} set for {:02}:{:02}.",
                        a.id, a.hour, a.minute
                    ))
                }
                "cancel_alarm" => {
                    let id = input
                        .get("id")
                        .and_then(Value::as_u64)
                        .ok_or_else(|| anyhow::anyhow!("id is required"))?;
                    if state.timers.cancel_alarm(id)? {
                        Ok(format!("Cancelled alarm #{id}."))
                    } else {
                        Ok(format!("No alarm with id #{id}."))
                    }
                }
                "set_reminder" => {
                    let text = input.get("label").and_then(Value::as_str).unwrap_or("");
                    let person = input
                        .get("person")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|p| !p.is_empty())
                        .map(str::to_owned);
                    let trigger = match input
                        .get("trigger")
                        .and_then(Value::as_str)
                        .unwrap_or("time")
                    {
                        "time" => None,
                        "next_seen" => Some(services::timers::ReminderTrigger::OnFaceSeen {
                            user_name: person,
                        }),
                        "next_morning" => {
                            Some(services::timers::ReminderTrigger::OnNextMorningSight {
                                user_name: person,
                                start_hour: input
                                    .get("start_hour")
                                    .and_then(Value::as_u64)
                                    .unwrap_or(6)
                                    .min(23) as u8,
                            })
                        }
                        other => anyhow::bail!(
                            "Unknown reminder trigger '{other}' (time, next_seen or next_morning)"
                        ),
                    };
                    if let Some(trigger) = trigger {
                        let r = state
                            .timers
                            .add_context_reminder(text, trigger, Local::now())?;
                        return Ok(format!(
                            "Reminder #{} set, {}: {}",
                            r.id,
                            r.trigger.describe(),
                            r.text
                        ));
                    }
                    let at = if let Some(mins) = input.get("in_minutes").and_then(Value::as_i64) {
                        Local::now() + chrono::Duration::minutes(mins)
                    } else if let Some(iso) = input.get("at_iso").and_then(Value::as_str) {
                        DateTime::parse_from_rfc3339(iso)
                            .map(|dt| dt.with_timezone(&Local))
                            .or_else(|_| {
                                chrono::NaiveDateTime::parse_from_str(iso, "%Y-%m-%dT%H:%M")
                                    .map(|ndt| ndt.and_local_timezone(Local).unwrap())
                            })?
                    } else {
                        anyhow::bail!("Provide in_minutes or at_iso for a reminder");
                    };
                    let r = state.timers.add_reminder(text, at)?;
                    Ok(format!(
                        "Reminder #{} set for {}: {}",
                        r.id,
                        r.at.format("%H:%M %b %-d"),
                        r.text
                    ))
                }
                "list" => {
                    let (timers, alarms, reminders) = state.timers.list_all();
                    let now = Local::now();
                    let t_lines: Vec<String> = timers
                        .iter()
                        .map(|t| {
                            let rem = (t.ends_at - now).num_seconds().max(0);
                            format!(
                                "Timer #{}: {} ({}s left)",
                                t.id,
                                if t.label.is_empty() {
                                    "Timer"
                                } else {
                                    &t.label
                                },
                                rem
                            )
                        })
                        .collect();
                    let a_lines: Vec<String> = alarms
                        .iter()
                        .map(|a| {
                            format!(
                                "Alarm #{}: {:02}:{:02} {}",
                                a.id,
                                a.hour,
                                a.minute,
                                if a.enabled { "enabled" } else { "off" }
                            )
                        })
                        .collect();
                    let r_lines: Vec<String> = reminders
                        .iter()
                        .map(|r| {
                            format!("Reminder #{}: '{}' {}", r.id, r.text, r.trigger.describe())
                        })
                        .collect();
                    let mut all = Vec::new();
                    all.extend(t_lines);
                    all.extend(a_lines);
                    all.extend(r_lines);
                    if all.is_empty() {
                        Ok("No active timers, alarms, or reminders.".into())
                    } else {
                        Ok(all.join("\n"))
                    }
                }
                "dismiss" => {
                    state.timers.dismiss_ringing();
                    Ok("Dismissed ringing.".into())
                }
                "snooze" => {
                    state.timers.snooze()?;
                    Ok("Snoozed for 9 minutes.".into())
                }
                other => anyhow::bail!("Unknown timer_alarm_reminder action '{other}'"),
            }
        })
    }
}
