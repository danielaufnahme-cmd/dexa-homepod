//! The screen controller: runs checks, applies live input and publishes the list as `SelfTestView`.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::checks::{run_auto, Probes};
use super::live_input::{expire_waiting, mark_operated, set_capturing, take_seen, touch_result};
use super::model::{
    blank_items, summary, Item, SelfTestView, Status, CHECK_TIMEOUT, OPERATE_TIMEOUT, UNAVAILABLE,
};
use super::real_probes::RealProbes;
use crate::bus::{Command, Event};
use crate::services::ServiceState;

pub struct SelfTest {
    st: Arc<ServiceState>,
    probes: Arc<dyn Probes>,
    hardware: bool,
    items: Mutex<Vec<Item>>,
    opened: Mutex<Option<Instant>>,
    touch_taps: Mutex<Option<usize>>,
    running: Mutex<bool>,
}

impl SelfTest {
    pub fn new(st: Arc<ServiceState>, probes: Arc<dyn Probes>, hardware: bool) -> Arc<Self> {
        Arc::new(Self {
            st,
            probes,
            hardware,
            items: Mutex::new(blank_items()),
            opened: Mutex::new(None),
            touch_taps: Mutex::new(None),
            running: Mutex::new(false),
        })
    }

    pub fn view(&self) -> SelfTestView {
        let items = self.items.lock().unwrap().clone();
        let mic_db = if self.hardware {
            crate::services::diag::mic_dbfs()
        } else {
            None
        };
        SelfTestView {
            summary: summary(&items),
            items,
            running: *self.running.lock().unwrap(),
            mic_db,
        }
    }

    fn publish(&self) {
        self.st.bus.emit(Event::SelfTest(self.view()));
    }

    fn set(&self, id: &str, status: Status, detail: &str) {
        if let Some(i) = self.items.lock().unwrap().iter_mut().find(|i| i.id == id) {
            i.status = status;
            i.detail = detail.to_owned();
        }
    }

    /// The screen was opened (or "Run again"): reset the list, start listening for presses, run the automatic checks.
    pub async fn open(self: &Arc<Self>) {
        *self.items.lock().unwrap() = blank_items();
        *self.opened.lock().unwrap() = Some(Instant::now());
        *self.touch_taps.lock().unwrap() = None;
        *self.running.lock().unwrap() = true;
        {
            let mut items = self.items.lock().unwrap();
            if self.hardware {
                for i in items.iter_mut().filter(|i| i.kind == "operate") {
                    i.status = Status::Waiting;
                    i.detail = match i.id.as_str() {
                        "knob_turn" => "turn the knob".into(),
                        "knob_press" => "press the knob".into(),
                        _ => "press it".into(),
                    };
                }
            } else {
                for i in items.iter_mut().filter(|i| i.kind != "auto") {
                    i.status = Status::Unavailable;
                    i.detail = UNAVAILABLE.into();
                }
            }
        }
        set_capturing(self.hardware);
        self.publish();
        for (id, status, detail) in run_auto(self.probes.clone(), CHECK_TIMEOUT).await {
            self.set(&id, status, &detail);
        }
        *self.running.lock().unwrap() = false;
        self.publish();
    }

    pub fn close(&self) {
        set_capturing(false);
        *self.opened.lock().unwrap() = None;
    }

    pub fn is_open(&self) -> bool {
        self.opened.lock().unwrap().is_some()
    }

    /// "touch" opens the touch test; "speaker" plays a short tone.
    pub fn action(self: &Arc<Self>, id: &str) {
        if !self.hardware {
            return;
        }
        match id {
            "touch" => {
                *self.touch_taps.lock().unwrap() = Some(0);
                crate::services::diag::touch_test(&self.st, true);
            }
            "speaker" => {
                self.set("speaker", Status::Waiting, "playing the tone...");
                self.publish();
                let me = self.clone();
                self.st.rt.spawn(async move {
                    me.st.bus.send(Command::Duck(true));
                    let play = tokio::task::spawn_blocking(|| {
                        crate::voice::tts::play_audio_bytes(
                            crate::services::diag::sweep_wav(660.0, 660.0, 1.2, 0.4),
                            "wav",
                        )
                    });
                    let result = tokio::time::timeout(Duration::from_secs(10), play).await;
                    me.st.bus.send(Command::Duck(false));
                    match result {
                        Ok(Ok(Ok(()))) => me.set(
                            "speaker",
                            Status::Ok,
                            "tone played: you should have heard it",
                        ),
                        Ok(Ok(Err(e))) => {
                            me.set("speaker", Status::Failed, &format!("cannot play: {e}"))
                        }
                        Ok(Err(_)) => {
                            me.set("speaker", Status::Failed, "the player stopped unexpectedly")
                        }
                        Err(_) => me.set(
                            "speaker",
                            Status::Timeout,
                            "the tone did not finish within 10 s",
                        ),
                    }
                    me.publish();
                });
            }
            _ => {}
        }
    }

    pub fn note_touch_tap(&self) {
        if let Some(n) = self.touch_taps.lock().unwrap().as_mut() {
            *n += 1;
        }
    }

    pub fn touch_done(&self) {
        let taps = self.touch_taps.lock().unwrap().take();
        if let Some(n) = taps {
            let (status, detail) = touch_result(n);
            self.set("touch", status, &detail);
            self.publish();
        }
    }

    /// Called twice a second while the screen is open.
    pub fn tick(&self) {
        let seen = take_seen();
        let waited = self
            .opened
            .lock()
            .unwrap()
            .map(|t| t.elapsed())
            .unwrap_or_default();
        let changed = {
            let mut items = self.items.lock().unwrap();
            let a = mark_operated(&mut items, &seen);
            let b = expire_waiting(&mut items, waited, OPERATE_TIMEOUT);
            a || b
        };
        // Also publish for the live microphone meter.
        if changed || self.hardware {
            self.publish();
        }
    }
}

/// Listen for the screen's commands. Does nothing until the self-test screen is opened.
pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    let hardware = crate::gpio::chip().is_some();
    let test = SelfTest::new(
        st.clone(),
        Arc::new(RealProbes::with_hardware(st.clone(), hardware)),
        hardware,
    );
    let mut cmds = st.bus.subscribe_commands();
    rt.spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_millis(500));
        loop {
            tokio::select! {
                cmd = cmds.recv() => match cmd {
                    Ok(Command::SelfTestOpen) => {
                        let t = test.clone();
                        tokio::spawn(async move { t.open().await });
                    }
                    Ok(Command::SelfTestClose) => test.close(),
                    Ok(Command::SelfTestAction { id }) => test.action(&id),
                    Ok(Command::TouchTestTap { .. }) => test.note_touch_tap(),
                    Ok(Command::TouchTestDone) => test.touch_done(),
                    Ok(Command::Quit) | Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    Ok(_) | Err(_) => {}
                },
                _ = tick.tick(), if test.is_open() => test.tick(),
            }
        }
    });
}

/// The list for the web panel: only the checks that need nobody to operate anything; the rest stays "not tested"
/// (on a machine without hardware they say "not available").
pub async fn snapshot(st: &Arc<ServiceState>) -> SelfTestView {
    let hardware = crate::gpio::chip().is_some();
    let probes: Arc<dyn Probes> = Arc::new(RealProbes::with_hardware(st.clone(), hardware));
    let mut items = blank_items();
    for i in items.iter_mut().filter(|i| i.kind != "auto") {
        if hardware {
            i.detail = "test it on the device screen (Tools > System > Self-test)".into();
        } else {
            i.status = Status::Unavailable;
            i.detail = UNAVAILABLE.into();
        }
    }
    for (id, status, detail) in run_auto(probes, CHECK_TIMEOUT).await {
        if let Some(i) = items.iter_mut().find(|i| i.id == id) {
            i.status = status;
            i.detail = detail;
        }
    }
    let mic_db = if hardware {
        crate::services::diag::mic_dbfs()
    } else {
        None
    };
    SelfTestView {
        summary: summary(&items),
        items,
        running: false,
        mic_db,
    }
}
