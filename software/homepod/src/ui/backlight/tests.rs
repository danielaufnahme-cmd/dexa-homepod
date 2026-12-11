//! Tests of `backlight`.

use super::*;

#[test]
fn a_guarded_screen_is_woken_only_by_the_knob_and_sleeps_after_its_idle_time() {
    let t0 = Instant::now();
    let mut bl = BacklightController::with_sysfs(0.8, None, t0);
    bl.set_mode(DisplayMode::AlwaysOn, t0);
    let guard = ScreenGuard {
        brightness: Some(0.30),
        idle: Duration::from_secs(18),
    };
    assert!(
        bl.set_guard(Some(guard), true, t0),
        "School Carry Mode: screen off at once, even in AlwaysOn"
    );
    assert!(bl.is_screen_off());
    // A touch, a toast, a new song: nothing.
    assert!(!bl.wake(t0 + Duration::from_secs(1)));
    assert!(bl.is_screen_off());
    // One knob click: on, at 30 %.
    assert!(bl.guard_wake(t0 + Duration::from_secs(2)));
    assert!(!bl.is_screen_off());
    assert!((bl.effective_brightness() - 0.30).abs() < 1e-6);
    // A touch while awake keeps it awake.
    assert!(!bl.tick(t0 + Duration::from_secs(15)));
    bl.wake(t0 + Duration::from_secs(15));
    assert!(!bl.tick(t0 + Duration::from_secs(30)));
    assert!(
        bl.tick(t0 + Duration::from_secs(34)),
        "18 s after the last touch it sleeps again"
    );
    assert!(bl.is_screen_off());
    // Guard lifted: the normal mode is back, awake, at the user's brightness.
    assert!(bl.set_guard(None, false, t0 + Duration::from_secs(40)));
    assert!(!bl.is_screen_off());
    assert!((bl.effective_brightness() - 0.8).abs() < 1e-6);
}

#[test]
fn on_battery_the_screen_dims_and_sleeps_after_25_seconds() {
    let t0 = Instant::now();
    let mut bl = BacklightController::with_sysfs(0.9, None, t0);
    bl.set_mode(DisplayMode::AlwaysOn, t0);
    assert!(
        !bl.tick(t0 + Duration::from_secs(3600)),
        "on wall power always-on stays on"
    );
    // Battery: 25–40 % and a 25 s sleep.
    let t1 = t0 + Duration::from_secs(3600);
    assert!(!bl.set_plan(Some((25, 40)), 25, t1));
    assert!((bl.effective_brightness() - 0.40).abs() < 1e-6);
    assert!(!bl.tick(t1 + Duration::from_secs(24)));
    assert!(bl.tick(t1 + Duration::from_secs(25)));
    assert!(bl.is_screen_off());
    assert!(bl.wake(t1 + Duration::from_secs(30)), "a touch wakes it");
    // Wall power is back: full brightness, no sleep, and a sleeping screen comes back on.
    assert!(bl.tick(t1 + Duration::from_secs(60)));
    assert!(bl.set_plan(None, 0, t1 + Duration::from_secs(61)));
    assert!(!bl.is_screen_off());
    assert!((bl.effective_brightness() - 0.9).abs() < 1e-6);
    // Touch-wake mode gets the short sleep as well.
    bl.set_mode(DisplayMode::TouchWake, t1);
    bl.set_plan(Some((25, 40)), 25, t1);
    assert!(bl.tick(t1 + Duration::from_secs(25)));
}

#[test]
fn a_guard_that_starts_while_the_screen_is_on_leaves_it_on() {
    let t0 = Instant::now();
    let mut bl = BacklightController::with_sysfs(0.8, None, t0);
    // A class recording starts: the screen stays lit, then sleeps after the idle time.
    assert!(!bl.set_guard(
        Some(ScreenGuard {
            brightness: None,
            idle: Duration::from_secs(15)
        }),
        false,
        t0
    ));
    assert!(!bl.is_screen_off());
    assert!(bl.tick(t0 + Duration::from_secs(15)));
    // The guard only changes: still asleep.
    assert!(!bl.set_guard(
        Some(ScreenGuard {
            brightness: Some(0.95),
            idle: Duration::from_secs(15)
        }),
        false,
        t0 + Duration::from_secs(16)
    ));
    assert!(bl.is_screen_off());
}

#[test]
fn sleep_now_only_in_touch_wake_and_not_while_ringing() {
    let t0 = Instant::now();
    let mut bl = BacklightController::with_sysfs(0.85, None, t0);
    bl.set_ringing(true, t0);
    assert!(!bl.sleep_now());
    assert!(!bl.is_screen_off());
    bl.set_ringing(false, t0);
    assert!(bl.sleep_now());
    assert!(bl.is_screen_off());
    assert!(!bl.sleep_now());
    assert!(bl.wake(t0));
    assert!(!bl.is_screen_off());
    bl.set_mode(DisplayMode::AlwaysOn, t0);
    assert!(!bl.sleep_now());
}

#[test]
fn touch_wake_sleeps_after_timeout_and_wakes_on_activity() {
    let t0 = Instant::now();
    let mut bl = BacklightController::with_sysfs(0.85, None, t0);
    assert_eq!(bl.mode(), DisplayMode::TouchWake);
    assert!(!bl.is_screen_off());

    assert!(!bl.tick(t0 + Duration::from_secs(179)));
    assert!(!bl.is_screen_off());

    assert!(bl.tick(t0 + Duration::from_secs(180)));
    assert!(bl.is_screen_off());

    assert!(bl.wake(t0 + Duration::from_secs(181)));
    assert!(!bl.is_screen_off());
}

#[test]
fn off_mode_ignores_wake_until_mode_changes() {
    let t0 = Instant::now();
    let mut bl = BacklightController::with_sysfs(0.85, None, t0);
    assert!(bl.set_mode(DisplayMode::Off, t0));
    assert!(bl.is_screen_off());

    assert!(!bl.wake(t0 + Duration::from_secs(5)));
    assert!(bl.is_screen_off());

    assert!(bl.set_mode(DisplayMode::AlwaysOn, t0 + Duration::from_secs(6)));
    assert!(!bl.is_screen_off());
    assert!(!bl.tick(t0 + Duration::from_secs(1000)));
    assert!(!bl.is_screen_off());
}

#[test]
fn ringing_inhibits_sleep() {
    let t0 = Instant::now();
    let mut bl = BacklightController::with_sysfs(0.85, None, t0);
    bl.set_ringing(true, t0);
    assert!(!bl.tick(t0 + Duration::from_secs(300)));
    assert!(!bl.is_screen_off());
}

#[test]
fn sysfs_writes_brightness_and_bl_power() {
    let root = std::env::temp_dir().join(format!("homepod-bl-test-{}", std::process::id()));
    let dev = root.join("rpi_backlight");
    fs::create_dir_all(&dev).unwrap();
    fs::write(dev.join("max_brightness"), "255\n").unwrap();
    fs::write(dev.join("brightness"), "0\n").unwrap();
    fs::write(dev.join("bl_power"), "1\n").unwrap();

    let sysfs = SysfsBacklight::discover_in(&root).unwrap();
    let t0 = Instant::now();
    let mut bl = BacklightController::with_sysfs(0.5, Some(sysfs), t0);

    assert_eq!(fs::read_to_string(dev.join("bl_power")).unwrap(), "0\n");
    assert_eq!(fs::read_to_string(dev.join("brightness")).unwrap(), "128\n");

    bl.set_night_mode(true);
    assert_eq!(fs::read_to_string(dev.join("brightness")).unwrap(), "45\n");

    bl.set_mode(DisplayMode::Off, t0);
    assert_eq!(fs::read_to_string(dev.join("bl_power")).unwrap(), "1\n");
    assert_eq!(fs::read_to_string(dev.join("brightness")).unwrap(), "0\n");

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn sunrise_progress_wakes_and_ramps_brightness() {
    let t0 = Instant::now();
    let mut bl = BacklightController::with_sysfs(0.85, None, t0);
    assert!(bl.tick(t0 + Duration::from_secs(180)));
    assert!(bl.is_screen_off());

    assert!(bl.set_sunrise_progress(0.01, t0 + Duration::from_secs(185)));
    assert!(!bl.is_screen_off());
    let b1 = bl.effective_brightness();

    assert!(!bl.set_sunrise_progress(0.5, t0 + Duration::from_secs(190)));
    let b2 = bl.effective_brightness();

    assert!(!bl.set_sunrise_progress(1.0, t0 + Duration::from_secs(195)));
    let b3 = bl.effective_brightness();

    assert!(b1 < b2 && b2 < b3);
    assert!((b3 - 0.85).abs() < 1e-4);
}
