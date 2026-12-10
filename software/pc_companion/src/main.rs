//! Dexa HomePod companion for the Linux desktop.
//!
//! * `dexa-companion`                  start the window (and tray)
//! * `dexa-companion --start-hidden`   start in the tray only
//! * `dexa-companion --headless`       engine only, no window
//! * `dexa-companion notify -- CMD..`  run CMD and report its result to the HomePod

mod app;
mod clipboard;
mod config;
mod core;
mod gitsync;
mod macros;
mod mic;
mod monitor;
mod notes;
mod notify;
mod proc;
mod screenshot;
mod shots;
mod telemetry;
mod transport;
mod tray;

const HELP: &str = "\
dexa-companion: companion app for the Dexa HomePod

USAGE
  dexa-companion [--start-hidden] [--no-tray] [--headless]
  dexa-companion notify -- <command> [args...]
  dexa-companion config-path
  dexa-companion --render-screenshots <dir>

OPTIONS
  --start-hidden   start in the tray without showing the window
  --no-tray        do not create a tray icon
  --headless       run the engine without a window
  --render-screenshots <dir>
                   draw the window offscreen to PNG files (no window, no network)
  -h, --help       show this help
  -V, --version    show the version

COMMANDS
  notify -- CMD    run CMD, pass its exit status through, and tell the HomePod
                   how it ended (exit code and duration). If the HomePod is not
                   reachable only a short warning is printed.
  config-path      print the config file path

The config file (pairing token, macros, monitors, repositories) is
~/.config/dexa-companion/config.toml. See pc_companion/README.md in deploy/pc.
";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(real_main(&args));
}

fn real_main(args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        Some("-h") | Some("--help") => {
            print!("{HELP}");
            return 0;
        }
        Some("-V") | Some("--version") => {
            println!("dexa-companion {}", env!("CARGO_PKG_VERSION"));
            return 0;
        }
        Some("config-path") => {
            println!("{}", config::config_path().display());
            return 0;
        }
        Some("notify") => {
            let rest = &args[1..];
            let cmd = match rest.first().map(String::as_str) {
                Some("--") => &rest[1..],
                _ => rest,
            };
            let path = config::config_path();
            // Never creates files: a missing config just means "no token".
            let cfg = config::load(&path).unwrap_or_default();
            return notify::run(cmd, &cfg);
        }
        Some("--render-screenshots") => {
            let Some(dir) = args.get(1) else {
                eprintln!("dexa-companion: --render-screenshots needs a folder");
                return 2;
            };
            return match shots::run(std::path::Path::new(dir)) {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("dexa-companion: {e:#}");
                    1
                }
            };
        }
        _ => {}
    }

    let mut opts = app::Options {
        start_hidden: false,
        no_tray: false,
    };
    let mut headless = false;
    for a in args {
        match a.as_str() {
            "--start-hidden" => opts.start_hidden = true,
            "--no-tray" => opts.no_tray = true,
            "--headless" => headless = true,
            other => {
                eprintln!("dexa-companion: unknown argument '{other}' (try --help)");
                return 2;
            }
        }
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let rt = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("dexa-companion: cannot start runtime: {e}");
            return 1;
        }
    };
    let path = config::config_path();
    let cfg = app::load_config(&path);
    let result = if headless {
        app::run_headless(&rt, cfg, path)
    } else {
        app::run(&rt, cfg, path, opts)
    };
    match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("dexa-companion: {e}");
            1
        }
    }
}
