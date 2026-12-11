//! Model download: size from HEAD, resume point, free-space check, progress state and the download task of `OfflineAi`.

use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use futures_util::StreamExt;

use super::models::{size_text, Mode, ModelSpec};
use super::service::OfflineAi;
use crate::bus::Event;

/// Size from the headers of a HEAD answer (`Content-Length`, or Hugging Face's `X-Linked-Size`). `Response::content_length`
/// is 0 for HEAD, so the headers are read directly.
pub fn head_size(headers: &reqwest::header::HeaderMap) -> Option<u64> {
    ["content-length", "x-linked-size"]
        .iter()
        .filter_map(|k| {
            headers
                .get(*k)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.trim().parse::<u64>().ok())
        })
        .find(|n| *n > 1_000_000)
}

#[derive(Debug, Clone, PartialEq)]
pub enum Dl {
    Idle,
    Downloading { done: u64, total: u64 },
    Failed(String),
    Done,
}

impl Dl {
    pub fn start(&self) -> Result<Dl, &'static str> {
        match self {
            Dl::Downloading { .. } => Err("A download is already running"),
            _ => Ok(Dl::Downloading { done: 0, total: 0 }),
        }
    }
    pub fn progress(&self, done: u64, total: u64) -> Dl {
        match self {
            Dl::Downloading { .. } => Dl::Downloading { done, total },
            other => other.clone(),
        }
    }
    pub fn cancel(&self) -> Dl {
        match self {
            Dl::Downloading { .. } => Dl::Idle,
            other => other.clone(),
        }
    }
    pub fn fail(&self, why: &str) -> Dl {
        match self {
            Dl::Downloading { .. } => Dl::Failed(why.into()),
            other => other.clone(),
        }
    }
    pub fn complete(&self) -> Dl {
        match self {
            Dl::Downloading { .. } => Dl::Done,
            other => other.clone(),
        }
    }
}

/// Enough room for the rest of the file plus 300 MB of margin?
pub fn check_free_space(total: u64, already: u64, free: u64) -> Result<(), String> {
    let need = total.saturating_sub(already) + 300 * 1024 * 1024;
    if free >= need {
        Ok(())
    } else {
        Err(format!(
            "Not enough free space: need {}, free {}",
            size_text(need, true),
            size_text(free, true)
        ))
    }
}

/// Where to continue a download: the bytes of the `.part` file, unless it is larger than the file now (then start over).
pub fn resume_from(part_len: u64, remote_total: u64) -> u64 {
    if remote_total > 0 && part_len > remote_total {
        0
    } else {
        part_len
    }
}

pub fn free_bytes(dir: &Path) -> u64 {
    let mut p = dir;
    while !p.exists() {
        match p.parent() {
            Some(x) => p = x,
            None => return u64::MAX,
        }
    }
    let Ok(c) = std::ffi::CString::new(p.to_string_lossy().as_bytes()) else {
        return u64::MAX;
    };
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } == 0 {
        (s.f_bavail as u64).saturating_mul(s.f_frsize as u64)
    } else {
        u64::MAX
    }
}

impl OfflineAi {
    pub fn cancel_download(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    /// Start (or resume) the download of the model of `mode`. Returns at once; progress comes as events.
    pub fn start_download(
        self: &Arc<Self>,
        mode: Mode,
        bus: crate::bus::Bus,
        rt: &tokio::runtime::Handle,
    ) -> Result<()> {
        let spec = self.spec_for(mode).context("Choose 2B or 3B first")?;
        {
            let mut dl = self.dl.lock().unwrap();
            *dl = dl.start().map_err(anyhow::Error::msg)?;
        }
        self.cancel.store(false, Ordering::SeqCst);
        let me = self.clone();
        let bus2 = bus.clone();
        rt.spawn(async move {
            let bus = bus2;
            let result = me.download(&spec, &bus).await;
            {
                let mut dl = me.dl.lock().unwrap();
                *dl = match &result {
                    Ok(true) => dl.complete(),
                    Ok(false) => dl.cancel(),
                    Err(e) => dl.fail(&e.to_string()),
                };
            }
            match result {
                Ok(true) => bus.emit(Event::Toast("Offline AI model downloaded".into())),
                Ok(false) => bus.emit(Event::Toast("Download cancelled (kept to resume)".into())),
                Err(e) => bus.emit(Event::Toast(format!("Offline AI download: {e}"))),
            }
            me.emit(&bus);
        });
        self.emit(&bus);
        Ok(())
    }

    /// Ok(true) = finished, Ok(false) = cancelled.
    async fn download(&self, spec: &ModelSpec, bus: &crate::bus::Bus) -> Result<bool> {
        std::fs::create_dir_all(&self.dir).context("cannot create the models folder")?;
        let part = self.dir.join(format!("{}.part", spec.file));
        let have = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
        let total = self.fetch_size_for(spec).await.unwrap_or(spec.approx_bytes);
        let from = resume_from(have, total);
        check_free_space(total, from, free_bytes(&self.dir)).map_err(anyhow::Error::msg)?;
        let mut req = self
            .http
            .get(spec.url)
            .timeout(Duration::from_secs(12 * 3600));
        if from > 0 {
            req = req.header("Range", format!("bytes={from}-"));
        }
        let resp = req.send().await.context("Hugging Face is not reachable")?;
        let status = resp.status();
        anyhow::ensure!(status.is_success(), "Hugging Face answered {status}");
        let resumed = from > 0 && status.as_u16() == 206;
        let mut done = if resumed { from } else { 0 };
        use tokio::io::AsyncWriteExt;
        let mut file = tokio::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .append(resumed)
            .truncate(!resumed)
            .open(&part)
            .await?;
        let mut stream = resp.bytes_stream();
        let mut last = Instant::now();
        while let Some(chunk) = stream.next().await {
            if self.cancel.load(Ordering::SeqCst) {
                file.flush().await?;
                return Ok(false);
            }
            let chunk = chunk.context("download interrupted (it can be resumed)")?;
            file.write_all(&chunk).await?;
            done += chunk.len() as u64;
            if last.elapsed() >= Duration::from_secs(1) {
                last = Instant::now();
                {
                    let mut dl = self.dl.lock().unwrap();
                    *dl = dl.progress(done, total);
                }
                self.emit(bus);
            }
        }
        file.flush().await?;
        drop(file);
        anyhow::ensure!(
            total == 0 || done >= total,
            "the download ended early (it can be resumed)"
        );
        std::fs::rename(&part, self.model_path(spec))?;
        Ok(true)
    }

    async fn fetch_size_for(&self, spec: &ModelSpec) -> Result<u64> {
        let r = self
            .http
            .head(spec.url)
            .timeout(Duration::from_secs(20))
            .send()
            .await?;
        let len = head_size(r.headers()).context("no size")?;
        self.sizes.lock().unwrap().insert(spec.key.to_owned(), len);
        Ok(len)
    }

    /// Delete the downloaded model of this tier (frees the disk).
    pub async fn delete_model(&self, mode: Mode) -> bool {
        let Some(spec) = self.spec_for(mode) else {
            return false;
        };
        if mode == self.mode() {
            self.unload().await;
        }
        std::fs::remove_file(self.model_path(&spec)).is_ok()
    }
}
