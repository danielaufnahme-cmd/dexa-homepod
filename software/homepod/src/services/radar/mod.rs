//! Presence radar (HLK-LD2410C): who is in the room, how far away, and what the automations do about it.
//!
//! Hardware: the OUT pin (presence, `[radar] out_gpio`) and optionally the UART report stream
//! (`uart_device`, 256000 baud) with moving / stationary distance and energy. A missing UART means
//! OUT-only; a missing GPIO chip means no radar at all and every automation sits idle.
//!
//! The parts, all pure and tested without hardware:
//! * [`Ld2410Parser`] and [`filter_frame`]     report frames -> filtered readings
//! * [`PresenceDebouncer`]                     OUT high >= 1.2 s = present, low for `hold_away_secs` = away
//! * [`route`]                                 what each [`TargetKind`] is allowed to trigger
//! * the automations                           [`camera_should_sleep`], [`distance_mode`], [`FollowMe`],
//!   [`meeting_should_stop`], [`should_hold_notifications`], [`StillnessTracker`],
//!   [`BreakNudger`], [`dark_wake_action`], [`adaptive_gain`]
//! * [`RadarBrain`]                            puts them together: inputs in, a list of [`Act`]s out
//!
//! The camera is only asked once per visit what it sees (`verify.request`, answered by `vision.py`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::bus::{Command, Event, VoiceState};
pub use crate::bus::{RadarTarget, TargetKind};
use crate::config::Config;
use crate::services::ServiceState;

mod brain;
mod config;
mod ld2410;
mod logs;
mod rules;
mod service;

pub use self::brain::*;
pub use self::config::*;
pub use self::ld2410::*;
pub use self::logs::*;
pub use self::rules::*;
pub use self::service::*;

#[cfg(test)]
mod tests;
