//! The System folder and the PIN-locked tiles.

use super::fixture::Fixture;
use super::*;

/// One stretch of the Tools wiring test, run in order by `tools_lock_and_settings_behave`.
pub(super) fn folder_and_locked_tiles(fx: &mut Fixture) {
    let win = &fx.win;
    let state = &fx.state;
    let t = win.global::<Tools>();
    let ev = |e: Event| state.borrow_mut().handle_event(win, e);
    let rx = &mut fx.rx;
    // ---- System folder: open, a tool, back to the folder, back to the Tools / Info slide
    t.invoke_show();
    drain(rx);
    t.invoke_open_tool("system".into());
    assert!(
        t.get_open() && t.get_tool() == "" && t.get_folder() == "system",
        "the folder covers the slides"
    );
    assert!(drain(rx).is_empty());
    t.invoke_open_tool("hotspot".into());
    assert_eq!(
        (t.get_tool().as_str(), t.get_folder().as_str()),
        ("hotspot", "system")
    );
    assert_eq!(drain(rx), vec![Command::HotspotRefresh]);
    t.invoke_back();
    assert!(
        t.get_open() && t.get_tool() == "" && t.get_folder() == "system",
        "back from a folder tool: the folder"
    );
    t.invoke_open_tool("selftest".into());
    t.invoke_back();
    assert_eq!(
        drain(rx),
        vec![Command::SelfTestOpen, Command::SelfTestClose],
        "its close command still goes out"
    );
    assert!(t.get_open() && t.get_folder() == "system");
    t.invoke_back();
    assert!(
        !t.get_open() && t.get_folder() == "" && t.get_tool() == "",
        "back from the folder: the Tools / Info slide"
    );
    assert_eq!(
        win.global::<Pack>().get_slide(),
        crate::ui::slides::SLIDE_TOOLS
    );
    // A folder tool opened from anywhere else goes back to where it came from.
    t.invoke_open_tool("usb".into());
    t.invoke_back();
    assert!(!t.get_open() && t.get_folder() == "");
    // A main-grid tool leaves the folder behind; `show` (Stream Deck, Settings) does too.
    t.invoke_open_tool("system".into());
    t.invoke_open_tool("cheats".into());
    assert_eq!(t.get_folder(), "");
    t.invoke_back();
    assert!(!t.get_open());
    t.invoke_open_tool("system".into());
    t.invoke_show();
    assert!(!t.get_open() && t.get_folder() == "");
    // The screen going off closes the terminal (a main-grid tool): back to the Tools / Info slide.
    t.invoke_open_tool("terminal".into());
    drain(rx);
    win.set_screen_off(true);
    let out = state.borrow_mut().tools.tick(win, 0);
    win.set_screen_off(false);
    assert_eq!(out.cmds, vec![Command::TermClose]);
    assert!(!t.get_open() && t.get_tool() == "" && t.get_folder() == "");
    drain(rx);

    // ---- PIN-locked tiles: Terminal and SSH on the main grid, Desktop in the folder
    ev(Event::LockState {
        locked: true,
        areas: demo::all_areas(),
        lockout_until: 0,
        guest: false,
    });
    assert!(
        t.get_lock_terminal() && t.get_lock_tunnels() && t.get_lock_desktop(),
        "the locked tiles show their lock"
    );
    for id in ["terminal", "tunnels"] {
        t.invoke_open_tool(id.into());
        assert!(t.get_pin_open(), "{id} asks for the PIN");
        assert!(
            t.get_tool() == "" && t.get_folder() == "",
            "{id}: stays on the grid"
        );
        assert!(drain(rx).is_empty());
        t.invoke_pin_cancel();
    }
    t.invoke_open_tool("system".into());
    t.invoke_open_tool("desktop".into());
    assert!(t.get_pin_open(), "desktop asks for the PIN");
    assert!(
        t.get_tool() == "" && !t.get_desktop_confirm() && t.get_folder() == "system",
        "desktop: the folder stays"
    );
    assert!(drain(rx).is_empty());
    t.invoke_pin_cancel();
    // Mixer, hotspot and USB are behind the lock too (areas appended after the first eight).
    ev(Event::LockState {
        locked: true,
        areas: [
            demo::all_areas(),
            ["mixer", "hotspot", "usb"]
                .iter()
                .map(|s| s.to_string())
                .collect(),
        ]
        .concat(),
        lockout_until: 0,
        guest: false,
    });
    for id in ["mixer", "hotspot", "usb"] {
        t.invoke_open_tool(id.into());
        assert!(t.get_pin_open(), "{id} asks for the PIN");
        assert!(t.get_tool() == "", "{id} stays closed while locked");
        assert!(drain(rx).is_empty(), "{id}: no command leaves while locked");
        t.invoke_pin_cancel();
    }
    t.invoke_open_tool("tunnels".into());
    ev(Event::LockState {
        locked: false,
        areas: demo::all_areas(),
        lockout_until: 0,
        guest: false,
    });
    assert!(!t.get_pin_open());
    assert_eq!(
        (t.get_tool().as_str(), t.get_folder().as_str()),
        ("tunnels", ""),
        "SSH is a main-grid tool: it leaves the folder"
    );
    assert_eq!(drain(rx), vec![Command::TunnelsRefresh]);
    t.invoke_back();
    assert!(!t.get_open() && t.get_tool() == "" && t.get_folder() == "");
    t.invoke_open_tool("system".into());
    // Desktop from the folder: the dialog over the folder; cancelling it leaves the folder open.
    t.invoke_open_tool("desktop".into());
    assert!(t.get_desktop_confirm() && t.get_open());
    t.invoke_back();
    assert!(t.get_desktop_confirm(), "back waits for the dialog");
    t.set_desktop_confirm(false);
    assert!(t.get_open() && t.get_folder() == "system");
    t.invoke_back();
    assert!(!t.get_open());
    drain(rx);
}
