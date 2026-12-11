//! The `llama-server` child process: idle timer, loading, asking and unloading.

use std::process::Stdio;
use std::sync::atomic::Ordering;
use std::time::Duration;

use anyhow::{Context, Result};
use serde_json::Value;

use super::chat::{binary_found, chat_request, parse_chat_response, server_argv};
use super::service::{now_s, OfflineAi};

pub(super) struct Child {
    pub(super) proc: tokio::process::Child,
    pub(super) model_file: String,
}

/// Idle unloading: the server stops `timeout` seconds after the last use.
#[derive(Debug, Clone, Copy)]
pub struct IdleTimer {
    pub timeout_s: u64,
    last_use_s: Option<u64>,
}

impl IdleTimer {
    pub fn new(timeout_s: u64) -> Self {
        Self {
            timeout_s,
            last_use_s: None,
        }
    }
    pub fn used(&mut self, now_s: u64) {
        self.last_use_s = Some(now_s);
    }
    pub fn stopped(&mut self) {
        self.last_use_s = None;
    }
    #[cfg(test)]
    pub fn should_unload(&self, now_s: u64) -> bool {
        self.should_unload_within(now_s, u64::MAX)
    }
    /// The same with a shorter limit from the battery saver (2 minutes on battery).
    pub fn should_unload_within(&self, now_s: u64, limit_s: u64) -> bool {
        self.last_use_s
            .is_some_and(|t| now_s.saturating_sub(t) >= self.timeout_s.min(limit_s))
    }
}

impl OfflineAi {
    async fn ensure_loaded(&self) -> Result<()> {
        let mode = self.mode();
        let spec = self.spec_for(mode).context("Offline AI is off")?;
        let model = self.model_path(&spec);
        anyhow::ensure!(model.is_file(), "The offline model is not downloaded");
        let mut guard = self.child.lock().await;
        if let Some(c) = guard.as_mut() {
            if c.model_file == spec.file && c.proc.try_wait().ok().flatten().is_none() {
                return Ok(());
            }
            let _ = c.proc.kill().await;
            *guard = None;
        }
        anyhow::ensure!(
            binary_found(&self.cfg.llama_server),
            "llama-server (llama.cpp) is not installed"
        );
        let argv = server_argv(
            &self.cfg.llama_server,
            &model,
            self.cfg.port,
            self.cfg.ctx,
            self.cfg.threads,
        );
        let proc = tokio::process::Command::new(&argv[0])
            .args(&argv[1..])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .context("could not start llama-server")?;
        *guard = Some(Child {
            proc,
            model_file: spec.file.to_owned(),
        });
        drop(guard);
        // Wait until it answers (loading a model takes a while on a Pi).
        let health = format!("http://127.0.0.1:{}/health", self.cfg.port);
        for _ in 0..120 {
            if self
                .http
                .get(&health)
                .timeout(Duration::from_secs(2))
                .send()
                .await
                .is_ok_and(|r| r.status().is_success())
            {
                self.loaded.store(true, Ordering::Relaxed);
                self.idle.lock().unwrap().used(now_s());
                return Ok(());
            }
            let exited = self
                .child
                .lock()
                .await
                .as_mut()
                .is_none_or(|c| c.proc.try_wait().ok().flatten().is_some());
            anyhow::ensure!(!exited, "llama-server stopped while loading the model");
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        self.unload().await;
        anyhow::bail!("llama-server did not become ready")
    }

    pub async fn unload(&self) {
        let mut g = self.child.lock().await;
        if let Some(mut c) = g.take() {
            let _ = c.proc.kill().await;
        }
        self.loaded.store(false, Ordering::Relaxed);
        self.idle.lock().unwrap().stopped();
    }

    /// One offline answer. Loads the model on demand.
    pub async fn ask(&self, question: &str) -> Result<String> {
        self.ensure_loaded().await?;
        self.idle.lock().unwrap().used(now_s());
        let spec = self.spec_for(self.mode()).context("Offline AI is off")?;
        let url = format!("http://127.0.0.1:{}/v1/chat/completions", self.cfg.port);
        let resp = self
            .http
            .post(url)
            .json(&chat_request(spec.key, question, 160))
            .timeout(Duration::from_secs(120))
            .send()
            .await
            .context("the local model did not answer")?;
        anyhow::ensure!(
            resp.status().is_success(),
            "the local model answered {}",
            resp.status()
        );
        let v: Value = resp.json().await?;
        self.idle.lock().unwrap().used(now_s());
        parse_chat_response(&v).context("the local model gave an empty answer")
    }

    pub(super) async fn idle_check(&self, bus: &crate::bus::Bus) {
        if self
            .idle
            .lock()
            .unwrap()
            .should_unload_within(now_s(), crate::services::power_save::llm_unload_secs())
        {
            self.unload().await;
            self.emit(bus);
        }
    }

    pub fn model_name(&self) -> String {
        self.spec_for(self.mode())
            .map(|s| s.name.to_owned())
            .unwrap_or_default()
    }
}
