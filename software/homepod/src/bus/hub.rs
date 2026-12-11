//! The `Bus` itself: two broadcast channels plus Do Not Disturb and call-time holding of events.

use tokio::sync::broadcast;

use super::command::Command;
use super::event::Event;

/// Both channels are broadcast: every part subscribes and ignores what isn't its own.
#[derive(Clone)]
pub struct Bus {
    pub events: broadcast::Sender<Event>,
    pub commands: broadcast::Sender<Command>,
    hold: std::sync::Arc<HoldGate>,
}

/// Non-urgent notifications can be held back while nobody is near (radar `hold_notifications`).
/// Held events wait here and go out in order when the gate opens.
#[derive(Default)]
struct HoldGate {
    holding: std::sync::atomic::AtomicBool,
    /// The "on a call" sign is on: also hold plain notifications (never alerts).
    call_hold: std::sync::atomic::AtomicBool,
    /// Do Not Disturb: the interruptions of `is_dnd_blocked` are dropped (not held: a nudge or a banner is stale by morning).
    dnd: std::sync::atomic::AtomicBool,
    queue: std::sync::Mutex<std::collections::VecDeque<Event>>,
}

const MAX_HELD: usize = 20;

/// Which events may be held: gentle nags and "ready" banners, never alarms, alerts or UI feedback.
pub fn is_holdable(e: &Event) -> bool {
    matches!(e, Event::HealthNudge(t) if !t.is_empty())
        || matches!(e, Event::MeetingSummaryReady { .. })
        || matches!(e, Event::UsbVideosFound { .. })
}

/// While "on a call": the holdable events above plus plain feed notifications (alerts, login codes and music still go through).
pub fn is_call_holdable(e: &Event) -> bool {
    is_holdable(e) || matches!(e, Event::Notification { kind, .. } if kind != "alert")
}

/// What Do Not Disturb keeps off the screen: health nudges, the "Summary Ready" banner and the "USB drive found" notice. Alarms, timers, reminders,
/// urgent alerts, answers to the user and the notification feed are never blocked. Greetings, parcel announcements and
/// the PC toasts check [`Bus::dnd`] where they are raised.
pub fn is_dnd_blocked(e: &Event) -> bool {
    is_holdable(e)
}

impl Bus {
    pub fn new() -> Self {
        let (events, _) = broadcast::channel(256);
        let (commands, _) = broadcast::channel(64);
        Self {
            events,
            commands,
            hold: std::sync::Arc::new(HoldGate::default()),
        }
    }
    pub fn emit(&self, e: Event) {
        if self.dnd() && is_dnd_blocked(&e) {
            return;
        }
        let call = self
            .hold
            .call_hold
            .load(std::sync::atomic::Ordering::Relaxed);
        if (self.hold.holding.load(std::sync::atomic::Ordering::Relaxed) && is_holdable(&e))
            || (call && is_call_holdable(&e))
        {
            let mut q = self.hold.queue.lock().unwrap();
            if q.len() >= MAX_HELD {
                q.pop_front();
            }
            q.push_back(e);
            return;
        }
        let _ = self.events.send(e);
    }
    /// Start or stop holding non-urgent notifications. Stopping sends what was held. Returns how many were released.
    pub fn hold_notifications(&self, hold: bool) -> usize {
        self.hold
            .holding
            .store(hold, std::sync::atomic::Ordering::Relaxed);
        if hold
            || self
                .hold
                .call_hold
                .load(std::sync::atomic::Ordering::Relaxed)
        {
            return 0;
        }
        let queued: Vec<Event> = self.hold.queue.lock().unwrap().drain(..).collect();
        let n = queued.len();
        for e in queued {
            let _ = self.events.send(e);
        }
        n
    }
    /// The "on a call" sign holds plain notifications while on; turning it off sends them (unless the radar still holds).
    pub fn hold_for_call(&self, on: bool) -> usize {
        self.hold
            .call_hold
            .store(on, std::sync::atomic::Ordering::Relaxed);
        if on || self.hold.holding.load(std::sync::atomic::Ordering::Relaxed) {
            return 0;
        }
        let queued: Vec<Event> = self.hold.queue.lock().unwrap().drain(..).collect();
        let n = queued.len();
        for e in queued {
            let _ = self.events.send(e);
        }
        n
    }
    /// Do Not Disturb on or off (the prefs service owns the saved state).
    pub fn set_dnd(&self, on: bool) {
        self.hold
            .dnd
            .store(on, std::sync::atomic::Ordering::Relaxed);
    }
    pub fn dnd(&self) -> bool {
        self.hold.dnd.load(std::sync::atomic::Ordering::Relaxed)
    }
    pub fn held_count(&self) -> usize {
        self.hold.queue.lock().unwrap().len()
    }
    pub fn send(&self, c: Command) {
        let _ = self.commands.send(c);
    }
    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }
    pub fn subscribe_commands(&self) -> broadcast::Receiver<Command> {
        self.commands.subscribe()
    }
}
