//! The Slint window and the glue between it and the engine.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use crate::config::{self, Config};
use crate::core::{self, LinkState, UiCommand, UiEvent};

slint::include_modules!();

/// Options from the command line.
pub struct Options {
    /// Do not show the window at start (only with a working tray).
    pub start_hidden: bool,
    /// Do not try to create a tray icon.
    pub no_tray: bool,
}

fn model_of<T: Clone + 'static>(
    ui: &AppWindow,
    get: impl Fn(&AppWindow) -> ModelRc<T>,
) -> Option<Vec<T>> {
    Some(get(ui).iter().collect())
}

fn apply_event(ui: &AppWindow, ev: UiEvent) {
    match ev {
        UiEvent::Link(st) => apply_link(ui, &st),
        UiEvent::Chat { mine, text } => {
            let mut lines = model_of(ui, |u| u.get_chat()).unwrap_or_default();
            lines.push(ChatLine {
                mine,
                text: text.into(),
            });
            if lines.len() > 500 {
                lines.remove(0);
            }
            ui.set_chat(ModelRc::new(VecModel::from(lines)));
            if !mine && ui.get_tab() != 1 {
                ui.set_knob_text("new chat message".into());
            }
        }
        UiEvent::Log(line) => {
            let mut lines: Vec<SharedString> = model_of(ui, |u| u.get_log()).unwrap_or_default();
            lines.insert(0, line.into());
            lines.truncate(200);
            ui.set_log(ModelRc::new(VecModel::from(lines)));
        }
        UiEvent::Knob(text) => ui.set_knob_text(text.into()),
    }
}

fn apply_link(ui: &AppWindow, st: &LinkState) {
    ui.set_connected(st.kind.is_some());
    ui.set_link_label(st.kind.map(|k| k.label()).unwrap_or("Offline").into());
    ui.set_link_detail(
        match (&st.kind, &st.error) {
            (Some(_), _) => st.base.clone(),
            (None, Some(e)) => e.clone(),
            _ => String::new(),
        }
        .into(),
    );
    let status = st.status.as_ref();
    let battery = status
        .and_then(|s| s.battery_percent.map(|p| (p, s.charging.unwrap_or(false))))
        .map(|(p, c)| format!("{p}%{}", if c { " (charging)" } else { "" }))
        .unwrap_or_else(|| "unknown".into());
    ui.set_battery_text(battery.into());
    let playing = status
        .and_then(|s| s.now_playing.as_ref())
        .map(|n| {
            let who = n
                .artist
                .as_deref()
                .map(|a| format!(" - {a}"))
                .unwrap_or_default();
            format!(
                "{}{}{}",
                if n.playing { "" } else { "(paused) " },
                n.title,
                who
            )
        })
        .unwrap_or_else(|| "nothing playing".into());
    ui.set_playing_text(playing.into());
}

fn load_settings(ui: &AppWindow, cfg: &Config, path: &std::path::Path) {
    ui.set_lan_url(cfg.lan_url.clone().into());
    ui.set_usb_url(cfg.usb_url.clone().into());
    ui.set_inbox(cfg.notes.inbox.clone().into());
    ui.set_clipboard_sync(cfg.clipboard.sync);
    ui.set_screenshot_enabled(cfg.screenshot.enabled);
    ui.set_token_set(!cfg.token.is_empty());
    ui.set_config_path(path.display().to_string().into());
}

/// Build the sink that forwards engine events to the window.
fn ui_sink(weak: slint::Weak<AppWindow>) -> core::UiSink {
    Arc::new(move |ev| {
        let _ = weak.upgrade_in_event_loop(move |ui| apply_event(&ui, ev));
    })
}

/// Run the window until quit.
pub fn run(
    rt: &tokio::runtime::Runtime,
    cfg: Config,
    path: PathBuf,
    opts: Options,
) -> anyhow::Result<()> {
    let ui = AppWindow::new()?;
    load_settings(&ui, &cfg, &path);

    let handle = core::start(
        rt.handle(),
        cfg.clone(),
        path.clone(),
        ui_sink(ui.as_weak()),
    );

    {
        let h = handle.clone();
        ui.on_send_chat(move |t| h.send(UiCommand::Chat(t.to_string())));
        let h = handle.clone();
        ui.on_send_drop(move |t| h.send(UiCommand::Drop(t.to_string())));
        let h = handle.clone();
        let base = cfg;
        ui.on_save_settings(move |lan, usb, inbox, clip, shot| {
            let mut c = base.clone();
            c.lan_url = lan.trim().to_string();
            c.usb_url = usb.trim().to_string();
            c.notes.inbox = inbox.trim().to_string();
            c.clipboard.sync = clip;
            c.screenshot.enabled = shot;
            h.send(UiCommand::Save(Box::new(c)));
        });
    }

    // Tray (optional).
    let tray_ok = Arc::new(AtomicBool::new(false));
    let tray_handle = if opts.no_tray {
        None
    } else {
        let w = ui.as_weak();
        let toggle: crate::tray::Action = Arc::new(move || {
            let _ = w.upgrade_in_event_loop(|ui| {
                if ui.window().is_visible() {
                    let _ = ui.hide();
                } else {
                    let _ = ui.show();
                }
            });
        });
        let quit: crate::tray::Action = Arc::new(|| {
            let _ = slint::invoke_from_event_loop(|| {
                let _ = slint::quit_event_loop();
            });
        });
        match rt.block_on(crate::tray::start(toggle, quit)) {
            Ok(h) => {
                tray_ok.store(true, Ordering::SeqCst);
                Some(h)
            }
            Err(e) => {
                tracing::warn!("tray not available, continuing without it: {e}");
                None
            }
        }
    };

    // Closing the window hides it when there is a tray, otherwise quits.
    let has_tray = tray_ok.clone();
    ui.window().on_close_requested(move || {
        if !has_tray.load(Ordering::SeqCst) {
            let _ = slint::quit_event_loop();
        }
        slint::CloseRequestResponse::HideWindow
    });

    if !(opts.start_hidden && tray_ok.load(Ordering::SeqCst)) {
        ui.show()?;
    }
    slint::run_event_loop_until_quit()?;
    drop(tray_handle);
    Ok(())
}

/// Run without a window: engine only, events go to the log.
pub fn run_headless(
    rt: &tokio::runtime::Runtime,
    cfg: Config,
    path: PathBuf,
) -> anyhow::Result<()> {
    let sink: core::UiSink = Arc::new(|ev| {
        if let UiEvent::Log(l) = ev {
            tracing::info!("{l}");
        }
    });
    let _handle = core::start(rt.handle(), cfg, path, sink);
    rt.block_on(async { tokio::signal::ctrl_c().await })?;
    Ok(())
}

/// Create the template config if needed and load it.
pub fn load_config(path: &std::path::Path) -> Config {
    match config::ensure_template(path) {
        Ok(true) => tracing::info!("created {}; add the pairing token", path.display()),
        Ok(false) => {}
        Err(e) => tracing::warn!("cannot create {}: {e}", path.display()),
    }
    if let Some(w) = config::permission_warning(path) {
        tracing::warn!("{w}");
    }
    match config::load(path) {
        Ok(c) => c,
        Err(e) => {
            tracing::error!("config error, using defaults: {e}");
            Config::default()
        }
    }
}
