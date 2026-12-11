//! Tests of power saving: plan, actions and the POWER button.

use super::*;

fn cfg() -> PowerSaveConfig {
    PowerSaveConfig::default()
}

fn every_input() -> Vec<Inputs> {
    let mut v = Vec::new();
    for on_battery in [false, true] {
        for carry in [CarryKind::Off, CarryKind::School, CarryKind::General] {
            for recording in [false, true] {
                for flag in [false, true] {
                    v.push(Inputs {
                        on_battery,
                        carry,
                        recording,
                        audio_muted: flag,
                        standby: flag,
                        keep_wifi: flag,
                        offline_cores: flag,
                        hdmi_connected: flag,
                        bluetooth_in_use: flag,
                        usb_wanted: flag,
                        usb_cut: !flag,
                        sun_boost: flag,
                    });
                }
            }
        }
    }
    v
}

#[test]
fn the_display_is_60_hz_in_every_plan() {
    assert_eq!(REFRESH_HZ, 60);
    for i in every_input() {
        assert_eq!(plan(&cfg(), &i).refresh_hz, 60, "{i:?}");
        let off = PowerSaveConfig {
            enabled: false,
            ..cfg()
        };
        assert_eq!(plan(&off, &i).refresh_hz, 60, "{i:?}");
    }
    // Both carry modes, on battery.
    for carry in [CarryKind::School, CarryKind::General] {
        assert_eq!(
            plan(
                &cfg(),
                &Inputs {
                    on_battery: true,
                    carry,
                    ..Default::default()
                }
            )
            .refresh_hz,
            60
        );
    }
}

#[test]
fn wall_power_is_full_speed() {
    let p = plan(&cfg(), &Inputs::default());
    assert_eq!(p.cpu, Cpu::Full);
    assert_eq!(Cpu::Full.default_max_khz(), 2_400_000);
    assert_eq!(
        (p.cores, p.brightness, p.screen_sleep_s, p.poll_s),
        (4, None, None, None)
    );
    assert!(
        p.radar_power
            && p.usb_power
            && p.leds_on
            && p.hdmi_on
            && !p.bluetooth_blocked
            && !p.background_frozen
    );
    assert_eq!(p.wifi, Wifi::On);
    assert_eq!(p.camera, Camera::Normal);
    assert_eq!(p.fan_zero_below_c, None);
}

#[test]
fn battery_saves_with_brightness_sleep_and_the_cpu_cap() {
    let p = plan(
        &cfg(),
        &Inputs {
            on_battery: true,
            ..Default::default()
        },
    );
    assert_eq!(p.cpu, Cpu::Battery);
    assert_eq!(p.cpu.governor(), "powersave");
    assert!((1_200_000..=1_500_000).contains(&p.cpu.default_max_khz()));
    let (lo, hi) = p.brightness.unwrap();
    assert!(lo >= 25 && hi <= 40 && lo <= hi);
    assert!((20..=30).contains(&p.screen_sleep_s.unwrap()));
    assert_eq!(
        p.camera,
        Camera::Gated,
        "camera asleep unless the radar asks"
    );
    assert_eq!(p.wifi, Wifi::PowerSave);
    assert!(p.bluetooth_blocked, "unused Bluetooth is blocked");
    assert!(!p.hdmi_on && !p.leds_on && p.aspm_powersave && !p.usb_power);
    assert!((60.0..=65.0).contains(&p.fan_zero_below_c.unwrap()));
    assert_eq!(p.llm_unload_s, 120);
    assert!((300..=600).contains(&p.poll_s.unwrap()));
    // Things in use stay on.
    let used = plan(
        &cfg(),
        &Inputs {
            on_battery: true,
            bluetooth_in_use: true,
            hdmi_connected: true,
            usb_wanted: true,
            ..Default::default()
        },
    );
    assert!(!used.bluetooth_blocked && used.hdmi_on && used.usb_power);
    // The 20 % rule wins over "wanted".
    assert!(
        !plan(
            &cfg(),
            &Inputs {
                on_battery: true,
                usb_wanted: true,
                usb_cut: true,
                ..Default::default()
            }
        )
        .usb_power
    );
    assert_eq!(clamp_brightness(0.9, p.brightness), 0.40);
    assert_eq!(clamp_brightness(0.1, p.brightness), 0.25);
    assert_eq!(clamp_brightness(0.9, None), 0.9);
}

#[test]
fn a_class_recording_turns_the_camera_off_and_the_fan_silent() {
    for on_battery in [false, true] {
        let p = plan(
            &cfg(),
            &Inputs {
                recording: true,
                audio_muted: true,
                on_battery,
                ..Default::default()
            },
        );
        assert_eq!(p.camera, Camera::Off);
        assert_eq!(p.fan_zero_below_c, Some(75.0));
        assert!(!p.wake_word && p.amp_shutdown && !p.music_allowed);
    }
}

#[test]
fn school_carry_mode_does_nothing_until_needed() {
    let p = plan(
        &cfg(),
        &Inputs {
            on_battery: true,
            carry: CarryKind::School,
            audio_muted: true,
            ..Default::default()
        },
    );
    assert_eq!(p.cpu, Cpu::School);
    assert_eq!(Cpu::School.default_max_khz(), 1_000_000);
    assert_eq!(p.brightness, Some((30, 30)));
    assert!((15..=20).contains(&p.screen_sleep_s.unwrap()));
    assert_eq!(p.camera, Camera::Off);
    assert!(
        p.amp_shutdown
            && !p.radar_power
            && !p.leds_on
            && !p.usb_power
            && !p.hdmi_on
            && !p.gadget_up
    );
    assert_eq!(p.wifi, Wifi::Blocked);
    assert!(p.bluetooth_blocked && !p.ethernet_up && !p.tailscale_up && !p.hotspot_allowed);
    assert!(
        p.background_frozen
            && p.render_suspended
            && !p.music_allowed
            && !p.wake_word
            && !p.desk_services
    );
    assert_eq!(p.llm_unload_s, 0);
    assert_eq!(p.fan_zero_below_c, Some(65.0));
    assert_eq!(p.cores, 4);
    // The two options.
    let opt = plan(
        &cfg(),
        &Inputs {
            carry: CarryKind::School,
            keep_wifi: true,
            offline_cores: true,
            ..Default::default()
        },
    );
    assert_eq!(opt.wifi, Wifi::PowerSave);
    assert_eq!(opt.cores, 2);
    // Even with a device connected, Bluetooth is blocked in the silent mode.
    assert!(
        plan(
            &cfg(),
            &Inputs {
                carry: CarryKind::School,
                bluetooth_in_use: true,
                ..Default::default()
            }
        )
        .bluetooth_blocked
    );
}

#[test]
fn carry_mode_is_media_ready_and_bluetooth_is_manual_only() {
    let p = plan(
        &cfg(),
        &Inputs {
            on_battery: true,
            carry: CarryKind::General,
            ..Default::default()
        },
    );
    assert!(
        p.music_allowed && p.wake_word && !p.amp_shutdown,
        "speaker and hands-free Dexa stay ready"
    );
    assert!(
        !p.bluetooth_auto_reconnect,
        "#7 is excluded: no automatic Bluetooth reconnect"
    );
    assert!(!p.bluetooth_blocked, "the user may still connect by hand");
    assert_eq!(p.camera, Camera::Off);
    assert!(!p.radar_power && !p.desk_services);
    assert!(
        !p.background_frozen,
        "mail and weather still work on the road"
    );
    assert_eq!(p.brightness, Some((25, 40)));
    // Sunlight boost: 90–100 %, back to the battery range when it is off.
    assert_eq!(
        plan(
            &cfg(),
            &Inputs {
                on_battery: true,
                carry: CarryKind::General,
                sun_boost: true,
                ..Default::default()
            }
        )
        .brightness,
        Some((90, 100))
    );
    // The power bank: on when wanted, off at the 20 % cut.
    assert!(
        plan(
            &cfg(),
            &Inputs {
                on_battery: true,
                carry: CarryKind::General,
                usb_wanted: true,
                ..Default::default()
            }
        )
        .usb_power
    );
    assert!(
        !plan(
            &cfg(),
            &Inputs {
                on_battery: true,
                carry: CarryKind::General,
                usb_wanted: true,
                usb_cut: true,
                ..Default::default()
            }
        )
        .usb_power
    );
    // School carry has no automatic reconnect either; at home it is allowed.
    assert!(
        !plan(
            &cfg(),
            &Inputs {
                carry: CarryKind::School,
                ..Default::default()
            }
        )
        .bluetooth_auto_reconnect
    );
    assert!(plan(&cfg(), &Inputs::default()).bluetooth_auto_reconnect);
}

#[test]
fn only_what_changed_is_applied_and_leaving_restores_everything() {
    let home = plan(&cfg(), &Inputs::default());
    let carry = plan(
        &cfg(),
        &Inputs {
            on_battery: true,
            carry: CarryKind::School,
            audio_muted: true,
            offline_cores: true,
            ..Default::default()
        },
    );
    assert!(diff(Some(&home), &home).is_empty());
    let into = diff(Some(&home), &carry);
    for a in [
        Action::Cpu(Cpu::School),
        Action::Cores(2),
        Action::Wifi(Wifi::Blocked),
        Action::Bluetooth { blocked: true },
        Action::Ethernet { up: false },
        Action::Tailscale { up: false },
        Action::Gadget { up: false },
        Action::Hdmi { on: false },
        Action::Leds { on: false },
        Action::Usb { on: false },
        Action::Amp { shutdown: true },
        Action::Radar { powered: false },
        Action::HotspotOff,
        Action::UnloadLlm,
    ] {
        assert!(into.contains(&a), "missing {a:?}");
    }
    let back = diff(Some(&carry), &home);
    for a in [
        Action::Cpu(Cpu::Full),
        Action::Cores(4),
        Action::Wifi(Wifi::On),
        Action::Bluetooth { blocked: false },
        Action::Ethernet { up: true },
        Action::Tailscale { up: true },
        Action::Leds { on: true },
        Action::Usb { on: true },
        Action::Amp { shutdown: false },
        Action::Radar { powered: true },
    ] {
        assert!(back.contains(&a), "missing {a:?}");
    }
    // Cores come back before the clock is raised (wake-up order).
    assert_eq!(back[0], Action::Cores(4));
    assert_eq!(back[1], Action::Cpu(Cpu::Full));
    // First plan after start: everything is applied.
    assert!(diff(None, &home).len() >= 12);
}

#[test]
fn every_helper_action_is_in_the_allowed_command_list_and_in_the_installer() {
    let allowed = helper_commands();
    let both = [true, false];
    let mut actions = vec![
        Action::Cpu(Cpu::Full),
        Action::Cpu(Cpu::Battery),
        Action::Cpu(Cpu::School),
        Action::Cores(2),
        Action::Cores(4),
        Action::Wifi(Wifi::On),
        Action::Wifi(Wifi::PowerSave),
        Action::Wifi(Wifi::Blocked),
    ];
    for b in both {
        actions.extend([
            Action::Bluetooth { blocked: b },
            Action::Ethernet { up: b },
            Action::Tailscale { up: b },
            Action::Gadget { up: b },
            Action::Hdmi { on: b },
            Action::Leds { on: b },
            Action::Aspm { powersave: b },
        ]);
    }
    for a in &actions {
        let args = helper_args(a).unwrap().join(" ");
        assert!(allowed.contains(&args), "{args} is not allowed");
    }
    assert_eq!(helper_args(&Action::Usb { on: true }), None);
    // The helper script and the sudoers rule know every command.
    let script = include_str!("../../../../deploy/power.sh");
    let lib = include_str!("../../../../deploy/lib.sh");
    for c in &allowed {
        let (verb, arg) = c.split_once(' ').unwrap_or((c, ""));
        assert!(
            script.contains(&format!("{verb})")),
            "power.sh has no `{verb}`"
        );
        assert!(
            arg.is_empty() || script.contains(arg),
            "power.sh has no `{c}`"
        );
        assert!(lib.contains(c), "lib.sh sudoers rule has no `{c}`");
    }
}

fn drive(timeline: &[(u64, bool)], end_ms: u64) -> Vec<(u64, PowerEvt)> {
    let t0 = Instant::now();
    let mut b = PowerButton::default();
    let mut out = Vec::new();
    let mut level = false;
    let mut idx = 0;
    for ms in (0..=end_ms).step_by(10) {
        while idx < timeline.len() && timeline[idx].0 <= ms {
            level = timeline[idx].1;
            idx += 1;
        }
        if let Some(e) = b.update(level, t0 + Duration::from_millis(ms)) {
            out.push((ms, e));
        }
    }
    out
}

#[test]
fn power_single_click_is_standby() {
    assert_eq!(
        drive(&[(0, true), (150, false)], 1000),
        vec![(150, PowerEvt::Click)]
    );
    // A 10 ms glitch is nothing.
    assert_eq!(drive(&[(0, true), (10, false)], 1000), vec![]);
    let bus = Bus::new();
    let mut cmds = bus.subscribe_commands();
    let _g = school::TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    school::test_set(false, false, CarryKind::Off, false);
    handle_power_evt(&bus, PowerEvt::Click, false);
    assert_eq!(cmds.try_recv().unwrap(), Command::Standby(true));
    school::set_standby(true);
    handle_power_evt(&bus, PowerEvt::Click, false);
    assert_eq!(
        cmds.try_recv().unwrap(),
        Command::Standby(false),
        "POWER wakes it again"
    );
    school::set_standby(false);
    // While something rings, the click silences it instead.
    handle_power_evt(&bus, PowerEvt::Click, true);
    assert_eq!(cmds.try_recv().unwrap(), Command::DismissRinging);
    // In the bag (carry mode, screen off) a bump does nothing.
    school::test_set(false, false, CarryKind::General, true);
    handle_power_evt(&bus, PowerEvt::Click, false);
    assert!(cmds.try_recv().is_err());
    school::test_set(false, false, CarryKind::Off, false);
}

#[test]
fn power_hold_counts_3_2_1_0_then_shuts_down() {
    let got = drive(&[(0, true)], 5000);
    assert_eq!(
        got,
        vec![
            (600, PowerEvt::Countdown(3)),
            (1600, PowerEvt::Countdown(2)),
            (2600, PowerEvt::Countdown(1)),
            (3600, PowerEvt::Countdown(0)),
            (4000, PowerEvt::Shutdown)
        ]
    );
    // Still held afterwards: nothing more, and the release is not a click.
    assert_eq!(drive(&[(0, true), (4500, false)], 5000).len(), 5);
}

#[test]
fn power_released_early_cancels_cleanly() {
    for release in [700, 1700, 2700, 3500] {
        let got = drive(&[(0, true), (release, false)], 6000);
        assert_eq!(
            got.last(),
            Some(&(release, PowerEvt::Cancelled)),
            "released at {release} ms"
        );
        assert!(
            !got.iter().any(|(_, e)| *e == PowerEvt::Shutdown),
            "released at {release} ms"
        );
        assert!(!got.iter().any(|(_, e)| *e == PowerEvt::Click));
    }
    // A new hold after a cancel starts again at 3.
    let got = drive(&[(0, true), (1700, false), (2000, true)], 3000);
    assert_eq!(got.last(), Some(&(2600, PowerEvt::Countdown(3))));
}

#[test]
fn the_countdown_goes_to_the_screen_and_a_cancel_clears_it() {
    let bus = Bus::new();
    let mut ev = bus.subscribe();
    for n in [3, 2, 1, 0] {
        handle_power_evt(&bus, PowerEvt::Countdown(n), false);
        assert_eq!(ev.try_recv().unwrap(), Event::PowerCountdown(Some(n)));
    }
    handle_power_evt(&bus, PowerEvt::Cancelled, false);
    assert_eq!(ev.try_recv().unwrap(), Event::PowerCountdown(None));
    // At 0 the shutdown runs; on a development PC it is refused and says so.
    handle_power_evt(&bus, PowerEvt::Shutdown, false);
    assert!(matches!(ev.try_recv().unwrap(), Event::Toast(t) if t.contains("Power")));
}

#[test]
fn the_plan_is_published_for_the_other_services() {
    let p = plan(
        &cfg(),
        &Inputs {
            on_battery: true,
            ..Default::default()
        },
    );
    let _g = school::TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    publish(&p);
    assert_eq!(
        poll_delay(Duration::from_secs(60)),
        Duration::from_secs(480)
    );
    assert_eq!(
        poll_delay(Duration::from_secs(900)),
        Duration::from_secs(900)
    );
    assert_eq!(llm_unload_secs(), 120);
    assert!(!leds_on() && camera_gated() && !frozen());
    assert_eq!(brightness_range(), Some((25, 40)));
    assert_eq!(screen_sleep_secs(), 25);
    assert_eq!(fan_zero_below(), Some(62.0));
    publish(&plan(&cfg(), &Inputs::default()));
    assert_eq!(poll_delay(Duration::from_secs(60)), Duration::from_secs(60));
    assert!(leds_on() && !camera_gated() && bluetooth_auto_reconnect());
    assert_eq!(
        (brightness_range(), screen_sleep_secs(), fan_zero_below()),
        (None, 0, None)
    );
}
