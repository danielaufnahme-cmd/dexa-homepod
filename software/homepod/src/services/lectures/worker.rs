//! Transcription worker: Deepgram chunks, finalizing a lecture into notes.

use super::*;

/// A failure worth trying again later (no connection, server trouble), as opposed to a refusal.
pub(super) fn is_retryable(e: &anyhow::Error) -> bool {
    e.chain().any(|c| {
        c.downcast_ref::<reqwest::Error>()
            .is_some_and(|r| r.is_connect() || r.is_timeout() || r.is_request() || r.is_body())
    }) || {
        let m = e.to_string();
        m.contains("HTTP 5")
            || m.contains("HTTP 429")
            || m.contains("offline")
            || m.contains("cloud failed")
    }
}

pub(super) async fn deepgram(
    http: &reqwest::Client,
    key: &str,
    audio: Vec<u8>,
    content_type: &'static str,
) -> Result<Vec<Utterance>> {
    let resp = http
        .post(nt::deepgram_url())
        .header("Authorization", format!("Token {key}"))
        .header("Content-Type", content_type)
        .body(audio)
        .send()
        .await?;
    let status = resp.status();
    if !status.is_success() {
        anyhow::bail!(
            "Deepgram HTTP {status}: {}",
            resp.text()
                .await
                .unwrap_or_default()
                .chars()
                .take(200)
                .collect::<String>()
        );
    }
    Ok(parse_deepgram(&resp.json::<Value>().await?))
}

pub(super) fn chunk_index(path: &Path) -> u64 {
    path.file_stem()
        .and_then(|s| s.to_str())
        .map(|s| s.chars().filter(char::is_ascii_digit).collect::<String>())
        .and_then(|d| d.parse().ok())
        .unwrap_or(1)
}

/// Clean, transcribe and delete one chunk. `Ok(false)` = try again later (the raw chunk stays until it is transcribed).
pub(super) async fn transcribe_one(
    st: &Arc<ServiceState>,
    http: &reqwest::Client,
    meta: &SessionMeta,
    wav: &Path,
) -> Result<bool> {
    let svc = &st.lectures;
    let chunk_s = if meta.chunk_s == 0 {
        svc.cfg.chunk_s()
    } else {
        meta.chunk_s
    } as u64;
    let mut dsp_file = None;
    let result = async {
        let size = tokio::fs::metadata(wav).await.map(|m| m.len()).unwrap_or(0);
        // Under a quarter of a second of WAV: nothing to hear.
        if size < 44 + 8_000 && wav.extension().is_some_and(|e| e == "wav") {
            return Ok::<Option<Vec<Utterance>>, anyhow::Error>(Some(Vec::new()));
        }
        let mut send = wav.to_path_buf();
        if !meta.dsp_done {
            let out = wav.with_extension("dsp.wav");
            if run_ffmpeg(nt::ffmpeg_dsp_args(wav, &out)).await.is_some() {
                send = out.clone();
                dsp_file = Some(out);
            }
        }
        let audio = tokio::fs::read(&send).await.context("chunk unreadable")?;
        match st
            .config
            .secret("DEEPGRAM_API_KEY")
            .filter(|k| !k.trim().is_empty())
        {
            Some(key) => {
                match deepgram(http, key.trim(), audio, nt::audio_content_type(&send)).await {
                    Ok(u) => Ok(Some(u)),
                    Err(e) if is_retryable(&e) => {
                        tracing::info!(
                            "lectures: chunk {} waits for the connection ({e})",
                            wav.display()
                        );
                        Ok(None)
                    }
                    Err(e) => {
                        tracing::warn!("lectures: chunk was refused: {e:#}");
                        Ok(Some(Vec::new()))
                    }
                }
            }
            None => {
                tracing::warn!(
                    "lectures: DEEPGRAM_API_KEY is not configured, the class has no transcript"
                );
                Ok(Some(Vec::new()))
            }
        }
    }
    .await;
    // The cleaned temp file never outlives its chunk.
    if let Some(d) = &dsp_file {
        let _ = std::fs::remove_file(d);
    }
    match result? {
        None => Ok(false),
        Some(utterances) => {
            let text = sanitize_lines(&assemble_transcript(&[utterances], &BTreeMap::new()));
            let idx = chunk_index(wav);
            let ct = ChunkText {
                start_s: idx.saturating_sub(1) * chunk_s,
                len_s: chunk_s,
                text,
            };
            write_atomic(
                &svc.text_dir(&meta.id).join(format!("chunk_{idx:04}.json")),
                &serde_json::to_vec(&ct)?,
            )?;
            // Zero retention: the audio goes the moment its transcript is saved.
            let _ = std::fs::remove_file(wav);
            if let Some(l) = svc
                .live
                .lock()
                .unwrap()
                .as_mut()
                .filter(|l| l.id == meta.id)
            {
                l.texts.push(ct.text.clone());
            }
            svc.done_chunks.fetch_add(1, Ordering::Relaxed);
            svc.emit();
            Ok(true)
        }
    }
}

pub(super) fn sanitize_lines(s: &str) -> String {
    nt::sanitize_text(s)
}

/// The Cornell note of a stopped class. `Ok(false)` = try again later.
pub(super) async fn finalize(st: &Arc<ServiceState>, id: &str) -> Result<bool> {
    let svc = &st.lectures;
    let Some(mut meta) = svc.meta(id) else {
        return Ok(true);
    };
    svc.claim_inbox_photos(&mut meta);
    let chunks = svc.chunk_texts(id);
    let transcript: String = nt::transcript_with_times(&chunks)
        .chars()
        .take(MAX_TRANSCRIPT_CHARS)
        .collect();
    let started = chrono::DateTime::from_timestamp(meta.started_unix, 0)
        .map(|d| d.with_timezone(&chrono::Local))
        .unwrap_or_else(chrono::Local::now);
    let date = started.format("%Y-%m-%d").to_string();

    if transcript.trim().is_empty() {
        nt::cleanup(&svc.session_dir(id).join("audio"));
        let _ = std::fs::remove_dir_all(svc.session_dir(id));
        st.bus.emit(Event::Toast(
            "Class ended: no speech was transcribed, no note written".into(),
        ));
        return Ok(true);
    }

    let tt = nt::timetable_subject(
        &svc.slots,
        chrono::Datelike::weekday(&started).num_days_from_monday(),
        chrono::Timelike::hour(&started) * 60 + chrono::Timelike::minute(&started),
    );
    let subject = nt::resolve_subject(&meta.subject, tt.as_deref(), &transcript);
    let local_hints = nt::detect_exam_cues(&transcript);
    let confused: Vec<(u64, String)> = meta
        .markers
        .iter()
        .map(|t| {
            (
                *t,
                nt::confused_window(&chunks, *t, svc.cfg.confused_radius_s),
            )
        })
        .collect();
    let prompt = nt::cornell_prompt(&subject, &date, &transcript, &confused, &local_hints);

    let parsed = match ask_llm(st, nt::CORNELL_SYSTEM, &prompt, 4000).await {
        Ok(a) => nt::parse_cornell(&a.text).map_err(|e| (e, a.offline)),
        Err(e) => {
            if is_retryable(&e) && meta.attempts < 3 {
                meta.attempts += 1;
                svc.save_meta(&meta)?;
                tracing::warn!("lectures: note waits for the model: {e:#}");
                return Ok(false);
            }
            tracing::warn!("lectures: no model for the note: {e:#}");
            Err((e, true))
        }
    };
    let mut cornell = match parsed {
        Ok(c) => c,
        Err((e, offline)) => {
            if !offline && meta.attempts < 2 {
                meta.attempts += 1;
                svc.save_meta(&meta)?;
                tracing::warn!("lectures: note answer unusable, will try again: {e:#}");
                return Ok(false);
            }
            nt::fallback_cornell(&subject, &date, &chunks, &local_hints)
        }
    };
    cornell.subject = subject.clone();
    cornell.date = date.clone();
    if cornell.topic.trim().is_empty() {
        cornell.topic = format!("{subject} class");
    }
    cornell.exam_hints = nt::merge_hints(&cornell.exam_hints, &local_hints);
    let mut cornell = cornell.sanitized();

    // Whiteboard photos: read, then embedded in the section they were taken in.
    for photo in &meta.photos {
        let Ok(bytes) = std::fs::read(svc.session_dir(id).join("photos").join(&photo.file)) else {
            continue;
        };
        let text =
            match ask_llm_vision(st, &bytes, nt::OCR_SYSTEM, "Transcribe this board.", 900).await {
                Ok(t) => nt::sanitize_text(t.trim()),
                Err(e) => {
                    tracing::info!("lectures: board photo not read: {e:#}");
                    continue;
                }
            };
        if text.is_empty() || text.trim().eq_ignore_ascii_case("none") {
            continue;
        }
        let off = nt::photo_offset_s(photo.taken_unix, meta.started_unix, meta.duration_s)
            .unwrap_or(meta.duration_s);
        match nt::match_photo_to_section(off, &cornell.notes) {
            Some(i) => cornell.notes[i].images.push(text),
            None => match cornell.notes.iter_mut().find(|s| s.heading.is_empty()) {
                Some(s) => s.images.push(text),
                None => cornell.notes.push(Section {
                    heading: String::new(),
                    t_s: None,
                    points: Vec::new(),
                    images: vec![text],
                }),
            },
        }
    }

    // Write the note and its JSON.
    let dir = svc.study_dir.join(&subject);
    std::fs::create_dir_all(&dir)?;
    let base = format!("{date}_{}", nt::slugify(&cornell.topic, 40));
    let mut name = base.clone();
    let mut n = 2;
    while dir.join(format!("{name}.md")).exists() {
        name = format!("{base}-{n}");
        n += 1;
    }
    let md = nt::cornell_markdown(&cornell);
    write_atomic(
        &dir.join(format!("{name}.json")),
        &serde_json::to_vec_pretty(&cornell)?,
    )?;
    write_atomic(&dir.join(format!("{name}.md")), md.as_bytes())?;
    meta.note = format!("{subject}/{name}.md");
    meta.status = "done".into();
    let _ = svc.save_meta(&meta);

    // The audio session is over: everything of it goes.
    nt::cleanup(&svc.session_dir(id).join("audio"));
    let _ = std::fs::remove_dir_all(svc.session_dir(id));

    {
        let mut s = svc.state.lock().unwrap();
        s.last_subject = subject.clone();
        for a in &cornell.announcements {
            let id = proposal_id(&subject, a);
            if !s.proposals.iter().any(|p| p.id == id) {
                s.proposals.push(CalendarProposal {
                    id,
                    title: a.title.clone(),
                    date: a.date.clone(),
                    kind: a.kind.clone(),
                    subject: subject.clone(),
                });
            }
        }
        svc.save_state(&s);
    }
    sync_to_pc(&md);
    st.bus.emit(Event::Toast(format!(
        "Class note ready: {} · {}",
        subject, cornell.topic
    )));
    svc.emit_all(st);
    Ok(true)
}

pub(super) fn proposal_id(subject: &str, a: &nt::Announcement) -> String {
    format!(
        "{}-{}-{}",
        nt::slugify(subject, 12),
        nt::slugify(&a.title, 30),
        if a.date.is_empty() { "nodate" } else { &a.date }
    )
}

pub(super) async fn run_worker(st: Arc<ServiceState>) {
    let svc = &st.lectures;
    let purged = svc.purge_leftover_audio();
    if purged > 0 {
        tracing::info!("lectures: removed {purged} leftover audio file(s) of finished classes");
    }
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(90))
        .build()
        .unwrap_or_default();
    loop {
        let mut waiting = false;
        let sessions = svc.open_sessions();
        'sessions: for meta in &sessions {
            for chunk in svc.pending_chunks(&meta.id) {
                match transcribe_one(&st, &http, meta, &chunk).await {
                    Ok(true) => {}
                    Ok(false) => {
                        waiting = true;
                        break 'sessions;
                    }
                    Err(e) => {
                        tracing::warn!("lectures: {e:#}");
                        waiting = true;
                        break 'sessions;
                    }
                }
            }
        }
        if !waiting {
            for meta in svc
                .open_sessions()
                .into_iter()
                .filter(|m| m.status == "stopped")
            {
                if !svc.pending_chunks(&meta.id).is_empty() {
                    continue;
                }
                svc.set_processing(true);
                match finalize(&st, &meta.id).await {
                    Ok(true) => {}
                    Ok(false) => waiting = true,
                    Err(e) => {
                        tracing::warn!("lectures: note could not be saved: {e:#}");
                        waiting = true;
                    }
                }
            }
        }
        let busy = waiting || svc.live.lock().unwrap().is_some() || !svc.open_sessions().is_empty();
        if !busy {
            svc.set_processing(false);
            svc.total_chunks.store(0, Ordering::Relaxed);
            svc.done_chunks.store(0, Ordering::Relaxed);
        }
        svc.emit();
        let nap = if waiting {
            Duration::from_secs(30)
        } else {
            Duration::from_secs(3600)
        };
        let _ = tokio::time::timeout(nap, svc.wake.notified()).await;
    }
}
