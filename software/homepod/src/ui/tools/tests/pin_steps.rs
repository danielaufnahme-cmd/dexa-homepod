//! The PIN pad, Desktop Mode and the tile grid.

use super::fixture::Fixture;
use super::*;

/// One stretch of the Tools wiring test, run in order by `tools_lock_and_settings_behave`.
pub(super) fn pin_pad_and_grid(fx: &mut Fixture) {
    let win = &fx.win;
    let state = &fx.state;
    let t = win.global::<Tools>();
    let ev = |e: Event| state.borrow_mut().handle_event(win, e);
    let rx = &mut fx.rx;
    // ---- PIN pad: protected areas ask while locked, open when unlocked, digits never stay
    ev(Event::LockState {
        locked: true,
        areas: demo::all_areas(),
        lockout_until: 0,
        guest: false,
    });
    assert!(t.get_locked() && t.get_lock_terminal());
    drain(rx);
    t.invoke_open_tool("terminal".into());
    assert!(t.get_pin_open());
    assert_eq!(t.get_tool(), "");
    assert!(drain(rx).is_empty());
    for d in [1, 2, 3] {
        t.invoke_pin_digit(d);
    }
    assert_eq!(t.get_pin_len(), 3);
    t.invoke_pin_digit(4);
    assert_eq!(t.get_pin_len(), 0, "dots reset at once");
    assert_eq!(drain(rx), vec![Command::UnlockPin("1234".into())]);
    assert!(state.borrow().tools.pin.is_empty());
    // wrong PIN: shake, tries on the pad, no toast
    let shake = t.get_pin_shake();
    ev(Event::Toast("Wrong PIN (3 tries left)".into()));
    assert_eq!(t.get_pin_info(), "Wrong PIN, 3 tries left");
    assert_eq!(t.get_pin_shake(), shake + 1);
    assert!(!win.get_toast_visible());
    // lockout text
    for d in [9, 9, 9, 9] {
        t.invoke_pin_digit(d);
    }
    drain(rx);
    ev(Event::Toast("Too many tries. Wait 42 s".into()));
    assert!(t.get_pin_locked_out());
    assert!(
        t.get_pin_info()
            .starts_with("Too many tries. Try again in 0:4"),
        "{}",
        t.get_pin_info()
    );
    for d in [1, 2, 3, 4] {
        t.invoke_pin_digit(d);
    }
    assert!(drain(rx).is_empty(), "no PIN is sent during a lockout");
    // unlocked: the pad closes and the waiting tool opens
    ev(Event::LockState {
        locked: false,
        areas: demo::all_areas(),
        lockout_until: 0,
        guest: false,
    });
    assert!(!t.get_pin_open());
    assert_eq!(t.get_tool(), "terminal");
    assert!(matches!(drain(rx).first(), Some(Command::TermOpen { .. })));
    // closing the lock closes the protected tool
    ev(Event::LockState {
        locked: true,
        areas: demo::all_areas(),
        lockout_until: 0,
        guest: false,
    });
    assert_eq!(t.get_tool(), "");
    assert!(drain(rx).contains(&Command::TermClose));
    // meetings tab and deck tiles are gated too
    assert!(!t.invoke_guard("meetings".into()));
    assert!(t.get_pin_open());
    t.invoke_pin_cancel();
    assert!(t.invoke_guard("something_else".into()));
    win.global::<Pack>().invoke_deck_tap("lock".into());
    assert!(t.get_pin_open());
    assert!(drain(rx).is_empty());
    t.invoke_pin_cancel();
    ev(Event::LockState {
        locked: false,
        areas: demo::all_areas(),
        lockout_until: 0,
        guest: false,
    });
    t.invoke_lock_now();
    t.invoke_set_guest(true);
    assert_eq!(
        drain(rx),
        vec![Command::LockNow, Command::SetGuestMode(true)]
    );
    // The switch shows what the lock service reports, not what was tapped.
    assert!(!t.get_guest_mode());
    ev(Event::LockState {
        locked: true,
        areas: demo::all_areas(),
        lockout_until: 0,
        guest: true,
    });
    assert!(t.get_guest_mode());
    ev(Event::LockState {
        locked: false,
        areas: demo::all_areas(),
        lockout_until: 0,
        guest: false,
    });
    assert!(!t.get_guest_mode());
    assert!(t.invoke_guard("meetings".into()));

    // ---- Desktop Mode: dialog, the confirm sends the command
    t.invoke_open_tool("desktop".into());
    assert!(t.get_desktop_confirm());
    t.invoke_desktop_go();
    assert!(!t.get_desktop_confirm());
    assert_eq!(drain(rx), vec![Command::EnterDesktopMode]);

    // ---- the grid: switches, then launchers; the System folder holds the rest
    let ids = |m: slint::ModelRc<crate::ui::TileUi>| {
        (0..m.row_count())
            .map(|i| m.row_data(i).unwrap().id.to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(t.get_switch_tiles()), ["carry", "bedtime", "call"]);
    let main = ids(t.get_main_tiles());
    assert_eq!(
        main,
        [
            "alarms", "meetings", "studyhub", "record", "stemref", "cheats", "markets", "cinema",
            "mixer", "stats", "guest", "terminal", "tunnels", "system", "desktop"
        ]
    );
    assert_eq!(ids(t.get_system_tiles()), SYSTEM_TOOLS);
    for gone in ["schoolcarry", "travel"].iter().chain(SYSTEM_TOOLS.iter()) {
        assert!(
            !main.contains(&gone.to_string()),
            "{gone} is not on the main grid"
        );
    }
    for tile in (0..t.get_main_tiles().row_count()).map(|i| t.get_main_tiles().row_data(i).unwrap())
    {
        assert!(
            tile.label.chars().count() <= 14,
            "{} fits a 480 x 320 tile",
            tile.label
        );
    }
}
