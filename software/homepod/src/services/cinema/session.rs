//! Starting a movie, the mpv session (direct or through the desktop helper) and what happens when it ends.

use super::service::{mpv_bin, CinemaService, Pending, Playing};

use super::*;

impl CinemaService {
    pub fn play(self: &Arc<Self>, id: &str) -> Result<()> {
        if !self.available() {
            bail!("{NOT_AVAILABLE}");
        }
        let Some(item) = self.find_item(id) else {
            bail!("That title is not in the library")
        };
        if !Path::new(&item.path).is_file() {
            bail!("The file is gone");
        }
        self.stop();
        let start = resume_point(self.stored.lock().unwrap().marks.get(id));
        match self.strategy() {
            handover::Strategy::Refused(why) => bail!("{why}"),
            handover::Strategy::DesktopSession => {
                return self.play_via_desktop_helper(
                    item,
                    start,
                    Arc::new(handover::SystemBackend::new(&self.data_dir)),
                )
            }
            handover::Strategy::Direct => {}
        }
        let argv = build_mpv_argv(&item.path, start, &self.sock.to_string_lossy(), &self.cfg);
        let gen = {
            let mut g = self.gen.lock().unwrap();
            *g += 1;
            *g
        };
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let (stop_tx, stop_rx) = tokio::sync::oneshot::channel();
        *self.playing.lock().unwrap() = Some(Playing {
            gen,
            id: id.to_owned(),
            tx,
            stop: Some(stop_tx),
        });
        *self.pb.lock().unwrap() = CinemaPlayback {
            state: "loading".into(),
            item: Some(item),
            volume: 100.0,
            ..Default::default()
        };
        self.emit_playback();
        let me = self.clone();
        self.rt
            .spawn(async move { me.run(gen, argv, rx, stop_rx).await });
        Ok(())
    }

    /// How this machine can show a movie right now (see the module notes).
    fn strategy(&self) -> handover::Strategy {
        handover::choose(handover::StrategyInput {
            device_build: cfg!(feature = "pi"),
            has_display_session: ["WAYLAND_DISPLAY", "DISPLAY"]
                .iter()
                .any(|k| std::env::var_os(k).is_some_and(|v| !v.is_empty())),
            custom_hooks: !self.cfg.pre_play.is_empty(),
            helper_installed: Path::new(crate::services::desktop::HELPER).exists(),
            device_data_dir: self.data_dir == Path::new(handover::DEVICE_DATA_DIR),
            desktop_lock_open: crate::services::lock::allowed(crate::services::lock::Area::Desktop),
        })
    }

    /// Device path: hand the display to the Desktop Mode helper. If the helper does not take over, nothing changed on
    /// screen and the playback state goes back to stopped with the reason.
    fn play_via_desktop_helper(
        self: &Arc<Self>,
        item: CinemaItem,
        start: f64,
        backend: Arc<dyn handover::Backend>,
    ) -> Result<()> {
        let issued = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let token = format!("{issued}{}", std::process::id());
        let req = handover::MovieRequest {
            token: token.clone(),
            issued,
            file: item.path.clone(),
            start_s: start,
            max_seconds: self.cfg.handover_max_minutes.clamp(1, 1440) * 60,
            audio_device: self.cfg.audio_device.clone(),
            alang: self.cfg.alang.clone(),
            slang: self.cfg.slang.clone(),
        };
        req.render().map_err(|e| anyhow::anyhow!(e))?;
        self.stored.lock().unwrap().pending = Some(Pending {
            token,
            id: item.id.clone(),
            start_s: start,
        });
        self.save();
        *self.pb.lock().unwrap() = CinemaPlayback {
            state: "loading".into(),
            item: Some(item),
            volume: 100.0,
            ..Default::default()
        };
        self.emit_playback();
        self.bus.emit(Event::DisplayHandover { to_player: true });
        let me = self.clone();
        self.rt.spawn(async move {
            let outcome = handover::hand_over(
                &*backend,
                &req,
                handover::HANDOVER_WAIT,
                Duration::from_millis(250),
            )
            .await;
            if let handover::Handoff::NotTaken(why) = outcome {
                me.stored.lock().unwrap().pending = None;
                me.save();
                me.bus.emit(Event::DisplayHandover { to_player: false });
                *me.pb.lock().unwrap() = CinemaPlayback {
                    state: "stopped".into(),
                    error: why.clone(),
                    volume: 100.0,
                    ..Default::default()
                };
                me.emit_playback();
                me.bus.emit(Event::Toast(format!("Cinema: {why}")));
            }
            // TookOver: this process is being stopped by the helper; the result is read after the restart.
        });
        Ok(())
    }

    /// After a restart: apply the result the Desktop Mode helper left for the movie it was given.
    pub fn reconcile(&self, result_path: &Path) {
        let pending = self.stored.lock().unwrap().pending.take();
        let Some(p) = pending else { return };
        // A stale request must never start a movie later.
        let _ = std::fs::remove_file(self.data_dir.join(handover::REQUEST_REL));
        let result = std::fs::read_to_string(result_path)
            .ok()
            .and_then(|t| handover::parse_result(&t))
            .filter(|r| r.token == p.token);
        if let Some(r) = result {
            let o = handover::outcome(p.start_s, &r);
            if let Some(pos) = o.position_s {
                update_mark(
                    self.stored
                        .lock()
                        .unwrap()
                        .marks
                        .entry(p.id.clone())
                        .or_default(),
                    pos,
                    0.0,
                );
            }
            if let Some(t) = o.toast {
                self.bus.emit(Event::Toast(format!("Cinema: {t}")));
            }
        }
        self.save();
        self.emit_library();
    }

    async fn hook(&self, argv: &[String]) {
        let Some((prog, args)) = argv.split_first() else {
            return;
        };
        let child = tokio::process::Command::new(prog)
            .args(args)
            .stdin(std::process::Stdio::null())
            .kill_on_drop(true)
            .spawn();
        match child {
            Ok(mut c) => {
                if tokio::time::timeout(Duration::from_secs(10), c.wait())
                    .await
                    .is_err()
                {
                    tracing::warn!("cinema: hand-over hook {prog} took longer than 10 s");
                }
            }
            Err(e) => tracing::warn!("cinema: hand-over hook {prog}: {e}"),
        }
    }

    async fn run(
        self: Arc<Self>,
        gen: u64,
        argv: Vec<String>,
        mut rx: tokio::sync::mpsc::UnboundedReceiver<Value>,
        mut stop_rx: tokio::sync::oneshot::Receiver<()>,
    ) {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let _ = std::fs::remove_file(&self.sock);
        self.hook(&self.cfg.pre_play).await;
        self.bus.emit(Event::DisplayHandover { to_player: true });
        tokio::time::sleep(Duration::from_millis(self.cfg.handover_wait_ms.min(10_000))).await;
        let spawned = tokio::process::Command::new(mpv_bin())
            .args(&argv)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .spawn();
        let mut child = match spawned {
            Ok(c) => c,
            Err(e) => {
                self.finish(gen, false, &format!("mpv failed to start: {e}"))
                    .await;
                return;
            }
        };
        let mut ended_naturally = false;
        // Connect to the IPC socket while watching that mpv is still alive.
        let mut stream = None;
        for _ in 0..80 {
            if let Ok(s) = tokio::net::UnixStream::connect(&self.sock).await {
                stream = Some(s);
                break;
            }
            tokio::select! {
                _ = child.wait() => break,
                _ = tokio::time::sleep(Duration::from_millis(100)) => {}
            }
        }
        if let Some(s) = stream {
            let (r, mut w) = s.into_split();
            let mut lines = BufReader::new(r).lines();
            for (i, prop) in ["time-pos", "duration", "pause", "volume", "track-list"]
                .iter()
                .enumerate()
            {
                let _ = w
                    .write_all(
                        format!(
                            "{}\n",
                            json!({"command": ["observe_property", i + 1, prop]})
                        )
                        .as_bytes(),
                    )
                    .await;
            }
            let mut last_emit = std::time::Instant::now() - Duration::from_secs(5);
            let mut last_save = std::time::Instant::now();
            loop {
                tokio::select! {
                    _ = &mut stop_rx => { let _ = w.write_all(b"{\"command\":[\"quit\"]}\n").await; let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await; break; }
                    _ = child.wait() => break,
                    cmd = rx.recv() => if let Some(c) = cmd { let _ = w.write_all(format!("{c}\n").as_bytes()).await; },
                    line = lines.next_line() => match line {
                        Ok(Some(l)) => match parse_mpv_line(&l) {
                            MpvMsg::Prop(name, data) => {
                                let (changed, pos, dur) = {
                                    let mut pb = self.pb.lock().unwrap();
                                    let c = apply_prop(&mut pb, &name, &data);
                                    if pb.state == "loading" && name == "duration" { pb.state = "playing".into(); }
                                    (c, pb.position_s, pb.duration_s)
                                };
                                if changed && (name != "time-pos" || last_emit.elapsed() >= Duration::from_millis(900)) {
                                    last_emit = std::time::Instant::now();
                                    self.emit_playback();
                                }
                                if last_save.elapsed() >= Duration::from_secs(5) {
                                    last_save = std::time::Instant::now();
                                    self.remember(gen, pos, dur);
                                }
                            }
                            MpvMsg::EndFile(reason) => ended_naturally = reason == "eof",
                            MpvMsg::Other => {}
                        },
                        _ => break,
                    },
                }
            }
        } else {
            let _ = child.kill().await;
        }
        let _ = child.wait().await;
        let (pos, dur) = {
            let pb = self.pb.lock().unwrap();
            (pb.position_s, pb.duration_s)
        };
        self.remember(gen, if ended_naturally { dur } else { pos }, dur);
        let next = if ended_naturally && self.cfg.autonext {
            self.playing
                .lock()
                .unwrap()
                .as_ref()
                .filter(|p| p.gen == gen)
                .and_then(|p| next_episode(&self.library_view(), &p.id))
        } else {
            None
        };
        self.finish(gen, ended_naturally, "").await;
        if let Some(n) = next {
            if let Err(e) = self.play(&n.id) {
                self.bus.emit(Event::Toast(format!("Next episode: {e}")));
            }
        }
    }

    fn remember(&self, gen: u64, pos: f64, dur: f64) {
        let id = self
            .playing
            .lock()
            .unwrap()
            .as_ref()
            .filter(|p| p.gen == gen)
            .map(|p| p.id.clone());
        if let Some(id) = id {
            update_mark(
                self.stored.lock().unwrap().marks.entry(id).or_default(),
                pos,
                dur,
            );
            self.save();
        }
    }

    async fn finish(&self, gen: u64, _natural: bool, error: &str) {
        let mine = {
            let mut g = self.playing.lock().unwrap();
            let mine = g.as_ref().is_some_and(|p| p.gen == gen);
            if mine {
                *g = None;
            }
            mine
        };
        let _ = std::fs::remove_file(&self.sock);
        if !mine {
            return; // a newer playback already took over
        }
        self.hook(&self.cfg.post_play).await;
        self.bus.emit(Event::DisplayHandover { to_player: false });
        *self.pb.lock().unwrap() = CinemaPlayback {
            state: "stopped".into(),
            error: error.to_owned(),
            volume: 100.0,
            ..Default::default()
        };
        self.emit_playback();
        self.emit_library();
    }
}
