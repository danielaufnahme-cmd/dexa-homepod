//! The `OfflineAi` service object: configuration, saved mode, state shown in the panel and the global handle.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use super::chat::binary_found;
use super::download::{free_bytes, head_size, Dl};
use super::models::{model_for, ram_estimate_mb, size_text, Mode, ModelSpec};
use super::server::{Child, IdleTimer};
use crate::bus::{Command, Event};
use crate::services::ServiceState;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct OfflineAiConfig {
    pub mode: String,
    pub models_dir: String,
    pub llama_server: String,
    pub port: u16,
    pub idle_unload_secs: u64,
    pub ctx: u32,
    pub threads: u32,
    /// "qwen" (Qwen2.5-1.5B, default) | "gemma" (Gemma-2-2B-it)
    pub model_2b: String,
    /// "qwen" (Qwen2.5-3B, default) | "llama" (Llama-3.2-3B)
    pub model_3b: String,
}

impl Default for OfflineAiConfig {
    fn default() -> Self {
        Self {
            mode: "off".into(),
            models_dir: String::new(),
            llama_server: "llama-server".into(),
            port: 18090,
            idle_unload_secs: 300,
            ctx: 2048,
            threads: 4,
            model_2b: "qwen".into(),
            model_3b: "qwen".into(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Saved {
    mode: String,
}

/// What the panel and the screen show.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OfflineAiInfo {
    /// "off" | "2b" | "3b"
    pub mode: String,
    pub model: String,
    pub downloaded: bool,
    pub size_bytes: u64,
    /// True when `size_bytes` is the exact HEAD answer; false = the built-in estimate ("about").
    pub size_exact: bool,
    pub size_text: String,
    pub downloading: bool,
    /// 0..=1
    pub progress: f32,
    pub error: String,
    pub loaded: bool,
    pub ram_mb: u32,
    pub free_bytes: u64,
    pub llama_server_found: bool,
}

pub struct OfflineAi {
    pub(super) cfg: OfflineAiConfig,
    pub(super) dir: PathBuf,
    pub(super) state_path: PathBuf,
    pub(super) mode: Mutex<Mode>,
    pub(super) dl: Mutex<Dl>,
    pub(super) cancel: AtomicBool,
    pub(super) sizes: Mutex<std::collections::HashMap<String, u64>>,
    pub(super) idle: Mutex<IdleTimer>,
    pub(super) child: tokio::sync::Mutex<Option<Child>>,
    pub(super) loaded: AtomicBool,
    pub(super) http: reqwest::Client,
}

static GLOBAL: OnceLock<Arc<OfflineAi>> = OnceLock::new();

pub fn global() -> Option<Arc<OfflineAi>> {
    GLOBAL.get().cloned()
}

pub(super) fn now_s() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl OfflineAi {
    pub fn new_in(data_dir: &Path, cfg: OfflineAiConfig) -> Self {
        let state_path = data_dir.join("state").join("offline_ai.toml");
        let saved: Saved = std::fs::read_to_string(&state_path)
            .ok()
            .and_then(|t| toml::from_str(&t).ok())
            .unwrap_or_default();
        let mode = Mode::parse(if saved.mode.is_empty() {
            &cfg.mode
        } else {
            &saved.mode
        })
        .unwrap_or(Mode::Off);
        let dir = if cfg.models_dir.trim().is_empty() {
            data_dir.join("models").join("llm")
        } else {
            PathBuf::from(cfg.models_dir.trim())
        };
        let idle = IdleTimer::new(cfg.idle_unload_secs.max(10));
        Self {
            cfg,
            dir,
            state_path,
            mode: Mutex::new(mode),
            dl: Mutex::new(Dl::Idle),
            cancel: AtomicBool::new(false),
            sizes: Mutex::new(Default::default()),
            idle: Mutex::new(idle),
            child: tokio::sync::Mutex::new(None),
            loaded: AtomicBool::new(false),
            http: reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(15))
                .build()
                .unwrap_or_default(),
        }
    }

    pub fn mode(&self) -> Mode {
        *self.mode.lock().unwrap()
    }

    pub(super) fn spec_for(&self, mode: Mode) -> Option<ModelSpec> {
        model_for(mode, &self.cfg.model_2b, &self.cfg.model_3b)
    }

    pub fn model_path(&self, spec: &ModelSpec) -> PathBuf {
        self.dir.join(spec.file)
    }

    pub fn downloaded(&self, mode: Mode) -> bool {
        self.spec_for(mode).is_some_and(|s| {
            std::fs::metadata(self.model_path(&s))
                .map(|m| m.len() > 0)
                .unwrap_or(false)
        })
    }

    /// The model for the chosen mode is on disk and the mode is on.
    pub fn ready(&self) -> bool {
        let m = self.mode();
        m != Mode::Off && self.downloaded(m)
    }

    pub fn info_for(&self, mode: Mode) -> OfflineAiInfo {
        let spec = self.spec_for(mode);
        let exact = spec
            .as_ref()
            .and_then(|s| self.sizes.lock().unwrap().get(s.key).copied());
        let size = exact.or(spec.as_ref().map(|s| s.approx_bytes)).unwrap_or(0);
        let (downloading, progress, error) = match &*self.dl.lock().unwrap() {
            Dl::Downloading { done, total } => (
                true,
                if *total > 0 {
                    (*done as f32 / *total as f32).clamp(0.0, 1.0)
                } else {
                    0.0
                },
                String::new(),
            ),
            Dl::Failed(e) => (false, 0.0, e.clone()),
            _ => (false, 0.0, String::new()),
        };
        OfflineAiInfo {
            mode: mode.as_str().into(),
            model: spec.as_ref().map(|s| s.name.to_owned()).unwrap_or_default(),
            downloaded: self.downloaded(mode),
            size_bytes: size,
            size_exact: exact.is_some(),
            size_text: if spec.is_some() {
                size_text(size, exact.is_some())
            } else {
                String::new()
            },
            downloading,
            progress,
            error,
            loaded: self.loaded.load(Ordering::Relaxed),
            ram_mb: if spec.is_some() {
                ram_estimate_mb(size, self.cfg.ctx)
            } else {
                0
            },
            free_bytes: free_bytes(&self.dir),
            llama_server_found: binary_found(&self.cfg.llama_server),
        }
    }

    pub fn info(&self) -> OfflineAiInfo {
        self.info_for(self.mode())
    }

    pub fn emit(&self, bus: &crate::bus::Bus) {
        bus.emit(Event::OfflineAi(self.info()));
    }

    /// Exact size right now: HTTP HEAD of the GGUF URL (redirects followed).
    pub async fn fetch_size(&self, mode: Mode) -> Result<u64> {
        let spec = self.spec_for(mode).context("Choose 2B or 3B first")?;
        let r = self
            .http
            .head(spec.url)
            .timeout(Duration::from_secs(20))
            .send()
            .await
            .context("Hugging Face is not reachable")?;
        anyhow::ensure!(
            r.status().is_success(),
            "Hugging Face answered {}",
            r.status()
        );
        let len = head_size(r.headers()).context("the server did not tell the size")?;
        self.sizes.lock().unwrap().insert(spec.key.to_owned(), len);
        Ok(len)
    }

    pub async fn set_mode(&self, mode: Mode, bus: &crate::bus::Bus) {
        *self.mode.lock().unwrap() = mode;
        if let Ok(text) = toml::to_string(&Saved {
            mode: mode.as_str().into(),
        }) {
            let _ = std::fs::create_dir_all(self.state_path.parent().unwrap_or(Path::new(".")));
            let _ = std::fs::write(&self.state_path, text);
        }
        if mode == Mode::Off {
            self.unload().await;
        }
        self.emit(bus);
    }
}

pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    let cfg: OfflineAiConfig = st.config.section("offline_ai");
    let svc = Arc::new(OfflineAi::new_in(&st.data_dir, cfg));
    let _ = GLOBAL.set(svc.clone());
    let svc = GLOBAL.get().cloned().unwrap_or(svc);
    svc.emit(&st.bus);
    let (s1, st1) = (svc.clone(), st.clone());
    rt.spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(15)).await;
            s1.idle_check(&st1.bus).await;
        }
    });
    let mut cmds = st.bus.subscribe_commands();
    let rt2 = rt.clone();
    rt.spawn(async move {
        while let Ok(c) = cmds.recv().await {
            match c {
                Command::SetOfflineAi(raw) => match Mode::parse(&raw) {
                    Some(m) => svc.set_mode(m, &st.bus).await,
                    None => st
                        .bus
                        .emit(Event::Toast("Offline AI: use off, 2b or 3b".into())),
                },
                Command::OfflineAiDownload => {
                    if let Err(e) = svc.start_download(svc.mode(), st.bus.clone(), &rt2) {
                        st.bus.emit(Event::Toast(format!("Offline AI: {e}")));
                    }
                }
                Command::OfflineAiCancel => svc.cancel_download(),
                Command::UiReady => svc.emit(&st.bus),
                _ => {}
            }
        }
    });
}
