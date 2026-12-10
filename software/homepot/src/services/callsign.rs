//! "On a call" sign.
//!
//! While on, the screen shows the sign (`Event::InCall(true)`), the fan guard stays quiet
//! (`guards::set_in_call`), and plain notifications are held back by the bus (alerts, login codes, timers and
//! alarms still come through) and are shown when the sign goes off. Music is never touched: an explicit
//! "play music" still plays.
//!
//! Switched by voice (`call_sign` tool), the web panel (`POST /api/callsign`), `Command::SetInCall(bool)`.
//! The PC companion reports "microphone in use" (`ToHomepod::MicInUse` -> `Command::PcMicInUse`): the sign goes
//! on with source `Pc` and off again when the PC stops recording, but only a sign that the PC switched on is
//! switched off by it (a manual sign stays). `[call_sign] pc_mic = false` ignores the PC. A forgotten sign
//! switches itself off after `[call_sign] max_minutes` (default 240).
//! `Command::RecordMeetingFromCall` starts the meeting recorder from the sign's "Record in Meeting" button.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Deserialize;

use crate::bus::{Bus, Command, Event};
use crate::services::{guards, meetings, ServiceState};

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct CallSignConfig {
    pub max_minutes: u64,
    /// Follow the PC companion's "microphone in use".
    pub pc_mic: bool,
}

impl Default for CallSignConfig {
    fn default() -> Self {
        Self {
            max_minutes: 240,
            pc_mic: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Manual,
    /// The PC companion reported "microphone in use".
    Pc,
}

impl Source {
    pub fn name(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Pc => "pc",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct InCall {
    pub on: bool,
    pub source: Option<Source>,
}

pub struct CallSign {
    bus: Bus,
    inner: Mutex<(InCall, Option<Instant>)>,
}

impl CallSign {
    pub fn new(bus: Bus) -> Self {
        Self {
            bus,
            inner: Mutex::new((InCall::default(), None)),
        }
    }

    pub fn state(&self) -> InCall {
        self.inner.lock().unwrap().0
    }

    /// Switch the sign. Returns true if anything changed.
    pub fn set(&self, on: bool, source: Source) -> bool {
        let changed = {
            let mut g = self.inner.lock().unwrap();
            if g.0.on == on {
                false
            } else {
                g.0 = InCall {
                    on,
                    source: on.then_some(source),
                };
                g.1 = on.then(Instant::now);
                true
            }
        };
        if changed {
            guards::set_in_call(on);
            self.bus.hold_for_call(on);
            self.bus.emit(Event::InCall(on));
            if on {
                self.bus.emit(Event::WakeScreen);
            }
        }
        changed
    }

    /// The PC's microphone state. On: sign on (source PC). Off: only a sign that the PC switched on goes off.
    /// Returns true if the sign changed.
    pub fn pc_mic(&self, active: bool) -> bool {
        if active {
            self.set(true, Source::Pc)
        } else if self.state().source == Some(Source::Pc) {
            self.set(false, Source::Pc)
        } else {
            false
        }
    }

    /// Switch off a forgotten sign. Returns true if it did.
    pub fn expire(&self, max: Duration) -> bool {
        let stale = self
            .inner
            .lock()
            .unwrap()
            .1
            .is_some_and(|t| t.elapsed() >= max);
        stale && self.set(false, Source::Manual)
    }

    pub fn emit_state(&self) {
        self.bus.emit(Event::InCall(self.state().on));
    }

    pub fn status_json(&self) -> serde_json::Value {
        let s = self.state();
        serde_json::json!({ "on": s.on, "source": s.source.map(Source::name), "recording_meeting": meetings::recording(), "pc_detection": false })
    }
}

pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    let mut rx = st.bus.subscribe_commands();
    let st2 = st.clone();
    rt.spawn(async move {
        while let Ok(cmd) = rx.recv().await {
            match cmd {
                Command::SetInCall(on) => {
                    st2.daily.call.set(on, Source::Manual);
                }
                Command::PcMicInUse { active } => {
                    if st2.config.section::<CallSignConfig>("call_sign").pc_mic {
                        st2.daily.call.pc_mic(active);
                    }
                }
                Command::RecordMeetingFromCall => {
                    if meetings::recording() {
                        st2.bus.emit(Event::Toast("Already recording".into()));
                    } else if let Err(e) = meetings::toggle(&st2) {
                        st2.bus.emit(Event::Toast(e.to_string()));
                    }
                }
                _ => {}
            }
        }
    });
    rt.spawn(async move {
        let max = Duration::from_secs(
            st.config
                .section::<CallSignConfig>("call_sign")
                .max_minutes
                .clamp(5, 24 * 60)
                * 60,
        );
        loop {
            tokio::time::sleep(Duration::from_secs(30)).await;
            if st.daily.call.expire(max) {
                st.bus.emit(Event::Toast("Call sign switched off".into()));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pc_microphone_switches_only_its_own_sign() {
        let c = CallSign::new(Bus::new());
        assert!(c.pc_mic(true));
        assert_eq!(
            c.state(),
            InCall {
                on: true,
                source: Some(Source::Pc)
            }
        );
        assert!(c.pc_mic(false));
        assert!(!c.state().on);
        // A manual sign is not switched off by the PC, and the PC does not take it over.
        c.set(true, Source::Manual);
        assert!(!c.pc_mic(true));
        assert!(!c.pc_mic(false));
        assert_eq!(
            c.state(),
            InCall {
                on: true,
                source: Some(Source::Manual)
            }
        );
        assert!(!c.pc_mic(false), "nothing to switch off");
    }

    #[test]
    fn the_sign_holds_plain_notifications_but_not_alerts() {
        let bus = Bus::new();
        let mut rx = bus.subscribe();
        let c = CallSign::new(bus.clone());
        assert!(c.set(true, Source::Manual));
        assert!(!c.set(true, Source::Manual)); // no change, no second event
        assert_eq!(
            c.state(),
            InCall {
                on: true,
                source: Some(Source::Manual)
            }
        );
        bus.emit(Event::Notification {
            kind: "pc".into(),
            title: "Job".into(),
            text: "done".into(),
        });
        bus.emit(Event::Notification {
            kind: "alert".into(),
            title: "Power".into(),
            text: "out".into(),
        });
        bus.emit(Event::Toast("hi".into()));
        assert_eq!(bus.held_count(), 1);
        assert!(c.set(false, Source::Manual));
        assert_eq!(bus.held_count(), 0);
        let mut seen = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            seen.push(ev);
        }
        assert!(seen.contains(&Event::InCall(true)) && seen.contains(&Event::InCall(false)));
        // the held feed item came out after the alert and the toast, when the sign went off
        let pos = |f: &dyn Fn(&Event) -> bool| seen.iter().position(|e| f(e)).unwrap();
        let alert = pos(&|e| matches!(e, Event::Notification { kind, .. } if kind == "alert"));
        let held = pos(&|e| matches!(e, Event::Notification { kind, .. } if kind == "pc"));
        assert!(alert < held);
    }

    #[test]
    fn a_forgotten_sign_switches_off() {
        let c = CallSign::new(Bus::new());
        assert!(!c.expire(Duration::from_secs(0)));
        c.set(true, Source::Manual);
        assert!(!c.expire(Duration::from_secs(3600)));
        assert!(c.expire(Duration::from_secs(0)));
        assert!(!c.state().on);
    }

    #[test]
    fn the_radar_hold_and_the_call_hold_do_not_release_each_other() {
        let bus = Bus::new();
        bus.hold_notifications(true);
        bus.hold_for_call(true);
        bus.emit(Event::HealthNudge("stretch".into()));
        bus.hold_notifications(false); // radar: someone is back, but the call goes on
        assert_eq!(bus.held_count(), 1);
        assert_eq!(bus.hold_for_call(false), 1);
    }
}
