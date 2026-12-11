//! The school service: applies the schedule and manual switch, publishes the view and runs the task.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::config::{Saved, SchoolConfig};
use super::globals::{audio_allowed, inputs, ALLOW_SOUND, CONFIG, SCHOOL_ON};
use super::rules::{audio_allowed_for, schedule_active, school_mode_on};
use crate::bus::{Bus, Command, Event};
use crate::config::Config;
use crate::services::schooltypes::SchoolView;
use crate::services::ServiceState;

pub struct SchoolService {
    bus: Bus,
    pub cfg: SchoolConfig,
    pub(super) saved: Mutex<Saved>,
    scheduled: AtomicBool,
}

impl SchoolService {
    pub fn new_in(bus: Bus, config: &Config) -> Self {
        let cfg: SchoolConfig = config.section("school");
        let _ = CONFIG.set(cfg.clone());
        let saved: Saved = crate::config::load_state("school");
        let svc = Self {
            bus,
            cfg,
            saved: Mutex::new(saved),
            scheduled: AtomicBool::new(false),
        };
        svc.apply();
        svc
    }

    #[cfg(test)]
    pub(super) fn for_test(bus: Bus, cfg: SchoolConfig) -> Self {
        Self {
            bus,
            cfg,
            saved: Mutex::new(Saved::default()),
            scheduled: AtomicBool::new(false),
        }
    }

    fn manual(&self) -> Option<bool> {
        let saved = self.saved.lock().unwrap().manual;
        saved.or(self.cfg.school_mode.then_some(true))
    }

    fn allow_sound(&self) -> bool {
        self.saved
            .lock()
            .unwrap()
            .allow_sound
            .unwrap_or(self.cfg.allow_sound_at_school)
    }

    /// Push the present state into the globals. Returns the new view.
    pub(super) fn apply(&self) -> SchoolView {
        let scheduled = self.scheduled.load(Ordering::Relaxed);
        let on = school_mode_on(self.manual(), scheduled);
        SCHOOL_ON.store(on, Ordering::Relaxed);
        ALLOW_SOUND.store(self.allow_sound(), Ordering::Relaxed);
        self.view()
    }

    pub fn view(&self) -> SchoolView {
        let i = inputs();
        SchoolView {
            school_mode: i.school_mode,
            manual: self.manual().unwrap_or(false),
            scheduled: self.scheduled.load(Ordering::Relaxed),
            allow_sound: i.allow_sound,
            audio_muted: !audio_allowed_for(&i),
        }
    }

    pub fn emit(&self) {
        self.bus.emit(Event::School(self.view()));
    }

    fn persist(&self) {
        if let Err(e) = crate::config::save_state("school", &*self.saved.lock().unwrap()) {
            tracing::warn!("school: state not saved: {e:#}");
        }
    }

    /// The switch on the screen / web panel.
    pub fn set_school_mode(&self, on: bool) -> SchoolView {
        self.saved.lock().unwrap().manual = Some(on);
        self.persist();
        let v = self.apply();
        self.emit();
        v
    }

    pub fn set_allow_sound(&self, on: bool) -> SchoolView {
        self.saved.lock().unwrap().allow_sound = Some(on);
        self.persist();
        let v = self.apply();
        self.emit();
        v
    }

    /// Follow the weekday schedule. When the schedule flips, the switch made by hand is forgotten, so school mode
    /// comes on in the morning and goes off in the afternoon without help. Returns true when school mode changed.
    pub fn tick_schedule(&self, now: chrono::NaiveDateTime) -> bool {
        let scheduled = schedule_active(&self.cfg.mon_fri_start, &self.cfg.mon_fri_end, now);
        let was = self.scheduled.swap(scheduled, Ordering::Relaxed);
        let before = SCHOOL_ON.load(Ordering::Relaxed);
        if was != scheduled {
            let mut s = self.saved.lock().unwrap();
            if s.manual.is_some() {
                s.manual = None;
                drop(s);
                self.persist();
            }
        }
        self.apply();
        before != SCHOOL_ON.load(Ordering::Relaxed)
    }
}

/// Stop whatever is audible the moment the mute comes on (music, an alarm song).
fn silence_now(st: &ServiceState) {
    st.music.pause_for_mute();
}

pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    let mut events = st.bus.subscribe();
    let mut commands = st.bus.subscribe_commands();
    rt.spawn(async move {
        use tokio::sync::broadcast::error::RecvError;
        let mut tick = tokio::time::interval(Duration::from_secs(20));
        let mut was_muted = !audio_allowed();
        loop {
            let mut changed = false;
            tokio::select! {
                _ = tick.tick() => {
                    if st.school.tick_schedule(chrono::Local::now().naive_local()) {
                        let on = st.school.view().school_mode;
                        st.bus.emit(Event::Toast(if on { "School mode on: silent".into() } else { "School mode off".into() }));
                        changed = true;
                    }
                }
                cmd = commands.recv() => match cmd {
                    Ok(Command::SetSchoolMode(on)) => { st.school.set_school_mode(on); changed = true; }
                    Ok(Command::SetAllowSchoolSound(on)) => { st.school.set_allow_sound(on); changed = true; }
                    Ok(Command::UiReady) => st.school.emit(),
                    Ok(Command::Quit) => break,
                    Ok(_) | Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => break,
                },
                ev = events.recv() => match ev {
                    // A class recording or a carry mode started or stopped: the mute may have changed.
                    Ok(Event::Lecture(_)) | Ok(Event::Carry(_)) => changed = true,
                    // Music that starts while muted (an alarm song, a voice command typed in) is stopped at once.
                    Ok(Event::Playing(true)) if !audio_allowed() => silence_now(&st),
                    Ok(_) | Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => break,
                },
            }
            let muted = !audio_allowed();
            if muted && !was_muted {
                silence_now(&st);
            }
            if changed || muted != was_muted {
                st.school.emit();
            }
            was_muted = muted;
        }
    });
}
