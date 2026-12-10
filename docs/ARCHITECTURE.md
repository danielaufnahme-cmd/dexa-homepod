# Architecture

Everything runs on the Pi except the PC companion, which runs on your Linux PC. The `homepot` app is the centre: the other parts talk to it.

```mermaid
flowchart LR
    subgraph Pi["Raspberry Pi"]
        L["Wake word listener<br/>(Python)"]
        V["Vision sidecar<br/>(Python)"]
        H["homepot app<br/>(Rust, touch UI, web panel)"]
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
    S -- "starts instead of homepot" --> A
    A -. "optional: PC telemetry over HTTP" .-> PC
```

## The parts

- **homepot app** (`software/homepot/`): the speaker itself. Touch UI, voice, music, timers, services and the web panel on port 8080. It starts the two Python helpers and keeps them running.
- **Wake word listener** (`software/listener/`): `listener.py` reads 16 kHz audio from the app on stdin, runs a microWakeWord model, and prints one JSON line when it hears the wake word.
- **Vision sidecar** (`software/vision/`): `vision.py` reads the camera and prints JSON lines for presence, gestures, faces and QR codes. The app asks for extra work (live view, full-size photo) by writing small flag files into its data folder.
- **Web panel** (`software/homepot/src/services/web_*.rs`): pages and API served by the app on port 8080, for your browser or phone on the same network.
- **PC companion** (`software/pc_companion/`): a tray app on your Linux PC. It never listens: it sends requests to the HomePod and keeps one long response open, which is how the HomePod sends it things (chat, macros, brightness, screenshots).
- **dexa_link** (`software/dexa_link/`): the message types and the line format both sides share, plus the token header. The HomePod side is `software/homepot/src/services/link.rs`. Details: [software/dexa_link/README.md](../software/dexa_link/README.md).
- **Aux deck** (`software/aux_deck/`): touch keyboard, touchpad and control deck for Desktop Mode on the HomePod's own screen. It runs while `homepot` is stopped and runs local commands; it can show PC telemetry from a URL in its config.
- **systemd and deploy scripts** (`software/deploy/`): `install.sh` and `update.sh` set up the service (`homepot.service`), the config in `/etc/homepot/` and the helpers. See [software/deploy/README.md](../software/deploy/README.md).
- **Matrix and ntfy** (`software/homepot/src/services/matrix.rs`, `ntfy.rs`): the app is a Matrix bot (the owner writes to it, it answers and sends alerts) and pushes alerts to your phone through an ntfy server. Both are optional and off until configured.
- **Enclosure** (`cad2/`, `out2/`): the 3D-printed case. It has no link to the software.
