//! Importing audio from Matrix or the PC: ffmpeg conversion and URL download.

use super::*;

pub(super) static FFMPEG_WARNED: AtomicBool = AtomicBool::new(false);

/// Run `ffmpeg`. `None` = it is not installed (logged once) or failed; the caller then uses the raw audio.
pub(super) async fn run_ffmpeg(args: Vec<String>) -> Option<()> {
    match tokio::process::Command::new("ffmpeg")
        .args(&args)
        .stdin(std::process::Stdio::null())
        .output()
        .await
    {
        Ok(o) if o.status.success() => Some(()),
        Ok(o) => {
            tracing::warn!(
                "lectures: ffmpeg failed: {}",
                String::from_utf8_lossy(&o.stderr)
                    .chars()
                    .take(200)
                    .collect::<String>()
            );
            None
        }
        Err(e) => {
            if !FFMPEG_WARNED.swap(true, Ordering::Relaxed) {
                tracing::warn!(
                    "lectures: ffmpeg is not available ({e}); the raw audio is sent to Deepgram"
                );
            }
            None
        }
    }
}

/// A recording file from the phone or the PC becomes a session: cleaned, cut into chunks, the source file deleted.
/// `uploaded_unix` is when it was sent (the class ended about then). Returns the session id.
pub async fn import_audio(
    st: &Arc<ServiceState>,
    file: &Path,
    subject: &str,
    uploaded_unix: Option<i64>,
    source: &str,
) -> Result<String> {
    let svc = &st.lectures;
    anyhow::ensure!(
        file.is_file() && nt::is_audio_file(file),
        "That is not an audio file"
    );
    let mut id = new_id();
    while svc.session_dir(&id).exists() {
        id.push('x');
    }
    let chunk_s = svc.cfg.chunk_s();
    let audio = svc.session_dir(&id).join("audio");
    std::fs::create_dir_all(&audio)?;
    let mut meta = SessionMeta {
        id: id.clone(),
        subject: nt::clean_subject(subject),
        status: "importing".into(),
        source: source.into(),
        chunk_s,
        ..Default::default()
    };
    svc.save_meta(&meta)?;
    svc.set_processing(true);
    svc.emit();

    let ok = run_ffmpeg(nt::ffmpeg_import_args(
        file,
        &audio.join("chunk_%04d.wav"),
        chunk_s,
    ))
    .await
    .is_some()
        && !svc.pending_chunks(&id).is_empty();
    meta.dsp_done = ok;
    if !ok {
        // No ffmpeg: the file goes to Deepgram as it is, as one chunk.
        let ext = file
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("wav")
            .to_ascii_lowercase();
        std::fs::copy(file, audio.join(format!("chunk_0001.{ext}")))?;
    }
    // The source copy is deleted at once.
    let _ = std::fs::remove_file(file);
    let chunks = svc.pending_chunks(&id).len() as u32;
    meta.duration_s = chunks as u64 * chunk_s as u64;
    let end = uploaded_unix.unwrap_or_else(now_unix);
    meta.started_unix = end - meta.duration_s as i64;
    meta.status = "stopped".into();
    svc.total_chunks.fetch_add(chunks, Ordering::Relaxed);
    svc.save_meta(&meta)?;
    svc.wake.notify_one();
    Ok(id)
}

/// A YouTube (or any `yt-dlp` page) lecture: the audio is fetched with `yt-dlp` when it is installed, then imported.
pub async fn import_url(st: &Arc<ServiceState>, url: &str, subject: &str) -> Result<String> {
    let url = url.trim();
    anyhow::ensure!(
        url.starts_with("https://") || url.starts_with("http://"),
        "Only http and https links can be fetched"
    );
    anyhow::ensure!(
        !url.starts_with('-') && !url.contains(char::is_whitespace),
        "That is not a link"
    );
    let dir = st.lectures.root.join(format!("download-{}", now_unix()));
    std::fs::create_dir_all(&dir)?;
    let template = dir.join("lecture.%(ext)s");
    let out = tokio::process::Command::new("yt-dlp")
        .args(["-x", "--audio-format", "wav", "--no-playlist", "-o"])
        .arg(&template)
        .arg("--")
        .arg(url)
        .stdin(std::process::Stdio::null())
        .output()
        .await;
    let result = match out {
        Ok(o) if o.status.success() => match std::fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .find(|p| nt::is_audio_file(p))
        {
            Some(file) => import_audio(st, &file, subject, None, "youtube").await,
            None => Err(anyhow::anyhow!("yt-dlp produced no audio")),
        },
        Ok(o) => Err(anyhow::anyhow!(
            "yt-dlp failed: {}",
            String::from_utf8_lossy(&o.stderr)
                .chars()
                .take(160)
                .collect::<String>()
        )),
        Err(_) => Err(anyhow::anyhow!(
            "yt-dlp is not installed: send an audio file instead"
        )),
    };
    nt::cleanup(&dir);
    result
}

impl LectureService {
    /// A whiteboard photo (JPEG / PNG bytes). It joins the running class, else the newest unfinished one, else it waits in
    /// the inbox for the next recording. The time comes from EXIF, else `fallback_unix` (the Matrix upload), else now.
    pub fn add_photo(&self, bytes: &[u8], fallback_unix: Option<i64>) -> Result<()> {
        let ext = if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
            "png"
        } else if bytes.starts_with(&[0xFF, 0xD8]) {
            "jpg"
        } else {
            anyhow::bail!("That is not a JPEG or PNG picture");
        };
        let taken = nt::exif_unix(bytes)
            .or(fallback_unix)
            .unwrap_or_else(now_unix);
        let live_id = self.live.lock().unwrap().as_ref().map(|l| l.id.clone());
        let target = live_id.or_else(|| self.open_sessions().into_iter().last().map(|m| m.id));
        let name = format!(
            "{taken}_{}.{ext}",
            self.done_chunks.load(Ordering::Relaxed) as u64 + now_unix() as u64 % 1000
        );
        match target {
            Some(id) => {
                let dir = self.session_dir(&id).join("photos");
                std::fs::create_dir_all(&dir)?;
                std::fs::write(dir.join(&name), bytes)?;
                if let Some(mut m) = self.meta(&id) {
                    m.photos.push(PhotoRec {
                        file: name,
                        taken_unix: taken,
                    });
                    self.save_meta(&m)?;
                }
            }
            None => {
                std::fs::create_dir_all(self.root.join("inbox"))?;
                std::fs::write(self.root.join("inbox").join(name), bytes)?;
            }
        }
        Ok(())
    }

    /// Inbox photos taken during this class move into its session.
    pub(super) fn claim_inbox_photos(&self, meta: &mut SessionMeta) {
        let inbox = self.root.join("inbox");
        for e in std::fs::read_dir(&inbox).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Some(taken) = name.split('_').next().and_then(|t| t.parse::<i64>().ok()) else {
                continue;
            };
            if nt::photo_offset_s(taken, meta.started_unix, meta.duration_s).is_some() {
                let dir = self.session_dir(&meta.id).join("photos");
                if std::fs::create_dir_all(&dir).is_ok()
                    && std::fs::rename(e.path(), dir.join(&name)).is_ok()
                {
                    meta.photos.push(PhotoRec {
                        file: name,
                        taken_unix: taken,
                    });
                }
            }
        }
    }
}
