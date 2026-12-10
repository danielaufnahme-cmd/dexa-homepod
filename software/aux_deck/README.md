# aux_deck (`homepod-aux`)

Touch keyboard, touchpad and control deck for the HomePod's built-in 7" screen (1280x720) while Desktop Mode (MangoWC) runs on an external monitor. Input is injected through `/dev/uinput` (a virtual keyboard and a virtual mouse). Without access to it the app still runs and shows "input not available".

Pages (tabs at the top): keyboard + touchpad, Stream Deck, workspaces 1-9, PC temps and build monitor, mixer + monitor, clipboard history. The look follows the HomePot theme (`homepot/ui/theme.slint`; fonts are taken from `homepot/assets/fonts` at build time).

The workspace tiles show the current workspace and the window count of each, read every second while that page is open with `mmsg get all-monitors` (read-only MangoWC IPC; the deck's own `--output` is skipped). Without `mmsg` / MangoWC the tiles are plain numbers.

## Build and run

    cargo build --release -p aux_deck          # binary: target/release/homepod-aux
    homepod-aux --windowed                     # development window
    homepod-aux --output DSI-1                 # fullscreen on the built-in screen
    homepod-aux --render-screenshots /tmp/aux  # PNG of every page, no window, no input
    cargo test -p aux_deck

Needs access to `/dev/uinput` (group `input`; `deploy/lib.sh` installs the udev rule). Optional tools used by the pages: `wpctl`, `ddcutil`, `gammastep`, `cliphist`, `wl-copy`, `curl`, `wtype`, `mmsg` (MangoWC).

## `~/.config/homepod-aux/deck.toml`

    pc_url = "http://homepot:8080/api/pc"            # the HomePod: GET, JSON with telemetry.cpu_temp_c / gpu_temp_c
    pc_token = "secret"                             # the HomePod pairing token (DEXA_LINK_TOKEN), sent as X-Dexa-Token
    repo_dir = "~/code/notes"                       # for the default Git pull / push tiles
    qr_cmd = ["homepod-screenshot-qr"]              # the "Screenshot to QR" tile
    unicode_method = "uinput"                       # or "wtype" (runs unicode_cmd + the character)
    unicode_cmd = ["wtype"]
    repeat_delay_ms = 400
    repeat_interval_ms = 40

    [[tile]]                                        # replaces the default tiles when present
    label = "Snip"
    color = "#7fb3e0"                               # optional: icon colour (the tile stays neutral)
    keys = "SUPER+SHIFT+S"                          # or: command = ["foot"]; confirm = true asks first (marked "Confirm")
