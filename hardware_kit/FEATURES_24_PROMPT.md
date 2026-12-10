# Dexa Homepot — 24-Feature Build Prompt for Claude Code

Copy and paste the prompt below into **Claude Code** inside `/home/daniel/Projects/dexa_homepot/software`:

---

```markdown
Work inside `/home/daniel/Projects/dexa_homepot/software` (Rust + Slint workspace `homepot`). Build directly on the existing codebase (`bus.rs`, `services/`, `tools/`, `voice/`, `ui/`, `vision/vision.py`, `web_panel.rs`) without rewriting from scratch.

### Target Hardware & Stack
- **Board:** Raspberry Pi 5 (4 GB RAM, ARM64 Debian / Raspberry Pi OS Lite)
- **Display:** 5.0" Slim HDMI IPS Capacitive Touchscreen (800×480, 60 FPS)
- **Camera:** Sony IMX219 8 MP CSI Camera (77° lens, OpenCV + YuNet/SFace + MediaPipe Hands)
- **Audio & LEDs:** Keyestudio ReSpeaker 2-Mic Pi HAT V1.0 (WM8960 codec + 3× APA102 RGB LEDs) + PAM8610 12 V amp + Echo Dot 3rd Gen speaker
- **Battery & Power:** 3× Samsung 35E 18650 (3S 12.6 V) + IP2326 charger + INA219 I2C sensor (`/dev/i2c-1`) + D4184 charge-cutoff GPIO
- **AI & Remote Access:** Claude Sonnet 5.5 (`claude-sonnet-5-5`, text + tools + Vision), Deepgram `nova-3` / ElevenLabs, and `0.0.0.0:8080` Web Control Panel accessible over Tailscale (`http://homepot:8080`)
- **Rule:** Keep every Pi-specific hardware driver (I2C, GPIO, CSI camera, APA102 SPI LEDs, Vosk/Piper) failing gracefully on desktop dev so `cargo check`, `cargo test`, and `--simulator` always work on Linux x86_64.
- **Exclusion:** Do NOT implement Focus Mode (#10).

Implement all **24 features** below across **5 phased milestones**, verifying compilation and tests after each phase:

---

### Phase 1 — Travel, Offline & Battery Features (#1, #2, #3, #4, #5, #24)
1. **#1 Auto-Hotspot Wi-Fi Setup (Hotels & Travel):**
   - On startup, if no known Wi-Fi network connects within 20 seconds, launch a temporary `Homepot-Setup` Wi-Fi AP (`nmcli`/`hostapd` helper script) and display a scannable Wi-Fi QR code + setup instructions on the 5.0" touchscreen alongside a local captive-portal Wi-Fi selector at `192.168.4.1:8080`.
2. **#2 Offline Travel Music Cache:**
   - Add a `music/cache` manager and Web Panel endpoint (`POST /api/music/cache`, `GET /api/music/cache`) allowing one-click download/sync of favorite tracks and playlists to `<data_dir>/music_cache/` on the MicroSD card so music, alarms, clock, and hand gestures work 100% offline.
3. **#3 Auto Timezone & Weather by Location:**
   - When internet comes up on a new network, resolve approximate location via IP geolocation (`ip-api` / `ipinfo`) when `auto_location` is enabled in settings, updating local timezone and Open-Meteo weather coordinates automatically while keeping manual city override intact.
4. **#4 Travel White Noise & Sunrise Wake-Up:**
   - Expose procedural rain, brown noise, white noise, ocean waves, and forest loops in both the touchscreen quick panel and Web Panel (`POST /api/sleep-sound`), paired with gradual sunrise screen glow leading up to alarms.
5. **#5 Live Battery & Power Analytics:**
   - From the `INA219` telemetry service, compute real-time power draw (`W`), smoothed time-remaining estimate (`hh:mm`), and charge cycle count; persist rolling 24-hour samples to `<data_dir>/state/power_history.json` and render a clean 24 h power/battery chart in `http://homepot:8080` plus a compact watt/runtime readout on the 5" screen.
24. **#24 Offline Emergency Voice Pack (Pi 5 Only):**
   - Add an offline fallback voice engine (`Vosk` small model + `Piper` TTS sidecar/CLI) that engages automatically whenever `Event::Offline(true)` is active, supporting local timers, alarms, volume, clock/date, and cached offline music playback with zero internet.

---

### Phase 2 — 5.0" Touchscreen Visuals & Interactive Cards (#6, #7, #8, #9)
6. **#6 Live Audio Visualizer / Retro VU Meter:**
   - Stream low-overhead FFT / RMS band levels from playback into the Slint UI (`Event::AudioSpectrum([f32; 16])`) and add switchable 60 FPS visualizer styles on the Now Playing screen: **Frequency Bars**, **Smooth Waveform**, and **Retro Analog VU Meter**.
7. **#7 Multiple Clock Faces & Themes:**
   - Build 5 selectable clock faces in Slint (`ui/clock.slint`) selectable from both the Web Panel and on-device `SettingsView`:
     - **Modern Bold** (default)
     - **Retro Split-Flip Clock**
     - **Minimal Analog**
     - **Weather-First**
     - **Neon Accent**
8. **#8 Digital Photo Frame Slideshow:**
   - Add `<data_dir>/photos_frame/` storage plus Web Panel upload/delete endpoints (`GET/POST/DELETE /api/frame/photos`). When idle slideshow mode is enabled, gently cross-fade through photos on the 5" screen with a clean corner clock & weather badge.
9. **#9 Swipeable Home Cards (Left / Right):**
   - Support horizontal swipe gestures on the 5.0" touchscreen to cycle cleanly between 5 home cards: **Clock**, **Now Playing**, **Today's Calendar & Tasks**, **5-Day Weather Forecast**, and **Battery & System Stats**.

---

### Phase 3 — Camera & Claude Sonnet 5.5 Vision Features (#11, #12, #13, #14, #15)
11. **#11 Receipt / Document / Note Scanner:**
    - Add a `Scan Document` action (voice command or button on the `#6` Peace Sign photo preview overlay) that sends a high-res snapshot to Claude Sonnet 5.5 Vision (`ask_vision`), extracts clean structured text/totals into `<data_dir>/scans/`, and optionally forwards the summary + image to Telegram.
12. **#12 Smart Mirror & Desk Timelapse Mode:**
    - Add a **Smart Mirror** live camera fullscreen view (`GET /api/camera/stream` MJPEG + on-device mirror toggle) and an interval **Timelapse Recorder** (`POST /api/timelapse/start|stop`, configurable interval, frames saved to `<data_dir>/timelapse/` with MP4/GIF export in the Web Panel).
13. **#13 Silent Desk Health Coach (Optional Toggle):**
    - Track continuous user presence via `vision.py`; when enabled in settings, quietly show a gentle posture / stretch / water break banner on the 5" screen after 45+ minutes of continuous sitting without interrupting audio.
14. **#14 Quick Finger-Count Timer:**
    - In `vision.py` (using MediaPipe Hands), recognize 1 to 5 raised fingers held steady for ~1 second right after wake word / screen wake, and map directly to starting a 1–5 minute countdown timer with a toast + spoken confirmation.
15. **#15 First-Sight Morning Briefing:**
    - Track the first recognized Face ID event each calendar day within a configurable morning window (default `07:00–11:00`, persisted in `state/briefing.toml`) and automatically trigger a concise <25 s spoken morning briefing (weather, today's first calendar event, and top tasks).

---

### Phase 4 — Voice, Assistant & Phone/Tailscale Features (#16, #17, #18, #19, #20)
16. **#16 Remote Voice Intercom via Tailscale:**
    - Add a **Voice Intercom** card in `http://homepot:8080` (`POST /api/intercom` accepting `{ text }` or raw audio upload) so you can make Homepot speak announcements out loud in your cloned voice from your phone anywhere over Tailscale.
17. **#17 Interactive EN / DE / CS Language Tutor Mode:**
    - Add a voice-triggered and UI-selectable **Language Tutor Mode** (English / German / Czech) that holds a natural spoken back-and-forth practice dialogue while displaying your spoken phrase, gentle grammar/vocab corrections, and translation live in the Slint `CaptionsCard`.
18. **#18 Brainstorm / Dictation Notepad Mode:**
    - Add a **Dictation Mode** (*"take a voice note / brainstorm mode"*) that keeps capturing speech chunks until you say *"finish note"* or tap **Save**, streaming live text onto the 5" screen and saving clean timestamped markdown notes to `<data_dir>/notes/` (viewable/editable in the Web Panel and optionally sent to Telegram).
19. **#19 Custom One-Phrase Routines / Macros:**
    - Add `routines.toml` + a Routine Builder in `http://homepot:8080` (`GET/POST/DELETE /api/routines`) mapping custom spoken trigger phrases (e.g., `"goodnight"`, `"desk mode"`) to an ordered list of internal actions (Night Mode, brightness, volume, sleep sound, playlist, alarm, spoken reply), intercepted in `fast_path.rs` before hitting Claude.
20. **#20 Smart Room Sound Alerts in Away Mode:**
    - Extend `sound_guard.rs` + `vision.rs` so when **Away Mode** is armed, sustained smoke-alarm beeps, knocking, glass-break spikes, or loud noises emit an alert, snap a camera frame, and send a notification + snapshot to your Telegram / Web Panel alert log.

---

### Phase 5 — Hardware Polish, Fun & Diagnostics (#21, #22, #23, #25)
21. **#21 Custom RGB LED Animations (ReSpeaker HAT's 3× APA102 LEDs):**
    - Add `homepot/src/services/leds.rs` driving the ReSpeaker 2-Mic HAT's 3× APA102 RGB LEDs over SPI (`/dev/spidev0.0`, no-op fallback on desktop) with smooth animations and customizable colors in `http://homepot:8080`: Listening, Thinking, Speaking, Muted (solid red), Low Battery (slow red pulse), and subtle music beat reactive glow.
22. **#22 Anti-Oversleep Alarm Mode:**
    - Add a per-alarm / global **Anti-Oversleep** setting: when active, the alarm dismissal screen requires **either** Face ID verifying your face awake in front of the camera for 2 seconds **or** solving a quick spoken/on-screen math problem before silencing.
23. **#23 Phone Remote DJ & Queue Manager:**
    - Add a **Remote DJ** tab in `http://homepot:8080` (`GET /api/music/state`, `POST /api/music/search`, `POST /api/music/play`, `POST /api/music/queue/reorder`, `POST /api/music/seek`, `POST /api/music/control`) so you can search tracks, reorder the queue, scrub, and control volume from your phone over Tailscale.
25. **#25 One-Click Hardware Diagnostics Page:**
    - Add a **Diagnostics** tab in `http://homepot:8080` (`GET /api/diag/status`, `POST /api/diag/speaker-sweep`, `POST /api/diag/led-test`, `POST /api/diag/touch-test`) to test left/right/sweep speaker audio, live mic dB level, camera FPS & frame test, touchscreen tap calibration overlay, `INA219` bus voltage/current, GPIO button press monitor, and Pi 5 CPU temperature/throttling status during assembly.

---

### Verification After Each Phase
1. Run `cargo check` and `cargo test` inside `/home/daniel/Projects/dexa_homepot/software`.
2. Run `python3 -m py_compile vision/vision.py` (and any new Python helper scripts).
3. Launch `homepot` (or `cargo run -- --simulator`) and verify `http://localhost:8080` + all Slint UI cards/overlays render cleanly at `800×480` (and `480×320`) with zero panics or layout clipping.
```
