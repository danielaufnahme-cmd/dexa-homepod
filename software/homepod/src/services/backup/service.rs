//! The backup service: scheduled and on-demand runs.

use super::*;

pub struct BackupService {
    path: PathBuf,
    data_dir: PathBuf,
    pub(super) config: Mutex<BackupConfig>,
    limits: Mutex<BackupLimits>,
    running: AtomicBool,
}

impl BackupService {
    pub fn new_in(data_dir: &Path) -> Self {
        let path = data_dir.join("state").join("backup.toml");
        let config = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| toml::from_str(&s).ok())
            .unwrap_or_default();
        Self {
            path,
            data_dir: data_dir.to_owned(),
            config: Mutex::new(config),
            limits: Mutex::new(BackupLimits::default()),
            running: AtomicBool::new(false),
        }
    }

    fn persist(&self, cfg: &BackupConfig) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = self.path.with_extension("toml.tmp");
        std::fs::write(&tmp, toml::to_string(cfg)?)?;
        std::fs::rename(tmp, &self.path)?;
        Ok(())
    }

    pub fn config(&self) -> BackupConfig {
        self.config.lock().unwrap().clone()
    }

    pub fn limits(&self) -> BackupLimits {
        self.limits.lock().unwrap().clone()
    }

    /// The `[backup]` section of config.toml.
    pub fn set_limits(&self, limits: BackupLimits) {
        *self.limits.lock().unwrap() = limits;
    }

    pub fn usage(&self) -> Usage {
        usage(&self.data_dir, &self.limits())
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Relaxed)
    }

    /// Change enabled / time / mode / remote. Everything is checked before anything is saved.
    pub fn set_config(
        &self,
        enabled: Option<bool>,
        time: Option<&str>,
        mode: Option<&str>,
        remote: Option<&str>,
    ) -> Result<BackupConfig> {
        let mut cfg = self.config.lock().unwrap();
        let mut next = cfg.clone();
        if let Some(t) = time {
            let (h, m) = parse_time(t).context("Use HH:MM for the backup time")?;
            next.time = format!("{h:02}:{m:02}");
        }
        if let Some(m) = mode {
            anyhow::ensure!(
                matches!(m, "git" | "tailscale_rsync" | "local"),
                "Unknown backup mode '{m}' (git, tailscale_rsync or local)"
            );
            next.mode = m.to_owned();
        }
        if let Some(r) = remote {
            next.remote = r.trim().to_owned();
        }
        if let Some(e) = enabled {
            next.enabled = e;
        }
        if !next.remote.is_empty() || next.enabled {
            check_remote(&next.mode, &next.remote)?;
        }
        self.persist(&next)?;
        *cfg = next.clone();
        Ok(next)
    }

    fn finish(&self, ok: bool, status: &str) {
        let mut cfg = self.config.lock().unwrap();
        cfg.last_run = Local::now().to_rfc3339();
        cfg.last_ok = ok;
        cfg.last_status = status.chars().take(300).collect();
        if let Err(e) = self.persist(&cfg) {
            tracing::warn!("backup: status not saved: {e:#}");
        }
    }

    /// Is the nightly run due at `now`? (Enabled, the set minute, and not yet run today.)
    pub fn due(&self, now: DateTime<Local>) -> bool {
        let cfg = self.config.lock().unwrap();
        let Some((h, m)) = parse_time(&cfg.time) else {
            return false;
        };
        let ran_today = DateTime::parse_from_rfc3339(&cfg.last_run)
            .is_ok_and(|t| t.with_timezone(&Local).date_naive() == now.date_naive());
        cfg.enabled && now.hour() == h && now.minute() == m && !ran_today
    }

    /// Stage, check, then commit+push or copy. The result is saved as the last status.
    pub async fn run_now(&self, config_dir: &Path) -> Result<String> {
        if self.running.swap(true, Ordering::SeqCst) {
            anyhow::bail!("A backup is already running");
        }
        let result = tokio::time::timeout(RUN_TIMEOUT, self.run_inner(config_dir))
            .await
            .unwrap_or_else(|_| Err(anyhow::anyhow!("Backup timed out")));
        self.running.store(false, Ordering::SeqCst);
        match &result {
            Ok(status) => self.finish(true, status),
            Err(e) => {
                self.finish(false, &format!("Failed: {e:#}"));
                crate::services::health::report(
                    "backup",
                    "backup",
                    &format!("Backup failed: {e:#}"),
                );
            }
        }
        result
    }

    async fn run_inner(&self, config_dir: &Path) -> Result<String> {
        let cfg = self.config();
        check_remote(&cfg.mode, &cfg.remote)?;
        let stage_dir = self.data_dir.join(STAGE_DIR);
        let (data_dir, config_dir, stage_in) = (
            self.data_dir.clone(),
            config_dir.to_owned(),
            stage_dir.clone(),
        );
        let report = tokio::task::spawn_blocking(move || -> Result<StageReport> {
            let report = stage(&data_dir, &config_dir, &stage_in)?;
            verify_stage(&stage_in)?;
            Ok(report)
        })
        .await??;
        for left_out in &report.excluded {
            tracing::info!("backup: left out {left_out}");
        }
        let limits = self.limits();
        let mut parts = Vec::new();
        if limits.keep_local || cfg.mode == "local" {
            let (dir, stage_in) = (self.data_dir.join(ARCHIVE_DIR), stage_dir.clone());
            let l = limits.clone();
            let kept = tokio::task::spawn_blocking(move || {
                archive_snapshot(&stage_in, &dir, &l, Local::now().naive_local())
            })
            .await??;
            parts.push(kept);
        }
        match cfg.mode.as_str() {
            "local" => {}
            "git" => parts.push(push_git(&stage_dir, cfg.remote.trim()).await?),
            _ => parts.push(push_rsync(&stage_dir, cfg.remote.trim()).await?),
        }
        let keep_git = cfg.mode == "git";
        let stage_for_cleanup = stage_dir.clone();
        let _ =
            tokio::task::spawn_blocking(move || shrink_stage(&stage_for_cleanup, keep_git)).await;
        let mut status = format!("{}: {} files", parts.join("; "), report.copied);
        if !report.excluded.is_empty() {
            status.push_str(&format!(", {} left out as secrets", report.excluded.len()));
        }
        Ok(status)
    }
}

/// Run a backup in the background and say how it went (screen only; it may be 03:30).
pub fn spawn_run(st: &Arc<ServiceState>) {
    let st = st.clone();
    st.backup.set_limits(st.config.section("backup"));
    st.rt.clone().spawn(async move {
        match st.backup.run_now(&st.config.dir).await {
            Ok(status) => st.bus.emit(Event::Toast(format!("Backup done: {status}"))),
            Err(e) => {
                tracing::warn!("backup failed: {e:#}");
                st.bus.emit(Event::Toast(format!("Backup failed: {e}")));
            }
        }
    });
}

pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    st.backup.set_limits(st.config.section("backup"));
    rt.spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(20));
        loop {
            ticker.tick().await;
            if st.backup.due(Local::now()) && !st.backup.is_running() {
                if let Err(e) = st.backup.run_now(&st.config.dir).await {
                    tracing::warn!("nightly backup failed: {e:#}");
                }
            }
        }
    });
}
