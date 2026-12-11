# Claude Code Prompt — Raspberry Pi 5 (4 GB) GPIO Migration, EC11 Knob, LD2410C Radar + Person/Dog/Object Classifier & Deploy Sync

Copy and paste the prompt below directly into **Claude Code** inside `/home/daniel/Projects/dexa_homepot`:

---

```text
Work in `/home/daniel/Projects/dexa_homepot/software`.

First, make sure `cargo test` passes with zero errors (finish any remaining `bus::Event` match arms in `homepod/src/ui/mod.rs` if `PackagesUpdated`, `TravelUpdated`, or `StudyCard` are still unfinished from the previous prompt). Keep every hardware feature toggleable and gracefully degrading to a quiet no-op on desktop dev machines without Raspberry Pi hardware.

Then implement the following six parts cleanly for our **Raspberry Pi 5 (4 GB)** build:

---

### Part 1 — Raspberry Pi 5 Linux GPIO cdev (`gpiochip`) Migration (Critical Fix)
Right now `homepod/src/buttons.rs` and `homepod/src/services/power.rs` use legacy `/sys/class/gpio`, which does NOT work on Raspberry Pi 5 (Bookworm / RP1 controller).

1. Create a shared `homepod/src/gpio.rs` helper module using the modern Linux GPIO character-device v2 API (`/dev/gpiochip*` via the `gpiocdev` crate or clean `libc` v2 ioctls):
   - Auto-detect the Raspberry Pi 5 `pinctrl-rp1` chip label first, falling back to `/dev/gpiochip4`, then `/dev/gpiochip0`.
   - On desktop Linux dev machines (or when `/dev/gpiochip*` is missing / permission denied), degrade quietly to a safe no-op without panicking or spamming logs.
   - Support:
     - **Input lines** with internal bias **Pull-Up** (for active-low buttons and EC11 encoder `CLK`/`DT`/`SW`) or **Pull-Down / None** (for `LD2410C` `OUT`), plus edge-event watching (`Rising` / `Falling` / `BothEdges`) and polling reads.
     - **Output lines** (initial high/low, `set_value`) for the `D4184` battery charge-cutoff MOSFET.
2. Migrate `homepod/src/buttons.rs` (`POWER`, `MUTE`, `MODE` buttons) and `homepod/src/services/power.rs` (`charge_cutoff_gpio`) onto `crate::gpio`. Keep all existing unit tests (`ButtonTracker`, `cell_percent`, etc.) green.

---

### Part 2 — EC11 Rotary Encoder (Physical Volume & Playback Knob)
Add full support for an **EC11 rotary encoder with push switch** wired to:
- `CLK` → `GPIO 23`
- `DT`  → `GPIO 24`
- `SW`  → `GPIO 25`

1. Add `[knob]` config section in `homepod/src/config.rs` (`KnobConfig` with `#[serde(default)]`):
   - `enabled: bool` (`true`)
   - `clk_gpio: u32` (`23`)
   - `dt_gpio: u32` (`24`)
   - `sw_gpio: u32` (`25`)
   - `step_pct: u8` (`4`, clamped `1..=15`)
   - `invert: bool` (`false`)
   - `long_press_ms: u64` (`700`)
2. Create `homepod/src/knob.rs`:
   - Implement a pure-Rust quadrature transition-table decoder (`QuadratureDecoder`) so fast turns never skip steps and contact bounce does not double-count.
   - Watch edge events on `CLK` & `DT` in a dedicated background thread and adjust speaker volume (`±step_pct`, clamped `0..=100`, respecting `invert`) via `Command::SetVolume`, keeping `music.rs` and the UI synced, plus popping up a brief crisp **Volume HUD bar** overlay on the Slint screen.
   - Watch `SW` (active-low, internal pull-up, 40 ms debounce):
     - **Short press:** If an alarm or timer is actively ringing, dismiss it; otherwise toggle Play/Pause (`Command::TogglePlay`).
     - **Double press** (within ~350 ms window): Next track (`Command::NextTrack`).
     - **Long press** (`>= long_press_ms`): Toggle mic mute (`Command::ToggleMute`).
3. Expose live knob counter / last turn direction in **Diagnostics** (`homepod/src/services/diag.rs`) and allow adjusting `step_pct` and `invert` from the Web Control Panel (`Settings` / `System`).

---

### Part 3 — HLK-LD2410C 24 GHz mmWave Radar Core + Fan/Hallway Clutter Filtering
Add core driver support for the **HLK-LD2410C** radar mounted invisibly behind the front PLA shell:
- `OUT` digital pin → `GPIO 16` (HIGH = target present, LOW = empty)
- Optional UART (`TX`/`RX`) → `/dev/ttyAMA0` at `256000` baud (for exact distance in `cm` and moving vs. stationary target energy)

1. Add `[radar]` config section in `homepod/src/config.rs` (`RadarConfig` with `#[serde(default)]`):
   - `enabled: bool` (`true`)
   - `out_gpio: u32` (`16`)
   - `uart_device: String` (`"/dev/ttyAMA0"`)
   - `uart_baud: u32` (`256000`)
   - `max_distance_cm: u16` (`300`, ignores hallway traffic beyond this range)
   - `ignored_gates: Vec<u8>` (`[]`, each gate `0..=8` is a `75 cm` band so you can mute e.g. a desk fan zone)
   - `hold_away_secs: u64` (`45`)
   - `verify_with_camera: bool` (`true`)
   - Individual toggles for every smart radar feature in Part 5:
     - `radar_gates_camera: bool` (`true`)
     - `wake_screen: bool` (`true`)
     - `distance_ui: bool` (`true`)
     - `follow_me_music: bool` (`true`)
     - `follow_me_pause_secs: u64` (`60`)
     - `follow_me_resume_window_secs: u64` (`900`)
     - `meeting_empty_stop_secs: u64` (`180`)
     - `hold_notifications_until_present: bool` (`true`)
     - `sleep_tracking: bool` (`true`)
     - `sleep_sound_off_mins: u64` (`25`)
     - `anti_oversleep_radar: bool` (`true`)
     - `desk_break_mins: u64` (`60`)
     - `distance_volume: bool` (`false`)
     - `log_pet_sightings: bool` (`true`)
     - `telegram_pet_alert: bool` (`false`)
2. Create `homepod/src/services/radar.rs`:
   - Always monitor `out_gpio` with hysteresis: wait `>= 1.2 s` continuous HIGH before triggering entry (drops tiny electrical spikes), and wait `hold_away_secs` continuous LOW before reporting empty.
   - In parallel, when `uart_device` opens cleanly (fail silently back to GPIO-only mode if UART isn't wired), parse standard LD2410C binary report frames (`F4 F3 F2 F1 ... F8 F7 F6 F5`, data type `0x02` normal target frame: target state byte `0x00..=0x03`, moving distance LE `u16`, moving energy `u8`, stationary distance LE `u16`, stationary energy `u8`, detection distance LE `u16`).
   - Apply `max_distance_cm` cutoff and `ignored_gates` filtering (`gate = (distance_cm / 75).min(8)`): if the reported distance falls outside `max_distance_cm` or inside an ignored gate while no valid gate is active, treat as filtered clutter instead of a room presence trigger.

---

### Part 4 — Two-Stage Person vs. Dog vs. Other Stuff Classifier (`radar.rs` + `vision.py`)
24 GHz mmWave alone cannot tell a human apart from a dog or a spinning fan, so combine **Radar (0.35 W always-on tripwire)** with **local on-device Vision (fast 1–2 s verification burst on Pi 5, zero cloud cost)**:

1. Define `TargetKind` in `homepod/src/bus.rs`:
   - `Empty`
   - `Person`
   - `Dog`
   - `Cat`
   - `Other` (moving curtains, fans, shadows, furniture)
   - `UnknownDark` (ambient light too dim for camera verification)
2. Emit `bus::Event::RadarPresence`:
   ```rust
   RadarPresence {
       present: bool,
       target: TargetKind,
       distance_cm: Option<u16>,
       moving: bool,
       stationary: bool,
       confidence: f32,
   }
   ```
3. Extend `software/vision/vision.py` with fast on-device target classification (`verify.request` flag file in `--data-dir` and CLI `--classify-target <image>`):
   - **Primary model (if present):** Check `<data_dir>/models/` for `efficientdet_lite0.tflite` (MediaPipe ObjectDetector, ~4.4 MB, COCO labels) or `yolov8n.onnx` (OpenCV DNN COCO). Run fast single-frame inference (~35–80 ms on Pi 5) and map COCO classes `person` → `"person"`, `dog` → `"dog"`, `cat` → `"cat"`, anything else (`chair`, `potted plant`, etc.) or empty scene → `"other"` with confidence (`>= 0.45`).
   - **Zero-download built-in fallback (when neither COCO model is present):** Run YuNet/Haar face detection + MediaPipe Pose/Hands + OpenCV `HOGDescriptor::getDefaultPeopleDetector()`. If a face, upper body, pose, or hand is detected → `"person"`. Otherwise check frame luminance (`ambient_lux < 8.0`) → `"unknown_dark"`, else → `"other"`.
   - Emit JSON line: `{"type":"target_class","kind":"person|dog|cat|other|unknown_dark","confidence":0.87,"lux":42.0}`.
4. Wire two-stage verification into `radar.rs` + `vision.rs`:
   - When the room goes from `Empty` → triggered (`verify_with_camera = true`), send a fast `verify.request` burst (up to ~1.5 s / a few frames) to classify what entered:
     - **`Person`**: Full wake, keep Face ID + hand gestures active, run greetings, queued notifications, Follow-Me music resume, desk break timer, and Away-Mode human alert.
     - **`Dog` / `Cat`**: **Ignore** for screen wake, Follow-Me music, desk timer, and Away security alarm (zero false dog alarms!). If `log_pet_sightings` is enabled, append a lightweight `"Dog spotted"` / `"Cat spotted"` entry (max 50 entries) shown in the Web Panel, and optionally send a Telegram pet photo if `telegram_pet_alert` is enabled.
     - **`Other`** (fans, curtains, shadows): Ignore silently and put camera back to sleep immediately.
     - **`UnknownDark`** (pitch-black bedroom): Allow soft dim clock wake and bedside sleep tracking, without firing false Away security alarms unless explicitly set.
   - Add a `HOMEPOD_FAKE_RADAR` dev env var (or test hooks) so desktop dev can simulate `person`, `dog`, `other`, distance in `cm`, and moving/stationary transitions cleanly.

---

### Part 5 — Smart Radar Features (Each Toggleable in `config.toml` & Web Control Panel)
1. **Camera Power-Saving Gate (`radar_gates_camera`):** When enabled, keep `vision.py` paused / idle (0% heavy CV CPU) whenever `TargetKind::Empty`. Spin up `vision.py` instantly when radar triggers, keep it active while `TargetKind::Person`, and sleep it again once empty (or after ignoring `Dog`/`Other`).
2. **Dark-Room Wake & Smart Desk Sleep (`wake_screen`):** Wakes the display softly in pitch darkness (`UnknownDark` or `Person`), resets the idle sleep timer continuously while a `Person` sits breathing at the desk, and turns off cleanly after `hold_away_secs` empty.
3. **Distance-Aware Screen UI (`distance_ui`):** When UART distance is available: `> 150 cm` switches the UI to clean **Glance Mode** (oversized clock, weather, album art); `< 60 cm` smoothly reveals touch buttons, quick controls, and agenda cards right before you touch the screen.
4. **Follow-Me Music Auto-Pause & Auto-Resume (`follow_me_music`):** If music is playing and the room stays empty `> follow_me_pause_secs` (default `60 s`), smoothly ramp volume down and pause; if a `Person` returns within `follow_me_resume_window_secs` (default `15 min`), fade music smoothly back in where it paused.
5. **Meeting Recorder Empty-Room Auto-Stop (`meeting_empty_stop_secs`):** If a meeting recording (`meetings.rs`) is active and the room stays empty for `180 s`, automatically stop recording, save, and start the Deepgram + `claude-sonnet-5-5` summary so no API credits are wasted on silence.
6. **Wait-Until-You're-Here Notifications (`hold_notifications_until_present`):** Hold non-urgent announcements (reminders, package deliveries, email summaries) while the room is empty, then chime softly and display/read them once a `Person` is within `150 cm`.
7. **Bedside Sleep-Sound Auto-Off & Rough Sleep Log (`sleep_tracking`):** During night hours, monitor moving vs. stationary energy: auto-fade ambient rain/brown-noise sleep sounds off after `sleep_sound_off_mins` (`25 min`) of continuous stillness, and persist bedtime / restless episode count / wake-up time in `<data_dir>/state/sleep_log.json` so Morning Briefing can report *"You slept ~7h 15m"*.
8. **Real Anti-Oversleep Bed Check (`anti_oversleep_radar`):** Integrates with `oversleep.rs`—if you're still stationary at bed distance, anti-oversleep stays armed; physically getting up and leaving the zone for `30 s` confirms you're actually out of bed.
9. **Smart Desk Break Nudger (`desk_break_mins`):** Counts continuous `Person` desk presence; after `60 min` without leaving, shows a gentle *"60 min at desk — stretch & grab water"* nudge, and auto-resets when you walk away for `>= 2 min`.
10. **Distance-Adaptive Voice Volume (`distance_volume`, default `false`):** Gently lowers TTS speech volume when you're `< 60 cm` away and restores normal volume when `> 200 cm`.
11. **Live Radar Arc & Classifier UI (Web Control Panel + Diagnostics Tab):**
    - Add a clean **Radar & Presence** card in the Web Control Panel showing: live state (`Person`, `Dog`, `Cat`, `Other`, `UnknownDark`, or `Empty`), live range arc + `cm` distance readout, moving vs. stationary status, recent sighting history, sliders for `max_distance_cm` and `ignored_gates`, and toggle switches for all features above.
    - Expose radar hardware status (GPIO `OUT` + UART live frame count + last classified `TargetKind`) in **Diagnostics** (`diag.rs`).

---

### Part 6 — Sync `software/deploy/` for Raspberry Pi 5 (4 GB)
Bring deployment scripts and config files completely in sync with all features:

1. `software/deploy/config.example.toml`:
   - Fix `listener_script = "/opt/homepod/listener/listener.py"` (currently typoed as `listen.py`).
   - Fix `[buttons]` keys to match `ButtonsConfig`: `power = 17`, `mute = 27`, `mode = 22`.
   - Fix `[power]` to match `PowerConfig`: `i2c_bus = "/dev/i2c-1"` (string, not integer `1`) and `charge_cutoff_gpio = 26`.
   - Add full `[knob]` and `[radar]` sections with documented defaults.
   - Add `DEEPGRAM_API_KEY = ""` to the commented `secrets.toml` template.
2. `software/deploy/homepod.service`:
   - Raise memory guardrails for Raspberry Pi 5 (4 GB) + OpenCV/MediaPipe/ONNX vision sidecar: `MemoryHigh=900M`, `MemoryMax=1400M`.
   - Expand `SupplementaryGroups=audio video input gpio bluetooth i2c spi dialout`.
   - Ensure `/var/lib/homepod`, `/sys/class/backlight`, and hardware device nodes (`/dev/gpiochip*`, `/dev/i2c-1`, `/dev/spidev0.0`, `/dev/ttyAMA0`, `/dev/dri/*`) are accessible to the `homepod` service user cleanly.
3. `software/deploy/install.sh` & `software/deploy/update.sh`:
   - Install `i2c-tools` and `python3-picamera2` via `apt-get`.
   - Copy `software/vision/` to `/opt/homepod/vision/` and create `/opt/homepod/vision/.venv` (`--system-site-packages` so `picamera2` works) installing `opencv-python-headless`, `mediapipe`, and `numpy`. Update `update.sh` to keep `/opt/homepod/vision/` updated too.
   - Add a best-effort optional step (or helper message) for downloading `efficientdet_lite0.tflite` into `/var/lib/homepod/models/` so Dog/Cat/Person object classification works out of the box.
   - Copy `deploy/hotspot.sh` to `/usr/local/bin/homepod-hotspot` (`chmod 0755`).
   - Add `DEEPGRAM_API_KEY = ""` to the `/etc/homepod/secrets.toml` template created by `install.sh`.
   - Update `homepod/src/services/vision.rs` to prefer `/opt/homepod/vision/.venv/bin/python` when present, falling back to `python3`.

---

### Verification
- Add comprehensive unit tests for:
  - `QuadratureDecoder` (CW, CCW, bounce rejection, invert flag)
  - LD2410C binary UART frame parser (`F4 F3 F2 F1 ... F8 F7 F6 F5`)
  - Distance & ignored-gate clutter filter
  - Two-stage `TargetKind` routing (`Person`, `Dog`, `Cat`, `Other`, `UnknownDark`, `Empty`)
  - Follow-Me music pause/resume state machine & sleep stillness detector
- Run `cargo test` in `/home/daniel/Projects/dexa_homepot/software` and confirm every test compiles and passes.
- Run `cargo check --features pi --no-default-features` to verify the Pi DRM build target compiles cleanly.
- Run `python3 -m py_compile listener/*.py vision/*.py`.
```
