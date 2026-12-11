# Changelog

Versions are simple: 0.1, 0.2, and so on. Newest first.

## Unreleased

- SSH quick commands: a server's lightning button runs uptime, disk space, memory, docker (only where it works), failed services or the last log lines, or your own saved commands, with one tap (key-only ssh, no tty, 20 s timeout, at most 64 KB of output), shown with exit code and time, Re-run and Terminal. Saved commands live with the server in `tunnels.json` (older files still load) and can also be edited in the web panel's SSH card.
- Meetings: a third tab "Ask" answers typed or spoken questions about that meeting from its summary and transcript (long transcripts: start, end and the parts that match the question, about 12k tokens; the meeting context uses prompt caching). Spoken questions get a spoken answer.
- Settings: segmented pickers (wake screen, sound) set the picked value directly; rows are more compact so General fits without scrolling, and a scrolling tab shows a hint at the bottom.
- Weather: a darker band behind the header on every sky, larger and bolder forecast icons, and rain, drizzle and snow icons that are easy to tell apart.
- Stream Deck: the default deck has an eighth tile, "Mute Mic" (PC macro `mic_mute`), so it fills a 4x2 grid. Saved decks are unchanged.
- PC simulator and desktop window draw with the software renderer by default (the GPU renderer drew the UI too big and shifted on a scale-1 Wayland monitor); `HOMEPOD_GPU=1` opts in to the GPU renderer. The Pi is unchanged.
- Slimmer and more useful: removed song lyrics, playback speed, alarm songs, split audio routing, network test, noise meter, wiki, special characters, QR scanner, car dashboard, login codes, price watch, language tutor, dictation, anti-oversleep (also the radar bed check), the health coach, Telegram and email reading / replies (`software/delete/removed-r5/REMOVED.md`; old config and state still load). Mirror is now a plain camera picture; Terminal and SSH sit on the main Tools grid. The 4th button is now the ACTION button (Settings > Modes: knob mode, Do Not Disturb, 5-minute timer, play/pause, next track, Bedtime, camera or screen off; `[buttons] aux_mode` still reads). Movies & TV can import videos from a USB stick (copy only, progress, cancel, space check, no eject while copying) and delete a title from the device. Sound Guard alerts go to the phone through ntfy. The screen is drawn on the GPU (`SLINT_BACKEND=linuxkms-software` forces software); the installer adds the GBM / EGL / GLES packages and the `render` group.
- Touch screen redesigned for the 1280x720 display: the layout is 400 logical px tall (scale 1.8), with larger text, touch targets of at least 44 logical px, a two-column full player, high/low and agenda, parcel and trip chips on the home screen, and play/next on the mini player. 800x480 and 480x320 use the same layout.
- Start screen with the "Dexa" wordmark until the home screen has data (at most 4 s); the first frame now draws only the wordmark. The log shows start-up times (`startup: first frame at … ms`). `HOMEPOD_OFFSCREEN=1` runs the app without a window, for timing.
- Golden screenshot test: 32 screens at 1280x720 compared with `software/homepod/tests/golden/` (frozen clock, fixed demo time, bundled fonts; skipped when `CI` is set). Screenshots are now the same on every run.
- New README screenshots, and the 3D model renders use the new home screen (`docs/images/ui/home_full.png`).
- Renamed everything from `homepot` to `homepod` (crate, binary, systemd unit `homepod.service`, user, `/etc/homepod`, `/var/lib/homepod`, `HOMEPOD_*` environment variables, Wi-Fi setup hotspot `HomePod-Setup`). Nothing was installed yet, so there is nothing to migrate.
- The web panel only answers requests from this machine, from Tailscale and from the networks in `[web] allowed_networks`. PC companion requests with the valid token and the Wi-Fi setup portal stay reachable.
- The calendar stays off until `[calendar] url` is set, and the server watchdog watches only the Internet and the gateway until you add your own servers.
- The config file is checked at start: a wrong value is shown on the screen and on the Health page, and the default is used for it.
- Hardware self-test screen, and the assistant tool `hardware_health` (68 tools now).
- Health page on the touch screen and in the web panel (tab "Health"): the last 50 problems with their cause, plus temperature, memory, disk and uptime.
- Works offline: the connectivity monitor shows when the Internet is gone, and timers, alarms, cached music and the offline AI keep working.
- Backups are compressed and limited in size (old ones are pruned). `homepod --restore-backup <archive> --to <folder>` unpacks one; before this change the command existed in the code but the binary did not call it.
- Updates keep the previous version and put it back automatically when the new one does not become healthy. By hand: `update.sh --rollback` (`deploy/rollback.sh`).
- Playback speed (0.75x to 2.0x) now also reaches the music player.
- WebDAV music sync (`[music_server]` kind `webdav`).
- Movies: the screen is handed over to Desktop Mode to play them and handed back afterwards.
- Aux deck: two-finger scroll and pinch on the touchpad.
- More tools sit behind the privacy lock: terminal, SSH tunnels, Desktop Mode, mixer, QR scan, hotspot, USB eject and parcels.
- Lyrics view in the player (one tap).
- Code: every feature has its own file (the big files are split into folders), dead code is removed, `cargo clippy -- -D warnings` is clean and now blocks in CI, and the workspace crates point to the `dexa-homepod` repository.
- GitHub Actions check on every push and pull request: format, lint, tests, the Pi build check and a Python syntax check.
- Secret check before every commit (`scripts/check-secrets.sh`, enabled through `.githooks/pre-commit`).
- `scripts/commit.sh` and `scripts/release.sh` for committing and releasing.
- `docs/ARCHITECTURE.md`: a diagram of the parts and how they talk.
- README: how to use your own wake word, and a "Working on it" section.

## 0.1.0 - 2026-12-10

First public version. Everything passes its tests on a desktop PC; nothing has run on the real hardware yet.

- HomePod app (Rust, Slint touch UI): voice assistant with the wake word "Dexa", music, timers and alarms, reminders, mail and calendar, parcels, notes, a study hub and a web panel.
- Wake word listener and camera helper (Python): microWakeWord detection, presence, gestures and QR codes. The "Dexa" wake model itself is not included.
- PC companion for Linux (tray app) and the `dexa_link` protocol between the PC and the HomePod.
- Aux deck: a touch keyboard, touchpad and control deck for Desktop Mode on the HomePod screen.
- Install and update scripts, a systemd service, Matrix and ntfy messages.
- 3D-printable folding enclosure (OpenSCAD files and STL files in `cad2/` and `out2/`).
