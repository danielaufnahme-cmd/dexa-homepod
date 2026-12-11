//! The radar service: UART reader, shared state and the spawn entry point.

use super::*;

#[derive(Debug, Default, Clone)]
pub(super) struct Shared {
    present: bool,
    kind: TargetKind,
    confidence: f32,
    reading: Reading,
    mode: DistanceMode,
}

pub struct RadarService {
    pub cfg: RadarConfig,
    data_dir: PathBuf,
    toggles: Mutex<Toggles>,
    shared: Mutex<Shared>,
    online: AtomicBool,
    uart: AtomicBool,
    suspended: AtomicBool,
    verify: Mutex<Option<(TargetKind, f32)>>,
    lux: Mutex<Option<f32>>,
    last_pet: Mutex<Option<Instant>>,
    bus: crate::bus::Bus,
}

impl RadarService {
    pub fn new_in(bus: crate::bus::Bus, config: &Config, data_dir: &Path) -> Self {
        let cfg: RadarConfig = config.section("radar");
        let mut toggles = Toggles::from_config(&cfg);
        let saved: BTreeMap<String, bool> =
            std::fs::read_to_string(data_dir.join("state").join("radar_toggles.json"))
                .ok()
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_default();
        for (k, v) in saved {
            toggles.set(&k, v);
        }
        Self {
            cfg,
            data_dir: data_dir.to_owned(),
            toggles: Mutex::new(toggles),
            shared: Mutex::new(Shared {
                confidence: 1.0,
                ..Default::default()
            }),
            online: AtomicBool::new(false),
            uart: AtomicBool::new(false),
            suspended: AtomicBool::new(false),
            verify: Mutex::new(None),
            lux: Mutex::new(None),
            last_pet: Mutex::new(None),
            bus,
        }
    }

    pub fn toggles(&self) -> Toggles {
        self.toggles.lock().unwrap().clone()
    }

    pub fn set_toggle(&self, key: &str, on: bool) -> anyhow::Result<()> {
        let snapshot = {
            let mut t = self.toggles.lock().unwrap();
            anyhow::ensure!(t.set(key, on), "unknown radar setting: {key}");
            t.0.clone()
        };
        let path = self.data_dir.join("state").join("radar_toggles.json");
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, serde_json::to_string(&snapshot)?)?;
        // Releasing the hold at once when its switch goes off.
        if key == "hold_notifications" && !on {
            self.bus.hold_notifications(false);
        }
        Ok(())
    }

    pub fn online(&self) -> bool {
        self.online.load(Ordering::Relaxed)
    }

    /// Travel mode switches the radar off completely.
    pub fn set_suspended(&self, on: bool) {
        self.suspended.store(on, Ordering::Relaxed);
        if on {
            self.bus.hold_notifications(false);
        }
    }

    /// `vision.py` answered a `verify.request`.
    pub fn on_verify(&self, kind: TargetKind, score: f32) {
        *self.verify.lock().unwrap() = Some((kind, score));
    }

    pub fn on_lux(&self, level: f32) {
        *self.lux.lock().unwrap() = Some(level);
    }

    pub fn pet_log(&self) -> Vec<PetSighting> {
        read_list(&pet_log_path(&self.data_dir))
    }

    pub fn sleep_log(&self) -> Vec<SleepEntry> {
        read_list(&sleep_log_path(&self.data_dir))
    }

    pub(super) fn log_pet(&self, kind: TargetKind) {
        let now = Instant::now();
        let mut last = self.last_pet.lock().unwrap();
        if last.is_some_and(|t| now.duration_since(t) < PET_REPEAT) {
            return;
        }
        *last = Some(now);
        push_capped(
            &pet_log_path(&self.data_dir),
            PetSighting {
                time: chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
                kind: kind_name(kind).into(),
            },
            PET_LOG_MAX,
        );
    }

    pub(super) fn log_sleep(&self, still_minutes: u32, sound: &str) {
        let now = chrono::Local::now();
        let from = now - chrono::Duration::minutes(still_minutes as i64);
        push_capped(
            &sleep_log_path(&self.data_dir),
            SleepEntry {
                date: now.format("%Y-%m-%d").to_string(),
                still_from: from.format("%H:%M").to_string(),
                still_minutes,
                sound: sound.into(),
            },
            SLEEP_LOG_MAX,
        );
    }

    fn store(&self, p: &Presence, mode: DistanceMode) {
        *self.shared.lock().unwrap() = Shared {
            present: p.present,
            kind: p.kind,
            confidence: p.confidence,
            reading: p.reading,
            mode,
        };
    }

    /// Everything the web panel and the diagnostics screen show.
    pub fn snapshot_json(&self) -> Value {
        let s = self.shared.lock().unwrap().clone();
        let tgt = |t: Option<RadarTarget>| {
            t.map(|t| json!({"distance_cm": t.distance_cm, "energy": t.energy}))
        };
        json!({
            "enabled": self.cfg.enabled,
            "online": self.online(),
            "uart": self.uart.load(Ordering::Relaxed),
            "suspended": self.suspended.load(Ordering::Relaxed),
            "present": s.present,
            "target": kind_name(s.kind),
            "confidence": s.confidence,
            "distance_cm": s.reading.nearest_cm(),
            "moving": tgt(s.reading.moving),
            "stationary": tgt(s.reading.stationary),
            "max_distance_cm": self.cfg.max_distance_cm,
            "glance": s.mode == DistanceMode::Glance,
            "touch": s.mode == DistanceMode::Touch,
            "held_notifications": self.bus.held_count(),
            "toggles": self.toggles().0,
            "pet_log": self.pet_log(),
            "sleep_log": self.sleep_log(),
        })
    }

    /// One line for the on-device Diagnostics card.
    pub fn status_text(&self) -> String {
        if !self.online() {
            return "no radar".into();
        }
        let s = self.shared.lock().unwrap().clone();
        if !s.present {
            return "empty".into();
        }
        match s.reading.nearest_cm() {
            Some(d) => format!("{} {} cm", kind_name(s.kind), d),
            None => kind_name(s.kind).to_owned(),
        }
    }

    /// Send the current state to whoever listens (start-up, `Command::UiReady`).
    pub fn emit(&self) {
        let s = self.shared.lock().unwrap().clone();
        self.bus.emit(Event::RadarPresence {
            present: s.present,
            target: s.kind,
            distance_cm: s.reading.nearest_cm().unwrap_or(0),
            moving: s.reading.moving,
            stationary: s.reading.stationary,
            confidence: s.confidence,
        });
        self.bus.emit(Event::DistanceUi {
            glance: s.mode == DistanceMode::Glance,
            touch: s.mode == DistanceMode::Touch,
        });
    }
}

// ------------------------------------------------------------------ hardware

/// Latest samples written by the hardware thread, read by the brain task.
#[derive(Default)]
pub(super) struct HwState {
    out_high: Option<bool>,
    reading: Option<(Reading, Instant)>,
}

/// A report older than this means the UART is quiet: fall back to the OUT pin.
pub(super) const UART_STALE: Duration = Duration::from_secs(3);

#[cfg(target_os = "linux")]
pub(super) fn open_uart(path: &str, baud: u32) -> Option<std::fs::File> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;

    #[repr(C)]
    struct Termios2 {
        c_iflag: u32,
        c_oflag: u32,
        c_cflag: u32,
        c_lflag: u32,
        c_line: u8,
        c_cc: [u8; 19],
        c_ispeed: u32,
        c_ospeed: u32,
    }
    const TCGETS2: u32 = 0x802C_542A;
    const TCSETS2: u32 = 0x402C_542B;
    const CBAUD: u32 = 0o010017;
    const BOTHER: u32 = 0o010000;
    const CS8: u32 = 0o60;
    const CREAD: u32 = 0o200;
    const CLOCAL: u32 = 0o4000;

    if !Path::new(path).exists() {
        return None;
    }
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOCTTY | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let fd = file.as_raw_fd();
    // SAFETY: Termios2 is plain data; TCGETS2/TCSETS2 take exactly this struct.
    unsafe {
        let mut t: Termios2 = std::mem::zeroed();
        if libc::ioctl(fd, TCGETS2 as _, &mut t as *mut Termios2) < 0 {
            return None;
        }
        t.c_iflag = 0;
        t.c_oflag = 0;
        t.c_lflag = 0;
        t.c_cflag = (t.c_cflag & !CBAUD) | BOTHER | CS8 | CREAD | CLOCAL;
        t.c_ispeed = baud;
        t.c_ospeed = baud;
        t.c_cc[6] = 0; // VMIN
        t.c_cc[5] = 0; // VTIME
        if libc::ioctl(fd, TCSETS2 as _, &t as *const Termios2) < 0 {
            return None;
        }
    }
    Some(file)
}

#[cfg(not(target_os = "linux"))]
pub(super) fn open_uart(_: &str, _: u32) -> Option<std::fs::File> {
    None
}

/// Start the radar. Without the GPIO chip and the UART it only registers itself as offline.
pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    let svc = st.radar.clone();
    if !svc.cfg.enabled {
        tracing::info!("radar: disabled in config");
        return;
    }
    let out = crate::gpio::inputs(
        &[svc.cfg.out_gpio],
        crate::gpio::Pull::Down,
        crate::gpio::Edge::None,
        "homepod-radar",
    );
    let uart = open_uart(&svc.cfg.uart_device, svc.cfg.uart_baud);
    if out.is_none() && uart.is_none() {
        tracing::info!("radar: no OUT pin and no UART; presence automations are idle");
        return;
    }
    svc.online.store(true, Ordering::Relaxed);
    svc.uart.store(uart.is_some(), Ordering::Relaxed);
    tracing::info!(
        "radar: OUT pin {}, UART {}",
        if out.is_some() { "on" } else { "off" },
        if uart.is_some() {
            "on"
        } else {
            "off (OUT only)"
        }
    );

    let hw = Arc::new(Mutex::new(HwState::default()));
    // Reader thread: blocking reads stay off the async workers.
    {
        let hw = Arc::downgrade(&hw);
        let (max_cm, gates) = (svc.cfg.max_distance_cm, svc.cfg.ignored_gates.clone());
        let _ = std::thread::Builder::new()
            .name("homepod-radar".into())
            .spawn(move || {
                use std::io::Read;
                let mut uart = uart;
                let mut parser = Ld2410Parser::default();
                let mut buf = [0u8; 256];
                while let Some(hw) = hw.upgrade() {
                    let out_high = out.as_ref().and_then(|l| l.get(0).ok());
                    let mut reading = None;
                    if let Some(f) = uart.as_mut() {
                        while let Ok(n) = f.read(&mut buf) {
                            if n == 0 {
                                break;
                            }
                            for frame in parser.feed(&buf[..n]) {
                                reading = Some(filter_frame(&frame, max_cm, &gates));
                            }
                        }
                    }
                    {
                        let mut s = hw.lock().unwrap();
                        s.out_high = out_high;
                        if let Some(r) = reading {
                            s.reading = Some((r, Instant::now()));
                        }
                    }
                    drop(hw);
                    std::thread::sleep(Duration::from_millis(50));
                }
            });
    }

    let mut events = st.bus.subscribe();
    rt.spawn(async move {
        use tokio::sync::broadcast::error::RecvError;
        let mut brain = RadarBrain::new(&svc.cfg, svc.toggles(), true);
        let mut tick = tokio::time::interval(Duration::from_millis(250));
        let mut sound_kind = String::new();
        loop {
            tokio::select! {
                _ = tick.tick() => {
                    if svc.suspended.load(Ordering::Relaxed) {
                        continue;
                    }
                    brain.set_toggles(svc.toggles());
                    brain.set_camera_available(st.vision.snapshot().enabled);
                    if let Some(l) = svc.lux.lock().unwrap().take() {
                        crate::voice::tts::set_dark_room(l < DARK_BELOW);
                        brain.on_lux(l);
                    }
                    let now = Instant::now();
                    let mut acts = Vec::new();
                    if let Some((kind, score)) = svc.verify.lock().unwrap().take() {
                        acts.extend(brain.on_verify(kind, score, now));
                    }
                    let input = {
                        let s = hw.lock().unwrap();
                        Input {
                            out_high: s.out_high,
                            reading: s.reading.filter(|(_, t)| now.duration_since(*t) < UART_STALE).map(|(r, _)| r),
                        }
                    };
                    acts.extend(brain.tick(&input, now));
                    svc.store(&brain.presence, brain.distance_mode());
                    apply(&st, &svc, acts, &sound_kind).await;
                }
                ev = events.recv() => match ev {
                    Ok(e) => {
                        if let Event::SleepSound(k) = &e { sound_kind = k.clone(); }
                        let acts = brain.on_event(&e, Instant::now());
                        apply(&st, &svc, acts, &sound_kind).await;
                    }
                    Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => break,
                },
            }
        }
    });
}

/// Carry out what the brain decided.
pub(super) async fn apply(
    st: &Arc<ServiceState>,
    svc: &RadarService,
    acts: Vec<Act>,
    sound_kind: &str,
) {
    for act in acts {
        match act {
            Act::Emit(e) => st.bus.emit(e),
            Act::Cmd(c) => st.bus.send(c),
            Act::CameraSleep(sleep) => {
                if !crate::services::guards::travel_mode() {
                    st.vision.set_gate(sleep);
                }
            }
            Act::RequestVerify => st.vision.request("verify"),
            Act::PetLog(kind) => svc.log_pet(kind),
            Act::SleepLog { still_minutes } => svc.log_sleep(still_minutes, sound_kind),
            Act::HoldNotifications(hold) => {
                let released = st.bus.hold_notifications(hold);
                if released > 0 {
                    tracing::info!("radar: released {released} held notification(s)");
                }
            }
            Act::VoiceGain(g) => crate::voice::tts::set_voice_gain(g),
            Act::AwayAlert => {
                if st.vision.snapshot().away_mode {
                    st.bus.emit(Event::SoundAlert {
                        kind: "person_detected".into(),
                        confidence: 0.8,
                    });
                }
            }
            Act::StopMeeting => {
                if let Err(e) = crate::services::meetings::toggle(st) {
                    tracing::warn!("radar: could not stop the meeting: {e:#}");
                } else {
                    st.bus
                        .emit(Event::Toast("Meeting stopped: the room is empty".into()));
                }
            }
            Act::StopSleepSound => st.bus.send(Command::SleepSound {
                kind: String::new(),
                minutes: 0,
            }),
            Act::Greeting if st.bus.dnd() => {}
            Act::Greeting => st.bus.send(Command::Speak("Welcome back.".into())),
        }
    }
}
