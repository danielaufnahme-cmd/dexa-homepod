# Claude Code Prompt — School & Learning Suite, Class Recorder, Carry Modes & Always-60Hz Battery Engine

Copy and paste this single prompt directly into **Claude Code** inside `/home/daniel/Projects/dexa_homepot/software`.
*(Designed to work seamlessly alongside the core `MASTER_FINAL_PROMPT.md` architecture on the 7" `1280×720` Raspberry Pi 5 build.)*

---

```text
Work in `/home/daniel/Projects/dexa_homepot/software`.

First, make sure `cargo test` compiles and passes before making changes. Integrate cleanly with `bus.rs`, `calendar.rs` (CalDAV at `cal.geonix.site`), `meetings.rs`, `knob.rs`, `radar.rs`, `vision.rs`, `matrix.rs`, `pc_companion`, and the 7" (`1280×720`) Slint UI + Web Control Panel. Use `claude-sonnet-5-5` for all cloud Claude calls (with local `2B`/`3B` fallback when offline).

Implement the complete **School & Learning Suite**, **School Carry Mode**, **General Carry Mode**, **Always-60Hz Adaptive Battery-Saver Engine**, **`POWER` Sleep + `3→2→1→0` Shutdown**, and **CalDAV Test-Linked Class Lecture Recorder** below:

---

## Part 1 — School Mode, Carry Modes, Battery Engine & Hardware Controls

1. **Always-Muted at School (`[school]` config + Settings & Web Control Panel toggle):**
   - Add `[school]` config in `homepod/src/config.rs` (`#[serde(default)]`):
     - `school_mode: bool` (`false`, manual toggle on Home/Study UI & Web Panel + optional weekday schedule e.g. `mon_fri_start = "08:00"`, `mon_fri_end = "15:30"`).
     - `allow_sound_at_school: bool` (`false` — **strict default**).
   - **Behavior:** Whenever `school_mode` is active OR a Class Lecture Recording is running, **ALL audio output is strictly muted** (zero TTS voice replies, zero chimes, zero alarm sounds aloud, zero confirmation beeps) **EXCEPT** if `allow_sound_at_school` is explicitly enabled in Settings!

2. **Class-Recording Input Lock & Knob Controls:**
   While a **Class / Lecture Recording** is active:
   - **Voice commands & wake word (`"Dexa"`) are 100% DISABLED:** Pause wake-word detection and ignore all spoken voice triggers so HomePod never activates or answers aloud during class.
   - **Touchscreen lock when screen is OFF:** While recording is running AND the 7" display is off/asleep, **all touchscreen taps and swipes are 100% ignored** (prevents accidental touches inside a pencil case, backpack, or under-desk cubby).
   - **Single click on EC11 knob (`SW`, `GPIO 25`):** Wakes the 7" screen cleanly (and restores touch interaction while the screen is awake; screen sleeps again after a short idle timeout, locking touch again).
   - **Double click on EC11 knob (`SW`, `GPIO 25`, ~400 ms window):** Drops a **`❓ Confused Here`** timestamp marker into the live lecture timeline (works even when the screen is OFF without necessarily waking the display!).
   - **Camera ALWAYS 100% OFF during Recording Mode:** Stops/pauses `vision.py` CSI camera capture & CV completely while a class recording is active (saves ~2.0–3.2 W and eliminates camera heat).
   - **Silent Thermal Mode:** Hold Pi 5 Active Cooler PWM at `0` (`0 RPM`) during recording while CPU `< 75°C`.

3. **Silent Keyboard Q&A (Ask Dexa by Typing — Tied Directly to Active Class):**
   - Add a clean **"Ask Dexa"** text-chat bar & modal accessible from the Study Hub and Home screen, usable with **both the 7" on-screen touch keyboard** (including math & diacritics keys) AND any **plugged-in physical USB keyboard**.
   - **Class-Aware Context Injection:** Whenever a class recording is running (or a subject is selected in the Study Hub), automatically inject into the `claude-sonnet-5-5` (or offline `2B`/`3B`) prompt:
     1. The **current class's live transcript chunks processed so far** (rolling window of what the teacher has literally just explained),
     2. The **active subject name & recent Cornell notes** from `Study/<Subject>/`, and
     3. Any **upcoming CalDAV exam topics** linked to that subject.
     This ensures typing *"Why did the sign flip here?"* or *"Explain that formula again"* gives an answer tied directly to what the teacher is teaching right now in that class rather than a generic textbook definition.
   - Works identically whether muted at school or at home: renders the answer as **clean formatted on-screen text + readable formulas + follow-up chips** with **zero spoken audio** unless `allow_sound_at_school` is enabled.

4. **`School Carry Mode` (1-Tap Tile in Tools Tab — Instant-Wake "Do-Nothing" Classroom Bag Standby):**
   - Add a prominent one-tap **`School Carry Mode`** toggle tile inside the **Tools tab** (and Web Control Panel, plus optional auto-exit when plugged back into 12 V wall power at home) for carrying HomePod alive in a backpack/pencil case with **instant `< 0.5 s` wake**, doing zero background work until needed:
     - **Screen OFF + Backlight `0%`:** Turns screen off immediately on activation (`0%` backlight). Deliberate **single EC11 knob click** wakes the 7" display cleanly at `30%` brightness and **strictly `60 Hz`** straight to Study Hub + Silent Keyboard Q&A + Quick Class Record tile, then auto-sleeps again after `15–20 s` idle.
     - **Bag-Safe Input Guard (No `❓ Confused Here` Outside Recording!):** Whenever the screen is OFF in `School Carry Mode`, **touchscreen taps/swipes are 100% ignored** and side buttons require a deliberate **`1.5 s` long-hold** so bumps inside a bag cannot trigger anything. **Do NOT trigger `❓ Confused Here` on EC11 double-click in `School Carry Mode`** — `❓ Confused Here` double-click is **strictly active ONLY during an active Class Lecture Recording**!
     - **Audio & Mic Completely Stopped:** Locks speaker output 100% muted (`allow_sound_at_school = false`), puts `PAM8610` amp into hardware shutdown (`amp_mute_gpio`), pauses music playback, and pauses `listener.py` wake-word capture (`0%` mic/CPU).
     - **Camera, Radar & LEDs 100% OFF:** Stops `vision.py`, cuts `LD2410C` radar (`radar_power_gpio`), and turns OFF all ReSpeaker APA102 + Pi 5 onboard `PWR`/`ACT` LEDs.
     - **Zero-Radio Deep Carry (Default, with optional `keep_wifi_powersave` toggle):** Blocks Wi-Fi (`rfkill block wifi`) and Bluetooth (`rfkill block bluetooth`), turns Hotspot OFF, brings Ethernet PHY down, and pauses Tailscale (optional toggle lets you keep low-power Wi-Fi `power_save on` if you want instant Keyboard Q&A / Matrix delivery).
     - **All Ports Powered Down:** Cuts power to USB-A ports (`uhubctl`), disables unused external Micro-HDMI PHY, and pauses USB-C gadget networking.
     - **All Background Tasks & UI Rendering Frozen:** Pauses IMAP, weather, stocks, price watcher, server watchdog, calendar sync, unloads offline `2B`/`3B` LLM (`0 MB`), and suspends Slint rendering while the screen is OFF.
     - **Ultra-Idle CPU + Bag Thermal & Failsafe Shutdown:** Sets CPU governor to `powersave` capped at `1.0 GHz` (optionally offlines CPU cores 2–3 via sysfs and restores all 4 cores in `< 50 ms` on wake), puts NVMe in `ASPM L1.2` + `log2ram`, holds fan at `0 RPM` below `65°C`, **triggers an emergency `sync && poweroff` if inside-case temperature hits `>= 68°C`** (prevents overheating inside a zipped bag), plus an optional configurable auto-poweroff timeout (`carry_auto_off_hours = 4`, `0` = never).

5. **General `Carry Mode` (1-Tap Tile in Tools Tab — Car Trips / Travel / Hotel / Backpack):**
   Add a separate **`Carry Mode`** tile in the **Tools tab** tailored for traveling (speaker & media ready, unlike silent `School Carry Mode`), implementing `#1–#6, #8–#20` — **strictly EXCLUDING Bluetooth auto-reconnect (`#7`), and strictly keeping `Car Dashboard` (`#8`) as an on-press button inside Tools (NEVER auto-opened!)**:
   1. **Bag-Lock When Screen Sleeps:** Screen off ignores touchscreen bumps; side buttons require `1.5 s` hold (or deliberate EC11 click).
   2. **Live Battery Countdown (`INA219`):** Exact remaining runtime at current draw (*e.g. Movie vs. Screen-Off Audio*).
   3. **1-Tap "Pre-Trip 100% Charge":** Temporarily lifts the `80%` battery health cutoff to **`100%`** before leaving home, automatically restoring `80%` once home.
   4. **Live Power-Bank Widget:** Shows live watts output (`W`) to iPhone/AirPods over USB-A, 1-tap ON/OFF (`uhubctl`), and enforces the automatic **`20%`** safety cutoff so phone charging never drains HomePod dead.
   5. **Enclosed-Bag & Hot-Car Thermal Guard:** Warns at `62°C`, runs clean `sync && poweroff` at `>= 68°C`.
   6. **1-Tap "Deep Off" (`0.01 W`):** Clean NVMe-safe shutdown (`POWER_OFF_ON_HALT=1`).
   *(NO auto Bluetooth reconnect `#7` — user connects Bluetooth manually only if desired.)*
   7. **`Car Dashboard` View (Strictly On Press Inside Tools Tab — `#8`):** Dedicated **`Car Dashboard`** button inside the **Tools tab** that opens a clean high-contrast landscape view (oversized play/pause/skip controls, big battery readout, EC11 volume/skip, hands-free Dexa) **ONLY when explicitly tapped in Tools**.
   8. **Screen-Off Audio Mode (`#9`):** Plays cached NVMe music, audiobooks, or video-essay audio with the 7" display OFF (`~2.5 W` saved), controlled smoothly via the physical EC11 knob.
   9. **1-Tap "Sunlight Car Boost" (`#10`):** Temporarily pushes the 500-nit anti-glare backlight to `90–100%` for bright car daylight, reverting to `30%` indoors.
   10. **Zero-Lag Offline-First Mode (`#11`):** Skips slow cloud retries immediately when cell/Wi-Fi drops on the road, switching seamlessly to NVMe `Movies/`, `Series/`, cached music, offline Wikis, and offline `2B`/`3B` AI.
   11. **1-Tap "Travel Cinema" + Hotel TV Remote (`#12`):** Launches `Movies/` & `Series/` (resumes exact timestamps, EC11 `±5 s` scrub); plugging into external Micro-HDMI TV turns the 7" display into a sleek Cinema Remote.
   12. **Plug-and-Play iPhone USB Tethering (`#13`):** Auto-detects iPhone USB Personal Hotspot (`ipheth` / `usbmuxd`) on exterior USB-A while charging.
   13. **1-Tap Hotel Ethernet → Private Ad-Blocked Wi-Fi + Tailscale VPN (`#14`).**
   14. **Hotel Captive-Portal Quick Login Helper (`#15`).**
   15. **Auto-Pause Desk-Only Services (`#16`):** Suspends `LD2410C` radar, `vision.py` camera, `pc_companion` Git sync, server watchdog, and price checks while away from home.
   16. **1-Tap External Monitor Picker (`#17`):** Plugging into external Micro-HDMI in Carry Mode prompts: **Cinema TV Remote** vs. **Desktop Mode (`MangoWC` + `Neovim` + `agy` CLI + `Moonlight`)**.
   17. **Travel Privacy Lock (`#18`):** Protects meetings, receipts, emails, SSH tunnels, and Desktop Mode behind a 4-digit PIN (keeping clock, music, and movies accessible).
   18. **Offline Trip & Emergency Card (`#19`):** 100% offline hotel address, saved flight/train info, phrasebook (`EN/ES/DE/CS`), and emergency numbers.
   19. **Auto-Exit "Welcome Home" (`#20`):** Seeing home Wi-Fi/Ethernet or 12 V wall power automatically restores full `2.4 GHz` CPU, radar, camera, PC link, and `80%` battery cutoff.

6. **Adaptive Battery-Saver Engine (`services/power_save.rs` — Always `60 Hz`!) & `POWER` Button:**
   Implement all power-saving optimizations on battery (restoring full desktop speed on 12 V wall power):
   - **Display strictly stays `60 Hz`:** NEVER drop Slint or DRM refresh rate below `60 Hz`. Apply adaptive indoor brightness (`25–40%` on battery) and `20–30 s` screen auto-sleep instead.
   - **Camera Always Gated / OFF:** Keep `vision.py` asleep unless radar triggers a brief check, and **100% OFF** in Recording Mode, `School Carry Mode`, and `Carry Mode`.
   - **CPU Frequency Scaling:** Switch Linux governor to `powersave` (`1.2–1.5 GHz` cap in normal battery use; `1.0 GHz` in `School Carry Mode`), restoring full `2.4 GHz` on wall power.
   - **Optional Hardware Shutdown GPIOs (`[power]`):**
     - `amp_mute_gpio: u32` (`0` = not wired; recommend `GPIO 13`, pin 33) → drives `PAM8610` `SD/MUTE` into shutdown whenever silent or in School Mode.
     - `radar_power_gpio: u32` (`0` = not wired; recommend `GPIO 4`, pin 7) → cuts `LD2410C` power in `School Carry Mode` / `Carry Mode`.
   - **USB Port Power Control (`uhubctl`):** Powers down idle USB-A ports on battery and cuts phone charging at `20%`.
   - **PCIe NVMe `ASPM L1.2` + `log2ram` + `10 min` Writeback:** Enable PCIe `pcie_aspm=force`, `log2ram`, and `dirty_writeback_centisecs=60000` in `deploy/install.sh` / boot config so the 512 GB NVMe sleeps at `~0.05 W`.
   - **Radios, HDMI PHY & LEDs:** Disable unused Micro-HDMI transmitter when unplugged, `rfkill` unused Bluetooth, `iw wlan0 set power_save on`, turn off APA102 + Pi 5 `PWR`/`ACT` LEDs on battery.
   - **Active Cooler Curve:** Hold Pi 5 fan PWM at `0 RPM` below `60–65°C` on battery.
   - **Fast Offline LLM Unload & Batched Polling:** Unload `2B`/`3B` local models after `2 min` idle on battery; slow IMAP/weather/stocks/watchdog polling to `5–10 min` on battery.
   - **Zero-Leak Deep Shutdown & Pack Sizing:** Apply Pi 5 EEPROM `POWER_OFF_ON_HALT=1` in `deploy/install.sh` (`~0.01 W` halt draw); keep `[power] capacity_mah` configurable for `3500` (`3× 18650`) or `5000` (`3× 21700`).
   - **`POWER` Button (`GPIO 17`) Sleep & `3 → 2 → 1 → 0` Hold-to-Shutdown:**
     - **Single click:** Immediately puts Dexa HomePod to **Sleep** (screen off / low-power standby; clicking `POWER` or the EC11 knob wakes it cleanly at `60 Hz`).
     - **Press & Hold:** Wakes the screen if asleep and renders a large crisp **`3 → 2 → 1 → 0`** countdown overlay on the 7" screen. Releasing early cancels shutdown cleanly; holding down to **`0`** runs a **complete clean shutdown of everything** (`sync` + `systemctl poweroff` with `POWER_OFF_ON_HALT=1`).

---

## Part 2 — Class Lecture Recorder (`services/lectures.rs`) & CalDAV Test Calendar Engine
*(Implements all Class Recorder features `#1, #2, #3, #5, #6, #7, #8, #9, #10` — explicitly EXCLUDING stealth `#4`!)*

1. **Three Lecture Input Paths:**
   - Live recording directly on Dexa HomePod (`Tools → Study → Record Class`, or single quick tile).
   - Recorded audio + whiteboard photos dropped from Daniel's iPhone into private Matrix chat tagged `#lecture <Subject>`.
   - YouTube or audio lecture sent via `pc_companion` / Matrix.

2. **Muffled-Mic Speech Cleanup DSP (`ffmpeg`, Optimized for Pencil Case / Under-Desk Storage):**
   - Before sending any recorded class chunk to Deepgram `nova-3`, run an automated `ffmpeg` voice-recovery filter chain:
     - `highpass=f=100` (eliminates fabric rustling, pencil-case thumps, and desk knocks)
     - Parametric presence boost (`+5 dB` around `2.5–4.5 kHz` to recover muffled consonants through fabric/plastic/wood)
     - `afftdn` noise reduction (strips room hum & shuffle noise)
     - `dynaudnorm` loudness normalization (lifts quiet/distant teacher speech cleanly)
   - Chunk nicely (e.g. `45–60 s`) for reliable Deepgram transcription.

3. **Strict Zero-Audio Retention (Never Save Lecture Audio):**
   - **Never keep raw lecture recordings on disk permanently:** Store active temp chunks ONLY while processing, and **immediately & permanently delete every raw WAV/audio file and temporary DSP file** the instant Deepgram transcription and `claude-sonnet-5-5` Cornell summarization succeed. Only compact Markdown/JSON study notes remain.

4. **Two-Layer Profanity & Off-Topic Chatter Filter:**
   - **Layer 1 (STT):** Call Deepgram `nova-3` with `profanity_filter=true`, `smart_format=true`, `diarize=true`, `detect_language=true` (`EN/ES/DE/CS`).
   - **Layer 2 (LLM Cleanup):** Instruct `claude-sonnet-5-5` to strictly strip all remaining swear words, slang profanity, classroom jokes, and off-topic student chatter across English, Spanish, German, and Czech, keeping **only** clean academic concepts, explanations, formulas, examples, exam hints, and deadlines.

5. **Structured Cornell Study Notes (`Study/<Subject>/YYYY-MM-DD_<topic>.md`):**
   - **Auto-Subject Detection (`#5`):** Uses an optional `[school.timetable]` in `config.toml` plus spoken keywords (*"integral"*, *"Kirchhoff"*, *"Konjunktiv"*, *"mitosis"*) to automatically name and file every recording under the right subject (`Study/Physics/`, `Study/Math/`, etc.).
   - **`🔥 Likely on the Exam` Auto-Detector (`#2`):** Scans transcripts in `EN/ES/DE/CS` for exam cues (*"this will be on the test"*, *"remember this formula"*, *"common mistake"*, *"entra en el examen"*) and pins them in a top callout box even without a knob click.
   - **`❓ Confused Here` Plain-English Breakdown (`#6`):** For every **EC11 double-click** timestamp dropped during class, `claude-sonnet-5-5` reads the ±90 s window around that timestamp and writes a dedicated **"Simple Explanation + Worked Example"** block right in the note!
   - **Whiteboard Photo Timestamp Auto-Matcher (`#8`):** Matches EXIF/Matrix upload timestamps of board photos taken during class to the exact moment in the transcript, runs vision OCR/LaTeX cleanup, and embeds clean equations/diagrams right inside that Cornell section.
   - **Auto-Extract Announced Tests & Homework → 1-Tap CalDAV Add (`#7`):** Extracts newly announced quizzes/tests/assignments and surfaces a 1-tap **"Add to Calendar?"** button that writes directly via `calendar.rs` (`CalDAV`).
   - **Output & 1-Tap Study Chain:** Auto-syncs `.md` + LaTeX to Daniel's Linux PC via `pc_companion` and opens cleanly on the 7" screen (scrollable via EC11 knob) with bottom action buttons: **`Make Flashcards`**, **`Quiz Me`** (Oral Exam #5), and **`Pin Formulas`** (straight to the Bedside Cheat-Sheet slide).

6. **CalDAV Test Calendar Integration (`#1, #3, #9, #10`):**
   - **Auto-Link Classes to Upcoming Calendar Tests (`#1`):** Reads Daniel's CalDAV events from `calendar.rs`, identifies tests/exams/quizzes, matches them to `Study/<Subject>/` lectures, and renders live **Exam Study Bundles** on the Study Hub (*"Physics Exam in 5 days — 4 classes linked"*).
   - **Automatic 7-Day / 3-Day / 1-Day Pre-Test Prep Packs (`#3`):** Automatically generates and surfaces a **1-Tap Prep Pack** before each calendar exam bundling linked Cornell notes, `🔥 Likely on the Exam` hints, formulas, and Mistake Journal (#2) entries into a targeted **Mock Exam** + **Oral Exam** + **Pre-Sleep Recap**.
   - **One-Tap Whole-Exam Master Cheat Sheet Merger (`#9`):** Merges all lectures linked to an upcoming exam into one deduplicated, ultra-clean 1-page Master Cheat Sheet, pinned automatically to the Bedside Cheat-Sheet slide and synced to the Linux PC.
   - **Voice & Keyboard "Ask My Classes" Search (`#10`):** Full-text / keyword search across every saved Cornell note from the entire year (*"What did my physics teacher say about Kirchhoff's laws?"*) accessible via typed Keyboard Q&A (silent at school) or Voice (at home).

---

## Part 3 — Complete 18-Tool School & Learning Hub (Keyboard, Touch, Knob & Voice)

Build a clean **Study Hub** accessible from the main UI / Tools tab (`Study Hub` + `Web Control Panel` support) housing all **18 additional learning tools**:

1. **Teach-It-Back ("Feynman Mode") Checker:** Explain a concept aloud (or type it silently at school); Dexa spots missing logic/wrong assumptions and asks 2 sharp follow-up questions until understood.
2. **Homework Mistake Journal (Auto-Error Bank):** Snap a photo of any missed test/homework problem → extracts the mistake category (*chain rule missed*, *sign error*, *unit conversion*) and re-quizzes similar problems before calendar exams.
3. **Mock Exam Generator:** Snap a textbook chapter/syllabus OR pick a linked CalDAV Exam Bundle → `claude-sonnet-5-5` builds a timed easy-to-hard mini-exam on the 7" screen with instant grading & step-by-step explanations.
4. **Socratic "Hints-Only" Homework Mode:** Hold stuck homework up to the camera (or type the problem) → gives ONLY the next small nudge without ever spoiling the final answer.
5. **Oral Exam Simulator:** Timed Q&A across Languages (`EN/DE/CS/ES`), History, Biology, Physics, and CS with teacher-style follow-ups and a clarity/depth score (spoken at home, silent text UI at school).
6. **Smart Exam Study Planner:** Reads upcoming CalDAV tests and lets Daniel split chapters into 20-minute daily CalDAV review blocks cleanly.
7. **Pre-Sleep 3-Minute Memory Recap:** Nightstand review (spoken calmly or displayed silently) of the **5 key facts & formulas** learned or missed earlier that day.
8. **Handwritten Notebook & Whiteboard → Clean Markdown + LaTeX:** Camera capture converted into tidy Markdown + LaTeX and synced straight to Daniel's Linux PC via `pc_companion`.
9. **Textbook Diagram & Circuit Step-Through (Camera):** Hold any circuit schematic, free-body diagram, or biology chart up to the lens → clear step-by-step breakdown.
10. **Phone-Free Reading Companion:** Type or speak a quick question (or snap a textbook paragraph) while studying without touching a phone.
11. **Essay & Lab Report Outliner + Devil's Advocate:** Talk or type through your thesis/lab conclusion → builds a structured outline and challenges weak spots.
12. **Citation & BibTeX Formatter:** Scan a book ISBN barcode or enter/speak title → creates APA/IEEE/BibTeX citation directly into PC clipboard + copy view.
13. **Radar-Verified Subject Balance Tracker:** Tracks real study minutes per subject (`Math`, `Physics`, `CS`, `Languages`), pausing automatically when `LD2410C` radar sees Daniel walk away from the desk.
14. **Rapid-Fire Formula & Unit Drill:** 2-minute STEM formula & SI-unit quizzes playable via **EC11 knob**, keyboard, or voice.
15. **Offline STEM Reference Sheet (Tools Tab):** 100% offline touch-friendly Periodic Table, physical constants (`c`, `G`, `h`, `k_B`, `N_A`, `e`), trig identities, and derivative/integral tables.
16. **CS Algorithm & Complexity Whiteboard Drills:** Shows coding/algorithm problems on the 7" screen; evaluate your approach, edge cases, and Big-O complexity before coding in Neovim.
17. **Automatic "Words I Looked Up" Vocab Deck:** Automatically saves `EN/DE/CS/ES` words Daniel asks/types about and slips 3 saved words into quick quizzes.
18. **Knob-Controlled Speed-Reading & Comprehension Trainer:** Phrase-by-phrase RSVP reader on the 7" screen (`200–600 WPM` smoothly adjusted with the EC11 knob) followed by 2 comprehension check questions.

---

## Part 4 — Verification & Stress Tests
Write thorough unit tests for:
- School Mode mute lock (`school_mode = true` & `allow_sound_at_school = false` guarantees zero TTS/chime audio events; enabling `allow_sound_at_school = true` lifts the mute).
- Recording lock state machine (camera 100% OFF while recording; wake-word disabled while recording; touch ignored when screen is off during recording; single EC11 click wakes screen & unlocks touch; double EC11 click inserts `❓ Confused Here` marker even while screen is off).
- `School Carry Mode`, General `Carry Mode`, & Adaptive Battery-Saver Engine:
  - Both modes strictly preserve **`60 Hz`** display refresh rate.
  - `❓ Confused Here` double-click fires ONLY during active recording (never in `School Carry Mode`).
  - General `Carry Mode` keeps Bluetooth manual-only (NO auto-reconnect `#7`), opens `Car Dashboard` ONLY when pressed in Tools (`#8`), enforces 20% USB cutoff, triggers clean shutdown at `>= 68°C`, and auto-exits cleanly on home Wi-Fi/wall power (`#20`).
  - `POWER` button single-click enters Sleep; hold displays `3 → 2 → 1 → 0` countdown, cancels on early release, and executes complete clean shutdown at `0`.
- `ffmpeg` muffled-audio DSP command builder (`highpass=f=100`, presence EQ, `afftdn`, `dynaudnorm`) and strict raw-audio deletion cleanup guarantee.
- Two-layer profanity & chatter sanitization + structured Cornell Markdown/JSON output parser.
- Class-aware Silent Keyboard Q&A context injection (verifying live class transcript chunks + recent subject notes + linked CalDAV exam topics are injected into prompts).
- CalDAV exam-to-lecture subject matching & `7d / 3d / 1d` Prep Pack trigger logic + "Ask My Classes" note search.

Run and verify **all green**:
1. `cargo test` in `/home/daniel/Projects/dexa_homepot/software`
2. `cargo check --features pi --no-default-features`
3. `python3 -m py_compile listener/*.py vision/*.py scripts/*.py`
```
