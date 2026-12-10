//! Anti-oversleep alarm mode (#22).
//!
//! When it is on (for every alarm, or for one alarm), a ringing alarm cannot simply be dismissed
//! or snoozed. It stops only when you EITHER look at the camera with your eyes open for two
//! seconds (Face ID) OR solve a quick sum, by tapping the answer or saying it. The alarm keeps
//! chiming meanwhile. After 15 minutes it gives up by itself so an empty flat is not rung forever.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::bus::{AlarmChallenge, Bus, Command, Event};
use crate::services::ServiceState;

const FACE_HOLD: Duration = Duration::from_secs(2);
/// A face report older than this no longer counts as "still looking".
const FACE_GAP: Duration = Duration::from_millis(1200);
const GIVE_UP: Duration = Duration::from_secs(15 * 60);

struct Active {
    question: String,
    answer: u32,
    choices: Vec<String>,
    face_since: Option<Instant>,
    last_face: Option<Instant>,
    progress: f32,
    started: Instant,
}

pub struct Oversleep {
    bus: Bus,
    active: Mutex<Option<Active>>,
}

/// A two-number sum and four answers (one right), from a seed.
pub fn make_problem(seed: u64) -> (String, u32, Vec<String>) {
    let mut x = seed | 1;
    let mut next = move || {
        // xorshift: small, good enough to vary the sums.
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    let a = 12 + (next() % 38) as u32; // 12..=49
    let b = 11 + (next() % 39) as u32; // 11..=49
    let answer = a + b;
    let mut choices = vec![answer];
    for offset in [10i64, -10, 1, -1, 2, -2, 11, -9] {
        let wrong = (answer as i64 + offset * if next() % 2 == 0 { 1 } else { -1 }) as u32;
        if !choices.contains(&wrong) && choices.len() < 4 {
            choices.push(wrong);
        }
    }
    let shift = (next() % 4) as usize;
    choices.rotate_left(shift);
    (
        format!("{a} + {b} = ?"),
        answer,
        choices.into_iter().map(|c| c.to_string()).collect(),
    )
}

fn random_seed() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    std::collections::hash_map::RandomState::new()
        .build_hasher()
        .finish()
}

/// Every number spoken or written in `text` ("it's 43", "forty three" as digits from the STT).
pub fn numbers_in(text: &str) -> Vec<u32> {
    text.split(|c: char| !c.is_ascii_digit())
        .filter_map(|t| t.parse().ok())
        .collect()
}

impl Oversleep {
    pub fn new(bus: Bus) -> Self {
        Self {
            bus,
            active: Mutex::new(None),
        }
    }

    pub fn is_active(&self) -> bool {
        self.active.lock().unwrap().is_some()
    }

    fn challenge_of(a: &Active) -> AlarmChallenge {
        AlarmChallenge {
            question: a.question.clone(),
            choices: a.choices.clone(),
            face_progress: a.progress,
        }
    }

    pub fn emit(&self) {
        let c = self.active.lock().unwrap().as_ref().map(Self::challenge_of);
        self.bus.emit(Event::AlarmChallenge(c));
    }

    fn begin(&self, seed: u64) {
        let (question, answer, choices) = make_problem(seed);
        *self.active.lock().unwrap() = Some(Active {
            question,
            answer,
            choices,
            face_since: None,
            last_face: None,
            progress: 0.0,
            started: Instant::now(),
        });
        self.emit();
    }

    /// Check an answer. Right = solved. Wrong = a fresh sum (no guessing through the buttons).
    fn try_answer(&self, text: &str, seed: u64) -> bool {
        let mut g = self.active.lock().unwrap();
        let Some(a) = g.as_mut() else { return false };
        if numbers_in(text).contains(&a.answer) {
            *g = None;
            return true;
        }
        let (question, answer, choices) = make_problem(seed);
        a.question = question;
        a.answer = answer;
        a.choices = choices;
        false
    }

    /// One face report. Returns true once an awake face has been held for two seconds.
    fn face(&self, awake: bool, now: Instant) -> (bool, bool) {
        let mut g = self.active.lock().unwrap();
        let Some(a) = g.as_mut() else {
            return (false, false);
        };
        let before = a.progress;
        // A pause in the reports (looked away, camera hiccup) starts the two seconds again.
        let continuous = a
            .last_face
            .is_some_and(|t| now.duration_since(t) <= FACE_GAP);
        if awake {
            if !continuous {
                a.face_since = Some(now);
            }
            a.last_face = Some(now);
            let held = now.duration_since(a.face_since.unwrap_or(now));
            a.progress = (held.as_secs_f32() / FACE_HOLD.as_secs_f32()).min(1.0);
            if held >= FACE_HOLD {
                *g = None;
                return (true, true);
            }
        } else {
            a.face_since = None;
            a.last_face = None;
            a.progress = 0.0;
        }
        (false, (a.progress - before).abs() > 0.01)
    }
}

fn solved(st: &Arc<ServiceState>, how: &str) {
    st.bus.emit(Event::AlarmChallenge(None));
    st.timers.set_dismiss_locked(false);
    st.timers.dismiss_ringing();
    st.bus
        .emit(Event::Toast(format!("Good morning! Alarm off ({how})")));
}

/// Start the challenge for the alarm that is ringing now.
pub fn arm(st: &Arc<ServiceState>) {
    if st.oversleep.is_active() {
        return;
    }
    st.timers.set_dismiss_locked(true);
    st.oversleep.begin(random_seed());
    let st = st.clone();
    st.rt.clone().spawn(async move {
        let mut beat = 0u32;
        loop {
            {
                let g = st.oversleep.active.lock().unwrap();
                match g.as_ref() {
                    None => break,
                    Some(a) if a.started.elapsed() >= GIVE_UP => {
                        drop(g);
                        *st.oversleep.active.lock().unwrap() = None;
                        solved(&st, "nobody answered");
                        break;
                    }
                    Some(_) => {}
                }
            }
            // Keep the camera reporting faces quickly, and keep ringing.
            st.vision.request("facefast");
            if beat % 3 == 0 {
                st.bus.send(Command::PlayChime);
                st.bus.emit(Event::WakeScreen);
            }
            beat += 1;
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    });
}

/// `Command::AlarmAnswer` (a tapped button) or a spoken answer. Returns true if that solved it.
pub fn answer(st: &Arc<ServiceState>, text: &str) -> bool {
    if !st.oversleep.is_active() {
        return false;
    }
    if st.oversleep.try_answer(text, random_seed()) {
        solved(st, "sum solved");
        true
    } else {
        st.oversleep.emit();
        st.bus.emit(Event::Toast("Not quite. Try this one".into()));
        false
    }
}

/// A face report from the camera (`awake` = an allowed face with eyes open).
pub fn on_face(st: &Arc<ServiceState>, awake: bool) {
    let (done, changed) = st.oversleep.face(awake, Instant::now());
    if done {
        solved(st, "Face ID");
    } else if changed {
        st.oversleep.emit();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn problems_have_one_right_answer_among_four() {
        for seed in 1..200u64 {
            let (q, answer, choices) = make_problem(seed * 7919);
            let nums = numbers_in(&q);
            assert_eq!(nums[0] + nums[1], answer, "{q}");
            assert_eq!(choices.len(), 4);
            assert_eq!(
                choices.iter().filter(|c| **c == answer.to_string()).count(),
                1
            );
            let mut unique = choices.clone();
            unique.sort();
            unique.dedup();
            assert_eq!(unique.len(), 4, "{choices:?}");
        }
        assert_eq!(numbers_in("it's 43, I think"), vec![43]);
    }

    #[test]
    fn a_wrong_answer_gives_a_new_sum_and_the_right_one_ends_it() {
        let o = Oversleep::new(Bus::new());
        assert!(!o.try_answer("5", 1));
        o.begin(12345);
        let first = o.active.lock().unwrap().as_ref().unwrap().question.clone();
        assert!(!o.try_answer("1", 99999));
        let (second, right) = {
            let g = o.active.lock().unwrap();
            let a = g.as_ref().unwrap();
            (a.question.clone(), a.answer)
        };
        assert_ne!(first, second);
        assert!(o.try_answer(&format!("the answer is {right}"), 5));
        assert!(!o.is_active());
    }

    #[test]
    fn face_must_be_held_for_two_seconds_without_a_gap() {
        let o = Oversleep::new(Bus::new());
        o.begin(42);
        let t0 = Instant::now();
        let ms = |n: u64| t0 + Duration::from_millis(n);
        assert_eq!(o.face(true, ms(0)), (false, false));
        assert!(!o.face(true, ms(500)).0);
        assert!(!o.face(true, ms(1000)).0);
        // Eyes closed: back to zero.
        assert_eq!(o.face(false, ms(1250)), (false, true));
        assert!(!o.face(true, ms(1500)).0);
        assert!(!o.face(true, ms(2500)).0);
        // Reports stopped for two seconds: that is not "held".
        assert!(!o.face(true, ms(4500)).0);
        for t in (4750..6500).step_by(250) {
            assert!(!o.face(true, ms(t)).0, "{t}");
        }
        assert!(o.face(true, ms(6500)).0);
        assert!(!o.is_active());
    }
}
