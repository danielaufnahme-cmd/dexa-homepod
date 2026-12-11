# Dexa HomePod

A self-built smart speaker with a 7-inch touch screen, on a Raspberry Pi 5. Say "Dexa" and ask for music, timers, the weather, your mail or your class notes. The software is a Rust app with small Python helpers for the wake word and the camera. The case is a 3D-printed folding enclosure: closed it is one block, open it stands like a tent.

<p align="center"><img src="docs/images/model_front.png" alt="The HomePod opened like a tent" width="720"></p>

## What it does

- Voice assistant with the wake word "Dexa", English, German and Czech quick commands
- Music, sleep sounds, Bluetooth and an offline music library (also from your own server over WebDAV)
- Timers, alarms with sunrise glow, reminders and a morning briefing
- Parcels, travel board, receipts, shopping list and calendar
- Meeting recorder and a study hub with flashcards and class notes
- Presence radar, camera, sound guard and a privacy lock
- Offline movies and series, copied from a USB stick for trips without Wi-Fi
- Companion app for a Linux PC, game streaming and a desktop mode
- Matrix messages and phone pushes through ntfy
- Health page, hardware self-test and a config check that shows problems on the screen
- The web panel only answers this machine and Tailscale (plus networks you list); updates roll back by themselves when the new version does not start

Full list, with notes on what is untested: [FEATURES.md](FEATURES.md).

## The screen

<table>
<tr>
<td><img src="docs/images/ui/home.png" width="300" alt="Home"></td>
<td><img src="docs/images/ui/pc.png" width="300" alt="PC slide"></td>
<td><img src="docs/images/ui/notifications.png" width="300" alt="Notifications"></td>
</tr>
<tr>
<td><img src="docs/images/ui/weather.png" width="300" alt="Weather"></td>
<td><img src="docs/images/ui/cheat_sheets.png" width="300" alt="Cheat sheets"></td>
<td><img src="docs/images/ui/stream_deck.png" width="300" alt="Stream deck"></td>
</tr>
<tr>
<td><img src="docs/images/ui/markets.png" width="300" alt="Markets"></td>
<td><img src="docs/images/ui/tools.png" width="300" alt="Tools"></td>
<td><img src="docs/images/ui/voice.png" width="300" alt="Voice"></td>
</tr>
</table>

These are rendered screenshots (1280 x 720) with demo data.

## The enclosure

<table>
<tr>
<td><img src="docs/images/model_closed.png" width="300" alt="Closed"></td>
<td><img src="docs/images/model_inside.png" width="300" alt="Inside"></td>
</tr>
<tr>
<td><img src="docs/images/model_ports.png" width="300" alt="Port side"></td>
<td><img src="docs/images/model_back.png" width="300" alt="Back with the printed speaker grille"></td>
</tr>
<tr>
<td colspan="2"><img src="docs/images/model_buttons.png" width="608" alt="The four top-edge buttons: power, mic mute, mode, action"></td>
</tr>
</table>

## Hardware

- Raspberry Pi 5, 4 GB, with the Active Cooler
- Pimoroni NVMe Base and a 512 GB NVMe drive
- Official Raspberry Pi 7" Touch Display 2
- ReSpeaker 2-Mic HAT
- PAM8610 amplifier and a speaker driver
- IMX219 camera
- HLK-LD2410C radar
- INA219 power monitor
- EC11 rotary knob and 4 buttons (POWER, MUTE, MODE and an ACTION button you assign in Settings)

## Try it on a desktop

You need a recent Rust toolchain. No Pi is needed.

```bash
cd software
cargo test                      # run all tests
```

Run the services and the web panel without a window, a microphone or GPIO:

```bash
cd software
HOMEPOD_NO_GPIO=1 HOMEPOD_NULL_AUDIO=1 \
HOMEPOD_DATA=/tmp/homepod-data HOMEPOD_WEB_BIND=127.0.0.1:8080 \
cargo run -p homepod -- --headless
```

Then open `http://127.0.0.1:8080`. Other options:

```bash
cargo run -p homepod -- --render-screenshots /tmp/shots   # PNGs of the screens, no window
cargo run -p homepod -- --simulator                       # interactive UI, no APIs
```

The screen tests compare 32 screens with the pictures in `software/homepod/tests/golden/`. After an intended UI change, regenerate them (from `software/`):

```bash
HOMEPOD_UPDATE_GOLDENS=1 cargo test -p homepod ui_events_and_callbacks_wire_correctly
```

`HOMEPOD_CONFIG` points to a `config.toml` (see `software/deploy/config.example.toml`). Without one, defaults are used. Keys for Claude, ElevenLabs and others go in `secrets.toml` next to it. Never commit that file.

## Install on the Pi

1. Flash Raspberry Pi OS Bookworm (64-bit) and boot the Pi.
2. Add the hardware lines that the installer prints to `/boot/firmware/config.txt`, then reboot.
3. Build and install: `cargo build --release --features pi --no-default-features`, then `cd software/deploy && sudo ./install.sh`.
4. Fill in `/etc/homepod/config.toml` and `/etc/homepod/secrets.toml`, then `sudo systemctl start homepod`.

The screen is drawn on the Pi's GPU (the installer adds the GBM / EGL / GLES packages and the `render` group). To force the software renderer, set `SLINT_BACKEND=linuxkms-software` for the service.

Update later with `sudo ./update.sh`; `sudo ./update.sh --rollback` puts the previous version back. Details, the PC companion and Desktop Mode: [software/deploy/README.md](software/deploy/README.md).

## Use your own wake word

The "Dexa" wake word model is not in this repo. The listener uses a microWakeWord model: a `.tflite` file plus its `.json` manifest. Such models are made with the microWakeWord project.

Name the files `dexa.tflite` and `dexa.tflite.json` (the manifest sits next to the model), then install them on the Pi:

```bash
cd software/deploy
sudo ./install.sh --wake-model /path/to/dexa.tflite
```

You can also set `DEXA_WAKE_MODEL=/path/to/dexa.tflite` instead of the option. The installer copies the model to `/var/lib/homepod/models/dexa.tflite`, which is what `wake_model` in `/etc/homepod/config.toml` points to. Without a model the listener does not start.

## Working on it

Once, after cloning, turn on the secret check that runs before every commit:

```bash
git config core.hooksPath .githooks
```

- `scripts/commit.sh "message"` shows the changes, checks for secrets, runs the tests (skip with `--no-test`), then commits and pushes.
- `scripts/release.sh 0.2.0` bumps the version, updates the changelog, tags `v0.2.0` and pushes.
- GitHub Actions runs format, lint, tests and the Pi build check on every push.
- What changed in each version: [CHANGELOG.md](CHANGELOG.md). How the parts fit together: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Print the enclosure

Parts, print settings and the assembly order are in [cad2/README.md](cad2/README.md). The STL files are in [out2/stl/](out2/stl/). They fit a 220 x 220 mm bed. Some sizes in `cad2/config.scad` are marked `MEASURE`: check them before printing.

## Status

The software passes its tests on a desktop PC. It has not yet run on the real hardware. Matrix voice calls are an optional build feature and are off by default.

## Licence

MIT. See [LICENSE](LICENSE).
