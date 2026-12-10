//! The background engine: link manager, HomePod stream, telemetry, clipboard,
//! and the dispatcher that turns HomePod messages into (allow-listed) actions.

use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use dexa_link::{
    decode_line, encode_png, DropKind, HomepodStatus, ToHomepod, ToPc, MAX_TEXT_BYTES,
};
use tokio::sync::{mpsc, watch};

use crate::config::{self, Config};
use crate::transport::{self, LinkKind};

/// Link state shown in the UI.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LinkState {
    /// Chosen link, `None` when the HomePod is not reachable.
    pub kind: Option<LinkKind>,
    /// Base URL of the chosen link.
    pub base: String,
    /// Last status answer.
    pub status: Option<HomepodStatus>,
    /// Why there is no link.
    pub error: Option<String>,
}

/// Events for the window.
#[derive(Debug, Clone)]
pub enum UiEvent {
    /// Link or status changed.
    Link(LinkState),
    /// A chat line (`mine` = typed on the PC).
    Chat { mine: bool, text: String },
    /// One line in the activity log.
    Log(String),
    /// Knob / volume information from the HomePod.
    Knob(String),
}

/// Commands from the window.
#[derive(Debug, Clone)]
pub enum UiCommand {
    /// Send a chat message.
    Chat(String),
    /// Send the drop box content.
    Drop(String),
    /// Save new settings.
    Save(Box<Config>),
}

/// Callback delivering events to the window (or to the log when headless).
pub type UiSink = Arc<dyn Fn(UiEvent) + Send + Sync>;

/// State shared by all background tasks.
pub struct Shared {
    cfg: RwLock<Arc<Config>>,
    config_path: PathBuf,
    http: reqwest::Client,
    stream_http: reqwest::Client,
    state: watch::Sender<LinkState>,
    ui: UiSink,
    night: crate::monitor::NightLight,
}

impl Shared {
    /// Current config snapshot.
    pub fn cfg(&self) -> Arc<Config> {
        self.cfg.read().expect("config lock").clone()
    }
    /// True while a link is up.
    pub fn is_connected(&self) -> bool {
        self.state.borrow().kind.is_some()
    }
    /// Send an event to the window.
    pub fn emit(&self, e: UiEvent) {
        (self.ui)(e);
    }
    fn log(&self, s: impl Into<String>) {
        let s = s.into();
        tracing::info!("{s}");
        self.emit(UiEvent::Log(s));
    }
    /// `POST` a message over the current link.
    pub async fn post(&self, msg: ToHomepod) -> Result<(), String> {
        let base = {
            let st = self.state.borrow();
            if st.kind.is_none() {
                return Err("HomePod not connected".into());
            }
            st.base.clone()
        };
        let cfg = self.cfg();
        transport::post_event(&self.http, &base, cfg.token.expose(), &msg).await
    }
}

/// Handle to send commands into the engine.
#[derive(Clone)]
pub struct CoreHandle {
    tx: mpsc::UnboundedSender<UiCommand>,
}

impl CoreHandle {
    /// Queue a command.
    pub fn send(&self, c: UiCommand) {
        let _ = self.tx.send(c);
    }
}

/// Start all background tasks on `rt`.
pub fn start(
    rt: &tokio::runtime::Handle,
    cfg: Config,
    config_path: PathBuf,
    ui: UiSink,
) -> CoreHandle {
    let (state, _) = watch::channel(LinkState::default());
    let shared = Arc::new(Shared {
        cfg: RwLock::new(Arc::new(cfg)),
        config_path,
        http: transport::short_client(),
        stream_http: transport::stream_client(),
        state,
        ui,
        night: Default::default(),
    });
    let (tx, rx) = mpsc::unbounded_channel();
    let (in_tx, in_rx) = mpsc::unbounded_channel::<ToPc>();
    rt.spawn(link_task(shared.clone()));
    rt.spawn(stream_task(shared.clone(), in_tx));
    rt.spawn(dispatch_task(shared.clone(), in_rx));
    rt.spawn(telemetry_task(shared.clone()));
    rt.spawn(crate::clipboard::run(shared.clone()));
    rt.spawn(crate::mic::run(shared.clone()));
    rt.spawn(command_task(shared, rx));
    CoreHandle { tx }
}

async fn link_task(shared: Arc<Shared>) {
    let mut last_kind: Option<LinkKind> = None;
    let mut last_base = String::new();
    loop {
        let cfg = shared.cfg();
        let result =
            transport::choose_link(&shared.http, &cfg.usb_url, &cfg.lan_url, cfg.token.expose())
                .await;
        let state = match result {
            Ok(c) => LinkState {
                kind: Some(c.kind),
                base: c.base,
                status: Some(c.status),
                error: None,
            },
            Err(e) => LinkState {
                kind: None,
                base: String::new(),
                status: None,
                error: Some(e.to_string()),
            },
        };
        let changed = shared.state.send_if_modified(|s| {
            let diff = *s != state;
            if diff {
                *s = state.clone();
            }
            diff
        });
        if changed {
            shared.emit(UiEvent::Link(state.clone()));
        }
        if state.kind != last_kind || state.base != last_base {
            match state.kind {
                Some(k) => {
                    shared.log(format!("Connected over {}", k.label()));
                    let _ = shared
                        .post(ToHomepod::Hello {
                            version: env!("CARGO_PKG_VERSION").into(),
                        })
                        .await;
                    if k == LinkKind::Usb {
                        let s = shared.clone();
                        tokio::spawn(async move { git_sync(&s, 0).await });
                    }
                }
                None => shared.log("HomePod not reachable"),
            }
            last_kind = state.kind;
            last_base = state.base.clone();
        }
        let secs = if state.kind.is_some() {
            cfg.probe_interval_secs
        } else {
            3
        };
        tokio::time::sleep(Duration::from_secs(secs.clamp(1, 60))).await;
    }
}

async fn stream_task(shared: Arc<Shared>, out: mpsc::UnboundedSender<ToPc>) {
    let mut rx = shared.state.subscribe();
    loop {
        let base = {
            let st = rx.borrow_and_update();
            st.kind.map(|_| st.base.clone())
        };
        let Some(base) = base else {
            if rx.changed().await.is_err() {
                return;
            }
            continue;
        };
        let token = shared.cfg().token.expose().to_string();
        let out2 = out.clone();
        let reader =
            transport::read_stream(
                &shared.stream_http,
                &base,
                &token,
                move |line| match decode_line::<ToPc>(&line) {
                    Ok(f) => {
                        let _ = out2.send(f.msg);
                    }
                    Err(e) => tracing::warn!("ignoring bad frame: {e}"),
                },
            );
        tokio::select! {
            r = reader => {
                if let Err(e) = r { tracing::debug!("stream ended: {e}"); }
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
            // Link switched: reconnect on the new base.
            _ = async {
                loop {
                    if rx.changed().await.is_err() { return; }
                    let cur = { let st = rx.borrow(); st.kind.map(|_| st.base.clone()) };
                    if cur.as_deref() != Some(base.as_str()) { return; }
                }
            } => {}
        }
    }
}

async fn telemetry_task(shared: Arc<Shared>) {
    loop {
        let secs = shared.cfg().telemetry_interval_secs.clamp(1, 600);
        tokio::time::sleep(Duration::from_secs(secs)).await;
        if shared.is_connected() {
            let _ = shared.post(crate::telemetry::collect().await).await;
        }
    }
}

async fn dispatch_task(shared: Arc<Shared>, mut rx: mpsc::UnboundedReceiver<ToPc>) {
    while let Some(msg) = rx.recv().await {
        let s = shared.clone();
        tokio::spawn(async move { handle_message(&s, msg).await });
    }
}

/// Act on one message from the HomePod.
pub async fn handle_message(shared: &Shared, msg: ToPc) {
    let cfg = shared.cfg();
    match msg {
        ToPc::Ping => {}
        ToPc::Chat { text } => shared.emit(UiEvent::Chat {
            mine: false,
            text: truncate_text(&text),
        }),
        ToPc::Macro { id } => {
            let res = match crate::macros::resolve(&cfg, &id) {
                Ok(plan) => crate::macros::execute(&plan).await,
                Err(e) => Err(e.to_string()),
            };
            shared.log(format!(
                "Macro {}: {}",
                crate::proc::short(&id, 40),
                summary(&res)
            ));
            let _ = shared
                .post(ToHomepod::MacroResult {
                    id,
                    ok: res.is_ok(),
                    message: text_of(res),
                })
                .await;
        }
        ToPc::Restart => {
            let res = match crate::macros::resolve(&cfg, "restart") {
                Ok(plan) => crate::macros::execute(&plan).await,
                Err(e) => Err(e.to_string()),
            };
            shared.log(format!("Restart request: {}", summary(&res)));
            let _ = shared
                .post(ToHomepod::RestartResult {
                    ok: res.is_ok(),
                    message: text_of(res),
                })
                .await;
        }
        ToPc::Brightness { output, percent } => {
            let res = crate::monitor::set_brightness(&cfg, &output, percent).await;
            shared.log(format!("Brightness: {}", summary(&res)));
            let _ = shared
                .post(ToHomepod::ControlResult {
                    what: "brightness".into(),
                    ok: res.is_ok(),
                    message: text_of(res),
                })
                .await;
        }
        ToPc::NightLight { on, temperature } => {
            let res = shared.night.set(on, temperature).await;
            shared.log(format!("Night light: {}", summary(&res)));
            let _ = shared
                .post(ToHomepod::ControlResult {
                    what: "night_light".into(),
                    ok: res.is_ok(),
                    message: text_of(res),
                })
                .await;
        }
        ToPc::Screenshot { request_id } => {
            let result = if cfg.screenshot.enabled {
                match crate::screenshot::capture().await {
                    Ok(png) => encode_png(&png).map_err(|e| e.to_string()),
                    Err(e) => Err(e),
                }
            } else {
                Err("screenshots are disabled in the PC config".into())
            };
            shared.log(format!(
                "Screenshot: {}",
                if result.is_ok() {
                    "sent"
                } else {
                    "refused or failed"
                }
            ));
            let reply = match result {
                Ok(b64) => ToHomepod::ScreenshotReply {
                    request_id,
                    ok: true,
                    png_base64: Some(b64),
                    error: None,
                },
                Err(e) => ToHomepod::ScreenshotReply {
                    request_id,
                    ok: false,
                    png_base64: None,
                    error: Some(e),
                },
            };
            let _ = shared.post(reply).await;
        }
        ToPc::VoiceNote { markdown, created } => {
            let inbox = config::expand_tilde(&cfg.notes.inbox);
            match crate::notes::append_note(&inbox, &markdown, &created) {
                Ok(p) => shared.log(format!("Voice note saved to {}", p.display())),
                Err(e) => shared.log(format!("Voice note refused: {e}")),
            }
        }
        ToPc::GitSync { request_id } => git_sync(shared, request_id).await,
        ToPc::Wheel { delta } => shared.emit(UiEvent::Knob(format!("Knob {delta:+}"))),
        ToPc::SetClipboard { text } => {
            let res = if !cfg.clipboard.receive {
                Err("receiving clipboard text is disabled in the PC config".to_string())
            } else if text.is_empty() || text.len() > dexa_link::MAX_CLIPBOARD_ENTRY_BYTES {
                Err("text is empty or too long".to_string())
            } else {
                let o = crate::proc::run_with_stdin(
                    &["wl-copy".to_string()],
                    text.as_bytes(),
                    Duration::from_secs(5),
                )
                .await;
                match o {
                    Ok(o) if o.code == 0 => Ok("copied".to_string()),
                    Ok(o) => Err(crate::proc::short(&o.stderr, 100)),
                    Err(e) => Err(e),
                }
            };
            // The text itself is never logged.
            shared.log(format!("Clipboard from HomePod: {}", summary(&res)));
            if res.is_ok() {
                let _ = crate::proc::run(
                    &crate::notify::notify_send_argv(
                        "Clipboard",
                        "The HomePod copied text to your clipboard",
                    ),
                    Duration::from_secs(3),
                    &[],
                )
                .await;
            }
        }
        ToPc::OpenUrl { url } => {
            let res = if !cfg.open_url.enabled {
                Err("opening links is disabled in the PC config".to_string())
            } else if !dexa_link::valid_open_url(&url) {
                Err("only http and https links are opened".to_string())
            } else {
                let _ = crate::proc::run(
                    &crate::notify::notify_send_argv(
                        "Opening a link",
                        &crate::proc::short(&url, 120),
                    ),
                    Duration::from_secs(3),
                    &[],
                )
                .await;
                crate::proc::spawn_detached(&crate::notify::open_url_argv(&url))
                    .map(|()| "opened".to_string())
            };
            shared.log(format!("Open link: {}", summary(&res)));
        }
        ToPc::Volume { percent } => {
            shared.emit(UiEvent::Knob(format!("HomePod volume {percent}%")))
        }
    }
}

async fn git_sync(shared: &Shared, request_id: u64) {
    let cfg = shared.cfg();
    if cfg.repos.is_empty() {
        if request_id != 0 {
            let _ = shared
                .post(ToHomepod::GitSyncResult {
                    request_id,
                    repos: vec![],
                })
                .await;
        }
        return;
    }
    let repos = crate::gitsync::sync_all(&cfg.repos).await;
    for r in &repos {
        shared.log(format!(
            "git {}: {} ahead {}, behind {}{}",
            r.path,
            r.branch,
            r.ahead,
            r.behind,
            r.error
                .as_deref()
                .map(|e| format!(" ({e})"))
                .unwrap_or_default()
        ));
    }
    let _ = shared
        .post(ToHomepod::GitSyncResult { request_id, repos })
        .await;
}

async fn command_task(shared: Arc<Shared>, mut rx: mpsc::UnboundedReceiver<UiCommand>) {
    while let Some(cmd) = rx.recv().await {
        match cmd {
            UiCommand::Chat(text) => {
                let text = truncate_text(text.trim());
                if text.is_empty() {
                    continue;
                }
                shared.emit(UiEvent::Chat {
                    mine: true,
                    text: text.clone(),
                });
                if let Err(e) = shared.post(ToHomepod::Chat { text }).await {
                    shared.log(format!("Chat not delivered: {e}"));
                }
            }
            UiCommand::Drop(text) => {
                let (kind, content) = classify_drop(&text, |p| config::expand_tilde(p).exists());
                if content.is_empty() {
                    continue;
                }
                let res = shared.post(ToHomepod::Drop { kind, content }).await;
                shared.log(match res {
                    Ok(()) => "Dropped to the HomePod".to_string(),
                    Err(e) => format!("Drop failed: {e}"),
                });
            }
            UiCommand::Save(new_cfg) => match config::save(&shared.config_path, &new_cfg) {
                Ok(()) => {
                    *shared.cfg.write().expect("config lock") = Arc::new(*new_cfg);
                    shared.log("Settings saved");
                }
                Err(e) => shared.log(format!("Could not save settings: {e}")),
            },
        }
    }
}

/// Decide what a drop-box entry is. `exists` checks whether a path exists.
pub fn classify_drop(input: &str, exists: impl Fn(&str) -> bool) -> (DropKind, String) {
    let t = input.trim();
    if t.starts_with("file://") {
        return (DropKind::File, t.trim_start_matches("file://").to_string());
    }
    if (t.starts_with("http://") || t.starts_with("https://")) && !t.contains(char::is_whitespace) {
        return (DropKind::Link, t.to_string());
    }
    if !t.contains('\n') && (t.starts_with('/') || t.starts_with("~/")) && exists(t) {
        return (DropKind::File, t.to_string());
    }
    (DropKind::Text, truncate_text(t))
}

/// Cut text to [`MAX_TEXT_BYTES`] on a character boundary.
pub fn truncate_text(s: &str) -> String {
    if s.len() <= MAX_TEXT_BYTES {
        return s.to_string();
    }
    let mut end = MAX_TEXT_BYTES;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

fn summary(r: &Result<String, String>) -> String {
    match r {
        Ok(s) if s.is_empty() => "ok".into(),
        Ok(s) => format!("ok ({})", crate::proc::short(s, 60)),
        Err(e) => format!("refused/failed ({})", crate::proc::short(e, 80)),
    }
}

fn text_of(r: Result<String, String>) -> String {
    crate::proc::short(&r.unwrap_or_else(|e| e), 300)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drop_classification() {
        let no = |_: &str| false;
        assert_eq!(
            classify_drop(" https://a.b/c ", no),
            (DropKind::Link, "https://a.b/c".into())
        );
        assert_eq!(classify_drop("https://a.b hello", no).0, DropKind::Text);
        assert_eq!(
            classify_drop("/home/x/f.pdf", |_| true),
            (DropKind::File, "/home/x/f.pdf".into())
        );
        assert_eq!(classify_drop("/home/x/missing", no).0, DropKind::Text);
        assert_eq!(
            classify_drop("file:///home/x/f.pdf", no),
            (DropKind::File, "/home/x/f.pdf".into())
        );
        assert_eq!(
            classify_drop("note to self", no),
            (DropKind::Text, "note to self".into())
        );
    }

    #[test]
    fn text_is_truncated_on_a_char_boundary() {
        let s = "ä".repeat(MAX_TEXT_BYTES);
        let t = truncate_text(&s);
        assert!(t.len() <= MAX_TEXT_BYTES && t.chars().all(|c| c == 'ä'));
    }

    fn shared_for_test(cfg: Config) -> (Shared, Arc<std::sync::Mutex<Vec<String>>>) {
        let events = Arc::new(std::sync::Mutex::new(Vec::new()));
        let e2 = events.clone();
        let (state, _) = watch::channel(LinkState::default());
        let shared = Shared {
            cfg: RwLock::new(Arc::new(cfg)),
            config_path: PathBuf::from("/nonexistent/never-written.toml"),
            http: transport::short_client(),
            stream_http: transport::stream_client(),
            state,
            ui: Arc::new(move |e| e2.lock().unwrap().push(format!("{e:?}"))),
            night: Default::default(),
        };
        (shared, events)
    }

    #[tokio::test]
    async fn unknown_macro_and_disabled_restart_are_answered_not_run() {
        let (base, seen) = transport::testutil::homepod("tok").await;
        let (shared, _events) = shared_for_test(Config::default());
        shared.state.send_replace(LinkState {
            kind: Some(LinkKind::Lan),
            base,
            status: None,
            error: None,
        });
        *shared.cfg.write().unwrap() = Arc::new(Config {
            token: crate::config::Secret::new("tok"),
            ..Config::default()
        });
        handle_message(
            &shared,
            ToPc::Macro {
                id: "format_disk; reboot".into(),
            },
        )
        .await;
        handle_message(&shared, ToPc::Restart).await;
        let bodies: Vec<String> = seen
            .lock()
            .unwrap()
            .iter()
            .map(|(_, b)| b.clone())
            .collect();
        assert!(
            bodies[0].contains(r#""type":"macro_result""#)
                && bodies[0].contains(r#""ok":false"#)
                && bodies[0].contains("unknown macro")
        );
        assert!(bodies[1].contains(r#""type":"restart_result""#) && bodies[1].contains("disabled"));
        assert_eq!(bodies.len(), 2);
    }

    #[tokio::test]
    async fn screenshot_switch_off_refuses_without_running_anything() {
        let (base, seen) = transport::testutil::homepod("tok").await;
        let mut cfg = Config {
            token: crate::config::Secret::new("tok"),
            ..Config::default()
        };
        cfg.screenshot.enabled = false;
        let (shared, _) = shared_for_test(cfg);
        shared.state.send_replace(LinkState {
            kind: Some(LinkKind::Usb),
            base,
            status: None,
            error: None,
        });
        handle_message(&shared, ToPc::Screenshot { request_id: 8 }).await;
        let body = seen.lock().unwrap().last().unwrap().1.clone();
        assert!(
            body.contains(r#""request_id":8"#)
                && body.contains(r#""ok":false"#)
                && body.contains("disabled")
        );
    }
}
