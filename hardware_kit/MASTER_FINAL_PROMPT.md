# Claude Code Master Prompt — Dexa HomePod Complete Build (Hardware, Features, Matrix/`ntfy`, MangoWC Desktop Mode, Linux Companion App & CAD v2)

Copy and paste the single prompt below directly into **Claude Code** inside `/home/daniel/Projects/dexa_homepot`.
*(Note: Before running, add any extra self-hosted servers you want monitored into `[watchdog] servers = [...]` or ask Claude Code right after.)*

---

```text
Work in `/home/daniel/Projects/dexa_homepot` across `software/`, `software/pc_companion/`, `software/deploy/`, and `cad2/`.

First, ensure `cargo test` in `/home/daniel/Projects/dexa_homepot/software` passes with zero errors (complete any unfinished `bus::Event` match arms in `homepot/src/ui/mod.rs` if `PackagesUpdated`, `TravelUpdated`, or `StudyCard` remain from the previous prompt). Keep all Pi-specific hardware drivers cleanly behind safe runtime checks so desktop development compiles, tests, and runs smoothly without hardware attached.

Branding & Target Hardware:
- Product name in UI & voice: **Dexa HomePod**, wake word **`Dexa`** (preserve internal `homepot` paths, binary name, and systemd unit compatibility so nothing breaks).
- Target board: **Raspberry Pi 5 (4 GB)** + **Pimoroni NVMe Base (`PIM699`)** + **512 GB M.2 2280 NVMe SSD** + **Official Pi 5 Active Cooler** + **40-pin 12 mm GPIO stacking header** + **Pi 5 RTC battery**.
- Display: **Official 7-inch Raspberry Pi Touch Display 2** (`720×1280` native portrait rotated `90°` to **`1280×720`** landscape, 60 Hz, 500 nits, 5-finger capacitive touch, DSI ribbon, `/sys/class/backlight` dimming).
- Audio & Camera: **ReSpeaker 2-Mic HAT (WM8960 + 3× APA102 SPI LEDs)**, **PAM8610 amp + Echo Dot 3 speaker**, **Sony IMX219 8 MP CSI camera**.
- Controls & Sensors: **4× side buttons** (`POWER=17`, `MUTE=27`, `MODE=22`, `AUX_MODE=6`), **`EC11` rotary encoder** (`CLK=23`, `DT=24`, `SW=25`), **`HLK-LD2410C` 24 GHz mmWave radar** (`OUT=16`, UART `/dev/ttyAMA0` @ `256000`), **`INA219` I2C battery monitor** (`0x40`, 3×18650 33 Wh pack), **`D4184` charge cutoff MOSFET** (`GPIO 26`).
- Exterior Ports: **All 4× USB-A** + **Gigabit Ethernet (`eth0`)** flush on left wall, **USB-C Gadget** (`dwc2` + `CDC-NCM`) + **2nd Micro-HDMI** (external monitor output) on exterior pigtails, **12 V DC jack**, plus `IP2326` travel USB-C port on Block B.
- Always use **`claude-sonnet-5-5`** as the cloud Claude model.

Implement the following **seven phases** completely, cleanly, and thoroughly:

---

## Phase 1 — Pi 5 Hardware Layer, Multi-Mode Knob, Radar + Person/Dog/Object Classifier & Power Guards

1. **Linux GPIO cdev (`gpiochip`) Migration (`homepot/src/gpio.rs`):**
   - Replace legacy `/sys/class/gpio` in `buttons.rs` and `services/power.rs` with Linux GPIO character-device v2 (`/dev/gpiochip*`, preferring `pinctrl-rp1`, fallback `/dev/gpiochip4`, then `/dev/gpiochip0`; safe no-op on desktop dev).
   - Support internal pull-up / pull-down inputs, rising/falling/both edge events, polling reads, and output lines.
   - Add 4th side button `aux_mode = 6` to `ButtonsConfig` (`power = 17`, `mute = 27`, `mode = 22`, `aux_mode = 6`).

2. **Multi-Mode `EC11` Rotary Knob (`homepot/src/knob.rs`):**
   - Config `[knob]` (`enabled = true`, `clk_gpio = 23`, `dt_gpio = 24`, `sw_gpio = 25`, `step_pct = 4`, `invert = false`, `long_press_ms = 700`).
   - Implement a pure-Rust `QuadratureDecoder` state machine with bounce rejection.
   - Pressing `AUX_MODE` (`GPIO 6`) cycles knob modes (with a brief HUD pill on screen):
     1. **Volume** (`±step_pct`, clamped `0..=100`, crisp Volume HUD overlay)
     2. **Scroll** (scrolls Cheat Sheets, Meeting Summaries, Notifications, Wiki pages, or PDF/EPUB views without touching the glass)
     3. **Timeline Scrub (`±5 s`)** (for Movies/Series, podcasts, or meeting playback)
     4. **Timer Dial** (adjusts active timer minutes)
     5. **PC Wheel** (forwards scroll/volume over USB-C link to Linux PC)
   - Click switch `SW` (`GPIO 25`):
     - During active meeting recording → drops a **`★ Important Moment`** timestamp bookmark (`meetings.rs`) that `claude-sonnet-5-5` puts at the top of the summary!
     - Otherwise: short press = dismiss ringing alarm/timer or Toggle Play/Pause; double press (350 ms) = Next Track; long press (`>= 700 ms`) = Toggle Mic Mute.

3. **`HLK-LD2410C` Radar + Two-Stage Person vs. Dog vs. Other Stuff Classifier (`services/radar.rs` + `vision/vision.py`):**
   - Config `[radar]` (`enabled = true`, `out_gpio = 16`, `uart_device = "/dev/ttyAMA0"`, `uart_baud = 256000`, `max_distance_cm = 300`, `ignored_gates = []`, `hold_away_secs = 45`, `verify_with_camera = true`, plus individual feature toggles below).
   - Parse `OUT` (`>= 1.2 s` spike debounce, `hold_away_secs` away hysteresis) and optional binary UART frames (`F4 F3 F2 F1 ... F8 F7 F6 F5`, data type `0x02`: moving distance cm + energy, stationary distance cm + energy, target state), filtering out distances `> max_distance_cm` or inside `ignored_gates`.
   - Define `TargetKind` (`Empty`, `Person`, `Dog`, `Cat`, `Other`, `UnknownDark`) and emit `bus::Event::RadarPresence { present, target, distance_cm, moving, stationary, confidence }`.
   - In `vision/vision.py`, add fast on-device classification (`verify.request` & `--classify-target`):
     - If `<data_dir>/models/efficientdet_lite0.tflite` or `yolov8n.onnx` exists, run single-frame detection classifying `person`, `dog`, `cat`, or `other` (`>= 0.45`).
     - Zero-download fallback: YuNet/Haar face + MediaPipe Pose/Hands + OpenCV HOG people detector → `"person"`; if `ambient_lux < 8.0` → `"unknown_dark"`; else `"other"`.
   - **Smart Routing & Toggleable Radar Automations:**
     - `Person` → full wake, Face ID & gestures, greetings, Follow-Me music resume, queued notifications, desk timer, Away security alert.
     - `Dog` / `Cat` → **ignored** for screen wake, music, desk timer, and Away alarms (logs optional timestamped pet sightings in Web Panel, max 50).
     - `Other` (fans, curtains, shadows) → silently ignored; returns camera to sleep.
     - `UnknownDark` → soft night clock wake & bedside sleep tracking without false Away alarms.
     - Automations (all toggleable): **Camera Power-Saving Gate** (0% heavy CV CPU when empty), **Dark-Room Wake & Smart Desk Sleep**, **Distance-Aware UI** (`> 150 cm` Glance Mode vs. `< 60 cm` touch controls), **Follow-Me Music Auto-Pause/Resume**, **Meeting Recorder Empty-Room Auto-Stop** (`180 s` empty stops & summarizes cleanly), **Wait-Until-You're-Here Notifications** (hold non-urgent alerts until `< 150 cm`), **Bedside Sleep-Sound Auto-Off & Rough Sleep Log** (stop rain/brown noise after `25 min` stillness, log into `sleep_log.json` for Morning Briefing), **Real Anti-Oversleep Bed Check**, **Smart Desk Break Nudger** (`60 min`), optional **Distance-Adaptive Voice Volume**, and **Live Radar Arc UI** in Web Panel & Diagnostics.

4. **Thermal, USB Power-Bank & UPS Guards:**
   - **Silent-Mic Fan Pause:** Drop Pi 5 Active Cooler PWM (`/sys/class/hwmon/*/pwm*`) to `0` while listening, on Matrix voice calls, or recording a meeting (as long as CPU `< 75°C`), then restore normal thermal curve.
   - **USB Power-Bank 20% Safety Cutoff (`uhubctl`):** Allow USB-A ports to charge iPhone/AirPods freely, but automatically cut USB port power (or warn) if battery drops to `20%` while unplugged (`--usb-eject` & per-port tools stay unaffected when plugged in).
   - **1-Tap Travel / Flight Battery Saver:** Disables camera, radar, hotspot, LEDs, dims screen, caps CPU to stretch the 33 Wh pack for long travel.
   - **Automatic Power-Outage Mini-UPS Alert:** Power-path bypass keeps Pi 5 running seamlessly on 12 V wall unplug; if unplugged unexpectedly (or configurable alert mode), fires an urgent `ntfy` + Matrix alert.
   - **`POWER` Button (`GPIO 17`) Sleep & `3 → 2 → 1 → 0` Shutdown:** Single click puts HomePod to **Sleep** (screen off / low-power standby; `POWER` or EC11 knob click wakes it at `60 Hz`); holding `POWER` displays an on-screen **`3 → 2 → 1 → 0`** countdown overlay—releasing early cancels cleanly, hitting **`0`** triggers a **complete clean shutdown of everything** (`sync` + `systemctl poweroff` with `POWER_OFF_ON_HALT=1`, protecting the 512 GB NVMe).

---

## Phase 2 — 7" Multi-Slide UI (`1280×720`) & All Selected Device Features

1. **7" Responsive Slint UI (`1280×720`) & Multi-Slide Carousel:**
   - Adapt Slint layout cleanly for `1280×720` (re-export / scale 1280×720 wallpaper assets if needed).
   - Build a smooth swipeable multi-slide top-level carousel:
     1. **Home Clock Slide:** Time, date, compact status, active playback bar, ambient glance info.
     2. **PC Temps & Long-Job Slide:** No big clock — live Linux PC CPU/GPU temps, RAM/load, active command/build completion banners via `dexa_link` / USB-C.
     3. **Notifications Slide:** Unified feed of reminders, server alerts, package/price alerts, Matrix messages, and missed calls.
     4. **Apple-Style Dynamic Weather Slide:** Full-bleed live animated background matching current Open-Meteo conditions (bright sun rays, falling rain streaks, drifting clouds, snow, fog, clear starry night) + hourly & 5-day strip.
     5. **Bedside Cheat-Sheet Slide:** View pinned cheat-sheet images & Markdown guides (GPIO pinouts, keybinds, study notes) with pinch/zoom & EC11 knob scrolling.
     6. **Stream Deck / PC Macro Slide:** Custom configurable grid controlling your Linux PC over USB-C/LAN — **must include One-Tap Screenshot → QR/Clipboard button** + **Wake-on-LAN PC Boot button** (`#22`), **Restart PC**, audio switch, lock PC, plus user-editable macro tiles.
     7. **Currency & Stock Watchlist:** On-tap card/slide with FX rates (`EUR/USD`, `EUR/CZK`, etc.) and live stocks (defaults: **`NVDA`**, **`AAPL`**, **`GOOGL`**, plus top tech picks like `MSFT`, `AMZN`, `BTC-USD`, plus a clean **Anthropic** private-company status/news card noting it has no public ticker yet), plus a **built-in mini on-screen keyboard** to type/add/remove any ticker!

2. **Core Intelligence & Daily Features:**
   - **2FA / Login Code Catcher (IMAP):** Polls/watches inbox for 6-digit verification codes; flashes huge on screen for **`60 s`**; **every tap on the banner adds `+30 s`** to the remaining countdown; auto-clears cleanly when expired.
   - **Clipboard & QR Drop + Visual Clipboard History (Last 20 Copies):** Receive links/text from PC/Web → show huge scannable QR code on screen or browse last 20 synced PC clipboard entries to copy/send back.
   - **Voice Note → Real PC Markdown Inbox + Dead-Air Trimmer:** *"Dexa, idea: ..."* automatically strips dead silence from WAVs and appends clean Markdown notes straight to a synced folder on Daniel's Linux PC.
   - **Price Drop & Back-in-Stock Watcher:** Add product URLs + target price in Web Panel; daily background check alerts via screen + `ntfy` + Matrix.
   - **Camera Receipt & Warranty Vault:** Hold receipt/serial to camera → `claude-sonnet-5-5` extracts store, item, price, date, warranty length, saves image on NVMe, alerts 14 days before expiry.
   - **Guest Wi-Fi QR Screen:** One tap / voice command shows giant scannable Wi-Fi QR + password.
   - **Birthday & Family/Friends Nudger:** Alerts at exact milestones: **1 month → 2 weeks → 1 week → 3 days → 2 days → 1 day** before each birthday, plus optional check-in nudges.
   - **"In a Call" Red Status Sign:** Detects active PC call/mic or manual toggle → switches HomePod screen & LEDs to a clean red **`ON A CALL`** banner and holds chimes. **Important rules:** saying *"Dexa, play music..."* still manually overrides and plays music, AND the call screen shows a prominent **"Record in Meeting"** button to launch a meeting recording cleanly right from the screen!
   - **"Remember Where I Put It" Visual Memory:** Voice + optional photo snapshot saved & searchable by voice later.
   - **Instant Unit / Timezone / Math Card**, **Sunrise Wake-Up Screen + 90 s Gentle Alarm Volume Ramp**, **Softer Night-Time Voice Replies** (softens TTS cadence/gain softly at night with NO hard speaker volume cap).
   - **60-Second Personalized News Digest:** Pre-configured topics: **AI**, **Computer Science**, **Engineering**, **Spain local news**, **EU news** — summarized cleanly by `claude-sonnet-5-5`.
   - **Self-Hosted Server & Wi-Fi Watchdog:** `[watchdog]` config with configurable `servers` list (include `cal.geonix.site` + internet/gateway + placeholder entries ready for Daniel's servers) checking HTTP/TCP/TLS/Ping with instant `ntfy` + Matrix alerts when down or recovered.
   - **Music, Voice & Offline Local AI (`2B` / `3B` Selector):**
     - **Music sync & downloads (`512 GB NVMe`):** Automatically cache/download every played song onto the NVMe, let user manually pick tracks/playlists for offline download, AND support syncing all songs from a configured personal music server (`config.toml`).
     - **Smart Alarm Song Randomizer** (fresh track each morning), **Dual-Audio Split Routing** (Bluetooth headphones music while speaker keeps alarms audible), **Pitch-Preserved Speed Control (`0.75× – 2.0×`)** via knob/UI, **Multi-Language Meeting Summary Output (`EN / DE / CS / ES`)**.
     - **Offline Local AI Selector (`llama.cpp`):** In Settings & Web Panel, select **`2B Fast`** (`Gemma-2-2B` / `Qwen2.5-1.5B` `Q4_K_M`), **`3B Smarter`** (`Qwen2.5-3B` / `Llama-3.2-3B` `Q4_K_M`), or **`Off`**; shows exact GB needed before downloading to NVMe, serves offline voice/text fallback when offline, and auto-unloads after `5 min` idle (0 MB RAM when idle).
     - **Voice "Look at My PC Screen" Debugger:** Say *"Look at my PC screen"* → Linux companion app sends active window screenshot over USB-C → `claude-sonnet-5-5` explains fix aloud.
     - **Face ID / 4-Digit PIN Privacy Lock Screen** (protects meetings, receipts, emails, Desktop Mode, SSH tunnels, and PC macros when guests are around).

3. **Tools Tab Modules (Complete Set):**
   - **Built-In Terminal Tool:** Interactive touch + USB-keyboard terminal directly inside Tools tab.
   - **One-Tap SSH Tunnel & Port-Forward Launcher:** View, add/edit in-UI, start/stop saved SSH tunnels & port-forwards.
   - **On-Demand QR / Barcode Scanner:** Camera stays off until you tap **QR / Barcode** in Tools → scans once and opens a smart action menu (**Open as Recipe**, **Open on PC**, **Add to Package Tracker**, **Copy Text / Open URL**).
   - **Offline `Movies/` & `Series/` Cinema Player:** Works **without entering Desktop Mode**; reads cleanly organized `<nvme>/Movies/` and `<nvme>/Series/` folders via `mpv`/hardware decode, remembers timestamps, supports next-episode button & external HDMI remote control.
   - **On-Demand Offline Wiki Packs:** Browse curated packs (Rust docs, Python docs, Linux Manpages, Arch Wiki, Simple English Wikipedia); if not downloaded, displays **exact required storage size (MB/GB)** with a Download button; once downloaded, browse directly OR query **by voice**!
   - **Special-Character & Diacritics Keyboard Page:** Dedicated tool/page for `€`, `°`, `→`, math symbols, and German/Czech letters (`ä, ö, ü, ß, č, ř, š, ž`).
   - **Safe Eject USB Drive (Selectable Picker):** Lists each mounted USB drive (`sda1`, `sdb1`, label + size) so you tap *which specific drive* to unmount safely (never forces ejecting everything at once).
   - **Basement Hotspot Dashboard + 1-Button OFF**
   - **Network & Cable Tester:** Shows Ethernet link speed (`100M` / `1000M`), IP/Gateway, real speedtest, and LAN device scanner.
   - **Room Noise / Decibel Meter:** Live calibrated dB meter using ReSpeaker mics.
   - **Per-App PipeWire Mixer Sliders & Monitor DDC Brightness / Night-Light (`gammastep`) Controls** (controls both external HDMI monitor when plugged in AND Daniel's main Linux PC monitors via `pc_companion` + `ddcutil`).

4. **School & Learning Suite (Features 1 – 19, Accessible via Study / Tools Tab & Voice):**
   1. **Teach-It-Back ("Feynman Mode") Voice Checker:** Listens to Daniel explain a topic aloud, spots conceptual gaps or wrong assumptions, and asks 2 targeted follow-ups until mastered.
   2. **Homework Mistake Journal (Auto-Error Bank):** Snap a photo of any missed test/worksheet problem → extracts mistake category (*sign flip*, *chain rule*, etc.) and re-quizzes similar problems before exams.
   3. **Mock Exam Generator:** Camera photo of textbook chapter or syllabus → `claude-sonnet-5-5` builds a timed easy-to-hard mini-exam on the 7" screen with instant grading & explanations.
   4. **Socratic "Hints-Only" Homework Mode:** Camera photo of stuck math/physics/CS work → gives ONLY the next small nudge so Daniel solves it himself without spoiling the full solution.
   5. **Oral Exam Simulator:** Timed voice Q&A across Languages (`EN/DE/CS/ES`), History, Biology, Physics, and CS with teacher-style follow-ups and clarity/depth scoring.
   6. **Smart Exam Study Planner:** Splits upcoming exam dates & chapters into 20-min daily CalDAV review blocks.
   7. **Pre-Sleep 3-Minute Memory Recap:** Calm bedside voice review of the 5 key facts or formulas learned or missed earlier that day.
   8. **Handwritten Notebook & Whiteboard → Clean Markdown + LaTeX:** Camera capture cleaned & converted into structured Markdown + LaTeX synced directly to Daniel's Linux PC via `pc_companion`.
   9. **Textbook Diagram & Circuit Step-Through (Camera):** Hold a circuit schematic, physics free-body diagram, or biology chart up to the lens → step-by-step spoken walkthrough.
   10. **Phone-Free Reading Companion:** Voice or quick camera-paragraph explanation while reading a book/textbook without touching a phone.
   11. **Lecture Recorder → Structured Cornell Study Notes (Zero Audio Kept, Muffled-Mic Cleanup & Swear Filter):**
       - **Capture paths:** (a) iPhone Voice Memo audio + whiteboard photos dropped into private Matrix chat tagged `#lecture <Subject>`; (b) live HomePod lecture recording (`0 RPM` silent fan, EC11 knob click = `★ Key Point` bookmark, tap to attach slide photo); (c) YouTube/PC lecture audio via `pc_companion`.
       - **Muffled-Mic DSP Pre-Processing (`ffmpeg`, tuned for recording inside a pencil case, bag, or under-desk cubby):** Before sending audio to Deepgram `nova-3`, automatically run a speech-clarity pipeline: `highpass=f=100` (strips fabric thumps/desk knocks/rumble) → presence EQ boost (`+5 dB` around `2.5–4.5 kHz` to recover muffled consonants) → `afftdn` noise reduction → `dynaudnorm` loudness normalization so quiet distant speech transcribes crisply.
       - **Strict Zero-Audio Retention:** Immediately and permanently delete the raw audio file and temporary DSP chunks the instant transcription + Cornell note generation succeeds — keep ONLY the structured Markdown/JSON notes (never retain raw lecture audio on disk).
       - **Two-Layer Profanity & Chatter Filter:** Enable Deepgram `profanity_filter=true` AND instruct `claude-sonnet-5-5` to strictly strip all swear words, slang profanity, jokes, and off-topic student chatter across `EN/ES/DE/CS`, outputting clean academic Cornell notes only (`Study/<Subject>/YYYY-MM-DD_<topic>.md`: `★ Highlighted Moments`, Cues & Exam Questions, Structured Notes + LaTeX Formulas, 3-Line Summary feeding Pre-Sleep Recap #7, and Homework/Dates with 1-tap CalDAV add).
       - **1-Tap Study Chain:** Action buttons at the bottom of every lecture note on the 7" screen: **`Make Flashcards`**, **`Quiz Me`** (Oral Exam #5), and **`Pin Formulas`** (to Bedside Cheat-Sheet slide); auto-syncs `.md` to Daniel's Linux PC.
   12. **Essay & Lab Report Voice Outliner + Devil's Advocate:** Turns spoken thesis/lab conclusions into a clean structured outline and challenges weak spots.
   13. **Citation & BibTeX Formatter:** Scan a book ISBN/barcode or speak a title → generates APA/IEEE/BibTeX citation directly into PC clipboard.
   14. **Radar-Verified Subject Balance Tracker:** Tracks real study minutes per subject (`Math`, `Physics`, `CS`, `Languages`), auto-pausing when radar detects leaving the desk.
   15. **Rapid-Fire Formula & Unit Drill:** 2-minute STEM formula & SI-unit quizzes playable via voice or EC11 knob.
   16. **Offline STEM Reference Sheet (Tools Tab):** Offline touch-friendly Periodic Table, physical constants (`c`, `G`, `h`, `k_B`), trig identities, and calculus tables.
   17. **CS Algorithm & Complexity Whiteboard Drills:** Shows coding/algorithm problems on the 7" screen; talk through approach, edge cases, and Big-O complexity aloud before coding in Neovim.
   18. **Automatic "Words I Looked Up" Vocab Deck:** Automatically saves `EN/DE/CS/ES` words asked by voice and rotates 3 saved words into quick quizzes.
   19. **Knob-Controlled Speed-Reading & Comprehension Trainer:** Phrase-by-phrase reader on the 7" screen (`200–600 WPM` adjusted via EC11 knob) followed by 2 comprehension check questions.

---

## Phase 3 — Matrix + `ntfy` iPhone Bridge, Silent Voice Calls & Networking (`eth0` + USB-C Gadget)

1. **Matrix Bot & Silent VoIP Call Integration (`services/matrix.rs`):**
   - Connect cleanly using configured Matrix homeserver, user ID, and access token (`secrets.toml`).
   - **Silent Phone Call to Dexa:** When Daniel calls Dexa over Matrix VoIP from his iPhone:
     - Route incoming phone voice → STT → `claude-sonnet-5-5` → ElevenLabs TTS **strictly back into the Matrix call audio stream**.
     - **Strictly mute HomePod's physical speaker (`PAM8610`/WM8960 output)** for the entire call so nobody in the room hears Dexa speak!
   - **Silent Room Listen-In Mode:** During a call, speaking a configurable secret/stop passphrase (default e.g. `"listen mode"`, configurable in `config.toml`) puts Dexa into silent listen-in (ignores all speech except repeating that exact same passphrase, which cleanly ends listen-in mode).
   - **Password-Protected Matrix Slash Commands:** `/pc-on` (Wake-on-LAN), `/pc-restart` (clean reboot via `pc_companion`), `/status`, `/temps`, `/hotspot`, `/backup`. Every sensitive command MUST require the password (verified via Argon2/SHA-256 hash configured later by user, or short authenticated session window); reject & log invalid attempts.
   - **Send-to-Desktop Later Queue:** Matrix links/messages tagged `#later` or `#desktop` queue cleanly for Desktop Mode.

2. **`ntfy` Push Client (`services/ntfy.rs`):**
   - Real push notifications for power outage, server watchdog down/up, price drops, <15% low battery, urgent reminders, and "Find My Phone" / ring alerts.

3. **Gigabit Ethernet, Basement Wi-Fi Hotspot, Ad-Blocker & USB-C Pass-Through (`services/netsetup.rs` & `deploy/hotspot.sh`):**
   - Automatic seamless **Ethernet ↔ Wi-Fi** failover.
   - **Basement Wi-Fi Hotspot:** Plug Ethernet into left-wall `eth0` → tap ON → creates WPA2/WPA3 Wi-Fi AP on `wlan0` sharing `eth0` with QR code + live clients + 1-button OFF.
   - **Automatic DNS Ad-Blocker (`dnsmasq` / adlist blocklist):** Filters ads/trackers automatically across **BOTH** the Basement Wi-Fi Hotspot **AND** Ethernet→USB-C Internet Pass-Through into Daniel's Linux PC!
   - **One-Tap Tailscale Exit-Node** toggle for hotspot traffic.
   - **USB-C Gadget Mode (`dwc2` + `CDC-NCM` `10.55.0.1/24` + optional USB HID):** Zero-latency `< 0.5 ms` wired PC link + **automatic Git project sync** when connected to Linux PC + direct PC-to-HomePod Ethernet rescue / Samba/SFTP drop into `Movies/` and `Series/`.

---

## Phase 4 — Ultra-Low-RAM Desktop Mode (`MangoWC` Matched to Daniel's Exact Hyprland Config) + Moonlight + 7" ThinkPad Aux Screen

1. **One-Tap Desktop Mode & `homepod-start` CLI:**
   - Tapping **Desktop Mode → Confirm** cleanly runs `systemctl stop homepot` (freeing all ~4 GB RAM) and starts **`MangoWC`** on DRM/Wayland.
   - Install **`/usr/local/bin/homepod-start`**: cleanly exits MangoWC / kills desktop apps and runs `sudo systemctl start homepot`. **No GUI button to return** — purely triggered from any terminal, SSH, or script via `homepod-start`.
   - Optimize for minimum RAM on Pi 5 (4 GB): configure **`4 GB zram`** + **`log2ram`**, lightweight **`foot`** terminal, **`Neovim`**, **`mpv`** (hardware video decode), **`fuzzel`**, **`cliphist`**, **`agy` CLI** (ARM64 installer helper `curl -fsSL https://antigravity.google/cli/install.sh | bash`), **`claude` CLI**, and **`moonlight-qt`** (One-Tap **Game Stream Mode**: sends Wake-on-LAN to PC, waits for Sunshine port, launches Moonlight 1080p60).

2. **Exact `MangoWC` Config Translation (`PineCabin` from Daniel's `~/.config/hypr/hyprland.lua` & `extras.lua`):**
   Generate `software/deploy/desktop/mango.conf` (and `autostart.sh`) translating Daniel's exact Hyprland configuration into MangoWC (`wlroots`/`scenefx`) with matching visuals, timing, and keybinds:
   - **Visuals & Layout:** `gaps_in = 4`, `gaps_out = 8`, `border_size = 2`, `rounding = 0`, active border `#7f9a6e` (PineCabin pine), inactive border `#2b352c` (PineCabin surface), shadow (`range 12`, `0x66000000`), subtle blur on bars/launchers/notifications, `dwindle`/scroller master behavior (`preserve_split`).
   - **Animations:** Cubic-bezier **`easeOutQuint (0.23, 1.0, 0.32, 1.0)`**, fast ~150–250 ms speeds: `windowsIn` popin 90% (250 ms), `windowsOut` popin 90% (150 ms), `windowsMove` (250 ms), `workspaces` slidefade 15% (250 ms), `layers` fade (150–250 ms).
   - **Input:** `kb_layout = us`, `follow_mouse = 1`, `natural_scroll = false`, 3-finger horizontal touchpad swipe switches workspaces.
   - **Exact Keybinds (`SUPER` mainMod):**
     - `Super + T` → `foot` (lightweight terminal)
     - `Super + W` → lightweight browser
     - `Super + Q` → kill/close window
     - `Super + E` → file manager
     - `Super + Space` / `Super + R` → app launcher (`fuzzel` / `rofi`)
     - `Super + F` → fullscreen toggle
     - `Super + H` → floating toggle
     - `Super + J` → toggle split direction
     - `Super + V` → `cliphist` clipboard picker
     - `Super + M` → power menu
     - `Super + L` → screen lock (`swaylock`)
     - `Super + Left/Right/Up/Down` → move focus
     - `Super + Alt + Left/Right/Up/Down` → resize window (`±40 px`)
     - `Super + 1..0` / `Super + Shift + 1..0` → switch / move window to workspace 1..10
     - `Super + Mouse Scroll Down/Up` → next / prev workspace
     - `Super + LMB / RMB` → drag move / drag resize
     - `Print` / `Super + Shift + S` / `Super + Shift + P` / `Super + Print` → region / monitor / full screenshots (`grim` + `slurp`)
     - Media keys (`XF86AudioRaiseVolume`, `LowerVolume`, `Mute`, `MicMute`, `MonBrightnessUp`, `Down`, `Next`, `Prev`, `Play`, `Pause`)
   - **Window Rules:** Float centered for `pavucontrol`, `blueman-manager`, `nm-connection-editor`, file dialogs (`Open File`, `Save File`, `Save As`), `qalculate`, `qt6ct`, `nwg-look`, `imv`, `feh`.

3. **7" Aux Touch Keyboard & Multi-Page Deck (When External Micro-HDMI Monitor Is Connected):**
   When an external monitor (`HDMI-A-*`) is connected in Desktop Mode, drive full `MangoWC` desktop on the external monitor and launch a lightweight fullscreen Aux Touch Deck on the built-in 7" DSI screen (`1280×720`) injecting virtual Wayland/uinput keyboard + mouse + shortcuts:
   - **Default Page — ThinkPad-Style Touch Keyboard + Touchpad:**
     - Dedicated top touchpad bar + **center ThinkPad-style zone** right in the middle of the keyboard: **touching and dragging on the center zone smoothly fades the keyboard keys down to low opacity (~20%) so the entire 7" surface acts as a responsive laptop touchpad (with left/right tap-clicks); releasing fades the full crisp keyboard cleanly back in!**
   - **Top-Left & Top-Right `<` `>` Arrows** cycle Aux Pages:
     1. **ThinkPad Keyboard / Touchpad** (plus Diacritics/Special symbols sub-page `€ ° → ä ö ü ß č ř š ž`)
     2. **Stream Deck** (including Screenshot → QR, Git pull/push, macro keys)
     3. **Workspace Switcher (`1–9`)**
     4. **PC Temps & Build Monitor**
     5. **PipeWire Mixer + Monitor DDC Brightness (`ddcutil`) & Warm Tint (`gammastep`)**
     6. **Visual Clipboard History (Last 20)**

---

## Phase 5 — Native Open-Source Linux Desktop Companion App (`software/pc_companion/`) + Sunshine Setup

Create a **real native open-source Linux desktop application** (Rust + Slint or GTK4 workspace crate — **NOT** a browser/web app!) for Daniel's Hyprland Linux PC:
- **Transport:** Auto-prefers zero-latency **USB-C Gadget (`10.55.0.1:8080`)**, seamlessly falling back to **LAN / Tailscale (`homepot:8080`)**.
- **Features:**
  - Native desktop UI + system tray icon for HomePod controls, settings, and live status.
  - **2-Way Text Chat** + file/link/QR drop straight to HomePod.
  - **Live PC Telemetry Stream:** CPU/GPU temps, RAM, build/command completion alerts pushed to HomePod's PC Temps slide.
  - **Monitor Brightness & Night-Light Bridge:** Executes `ddcutil` on Daniel's Linux PC monitors (`DP-4` Samsung Odyssey G65B & `HDMI-A-2` AOC Q27B35E) + `gammastep` when adjusted from HomePod!
  - **Macro Deck Executor & Restart Receiver:** Runs allowlisted PC macros and clean restart/commands triggered from HomePod's Stream Deck or password-protected Matrix commands.
  - **Active-Window Screenshot Capture:** Captures active Hyprland window over USB-C when Daniel asks *"Dexa, look at my PC screen"*.
  - **Last-20 Clipboard Sync** + **Voice → Local Markdown Inbox Writer** + **Automatic Git Repo Sync** on USB-C plug-in.
  - Include `software/deploy/pc/install_pc_companion.sh` covering **Sunshine** setup for low-latency PC game streaming to HomePod's **Moonlight** client.

---

## Phase 6 — `software/deploy/` Sync & `cad2/` 3D Enclosure Resizing for 7" Display + NVMe Base + All Ports

1. **`software/deploy/` Synchronization (Pi 5 4 GB):**
   - Update `config.example.toml`: fix `listener_script = "/opt/homepot/listener/listener.py"`, fix `[buttons]` (`power = 17`, `mute = 27`, `mode = 22`, `aux_mode = 6`), fix `[power]` `i2c_bus = "/dev/i2c-1"` + `charge_cutoff_gpio = 26`, set `[display]` `width = 1280`, `height = 720`, `dsi_rotate = 90`, add `[knob]`, `[radar]`, `[matrix]`, `[ntfy]`, `[watchdog]`, `[offline_ai]`, `[movies]`, `[desktop]` sections, and update the `secrets.toml` template with `DEEPGRAM_API_KEY`, `MATRIX_*`, `NTFY_*`, and `MATRIX_CMD_PASSWORD_HASH`.
   - Update `homepot.service`: `MemoryHigh=900M`, `MemoryMax=1400M`, `SupplementaryGroups=audio video input gpio bluetooth i2c spi dialout`, appropriate device `ReadWritePaths`.
   - Update `install.sh` & `update.sh`: install `i2c-tools`, `python3-picamera2`, `mpv`, `uhubctl`, `dnsmasq`, `zram-tools`, `log2ram`, `mangowc` (or build recipe), `foot`, `fuzzel`, `cliphist`, `grim`, `slurp`, `moonlight-qt`, `samba`; set up `/opt/homepot/vision/.venv` (`--system-site-packages`, `opencv-python-headless`, `mediapipe`, `numpy`) and optional `efficientdet_lite0.tflite`; install `/usr/local/bin/homepod-hotspot` and `/usr/local/bin/homepod-start`; create `/var/lib/homepot/Movies` and `/var/lib/homepot/Series`; document Pi 5 `/boot/firmware/config.txt` lines (`dtoverlay=dwc2`, `dtoverlay=vc4-kms-dsi-ili9881-7inch,rotation=90` / Touch Display 2 auto-detect, `dtoverlay=seeed-2mic-voicecard`, `dtparam=i2c_arm=on,spi=on`, `enable_uart=1`).

2. **`cad2/` OpenSCAD Enclosure Update (`config.scad`, `blocks.scad`, `components.scad`, `check.scad`):**
   - Resize enclosure around **Official 7-inch Raspberry Pi Touch Display 2** (`189.32 × 120.24 mm` unit, `154.56 × 86.94 mm` active window, keeping total width `<= 204 mm` so it prints flat on a **Creality Ender 3 V3 KE `220 × 220 mm` bed** with zero splitting!).
   - Adjust Pi 5 mounting stack (`pi_standoff`, `hat_gap`, total depth `T`): room underneath Pi 5 for **Pimoroni NVMe Base (`PIM699`, ~7 mm)** and room above Pi 5 for **Official Active Cooler + 12 mm GPIO riser + ReSpeaker 2-Mic HAT**.
   - Flush Pi 5 to **Left Wall** with crisp exterior cutouts exposing **all 4× USB-A + Gigabit Ethernet (RJ45)** directly; relocate `DC-022K` barrel jack cleanly clear of the port cluster.
   - Right/Side cutouts for **4× `PBS-33B` buttons** (`POWER`, `MUTE`, `MODE`, `AUX`), **`EC11` rotary knob (`Ø 7.2 mm` + recess for `15 mm` knob)**, plus **exterior USB-C Gadget** & **exterior 2nd Micro-HDMI** panel-mount pigtail cutouts.
   - Add **internal bare-PLA pocket** (`16.5 × 22.5 × 5 mm`, behind `1.5–2.0 mm` front PLA face with zero metal in front) for the **`HLK-LD2410C` radar**.
   - Split **Block B** cleanly into an **airtight sealed Echo Dot 3rd Gen speaker chamber** + **3×18650 battery & power-path bay** (with exterior `IP2326` USB-C travel charge slot & `KCD11` kill switch cutout).
   - Run OpenSCAD collision check (`check.scad`) and re-export updated STLs to `out2/stl/`.

---

## Phase 7 — Deep Stress-Test & Full Verification
Write comprehensive unit & integration tests (and fix every warning/edge case found):
- `QuadratureDecoder`, `ButtonTracker` (4 buttons), `LD2410C` binary UART parser & clutter gate filter, `TargetKind` routing (`Person`/`Dog`/`Cat`/`Other`/`UnknownDark`), Follow-Me music & sleep stillness detectors, 2FA code parser + `+30 s` tap extension math, password-gated Matrix command auth, `dd/watchdog` checks, `ffmpeg` muffled-audio DSP chain & profanity-filter + zero-audio-retention verification for lecture notes, and `pc_companion` protocol/client tests.
- Run and confirm **all green**:
  1. `cargo test` in `software/` (including both `homepot` and `pc_companion`)
  2. `cargo check --features pi --no-default-features`
  3. `python3 -m py_compile listener/*.py vision/*.py scripts/*.py`
  4. `openscad` collision checks (`check.scad`) reporting empty overlap!
```
