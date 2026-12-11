//! Starting and stopping a meeting recording.

use super::*;

pub(super) fn new_id(now: chrono::DateTime<chrono::Local>) -> String {
    now.format("%Y%m%d-%H%M%S").to_string()
}

/// Start recording, or stop and summarize. Returns the new recording state.
pub fn toggle(st: &Arc<ServiceState>) -> Result<bool> {
    let live = st
        .meetings
        .live
        .lock()
        .unwrap()
        .as_ref()
        .map(|l| l.stop.clone());
    match live {
        Some(stop) => {
            stop.store(true, Ordering::Relaxed);
            Ok(false)
        }
        None => start(st).map(|_| true),
    }
}

pub(super) fn start(st: &Arc<ServiceState>) -> Result<String> {
    let mic = crate::voice::mic_handle();
    let fake = std::env::var("HOMEPOD_FAKE_MIC").is_ok();
    anyhow::ensure!(
        mic.is_some() || fake,
        "No microphone: recording works on the device only"
    );

    let now = chrono::Local::now();
    let id = new_id(now);
    let dir = st.meetings.dir.join(&id);
    let mut writer = ChunkWriter::new(dir.join("chunks"), (SAMPLE_RATE * CHUNK_SECONDS) as usize)?;
    let mut meta = Meta {
        id: id.clone(),
        date: now.format("%Y-%m-%d %H:%M").to_string(),
        status: "recording".into(),
        ..Default::default()
    };
    meta.participants.extend(st.vision.recent_face_name());
    st.meetings.save_meta(&meta)?;

    let stop = Arc::new(AtomicBool::new(false));
    st.meetings.moments.lock().unwrap().clear();
    *st.meetings.live.lock().unwrap() = Some(Live {
        id: id.clone(),
        started: Instant::now(),
        stop: stop.clone(),
    });
    RECORDING.store(true, Ordering::Relaxed);
    st.meetings.emit_state();

    let st = st.clone();
    let started_id = id.clone();
    st.rt.clone().spawn(async move {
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
                    st.meetings.emit_state();
                    // Who is in the room? (Face ID hints for the summary)
                    if let Some(name) = st.vision.recent_face_name().filter(|n| !meta.participants.contains(n)) {
                        meta.participants.push(name);
                        meta.moments = st.meetings.moments.lock().unwrap().clone();
                        let _ = st.meetings.save_meta(&meta);
                    }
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
                Ok(chunks) => {
                    for chunk in chunks {
                        if let Err(e) = st.meetings.enqueue(&id, &chunk) {
                            tracing::warn!("meeting: queue failed: {e:#}");
                        }
                    }
                }
                Err(e) => {
                    failed = Some(e);
                    break;
                }
            }
        }
        if let Some(e) = failed {
            tracing::warn!("meeting: recording stopped, disk write failed: {e:#}");
            st.bus.emit(Event::Toast("Recording stopped: the disk could not be written".into()));
        }
        // Stop: flush the last chunk, then the worker finishes transcripts and the summary.
        match writer.finish() {
            Ok(Some(chunk)) => {
                let _ = st.meetings.enqueue(&id, &chunk);
            }
            Ok(None) => {}
            Err(e) => tracing::warn!("meeting: closing the last chunk failed: {e:#}"),
        }
        meta.duration_s = writer.total_samples() / SAMPLE_RATE as u64;
        meta.status = "stopped".into();
        meta.moments = st.meetings.moments.lock().unwrap().clone();
        let _ = st.meetings.save_meta(&meta);
        st.meetings.summarizing.lock().unwrap().push(id.clone());
        *st.meetings.live.lock().unwrap() = None;
        RECORDING.store(false, Ordering::Relaxed);
        st.meetings.emit_state();
        st.meetings.wake.notify_one();
    });
    Ok(started_id)
}
