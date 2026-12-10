//! homepod-aux: touch keyboard, touchpad and control deck for the HomePod's built-in 7" screen.

mod app;
mod audio;
mod clip;
mod config;
mod ctl;
mod exec;
mod gesture;
mod keys;
mod layout;
mod repeat;
mod shots;
mod sink;
mod sticky;
mod sysinfo;
mod touch;
mod uinput;
mod unicode;

slint::include_modules!();

use slint::winit_030::{winit, WinitWindowAccessor};
use slint::ComponentHandle;
use std::path::PathBuf;

const HELP: &str = "homepod-aux: touch keyboard, touchpad and control deck for the HomePod's built-in 7\" screen

USAGE:
    homepod-aux [--output <name>] [--windowed]
    homepod-aux --render-screenshots <dir>

OPTIONS:
    --output <name>             Go fullscreen on this output (e.g. DSI-1). Asked of winit/Wayland through
                                the fullscreen API; if the output is not found, or the compositor ignores
                                it, use a MangoWC window rule (see deploy/desktop/README.md).
    --windowed                  A normal 1280x720 window instead of fullscreen (development)
    --render-screenshots <dir>  Render every page to PNG files with the software renderer and exit
                                (no window, no input)
    -h, --help                  Show this help

CONFIG: ~/.config/homepod-aux/deck.toml (Stream Deck tiles and settings). Input is injected through
/dev/uinput; without access the app still runs and shows \"input not available\".
";

#[derive(Debug, Default, PartialEq)]
struct Args {
    output: Option<String>,
    windowed: bool,
    shots: Option<PathBuf>,
    help: bool,
}

fn parse_args(args: &[String]) -> Result<Args, String> {
    let mut a = Args::default();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--output" => a.output = Some(it.next().ok_or("--output needs a name")?.clone()),
            "--windowed" => a.windowed = true,
            "--render-screenshots" => {
                a.shots = Some(PathBuf::from(
                    it.next().ok_or("--render-screenshots needs a directory")?,
                ))
            }
            "-h" | "--help" => a.help = true,
            other => return Err(format!("unknown argument '{other}' (see --help)")),
        }
    }
    Ok(a)
}

/// Fullscreen on the named output. The winit window may not exist until the event loop runs, so this is retried.
fn place_on_output(ui: &MainWindow, output: &str) -> bool {
    ui.window()
        .with_winit_window(|w: &winit::window::Window| {
            let monitor = w.available_monitors().find(|m| m.name().as_deref() == Some(output));
            match monitor {
                Some(m) => {
                    w.set_fullscreen(Some(winit::window::Fullscreen::Borderless(Some(m))));
                    true
                }
                None => {
                    eprintln!("homepod-aux: output '{output}' not found; staying fullscreen where the compositor put the window");
                    false
                }
            }
        })
        .is_some()
}

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let args = match parse_args(&argv) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("homepod-aux: {e}");
            std::process::exit(2);
        }
    };
    if args.help {
        print!("{HELP}");
        return;
    }
    if let Some(dir) = &args.shots {
        if let Err(e) = shots::render_screenshots(dir) {
            eprintln!("homepod-aux: {e}");
            std::process::exit(1);
        }
        println!("screenshots written to {}", dir.display());
        return;
    }

    let home = std::env::var("HOME").unwrap_or_else(|_| "/".into());
    let cfg = config::Config::load(&config::config_path(), &home);
    let _ = slint::set_xdg_app_id("homepod-aux");
    let ui = match MainWindow::new() {
        Ok(u) => u,
        Err(e) => {
            eprintln!("homepod-aux: cannot create the window: {e}");
            std::process::exit(1);
        }
    };
    let _running = app::wire(&ui, cfg, app::open_sink(), args.output.clone());
    if !args.windowed {
        ui.window().set_fullscreen(true);
    }
    if let Err(e) = ui.show() {
        eprintln!("homepod-aux: cannot show the window: {e}");
        std::process::exit(1);
    }
    // The winit window may not exist until the event loop runs: retry for ~5 s until it is placed.
    let placer = slint::Timer::default();
    if let (false, Some(output)) = (args.windowed, args.output.clone()) {
        let weak = ui.as_weak();
        let tries = std::cell::Cell::new(0);
        placer.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(250),
            move || {
                tries.set(tries.get() + 1);
                if tries.get() > 20 {
                    return;
                }
                if let Some(ui) = weak.upgrade() {
                    if place_on_output(&ui, &output) {
                        tries.set(100);
                    }
                }
            },
        );
    }
    if let Err(e) = slint::run_event_loop() {
        eprintln!("homepod-aux: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn cli_parsing() {
        assert_eq!(parse_args(&a(&[])).unwrap(), Args::default());
        let x = parse_args(&a(&["--output", "DSI-1", "--windowed"])).unwrap();
        assert_eq!(x.output.as_deref(), Some("DSI-1"));
        assert!(x.windowed);
        assert!(parse_args(&a(&["--output"])).is_err());
        assert!(parse_args(&a(&["--bogus"])).is_err());
        assert_eq!(
            parse_args(&a(&["--render-screenshots", "/x"]))
                .unwrap()
                .shots,
            Some(PathBuf::from("/x"))
        );
        assert!(parse_args(&a(&["-h"])).unwrap().help);
    }
}
