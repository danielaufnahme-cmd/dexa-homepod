//! Clocks: the once-a-second tick for drill, exams, speed reader and subject balance, and the service task.

use std::sync::Arc;
use std::time::Duration;

use super::{Inner, StudyHub};
use chrono::Local;

use crate::bus::Event;
use crate::services::studyhub_engine::*;
use crate::services::studyhub_tools::*;
use crate::services::ServiceState;

fn is_clock_tool(tool: &str) -> bool {
    matches!(tool, "drill" | "oral" | "mock")
}

impl StudyHub {
    /// Once a second: the tools' clocks and the subject balance.
    pub fn on_second(self: &Arc<Self>, st: &Arc<ServiceState>) {
        let save_now = {
            let mut g = self.lock();
            g.ticks = g.ticks.wrapping_add(1);
            if g.ticks.is_multiple_of(5) {
                let week = iso_week_key(Local::now().date_naive());
                if g.store.balance.tick(5.0, &week) {
                    g.dirty = true;
                }
            }
            g.ticks.is_multiple_of(60)
        };
        if save_now {
            self.save_if_dirty();
        }
        let tool = self.lock().session.as_ref().map(|s| s.tool.clone());
        match tool.as_deref() {
            Some(t) if is_clock_tool(t) => {
                let env = self.env(st);
                let (before, after, fx, seq) = {
                    let mut g = self.lock();
                    let seq = g.seq;
                    let Inner { store, session, .. } = &mut *g;
                    let Some(s) = session.as_mut() else { return };
                    let before = render(s, store, &env);
                    let fx = step(s, store, &env, Action::Tick(1));
                    if fx.iter().any(Effect::is_async) {
                        s.busy = true;
                    }
                    (before, render(s, store, &env), fx, seq)
                };
                if before != after {
                    self.publish(after);
                }
                self.run_effects(st, fx, seq);
            }
            Some("balance") if self.lock().ticks.is_multiple_of(15) => self.refresh(st),
            _ => {}
        }
    }

    fn refresh(&self, st: &Arc<ServiceState>) {
        let env = self.env(st);
        let g = self.lock();
        if let Some(s) = g.session.as_ref() {
            self.publish(render(s, &g.store, &env));
        }
    }

    /// The speed reader: one phrase at a time, the WPM is read again before every phrase so the knob works live.
    pub(super) fn spawn_rsvp(self: &Arc<Self>, st: &Arc<ServiceState>) {
        let gen = {
            let mut g = self.lock();
            g.rsvp_gen += 1;
            g.rsvp_gen
        };
        let (hub, st) = (self.clone(), st.clone());
        st.rt.clone().spawn(async move {
            loop {
                let delay = {
                    let g = hub.lock();
                    if g.rsvp_gen != gen {
                        break;
                    }
                    match g.session.as_ref().map(|s| &s.kind) {
                        Some(Kind::Rsvp(r))
                            if r.phase == 1 && r.rsvp.as_ref().is_some_and(|x| x.playing) =>
                        {
                            r.rsvp.as_ref().map(Rsvp::delay_ms).unwrap_or(500)
                        }
                        _ => break,
                    }
                };
                tokio::time::sleep(Duration::from_millis(delay)).await;
                if hub.lock().rsvp_gen != gen {
                    break;
                }
                hub.act(&st, Action::Advance, false);
            }
        });
    }

    fn set_present(&self, present: bool) {
        let mut g = self.lock();
        g.store.balance.set_present(present);
    }
}

pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    let hub = st.hub.clone();
    let mut commands = st.bus.subscribe_commands();
    let mut events = st.bus.subscribe();
    rt.spawn(async move {
        use tokio::sync::broadcast::error::RecvError;
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                c = commands.recv() => match c {
                    Ok(cmd) => hub.handle(&st, cmd),
                    Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => break,
                },
                e = events.recv() => match e {
                    Ok(Event::RadarPresence { present, .. }) => hub.set_present(present),
                    Ok(_) | Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => break,
                },
                _ = tick.tick() => hub.on_second(&st),
            }
        }
    });
}
