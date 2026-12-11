# Architecture

Everything runs on the Pi except the PC companion, which runs on your Linux PC. The `homepod` app is the centre: the other parts talk to it.

```mermaid
flowchart LR
    subgraph Pi["Raspberry Pi"]
        L["Wake word listener<br/>(Python)"]
        V["Vision sidecar<br/>(Python)"]
        H["homepod app<br/>(Rust, touch UI, web panel)"]
        A["Aux deck<br/>(Desktop Mode only)"]
        S["systemd + deploy scripts"]
    end
    PC["PC companion<br/>(tray app on your PC)"]
    B["Browser or phone<br/>(web panel)"]
    M["Matrix server"]
    N["ntfy server"]

    H -- "mic audio (stdin)" --> L
    L -- "wake events (JSON lines)" --> H
    V -- "presence, gestures, QR (JSON lines)" --> H
    H -- "request flag files" --> V
    B -- "HTTP :8080" --> H
    PC -- "HTTP :8080 events + token" --> H
    H -- "long-lived stream, one line per message" --> PC
    H -- "HTTPS, bot" --> M
    M -- "owner messages" --> H
    H -- "HTTPS push" --> N
    S -- "installs and starts" --> H
    S -- "starts instead of homepod" --> A
    A -. "optional: PC telemetry over HTTP" .-> PC
```

## The parts

- **homepod app** (`software/homepod/`): the speaker itself. Touch UI, voice, music, timers, services and the web panel on port 8080. It starts the two Python helpers and keeps them running.
- **Wake word listener** (`software/listener/`): `listener.py` reads 16 kHz audio from the app on stdin, runs a microWakeWord model, and prints one JSON line when it hears the wake word.
- **Vision sidecar** (`software/vision/`): `vision.py` reads the camera and prints JSON lines for presence, gestures, faces and QR codes. The app asks for extra work (live view, full-size photo) by writing small flag files into its data folder.
- **Web panel** (`software/homepod/src/services/web_panel/` and the `web_*.rs` files next to it): pages and API served by the app on port 8080. It answers this machine, Tailscale and the networks in `[web] allowed_networks` (`web_panel/access.rs`).
- **PC companion** (`software/pc_companion/`): a tray app on your Linux PC. It never listens: it sends requests to the HomePod and keeps one long response open, which is how the HomePod sends it things (chat, macros, brightness, screenshots).
- **dexa_link** (`software/dexa_link/`): the message types and the line format both sides share, plus the token header. The HomePod side is `software/homepod/src/services/link.rs`. Details: [software/dexa_link/README.md](../software/dexa_link/README.md).
- **Aux deck** (`software/aux_deck/`): touch keyboard, touchpad and control deck for Desktop Mode on the HomePod's own screen. It runs while `homepod` is stopped and runs local commands; it can show PC telemetry from a URL in its config.
- **systemd and deploy scripts** (`software/deploy/`): `install.sh` and `update.sh` set up the service (`homepod.service`), the config in `/etc/homepod/` and the helpers. See [software/deploy/README.md](../software/deploy/README.md).
- **Matrix and ntfy** (`software/homepod/src/services/matrix/`, `ntfy.rs`): the app is a Matrix bot (the owner writes to it, it answers and sends alerts) and pushes alerts to your phone through an ntfy server. Both are optional and off until configured.
- **Enclosure** (`cad2/`, `out2/`): the 3D-printed case. It has no link to the software.

## Code layout of the app (`software/homepod/src/`)

One feature per file. A feature that needs more than one file becomes a folder: `mod.rs` holds the entry point (`spawn`) and the shared types, the children hold the parts, and the tests sit next to the code in `tests.rs`.

- `main.rs`, `bus.rs` (events and commands every part shares), `config.rs` (settings, checked at start; its test compares the sections with `deploy/config.example.toml`), `gpio.rs`, `knob.rs`, `buttons.rs` (POWER, MUTE, MODE and the ACTION button, whose job is a Settings choice).
- `voice/`: microphone, wake word sidecar, speech to text, the assistant and text to speech.
- `tools/`: what the assistant can do (68 tools, one file per group).
- `ui/`: the Slint window. `mod.rs` holds `UiState`; `events.rs` maps bus events onto the window, `callbacks*.rs` map touches back to commands, `controller.rs` has its helpers, `run.rs` starts it. `simulator.rs`, `screenshots*.rs`, `offscreen.rs` and `demo_data.rs` are the simulator and the `--render-screenshots` renderer. `tools/` is the Tools area (lock, terminal, tunnels, movies and the USB import, alarms ...), `tools_demo/` its demo data, `school.rs`, `slides.rs`, `pack.rs`, `daily.rs` the other screens.
- `services/`: one file per feature. Folders: `matrix/` (bot, password gate, calls), `musicsync/` (library, Subsonic, WebDAV), `lectures/`, `meetings/`, `cinema/` (library, mpv, hand-over, delete), `usbimport.rs` (copy movies from a USB drive into the library), `slides/` (feed, cheat sheets, deck, markets), `radar/`, `backup/` (staging, archives, restore), `email/`, `studyhub_engine/`, `studyhub_tools/`, `power_save/`, `carry/`, `web_panel/`.
- `ui/*.slint` (in `software/homepod/ui/`), drawn on the Pi 5 GPU (`SLINT_BACKEND=linuxkms-software` forces software; screenshots and goldens use the software renderer): one file per screen or widget group; `slides.slint` only re-exports the slides, `overlays.slint` holds the small overlays.
