# Dexa HomePod

DIY smart speaker (product name "Dexa HomePod"; paths, binary and unit stay `homepod`) on:

- Raspberry Pi 5 (4 GB), Pimoroni NVMe Base + 512 GB NVMe, `eth0` gigabit, second Micro-HDMI for an external monitor
- Official 7" Touch Display 2 (DSI, 720x1280 native portrait, rotated 90 degrees to 1280x720 landscape)
- ReSpeaker 2-Mic HAT (WM8960 + 3 APA102 LEDs on SPI), IMX219 CSI camera
- Buttons POWER=GPIO17, MUTE=GPIO27, MODE=GPIO22, ACTION=GPIO6 (its job is chosen in Settings > Modes; config key `[buttons] action`, an older `aux_mode` still works); EC11 knob CLK=23 DT=24 SW=25
- HLK-LD2410C radar (OUT=GPIO16, UART `/dev/ttyAMA0` at 256000 baud)
- INA219 battery monitor (I2C 0x40 on `/dev/i2c-1`), D4184 charge cut-off MOSFET on GPIO26
- USB-C gadget (`dwc2` + CDC-NCM, 10.55.0.1/24)

## Architecture Overview

HomePod runs as a **single Rust binary** (`homepod`) plus a tiny offline Python wake-word / sound-guard sidecar (`listener/`):

- **Shared Bus (`src/bus.rs`)**: `Event` (broadcast to UI & services) and `Command` (broadcast to owners).
- **UI (`ui/`, `src/ui/`)**: Slint 1.18 drawn on the GPU (FemtoVG over GBM/EGL/GLES) on DRM/KMS (`--features pi`) or in a desktop winit window (`--features desktop`); without GL it falls back to software, and `SLINT_BACKEND=linuxkms-software` forces software on the Pi. Screenshots and golden tests use the software renderer.
- **Voice & Buttons (`src/voice/`, `src/buttons.rs`, `listener/`)**: Local microWakeWord ("Dexa") & sound classification sidecar -> ElevenLabs Scribe STT -> Claude (`claude-sonnet-5-5`) with tool use -> ElevenLabs TTS streaming in Dexa's cloned voice.
- **Services & Tools (`src/services/`, `src/tools/`)**:
  - **Music (`music.rs`)**: `geonix-player` + `geonix-yt` (YouTube Music search, stream URLs, taste radio, 200-entry play history) + procedural low-RAM WAV sleep sounds (`rain`, `brown_noise`, `white_noise`, `ocean`, `forest`) with fade-out timer.
  - **Timers / Alarms / Reminders (`timers.rs`)**: 1s tick loop, music wake-up alarms, morning briefing trigger, 9-min snooze, persisted in `timers.json`.
  - **Morning Briefing (`briefing.rs`)**: Open-Meteo weather + today's ICS calendar + pure-Rust RSS headlines -> spoken summary + optional morning music.
  - **Memory (`memory.rs`)**: Personal facts CRUD in `memory.json`, injected into Claude's system context.
  - **Calendar (`calendar.rs`)**: Read-only ICS/CalDAV fetcher & pure-Rust RFC 5545 parser.
  - **Email (`email/`)**: Read-only IMAP-over-TLS (`tokio-rustls` + `webpki-roots`) for the parcel tracker, capped at 4000 chars.
  - **Modes (`modes.rs`)**: Live translator + on-screen captions.
  - **Recipes (`recipe.rs`)**: a recipe URL -> strips HTML to <=12 KB -> Claude extracts structured steps & timers -> step navigation auto-starts step timers.
  - **Sound Guard and Away Mode alerts (`alerts.rs`)**: `SoundAlert` events go to the phone through ntfy (Away Mode: also Matrix and a camera frame in the alert log).
  - **Movies & TV (`cinema/`, `usbimport.rs`)**: offline player over mpv; Delete removes a title from the device only; USB import copies videos from a USB stick / SD card reader into `[movies] movies_dir` / `series_dir` (temp name + rename, cancel removes the partial file, 1 GB must stay free, the drive cannot be ejected while it copies).
  - **Welcome Home Presence (`presence.rs`)**: Polls `/proc/net/arp` (+ short TCP probe) with arrival/departure hysteresis.
  - **Bluetooth (`bluetooth.rs`)**: `bluetoothctl` wrapper for pairing headphones/speakers and A2DP sink mode.
  - **Dexa PC Link (`dexa_link.rs`)**: HTTP JSON bridge to your PC Dexa instance (`open_email`, `play_on_pc`, `list_playlists`).
  - **Settings (`settings.rs`)**: Persisted UI settings + Open-Meteo city geocoding.

## Setup on Raspberry Pi OS Bookworm (64-bit)

1. Flash **Raspberry Pi OS Bookworm (64-bit)** to the NVMe (or SD card) and boot.
2. Add the hardware lines to `/boot/firmware/config.txt` (the installer prints them, it never edits the file), then reboot:
   ```ini
   # USB-C gadget (CDC-NCM, 10.55.0.1/24)
   dtoverlay=dwc2
   # ReSpeaker 2-Mic HAT (WM8960)
   dtoverlay=seeed-2mic-voicecard
   # INA219 (I2C) and APA102 LEDs (SPI)
   dtparam=i2c_arm=on,spi=on
   # LD2410C radar UART
   enable_uart=1
   # Touch Display 2: auto-detected on Pi 5. Add this explicit line only if the panel is not
   # detected or you want the 90 degree rotation set in firmware:
   dtoverlay=vc4-kms-dsi-ili9881-7inch,rotation=90
   ```
3. Build on the Pi (or cross-compile):
   ```bash
   cargo build --release --features pi --no-default-features
   ```
   Matrix voice calls are an opt-in build feature (adds WebRTC and Opus; libopus is built from bundled source, so the build needs `cmake` and a C compiler: `sudo apt install cmake build-essential`):
   ```bash
   cargo build --release --features pi,calls --no-default-features
   ```
   Without `calls` the bot rejects incoming calls with a polite text. With it, the owner can call the HomePod
   from a legacy 1:1 Matrix call (Element Web/Desktop, classic Element iOS/Android; NOT Element X / Element Call)
   in an unencrypted room; settings are under `[matrix]` in `config.example.toml`. Calls need UDP out to the
   internet; behind a strict (symmetric) NAT they only work if the caller's homeserver offers TURN.
4. Run the installer (safe to re-run):
   ```bash
   cd software/deploy
   sudo ./install.sh              # add --models, --build-mango, --with-agy as needed
   ```
   It installs the apt packages (optional ones only warn), the log2ram and moonlight-qt apt repositories,
   MangoWC (apt package if one exists, otherwise `--build-mango` builds it), the vision venv
   `/opt/homepod/vision/.venv`, 4 GB zram, `/var/lib/homepod/Movies` and `Series`, and these commands:
   `homepod-hotspot`, `homepod-desktop`, `homepod-start`, `homepod-screenshot-qr` (region screenshot to clipboard, or `--url` for a QR to fetch it on a phone), the GPU renderer packages (`libgbm1 libegl1 libegl-mesa0 libgles2`, and `libgbm-dev libegl-dev libgles-dev` for building on the Pi; the `homepod` user joins the `render` group, also in the unit's `SupplementaryGroups`), builds and installs `homepod-aux` (if cargo is available to the login user), installs the hotspot sudoers rule and the packages the newer features call (`kiwix-tools udisks2 pipewire-bin pulseaudio-utils ddcutil gammastep rsync man-db qrencode libnotify-bin python3-opencv python3-pyzbar`; llama.cpp is not packaged and is only a note).
   - `--models` downloads `efficientdet_lite0.tflite` into `/var/lib/homepod/models/`.
   - `--wake-model /path/to/dexa.tflite` copies the trained "Dexa" wake-word model (and `dexa.tflite.json` next to it, if present) to `/var/lib/homepod/models/dexa.tflite`, which is what `wake_model` in `config.example.toml` points at. Without the flag the installer looks for `dexa.tflite` next to `install.sh` (`deploy/`, `deploy/models/`, `listener/`, `listener/models/`) or in `$DEXA_WAKE_MODEL`; if none is found it prints a warning and the listener cannot start until the file exists. The model is not part of the repo by default.
   - `--with-agy` runs the Antigravity CLI installer (`curl ... | bash`); it never runs without the flag.
5. Edit `/etc/homepod/config.toml` and `/etc/homepod/secrets.toml` (keep `secrets.toml` at `chmod 0600`).
   New sections (`[knob]`, `[radar]`, `[matrix]`, `[ntfy]`, `[watchdog]`, `[offline_ai]`, `[movies]`, `[desktop]`) are commented in `config.example.toml`.
6. Start the service:
   ```bash
   sudo systemctl start homepod
   journalctl -u homepod -f
   ```

`homepod.service` limits memory to `MemoryHigh=900M` / `MemoryMax=1400M` and allows only the devices
the app needs (DRM, input, sound, GPIO, I2C, SPI, `/dev/ttyAMA0`, camera). If a new device is added, add a
`DeviceAllow=` line.

## Commands

| Command | What it does |
|---|---|
| `sudo homepod-hotspot on [ssid] [password]` / `off` / `status` | WPA2 (or WPA3 with `HOTSPOT_SECURITY=wpa3`) access point on `wlan0`, sharing `eth0`; `status` lists clients. Defaults from `/etc/homepod/hotspot.env` |
| `sudo homepod-hotspot adblock on\|off\|refresh` | dnsmasq ad-block list (`ADLIST_URL` in `hotspot.env`) for the hotspot and the USB-C gadget `usb0` |
| `sudo homepod-hotspot exit-node on\|off` | Tailscale exit node toggle |
| `homepod-desktop` | Stop `homepod` and start the MangoWC desktop (see `desktop/README.md`) |
| `homepod-start` | End the desktop and start `homepod` again (works over SSH) |
| `desktop/game-stream.sh` | Wake the PC and stream it with Moonlight at 1080p60 |

`homepod-hotspot up <ssid> <password>` and `down` still work without root for the built-in Wi-Fi setup
(they go through NetworkManager's polkit rules); every other subcommand requires root.

**Hotspot sudoers rule.** `install.sh` / `update.sh` write `/etc/sudoers.d/homepod-hotspot` (checked with `visudo -cf` first, mode 0440): the `homepod` user may run exactly `homepod-hotspot status`, `adblock on|off|refresh` and `exit-node on|off` as root, nothing else. For that, `homepod.service` has `NoNewPrivileges=false` (sudo is setuid) and a few `-` ReadWritePaths for the helper (`/var/lib/homepod-adblock`, `/etc/NetworkManager/dnsmasq-shared.d`, `/etc/sysctl.d`). `hotspot.sh` checks its arguments strictly, ignores `hotspot.env` unless it is root-owned and not group/other-writable, and keeps the ad-block list in the root-owned `/var/lib/homepod-adblock`. To switch it off, delete the sudoers file and set `NoNewPrivileges=true` again.

**Desktop Mode sudoers rule.** `install.sh` / `update.sh` also write `/etc/sudoers.d/homepod-desktop-service` (`visudo -cf` first, mode 0440): the `homepod` user may run exactly `/usr/local/bin/homepod-desktop --from-service` as root. The Tools -> Desktop button uses it; the helper hands over to a transient systemd unit (`homepod-desktop-session`) so it survives stopping `homepod`, and starts MangoWC as the login user recorded in `/opt/homepod/desktop/user`. There is deliberately no way back from the screen: run `homepod-start` from a terminal or SSH.

**Who can reach the web panel.** The panel (port 8080) has no login. It answers only connections from this device (127.0.0.0/8, ::1) and from Tailscale (100.64.0.0/10, fd7a:115c:a1e0::/48); every other address gets `403`, and the refusal is logged at most once a minute per address. The address is the one of the TCP connection: `X-Forwarded-For` and other headers are ignored. Add more networks (for example the Ethernet subnet) with `[web] allowed_networks = ["192.168.1.0/24"]` in `config.toml`. Two exceptions stay open from any address: the PC companion link calls (`GET /api/status`, `GET /api/link/stream`, `POST /api/link/event`) when they carry the valid `X-Dexa-Token`, and, only while the Wi-Fi setup hotspot is on, the setup page for clients of the hotspot network 192.168.4.0/24 (`GET /`, `/setup`, `/api/wifi/scan`, `POST /api/wifi/connect`, and the captive-portal probes that only redirect to `/setup`). Phones and laptops on the home Wi-Fi therefore need Tailscale (or an `allowed_networks` entry) to open the panel.

**Config check at start.** `homepod` checks `config.toml` when it starts: unknown sections or keys, wrong types and out-of-range values (pins, ports, percentages, times, URLs, `allowed_networks`) are replaced by the default for that key only, listed in the log, shown on the screen (a toast and a notification card) and listed as `config_problems` in `GET /api/status` of the panel. A file that does not parse at all makes the speaker start on all defaults. The calendar has no built-in server: with an empty `[calendar] url` the screen and the assistant say "no calendar set up".

**Privacy lock and the panel.** The panel has no login, so the first PIN can only be set from the device itself (open the panel at `http://127.0.0.1:8080` there); from another device a PIN can only be changed or removed with the current PIN.

## Privacy Disclosure (Cloud APIs Used)

- **Offline / Local only**: Wake word detection ("Dexa"), Sound Guard audio classification, procedural sleep sounds, Wi-Fi presence (`/proc/net/arp`), timers/alarms/memory persistence, and Bluetooth control stay completely local.
- **Cloud APIs contacted when invoked**:
  - **Anthropic Claude API** (`api.anthropic.com`): Receives transcribed voice commands, memory context, tool results, and stripped recipe web page text when extracting recipes.
  - **ElevenLabs** (`api.elevenlabs.io`): Speech-to-text (Scribe) for recorded utterances after wake word, and text-to-speech for spoken answers.
  - **Deepgram** (`api.deepgram.com`): Only while the meeting recorder is used. Each 45-second audio chunk of a recording is sent for transcription (nova-3); the transcript then goes to Claude for the summary. Audio stays on the device in `<data dir>/meetings/` unless "Remove the audio after the summary" is on.
  - **ip-api.com / ipinfo.io**: Rough location from the internet address, only when Auto location is on.
  - **Open-Meteo** (`api.open-meteo.com`, `geocoding-api.open-meteo.com`): Weather forecasts and city geocoding (no API key).
  - **YouTube Music** (`geonix-yt` + `yt-dlp`): Music search, stream URLs and recommendations.
  - **ntfy** (your `[ntfy] server`): Sound Guard, Away Mode and other alerts as phone pushes (only if `[ntfy]` is configured).
  - **Your own servers**: Calendar ICS/CalDAV, IMAP email server (parcel mails), RSS feeds, and LAN Dexa PC (`dexa_link`).

## WhatsApp Bot Options (Why Personal-Account Bots Aren't Built)

WhatsApp **does not provide an official bot API for personal WhatsApp accounts**. Automated bots logging into a personal account via reverse-engineered WhatsApp Web protocols (e.g., Baileys / whatsmeow / whatsapp-web.js) violate WhatsApp's Terms of Service and frequently result in **account bans or phone-number blocks**.

Supported alternatives if you want WhatsApp integration later:
1. **Official WhatsApp Cloud API (Meta Business Platform)**: Free tier for user-initiated conversations, requires a Meta developer app and a dedicated phone number (cannot share your personal WhatsApp app number).
2. **Twilio / MessageBird WhatsApp Sandbox**: Quick webhook bridge using a dedicated sandbox/business number.
3. **Matrix / Beeper bridge (self-hosted)**: Bridges WhatsApp to a local Matrix server, though still relies on WhatsApp Web session linking under the hood.

For HomePod, **Matrix** (chat with the device) and **ntfy** (phone pushes, e.g. Sound Guard alerts) are built in instead.

## Pi Hardware Verification Checklist

Items requiring physical Raspberry Pi 5 hardware, live API keys, or external devices (mark verified on target hardware):

- [ ] **DRM Display & Touch**: `homepod` renders the 1280x720 Slint UI onto `/dev/dri/card*` with the GPU renderer (and with `SLINT_BACKEND=linuxkms-software`) and wakes on touchscreen tap.
- [ ] **USB movie import**: a stick with videos shows "USB drive found"; import, cancel and Delete work; Eject USB refuses while it copies.
- [ ] **Backlight Sysfs**: `/sys/class/backlight/*/brightness` responds to night mode and `device_settings` brightness changes.
- [ ] **ReSpeaker 2-Mic HAT + Amp**: `aplay -l` and `arecord -l` show WM8960; wake word "Dexa" triggers recording, ElevenLabs STT/TTS plays cleanly through speaker, and `Command::Duck` lowers music volume to 25%.
- [ ] **GPIO Side Buttons**: `POWER` (17), `MUTE` (27, toggles mic), `MODE` (22, cycles `Off -> TouchWake -> AlwaysOn`) and `ACTION` (6, does what Settings > Modes says) trigger reliably; the EC11 knob (23/24/25) changes volume.
- [ ] **Bluetooth Audio & A2DP Sink**: `bluetoothctl` connects headphones/speakers and accepts phone A2DP audio when `sink_on` is enabled.
- [ ] **Live Cloud Credentials**: `ANTHROPIC_API_KEY`, `ELEVENLABS_API_KEY`, `IMAP_PASSWORD`, `CALENDAR_PASSWORD` and `NTFY_TOKEN` tested end-to-end.
- [ ] **Wi-Fi Presence**: `/proc/net/arp` detects arrival/departure of configured `phone_ip` / `phone_mac`.
- [ ] **RAM Footprint**: `systemctl status homepod` stays `< 900 MB` RSS under idle and active music playback.
- [ ] **Radar, power, camera**: LD2410C reports on `/dev/ttyAMA0`, INA219 answers at I2C 0x40, charge cut-off on GPIO26 switches, IMX219 opens through picamera2.
- [ ] **Desktop Mode**: `homepod-desktop` brings up MangoWC on the DSI panel (and an HDMI monitor), `homepod-start` returns to the HomePod UI.
- [ ] **USB-C gadget**: `usb0` comes up as 10.55.0.1/24 when connected to a PC.
