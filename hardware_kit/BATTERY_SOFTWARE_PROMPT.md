# Battery & Power-Path Software Prompt for Claude Code

Copy and paste the prompt below into **Claude Code** inside `/home/daniel/Projects/dexa_homepot/software`:

---

```markdown
Work inside `/home/daniel/Projects/dexa_homepot/software` (Rust + Slint workspace `homepot`). Build on the existing codebase (`bus.rs`, `services/`, `ui/`, `web_panel.rs`, `scripts/`) and keep `cargo check` and `cargo test` passing cleanly.

### Goal
Implement full smart-battery telemetry, laptop-style 80%/90%/100% charge cutoff, automatic battery-saver mode, 30 s screen sleep → 2 min clean shutdown on battery, emergency 2% shutdown, and Raspberry Pi 5 fast-boot setup.

---

### 1. New Service: `homepot/src/services/battery.rs`
- **INA219 I2C Telemetry (`/dev/i2c-1`, default address `0x40`):**
  - Poll the INA219 every 2 seconds using raw Linux `i2cdev` / `ioctl` (or `rppal`/`linux-embedded-hal` or direct `/dev/i2c-1` file ioctl — fail gracefully into simulated/wall-powered mode on desktop dev where `/dev/i2c-1` is absent).
  - Read bus voltage (3S Li-ion pack: map `9.30 V` = `0%` to `12.60 V` = `100%` with exponential moving average smoothing to avoid sag jitter) and shunt current (`mA`) to detect `on_wall` vs discharging.
  - Persist `BatterySettings` to `state/battery.toml`:
    - `charge_limit_pct: u8` (default `80`, range `70..=100`)
    - `hysteresis_pct: u8` (default `5` — turns charger back ON below `charge_limit_pct - 5`)
    - `travel_charge_once: bool` (default `false`)
    - `battery_sleep_secs: u64` (default `30`)
    - `battery_shutdown_secs: u64` (default `120`)
    - `emergency_cutoff_pct: u8` (default `2`)
    - `charger_gpio: u32` (default `26`, connected to the `D4184` MOSFET switch)
    - `amp_shutdown_gpio: Option<u32>` (optional PAM8610 mute/SD pin)
- **80% / 90% Charge-Cutoff Controller (`D4184` MOSFET via `libgpiod` / `gpioset`):**
  - When `on_wall == true`:
    - Effective target = `if travel_charge_once { 100 } else { charge_limit_pct }`.
    - Drive `charger_gpio` **HIGH** (charging ON) when `percent <= target.saturating_sub(hysteresis_pct)`.
    - Drive `charger_gpio` **LOW** (charging OFF) when `percent >= target`.
    - If `travel_charge_once` was true and `percent >= 100`, automatically reset `travel_charge_once = false`, turn charger OFF, save state, and emit `Event::Toast("Travel charge 100% complete — restored 80% limit")`.
- **Battery Auto-Sleep, Clean 2-Minute Shutdown & 2% Emergency Cutoff (`!on_wall` ONLY):**
  - While plugged into wall power (`on_wall == true`), NEVER auto-shutdown and obey normal display mode.
  - While on battery (`on_wall == false`):
    - Trigger screen sleep after `battery_sleep_secs` (default **30 s**) of no touch/voice/active music UI.
    - Trigger clean `sudo shutdown -h now` after `battery_shutdown_secs` (default **120 s / 2 min**) of idle sleep (assumes Pi 5 `POWER_OFF_ON_HALT=1` so power drops to ~0.01 W and side POWER button on `J2` boots it back up).
    - Emit spoken + toast low-battery warnings at `10%` and `5%`.
    - At `percent <= emergency_cutoff_pct` (default `2%`), speak `"Battery critical, shutting down."`, sync state, and execute `sudo shutdown -h now`.
- **Automatic Battery Saver Mode (when `!on_wall`):**
  - Drop screen brightness to ~35% while awake, pause/throttle camera sidecar when screen is asleep, optionally cap CPU frequency when on battery, and mute/sleep PAM8610 `amp_shutdown_gpio` when no audio is playing.
- **Bus Events & Commands (`homepot/src/bus.rs`):**
  - Add `Event::Battery { percent: u8, voltage_v: f32, current_ma: f32, charging: bool, on_wall: bool, charge_limit_pct: u8, travel_charge_once: bool }`.
  - Add `Command::SetChargeLimit(u8)`, `Command::TriggerTravelChargeOnce`, and `Command::SetBatteryTimeouts { sleep_s: u64, shutdown_s: u64 }`.

### 2. Touchscreen UI & Web Control Panel (`http://homepot:8080`)
- **Clock / Status Bar (`ui/clock.slint`, `ui/main.slint`, `src/ui/mod.rs`):**
  - Display a clean compact battery % pill + charging bolt icon in the top bar (hidden or showing AC plug icon when no INA219 is attached on dev desktop).
- **On-Device `SettingsView` (`ui/overlays.slint`):**
  - Add a **CHARGE LIMIT** chip cycling `80% → 90% → 100% (Once)` and a **BATTERY** status readout.
- **Web Control Panel (`homepot/src/services/web_panel.rs`):**
  - Add `GET /api/battery` and `POST /api/battery` endpoints.
  - Add a **Battery & Power** card/tab showing live `voltage_v`, `current_ma`, `percent%`, Wall/Battery status, Charge Limit selector (`80%` / `90%` / `100%`), a **"Travel Charge (100% Once)"** button, and sliders/inputs for `battery_sleep_secs` (default `30s`) and `battery_shutdown_secs` (default `120s`).

### 3. Raspberry Pi 5 Fast-Boot & Zero-Draw Setup Script
- Create `software/scripts/setup_pi5_power.sh` (idempotent, clearly commented) that configures:
  - `rpi-eeprom-config`: `POWER_OFF_ON_HALT=1` and `BOOT_ORDER=0xf1` (SD-first fast boot).
  - `/boot/firmware/config.txt`: `dtparam=i2c_arm=on`, `boot_delay=0`, `disable_splash=1`, `initial_turbo=30`.
  - `/boot/firmware/cmdline.txt`: `quiet loglevel=1 fastboot noatime`.
  - Disables `NetworkManager-wait-online.service` and unnecessary background wait units so `homepot.service` starts right after `local-fs.target` (~6–9 s to UI).

### Verification
- Write unit tests in `battery.rs` covering 3S voltage-to-percent mapping, 80%/75% hysteresis charge cutoff, `travel_charge_once` auto-reset at 100%, and 30 s sleep / 120 s shutdown / 2% cutoff state transitions.
- Run `cargo check` and `cargo test` in `/home/daniel/Projects/dexa_homepot/software` and confirm all tests pass.
```
