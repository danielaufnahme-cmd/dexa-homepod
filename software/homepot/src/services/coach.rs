//! Silent desk health coach (#13, optional).
//!
//! The camera sidecar reports every 30 s whether somebody is at the desk. After 45 minutes of
//! sitting without a real break a gentle banner (posture, stretch, water) appears on the screen;
//! it comes back every 30 minutes until the person has been away for three minutes. No sound, and
//! audio is never interrupted. Off unless `health_coach` is switched on.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::bus::{Bus, Event};

const FIRST_NUDGE: Duration = Duration::from_secs(45 * 60);
const REPEAT_NUDGE: Duration = Duration::from_secs(30 * 60);
/// Away for this long = a real break: the sitting clock starts again.
const BREAK: Duration = Duration::from_secs(3 * 60);
/// The banner goes away by itself after this long.
const BANNER_TIME: Duration = Duration::from_secs(120);

const NUDGES: [&str; 4] = [
    "45 minutes at the desk. Stand up and stretch for a minute.",
    "Posture check: shoulders down, back straight, screen at eye level.",
    "Time for a glass of water.",
    "Look out of the window for 20 seconds to rest your eyes.",
];

#[derive(Default)]
pub struct SitTracker {
    sitting_since: Option<Instant>,
    last_present: Option<Instant>,
    next_nudge_after: Option<Duration>,
    nudges: usize,
}

impl SitTracker {
    /// Feed one presence report. Returns a banner text when it is time for one.
    pub fn update(&mut self, present: bool, now: Instant) -> Option<&'static str> {
        if present {
            self.last_present = Some(now);
            let since = *self.sitting_since.get_or_insert(now);
            let due = *self.next_nudge_after.get_or_insert(FIRST_NUDGE);
            if now.duration_since(since) >= due {
                self.next_nudge_after = Some(due + REPEAT_NUDGE);
                let text = NUDGES[self.nudges % NUDGES.len()];
                self.nudges += 1;
                return Some(text);
            }
        } else if self
            .last_present
            .is_none_or(|t| now.duration_since(t) >= BREAK)
        {
            self.reset();
        }
        None
    }

    pub fn reset(&mut self) {
        let nudges = self.nudges;
        *self = Self {
            nudges,
            ..Self::default()
        };
    }

    /// Minutes of continuous sitting so far.
    pub fn sitting_minutes(&self, now: Instant) -> u64 {
        self.sitting_since
            .map_or(0, |t| now.duration_since(t).as_secs() / 60)
    }
}

pub struct CoachService {
    bus: Bus,
    tracker: Mutex<SitTracker>,
    /// Counts banners and dismissals, so a delayed "hide" never closes a newer banner.
    banner_gen: Arc<AtomicU64>,
}

impl CoachService {
    pub fn new(bus: Bus) -> Self {
        Self {
            bus,
            tracker: Mutex::new(SitTracker::default()),
            banner_gen: Arc::new(AtomicU64::new(0)),
        }
    }

    pub fn sitting_minutes(&self) -> u64 {
        self.tracker.lock().unwrap().sitting_minutes(Instant::now())
    }

    /// A presence report from the camera. `enabled` = the `health_coach` preference.
    pub fn on_presence(&self, present: bool, enabled: bool, rt: &tokio::runtime::Handle) {
        if !enabled {
            self.tracker.lock().unwrap().reset();
            return;
        }
        let Some(text) = self.tracker.lock().unwrap().update(present, Instant::now()) else {
            return;
        };
        let this_gen = self.banner_gen.fetch_add(1, Ordering::SeqCst) + 1;
        self.bus.emit(Event::WakeScreen);
        self.bus.emit(Event::HealthNudge(text.into()));
        // Hide it again later, unless a newer banner or a dismiss came in between.
        let (bus, gen) = (self.bus.clone(), self.banner_gen.clone());
        rt.spawn(async move {
            tokio::time::sleep(BANNER_TIME).await;
            if gen.load(Ordering::SeqCst) == this_gen {
                bus.emit(Event::HealthNudge(String::new()));
            }
        });
    }

    /// The user tapped the banner away.
    pub fn dismiss(&self) {
        self.banner_gen.fetch_add(1, Ordering::SeqCst);
        self.bus.emit(Event::HealthNudge(String::new()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nudges_after_45_minutes_then_every_30_until_a_real_break() {
        let mut t = SitTracker::default();
        let start = Instant::now();
        let at = |min: u64| start + Duration::from_secs(min * 60);

        for m in 0..45 {
            assert_eq!(t.update(true, at(m)), None, "minute {m}");
        }
        assert_eq!(t.update(true, at(45)), Some(NUDGES[0]));
        assert_eq!(t.update(true, at(46)), None);
        assert_eq!(t.sitting_minutes(at(46)), 46);
        // A short walk to the printer is not a break.
        assert_eq!(t.update(false, at(47)), None);
        assert_eq!(t.update(true, at(48)), None);
        assert_eq!(t.update(true, at(75)), Some(NUDGES[1]));

        // Three minutes away: the clock starts again.
        assert_eq!(t.update(false, at(76)), None);
        assert_eq!(t.update(false, at(79)), None);
        assert_eq!(t.sitting_minutes(at(79)), 0);
        assert_eq!(t.update(true, at(80)), None);
        assert_eq!(t.update(true, at(124)), None);
        assert_eq!(t.update(true, at(125)), Some(NUDGES[2]));
    }

    #[tokio::test]
    async fn nothing_is_shown_while_the_coach_is_off() {
        let bus = Bus::new();
        let mut rx = bus.subscribe();
        let coach = CoachService::new(bus);
        let rt = tokio::runtime::Handle::current();
        coach.on_presence(true, false, &rt);
        assert_eq!(coach.sitting_minutes(), 0);
        assert!(rx.try_recv().is_err());
        coach.dismiss();
        assert!(matches!(rx.try_recv(), Ok(Event::HealthNudge(t)) if t.is_empty()));
    }
}
