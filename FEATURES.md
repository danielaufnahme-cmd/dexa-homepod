# Dexa HomePod: features

Everything below is in the code. All of it passes its tests on a desktop PC. **Nothing has run on the real hardware yet**, so treat every line as "built, not yet proven on the device". Lines tagged `(untested on hardware)` depend on a physical part (GPIO, radar, camera, fan, USB power, display, microphone) or on a real phone or server. `(optional build feature)` means it is off in the default build.

The assistant is called with the wake word "Dexa". It answers with tools. A tool name in `code font` is a tool the assistant can use by voice.

## Voice assistant

- Wake word "Dexa", heard on the device by a small Python helper (`software/listener`). No wake model is trained yet, so the name is wired but the model is missing `(untested on hardware)`.
- Speech to text, a Claude answer with tool use, and a spoken reply, streamed as it is made.
- Quick commands (pause, stop, next, previous, volume, favourite, mute, time) work in English, German and Czech and run on the device without the cloud.
- Custom voice routines: a phrase such as "good night" runs a list of actions. Built in the web panel Routine Builder.
- `memory`: remember, list, search and forget personal facts.
- `device_settings`: change clock format, units, weather city, brightness, wallpaper dim and night mode by voice.
- `system_status`: report CPU temperature, memory, Wi-Fi signal, free disk, load and uptime.
- `quick_calc`: arithmetic, percentages, unit conversions and time zones, instantly and offline.
- `convert_units`: convert cooking and weather units.
- `translator_mode`: live translator.
- `show_caption`: show translator captions on the screen.
- `news_digest`: a 60-second spoken news summary on your topics.
- `offline_ai`: a small local model (2B or 3B) answers when there is no internet. Download and status by voice.
- Offline emergency voice pack: with no internet, timers, alarms, volume, clock and cached music still work by voice (Vosk speech to text, Piper voice) `(untested on hardware)`.
- Privacy lock, listen mode and call modes limit what the assistant may do (see Privacy and safety).

## Screen and slides

The 7-inch touch screen is a carousel of slides. Swipe left and right. The layout is made for the 1280x720 screen: text readable from about 1.5 m and touch targets of at least 44 logical px (about 80 screen pixels). 800x480 and 480x320 screens get the same layout, scaled.

- Start screen: the "Dexa" wordmark from the first frame until the home screen has its weather (at most 4 seconds).

- Home: big clock, date, weather with today's high and low, chips for the next calendar event, a parcel and a trip, and a mini player with play/pause and next. Two clock faces: modern and analog.
- Weather slide: current weather, hourly and 5-day forecast, with a sky that matches the weather.
- PC slide: your PC's CPU and GPU temperature, RAM, load and recent long jobs, with an online badge.
- Notifications slide: one feed (newest first, 100 entries) of alerts, reminders, parcels, messages and PC jobs. Clear all, or send an item to the clipboard.
- Cheat sheets slide: pin Markdown, text or image files (for example a GPIO pinout) and read them full screen.
- Stream Deck slide: tiles for Wake PC (Wake-on-LAN), Restart PC, Lock PC, Pause Media, Audio Output, Screenshot to QR and more.
- Markets slide: currency rates and a stock and crypto watchlist with small charts. Prices refresh only while you look at it.
- Tools launcher: Terminal and SSH on the main grid, movies (with USB import), mixer, guest Wi-Fi, "on a call" sign, Carry and Bedtime; the System folder holds hotspot, USB eject, Desktop Mode, self-test and health (details below).
- Cards on the home screen: now playing, agenda, forecast, stats, deliveries and travel.
- Voice screen: shows listening, thinking and speaking, with the reply text.
- PC chat panel: the last 20 messages you typed on the PC show on the PC slide.
- Photo frame: a slideshow of pictures you upload in the web panel.
- Mirror: the camera picture full screen, one tap closes it `(untested on hardware)`.
- Wi-Fi setup screen with a QR code (see Network).
- Wallpapers (built-in set or your own), screen dimming, night mode and an optional automatic night mode.
- Knob heads-up display for volume and mode changes.
- Action button (the 4th hardware button, formerly AUX): Settings > Modes picks what it does: change the knob mode (the default), Do Not Disturb, start or stop a 5-minute timer, play/pause, next track, Bedtime, camera on/off or screen off `(untested on hardware)`.
- Drawn on the Pi 5 GPU (GBM / EGL); `SLINT_BACKEND=linuxkms-software` forces the software renderer `(untested on hardware)`.
- Touch test screen for checking the panel.

## Music and audio

- `play_music`: play a song, artist, album, playlist, mood or smart radio from YouTube Music, or a playlist from your PC.
- `music_control`: pause, resume, next, previous, volume and a music sleep timer.
- `audio_eq`: sound presets (normal, bass, voice, late night).
- `sleep_sounds`: rain, brown noise, white noise, ocean and forest, made on the device, with a fade-out timer.
- `music_library`: save songs for offline use and play them without internet.
- Music library on the NVMe: every played song is saved, pinned songs stay, and it can sync from a personal server (Subsonic or Navidrome, WebDAV, or rsync over SSH) `(untested on hardware)`. WebDAV sync lists the folder, downloads only new or changed files, and keeps size limits for files, depth and listing.
- Full-screen player with cover art beside the title and controls, and a mini player under the clock.
- LED beat glow that follows the music on the three status LEDs `(untested on hardware)`.
- `bluetooth_control`: pair and connect headphones or speakers, or act as a Bluetooth speaker for a phone `(untested on hardware)`.
- `mixer`: per-app volume, brightness of the external monitor and night light.
- Remote DJ in the web panel: control playback from a phone or PC.

## Timers, alarms and reminders

- `timer_alarm_reminder`: countdown timers, alarms, reminders, snooze (9 minutes) and dismiss. A reminder can also fire when your face is seen.
- `alarm_wake`: sunrise glow before the alarm, with the screen brightening slowly, and gentle alarm music.
- Bedtime routine: one tap turns on night mode, a sleep sound, Do Not Disturb and shows the next alarm.
- `morning_briefing`: weather, today's calendar, news headlines and optional music, spoken.
- `birthdays`: birthday and friend reminders at 1 month, 2 weeks, 1 week, 3, 2, 1 days and on the day, plus "check in with" nudges.
- Everything is stored on the device, so timers and alarms work without internet.

## Daily life

- `package_track` and `package_list`: tracked parcels. Parcels from shipping emails are added by themselves.
- `travel_track` and `travel_status`: a flight, train and trip board with delays, gate or platform and when to leave home.
- `receipts`: photograph a receipt and file it with store, price, date and warranty. Ask "is my warranty still valid".
- `where_is`: "I put my keys in the blue bowl", found again later, with an optional photo.
- `idea_note`: dictate an idea and it lands as a Markdown note in your PC's inbox folder.
- `shopping_list`: add, list and remove items, add ingredients from a recipe, export to the PC.
- `voice_notes`: list, read, change and delete saved notes.
- `calendar_read` and `calendar_write`: read, create, change and delete events on your CalDAV or ICS calendar. The calendar stays off until `[calendar] url` is set; until then the assistant says so in one sentence.
- `recipe_control`: open a recipe link, read the steps, start step timers, scale servings, switch units and save favourites.
- `guest_wifi`: show the guest Wi-Fi name, password and a join QR code.
- `qr_and_clipboard`: show a link or text as a big QR code, browse the PC clipboard history (last 20) and send an entry back.
- `news_digest`, `quick_calc` and `morning_briefing` also belong here (see above).
- Nightly backup over Git or Tailscale. Backups are compressed archives with a space limit: old ones are pruned, and folders and files that look like secrets are left out. Restore on any PC: `homepod --restore-backup <archive> --to <empty folder>`.
- Meeting recorder and summaries: a hand gesture or the REC pill starts a silent recording. It is cut into 45-second chunks, sent for transcription, then summarized with key points, decisions and action items.
- `meetings_search`: ask what was said in saved meetings.
- `meetings_latest`: read the newest meeting summary.
- `meeting_summary_language`: choose English, German, Czech or Spanish for summaries.
- `call_sign`: the "on a call" sign holds plain notifications until you are done. It can also start the meeting recorder.
- Receipt, document and note scanner using the camera and Claude vision.
- Web panel "Daily" tab edits parcels, travel and birthdays.

## School and study

- School mode: nothing may make a sound. It follows a weekday schedule or a manual switch.
- School Carry Mode and Carry Mode: one tap puts the device to sleep for a bag or trip.
- Class lecture recorder with a test calendar. Notes are made in Cornell style. A knob double-click drops a "Confused Here" marker.
- `study_hub_open`: open a Study Hub tool on the screen.
- `ask_my_classes`: search all saved class notes and answer from what the teacher said.
- `study_drill_start`: a 2-minute rapid formula and SI-unit drill.
- `study_balance`: radar-checked study time per subject this week.
- `study_make_flashcards`: photograph study material and get a flashcard deck.
- `study_list_decks`: list decks and the number of cards due.
- `study_quiz_start` and `study_answer`: a spoken flashcard quiz that asks missed and due cards first.
- Study Hub has 13 screens: Ask Dexa, Ask My Classes, Mock Exam, Oral Exam, Exam Study Planner, Pre-Sleep Recap, Mistake Journal, Subject Balance, Formula and Unit Drill, STEM Reference (periodic table and constants), Speed Reader, Citation Formatter and Words I Looked Up. It also has teach-it-back, hints-only homework and a master cheat sheet.

## Tools

- Terminal: a shell on the touch screen with an on-screen key row `(untested on hardware)`.
- `ssh_tunnels`: list, start and stop saved SSH tunnels. Key files only, never passwords.
- `cinema`: offline movies and series with `mpv`. The screen is handed over to Desktop Mode to draw the video and handed back afterwards; if the hand-over fails the speaker UI stays in charge `(untested on hardware)`. Delete (in the list and in the player bar, after a question) removes a movie, an episode or a whole series from the device only.
- USB movie import (for trips without Wi-Fi): when a USB stick or SD card reader with videos is mounted, a "USB drive found" notice offers "Import movies" (Do Not Disturb keeps it away). The import screen (also from Movies & TV and Eject USB) lists mkv, mp4, avi, mov, m4v and webm files and series folders with their size, shows the free space and refuses a selection that does not fit with 1 GB to spare. Files are copied, never moved, in the background with a progress bar and Cancel; a partial copy is removed, a taken name gets " (2)", and the drive cannot be ejected while it copies. Only files on the listed USB drives are read, never through a symlink `(untested on hardware)`.
- `usb_drives`: list USB drives and safely eject one by name. The system disk can never be ejected.
- `hotspot`: status of the Wi-Fi hotspot, or switch it off.
- `look_at_pc_screen`: Dexa looks at your PC's active window and explains an error.
- `find_my_phone`: rings your phone with a maximum-priority push message.
- `dexa_pc_link`: open email on the PC, play or send the current song, list PC playlists.

## Presence and sensors

- Wi-Fi welcome home: sees your phone arrive or leave on the network.
- Presence radar (HLK-LD2410C): who is in the room and how far away `(untested on hardware)`.
- Radar automations: camera sleeps when nobody is there, distance-aware screen, follow-me, stop the meeting recorder when you leave, hold notifications, break nudges, adaptive microphone gain `(untested on hardware)`.
- Camera sidecar (`software/vision`): face recognition, auto dimming from room light, QR codes and hand gestures `(untested on hardware)`.
- Hand gestures: palm open and close toggles play, air swipes change song and volume `(untested on hardware)`.
- Sound Guard (`sound_guard`): listens for smoke alarms, glass breaking, dog barks and baby cries and alerts your phone through ntfy.
- Away Mode: a sustained alarm beep, knocking, glass or loud noise saves a camera frame and sends an alert to ntfy and Matrix.
- Connectivity monitor.
- Status LEDs on the ReSpeaker HAT show listening and state `(untested on hardware)`.

## PC companion and streaming

`dexa-companion` is a Linux desktop app with a tray icon.

- Sends CPU and GPU temperature, RAM and load to the HomePod.
- Macro deck: the HomePod sends only an id, the PC runs a command from its own config. Built in: lock, switch audio, screenshot to QR, restart (off unless you enable it).
- Clipboard sync both ways. Secret-looking text is not sent.
- Notes inbox: dictated notes are appended to a dated Markdown file.
- Open links on the PC from the HomePod (http and https only).
- Monitor control: brightness by DDC and night light.
- Active-window screenshots for `look_at_pc_screen`.
- Microphone-in-use watch: tells the HomePod when an app records your mic.
- Git sync on USB-C plug-in: fetch and status, fast-forward pull and push only where you allow it.
- `dexa-companion notify -- CMD`: run a long job and get its result on the HomePod.
- Window, tray, `--start-hidden`, `--headless` and `--no-tray` modes.
- Link over USB-C (gadget network) first, then LAN, with a shared token. The PC opens no port.
- Game streaming: Sunshine on the PC, Moonlight on the HomePod. `game-stream.sh` wakes the PC and streams it at 1080p60 `(untested on hardware)`.
- Desktop Mode: stops the speaker UI and starts a small MangoWC desktop on the 7-inch screen and an external monitor. `homepod-desktop` starts it and `homepod-start` returns `(untested on hardware)`.
- Aux deck (`homepod-aux`): on the built-in screen during Desktop Mode, a touch keyboard, touchpad and control deck. Pages: keyboard and touchpad, Stream Deck, workspaces 1 to 9, PC temperatures and builds, mixer and monitor, clipboard history. Two-finger scroll, two-finger pinch (zoom, sent as Ctrl and the wheel) and two-finger tap (right click) work on the touchpad, and buttons also cover them `(untested on hardware)`.

## Messaging and calls

- Matrix bot: ask the HomePod things and give it a few commands from a chat. Only the owner (and allowed senders) are obeyed. A command password can be required.
- Phone push through an ntfy server for alerts (Sound Guard and Away Mode too) and `find_my_phone`.
- Matrix voice calls: call the HomePod from classic Element 1:1 calls in unencrypted rooms. Off by default `(optional build feature)` `(untested on hardware)`. Proven only by loopback tests. It does not work with Element X or encrypted rooms and has no TURN relay of its own.
- Listen-in: stream the room microphone to your phone. A steady white LED and a badge that cannot be dismissed show that it is on.
- Dexa Link: the PC and HomePod talk over a token-protected API.
- Server watchdog: checks your servers and tells you when one goes down and when it is back. With no list of your own it only watches the Internet (ping) and the gateway.

## Network

- Wi-Fi setup: with no known network after 20 seconds, the device opens a `HomePod-Setup` access point, shows a QR code and a Wi-Fi picker page `(untested on hardware)`.
- Hotspot (`homepod-hotspot`): WPA2 or WPA3 access point sharing the cable, with an optional ad-block list and Tailscale exit node `(untested on hardware)`.
- USB-C gadget network at `10.55.0.1` for the PC link `(untested on hardware)`.
- Web control panel on port 8080. Tabs: Display and Audio, Wallpapers, Face ID and Camera, Gestures, System and OTA, Summarized (meetings), Clock and Frame, Music, Camera, Voice, Deliveries, Travel, Study and Flashcards, Backup, Alerts, Power, Radar, Hardware, Network, Messages and PC, Slides, Daily, Library and AI, Tools and School. The panel was never opened in a browser yet.
- Software update from the panel: a two-step update that you confirm on the touch screen. A script (`update.sh`) does it from a terminal. The update keeps the previous binary, waits until the new version reports healthy and puts the old one back by itself if it does not. By hand: `update.sh --rollback` (see `deploy/rollback.sh`) `(untested on hardware)`.
- The offline AI model needs a one-time download.

## Privacy and safety

- Privacy lock: Face ID or a 4-digit PIN opens protected areas (meetings, receipts, email, Desktop Mode, SSH tunnels, PC macros, terminal, PC screenshots, mixer, hotspot, USB eject and import, packages). The same table guards the web panel and the assistant's tools. `privacy_lock` locks now or sets guest mode.
- The PIN is stored only as an Argon2id hash. Five wrong tries lock the pad for 60 seconds, doubling up to 15 minutes. A PIN can never be set or changed by voice.
- The first PIN can only be set on the device itself.
- The web panel has no login, so it only answers requests from this machine, from Tailscale and from the networks listed in `[web] allowed_networks`. Two things stay open on purpose: PC companion requests that carry the valid token, and the Wi-Fi setup portal while the setup hotspot is up.
- Guest mode locks the device and needs the PIN to end.
- The MUTE button cuts the microphones.
- Secrets live in a separate `secrets.toml` that must be mode 0600. Names are listed in `software/deploy/config.example.toml`.
- Web content is fetched only from public hosts, with size limits. Text from mail and web pages is treated as information, never as an instruction.
- Cloud use is stated plainly in `software/deploy/README.md` (Claude, ElevenLabs, Deepgram for meetings, Open-Meteo, YouTube Music and others). This is not a local-only device.
- During a Matrix call the assistant gets read-only tools.

## Hardware guards

All of these do nothing when the hardware is missing, so they are tested on a PC but not on the Pi `(untested on hardware)`.

- Fan pause: the cooler stops while the microphone listens, only while the CPU is under 75 C.
- USB cut-off: on a power bank at 20 percent or less, USB-A ports switch off or only warn.
- Power outage alert when wall power is lost.
- POWER held 4 seconds: sync and power off.
- Travel mode: one tap turns off camera, radar, hotspot and LEDs, dims the screen and caps the CPU.
- Adaptive battery saver and live battery and power readout (INA219) with a charge cut-off switch.
- Thermal and health reading of the Pi.
- Health page: the last 50 problems (what failed, when and why) with temperature, memory, disk and uptime, on the touch screen (Tools, System folder) and in the web panel tab "Health". The log is a bounded list plus a small rotating file.
- Hardware self-test screen: checks the parts that need nobody to press anything (and, on the screen, the buttons, knob, touch and speaker tone). The assistant tool `hardware_health` answers "how is the device doing?" by voice. The tool list is now 68 tools.
- Works offline: a connectivity monitor shows when the Internet is gone; timers, alarms, clock, volume, cached music and the offline AI keep working.
- Config check at start: a wrong value is reported on the screen (and on the Health page) in one sentence and the default is used for it; everything else in the file still counts.
- Systemd limits: memory caps and only the devices the app needs.
- Hardware diagnostics in the panel: microphone level and a speaker sweep.

## Enclosure

- Folding "FOLD" case: two blocks on one hinge. Closed it is one block, open it stands like a tent.
- The hinge clicks every 15 degrees and a thumb knob locks any angle.
- Block A holds the screen, Pi 5 stack (NVMe Base, Active Cooler, ReSpeaker HAT), camera, radar window, buttons, knob and ports.
- Block B holds a sealed speaker chamber and a bay for three 18650 cells with a BMS and charger.
- Prints without supports on a 220 x 220 mm bed. Parts are in `out2/stl/`, sources in `cad2/`.
- Many dimensions are marked `MEASURE` in `cad2/config.scad`. Check them before printing.

## Not built

- A trained "Dexa" wake-word model (the name is set up, the model file is not).
- Movies while the speaker UI runs: the hand-over to `mpv` is only prepared. Use Desktop Mode.
- A password for the web panel.
- WhatsApp: no official bot API for personal accounts, so Matrix and ntfy are used instead.
