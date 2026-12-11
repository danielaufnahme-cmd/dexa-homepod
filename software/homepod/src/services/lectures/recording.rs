//! Live recording: start/stop toggle and the chunk recorder.

use super::*;

/// Start or stop the class recording. Returns whether a recording runs now.
pub fn toggle(st: &Arc<ServiceState>, subject: &str) -> Result<bool> {
    let stop = st
        .lectures
        .live
        .lock()
        .unwrap()
        .as_ref()
        .map(|l| l.stop.clone());
    match stop {
        Some(stop) => {
            stop.store(true, Ordering::Relaxed);
            Ok(false)
        }
        None => start(st, subject).map(|_| true),
    }
}

pub(super) fn new_id() -> String {
    chrono::Local::now().format("%Y%m%d-%H%M%S").to_string()
}

pub(super) fn start(st: &Arc<ServiceState>, subject: &str) -> Result<String> {
    let svc = &st.lectures;
    let mic = crate::voice::mic_handle();
    let fake = std::env::var("HOMEPOD_FAKE_MIC").is_ok();
    anyhow::ensure!(
        mic.is_some() || fake,
        "No microphone: class recording works on the device only"
    );
    anyhow::ensure!(!recording(), "A class is already being recorded");

    let id = new_id();
    let chunk_s = svc.cfg.chunk_s();
    let subject = nt::clean_subject(subject);
    let shown = if subject.is_empty() {
        nt::timetable_subject_now(&svc.slots).unwrap_or_default()
    } else {
        subject.clone()
    };
    let mut writer = ChunkWriter::new(
        svc.session_dir(&id).join("audio"),
        (SAMPLE_RATE * chunk_s) as usize,
    )?;
    let mut meta = SessionMeta {
        id: id.clone(),
        subject,
        started_unix: now_unix(),
        status: "recording".into(),
        source: "live".into(),
        chunk_s,
        ..Default::default()
    };
    svc.save_meta(&meta)?;

    let stop = Arc::new(AtomicBool::new(false));
    svc.total_chunks.store(0, Ordering::Relaxed);
    svc.done_chunks.store(0, Ordering::Relaxed);
    *svc.live.lock().unwrap() = Some(Live {
        id: id.clone(),
        subject: shown,
        started: Instant::now(),
        markers: Vec::new(),
        texts: Vec::new(),
        stop: stop.clone(),
    });
    RECORDING.store(true, Ordering::Relaxed);
    svc.emit();
    st.bus.emit(Event::Toast("Recording the class".into()));

    let st = st.clone();
    st.rt.clone().spawn(async move {
        let svc = &st.lectures;
        let mut mic_rx = mic.map(|m| m.subscribe());
        let started = Instant::now();
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        let silence = [0i16; 160];
        let mut failed = None;
        while !stop.load(Ordering::Relaxed) && started.elapsed() < MAX_RECORDING {
            let closed = tokio::select! {
                frame = async { match mic_rx.as_mut() { Some(rx) => rx.recv().await, None => std::future::pending().await } } => match frame {
                    Ok(frame) => writer.push(&frame[..]),
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => Ok(Vec::new()),
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                },
                _ = tick.tick() => {
                    // About once a second: the screen guard, the fan and the mute follow this.
                    st.bus.emit(Event::Lecture(svc.view()));
                    // Test microphone: one second of silence per second.
                    if mic_rx.is_none() {
                        let mut all = Vec::new();
                        let mut result = Ok(());
                        for _ in 0..100 {
                            match writer.push(&silence) {
                                Ok(c) => all.extend(c),
                                Err(e) => { result = Err(e); break; }
                            }
                        }
                        result.map(|()| all)
                    } else {
                        Ok(Vec::new())
                    }
                }
            };
            match closed {
                Ok(chunks) if !chunks.is_empty() => {
                    svc.total_chunks.fetch_add(chunks.len() as u32, Ordering::Relaxed);
                    svc.wake.notify_one();
                }
                Ok(_) => {}
                Err(e) => {
                    failed = Some(e);
                    break;
                }
            }
        }
        if let Some(e) = failed {
            tracing::warn!("lectures: recording stopped, disk write failed: {e:#}");
            st.bus.emit(Event::Toast("Recording stopped: the disk could not be written".into()));
        }
        match writer.finish() {
            Ok(Some(_)) => {
                svc.total_chunks.fetch_add(1, Ordering::Relaxed);
            }
            Ok(None) => {}
            Err(e) => tracing::warn!("lectures: closing the last chunk failed: {e:#}"),
        }
        meta.duration_s = writer.total_samples() / SAMPLE_RATE as u64;
        meta.status = "stopped".into();
        if let Some(l) = svc.live.lock().unwrap().take() {
            meta.markers = l.markers;
        }
        let _ = svc.save_meta(&meta);
        RECORDING.store(false, Ordering::Relaxed);
        svc.set_processing(true);
        svc.emit();
        st.bus.emit(Event::Toast("Class recording stopped, writing the notes".into()));
        svc.wake.notify_one();
    });
    Ok(id)
}
