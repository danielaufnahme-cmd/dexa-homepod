//! Background worker: transcribes the chunks and writes the summary.

use super::*;

pub(super) async fn deepgram(
    http: &reqwest::Client,
    key: &str,
    wav: Vec<u8>,
) -> Result<Vec<Utterance>> {
    let resp = http
        .post(DEEPGRAM_URL)
        .header("Authorization", format!("Token {key}"))
        .header("Content-Type", "audio/wav")
        .body(wav)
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

/// A failure worth trying again later (no connection, server trouble), as opposed to a refusal.
pub(super) fn is_retryable(e: &anyhow::Error) -> bool {
    e.chain().any(|c| {
        c.downcast_ref::<reqwest::Error>()
            .is_some_and(|r| r.is_connect() || r.is_timeout() || r.is_request() || r.is_body())
    }) || {
        let m = e.to_string();
        m.contains("HTTP 5") || m.contains("HTTP 429")
    }
}

/// Transcribe one queued chunk. `Ok(false)` = try again later.
pub(super) async fn transcribe_one(
    st: &Arc<ServiceState>,
    http: &reqwest::Client,
    item: &Pending,
) -> Result<bool> {
    let wav_path = st
        .meetings
        .dir
        .join(&item.meeting)
        .join("chunks")
        .join(&item.chunk);
    let out = st
        .meetings
        .chunk_transcript_path(&item.meeting, &item.chunk);
    let utterances = match tokio::fs::read(&wav_path).await {
        // Under a quarter of a second: nothing to hear.
        Ok(wav) if wav.len() < 44 + 8_000 => Vec::new(),
        Ok(wav) => match st
            .config
            .secret("DEEPGRAM_API_KEY")
            .filter(|k| !k.trim().is_empty())
        {
            Some(key) => match deepgram(http, key.trim(), wav).await {
                Ok(u) => u,
                Err(e) if is_retryable(&e) => {
                    tracing::info!(
                        "meeting: chunk {} waits for the connection ({e})",
                        item.chunk
                    );
                    return Ok(false);
                }
                Err(e) => {
                    tracing::warn!("meeting: chunk {} was refused: {e:#}", item.chunk);
                    Vec::new()
                }
            },
            None => {
                tracing::warn!(
                    "meeting: DEEPGRAM_API_KEY is not configured, chunk {} has no transcript",
                    item.chunk
                );
                Vec::new()
            }
        },
        // The audio is gone (meeting deleted): nothing to do.
        Err(_) => return Ok(true),
    };
    if out.parent().is_some_and(Path::is_dir) {
        write_json(&out, &utterances)?;
    }
    Ok(true)
}

/// Write `transcript.txt`, ask Claude for the summary and save it. `Ok(false)` = try again later.
pub(super) async fn summarize(
    st: &Arc<ServiceState>,
    http: &reqwest::Client,
    id: &str,
) -> Result<bool> {
    let svc = &st.meetings;
    let Some(mut meta) = svc.meta(id) else {
        return Ok(true);
    };
    let dir = svc.dir.join(id);
    let transcript = assemble_transcript(&svc.chunk_transcripts(id), &meta.speakers);
    std::fs::write(dir.join("transcript.txt"), &transcript)?;

    let summary = if transcript.trim().is_empty() {
        Summary {
            title: format!("Recording {}", meta.date),
            key_points: vec!["No speech was transcribed.".into()],
            ..Default::default()
        }
    } else {
        let vcfg: crate::voice::VoiceConfig = st.config.section("voice");
        let text: String = transcript.chars().take(MAX_TRANSCRIPT_CHARS).collect();
        let default_language = svc.settings().summary_language;
        let answer = crate::voice::claude::simple_text(
            http,
            &st.config,
            &vcfg,
            SUMMARY_SYSTEM,
            &summary_prompt(
                &text,
                &meta.participants,
                &meta.moments,
                if meta.summary_language.is_empty() {
                    &default_language
                } else {
                    &meta.summary_language
                },
            ),
            1500,
        )
        .await;
        match answer.and_then(|a| parse_summary(&a)) {
            Ok(s) => s,
            Err(e) => {
                meta.summary_attempts += 1;
                svc.save_meta(&meta)?;
                if meta.summary_attempts < 3 || is_retryable(&e) {
                    tracing::warn!("meeting: summary failed, will try again: {e:#}");
                    return Ok(false);
                }
                tracing::warn!("meeting: summary failed for good: {e:#}");
                Summary {
                    title: format!("Meeting {}", meta.date),
                    key_points: vec![
                        "The summary could not be written. The transcript is saved.".into()
                    ],
                    ..Default::default()
                }
            }
        }
    };
    write_json(&dir.join("summary.json"), &summary)?;
    meta.title = summary.title.clone();
    meta.status = "done".into();
    std::fs::write(dir.join("summary.md"), summary_markdown(&meta, &summary))?;
    svc.save_meta(&meta)?;

    if svc.settings().delete_audio_after_summary {
        for entry in std::fs::read_dir(dir.join("chunks"))
            .into_iter()
            .flatten()
            .flatten()
        {
            if entry.path().extension().is_some_and(|x| x == "wav") {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
    svc.summarizing.lock().unwrap().retain(|x| x != id);
    svc.emit_state();
    svc.emit_list();
    st.bus.emit(Event::WakeScreen);
    st.bus.emit(Event::MeetingSummaryReady {
        id: id.to_owned(),
        title: summary.title,
        duration_s: meta.duration_s,
    });
    Ok(true)
}

/// After a crash or power loss: close open chunks and queue what was never transcribed.
pub(super) fn recover(svc: &MeetingService) {
    for mut meta in svc.all().into_iter().filter(|m| m.status != "done") {
        let chunks = svc.dir.join(&meta.id).join("chunks");
        let mut samples = 0u64;
        let mut wavs: Vec<PathBuf> = std::fs::read_dir(&chunks)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "wav"))
            .collect();
        wavs.sort();
        for wav in &wavs {
            samples += repair_wav(wav).unwrap_or(0) as u64;
            if !wav.with_extension("json").is_file() {
                let _ = svc.enqueue(&meta.id, wav);
            }
        }
        if meta.status == "recording" {
            meta.duration_s = samples / SAMPLE_RATE as u64;
            meta.status = "stopped".into();
            let _ = svc.save_meta(&meta);
        }
    }
}
