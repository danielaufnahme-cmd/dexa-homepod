//! Dexa HomePod: one process, with the Slint UI on the main thread and a tokio runtime for everything else.
//!
//! Start-up wiring only; each part begins with one `spawn` / `run` call:
//!   `ui::run`        the Slint event loop (blocks the main thread)
//!   `voice::spawn`   microphone, listener sidecar, speech-to-text, Claude, text-to-speech
//!   `buttons::spawn` GPIO POWER / MUTE / MODE / ACTION buttons
//!   `knob::spawn`    rotary knob and its switch
//!   `services::spawn` music, timers, presence and the other background services

mod bus;
mod buttons;
mod config;
mod gpio;
mod knob;
mod services;
mod tools;
mod ui;
mod voice;

use std::path::Path;
use std::sync::Arc;

fn screenshot_dir_arg() -> Option<String> {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if let Some(dir) = arg.strip_prefix("--render-screenshots=") {
            return Some(dir.to_owned());
        }
        if arg == "--render-screenshots" {
            return args.next();
        }
    }
    None
}

fn has_flag(flag: &str) -> bool {
    std::env::args().skip(1).any(|a| a == flag)
}

fn main() -> anyhow::Result<()> {
    ui::startup::mark_process_start();
    // `homepod --hash-password`: read a password on stdin, print its Argon2id hash for MATRIX_CMD_PASSWORD_HASH.
    if has_flag("--hash-password") {
        return services::matrix::hash_password_cli();
    }

    // `homepod --restore-backup <archive> --to <dir>`: unpack a backup archive and exit.
    if has_flag("--restore-backup") {
        return services::backup::restore_cli();
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();

    if let Some(dir) = screenshot_dir_arg() {
        return ui::render_screenshots(Path::new(&dir));
    }

    if has_flag("--simulator") {
        return ui::run_simulator();
    }

    ui::startup::mark("logging ready");
    let config = Arc::new(config::Config::load()?);
    let bus = bus::Bus::new();
    let tool_ctx = tools::ToolCtx {
        bus: bus.clone(),
        config: config.clone(),
    };

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;

    // Mistakes in config.toml were already replaced by defaults while loading; tell the owner (log, screen, web panel).
    config::announce_problems(&config, &bus, rt.handle());

    services::spawn(bus.clone(), config.clone(), tool_ctx.clone(), rt.handle());
    ui::startup::mark("services started");

    // `--headless`: services and the Web Control Panel only, with no window, microphone or
    // buttons. For checking the panel and the API on a machine without a screen.
    if has_flag("--headless") {
        tracing::info!("headless: services and web panel only (Ctrl-C to stop)");
        rt.block_on(tokio::signal::ctrl_c())?;
        return Ok(());
    }
    voice::spawn(bus.clone(), config.clone(), tool_ctx, rt.handle());
    buttons::spawn(bus.clone(), config.clone(), rt.handle());
    knob::spawn(bus.clone(), config.clone(), rt.handle());

    ui::run(bus, config, rt.handle().clone())?;
    Ok(())
}
