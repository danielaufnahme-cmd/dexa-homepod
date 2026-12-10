# Dexa companion for the PC (Arch Linux, Hyprland)

Native Rust + Slint app (`dexa-companion`) that links this PC with the Dexa HomePod. Code:
`software/pc_companion`, protocol: `software/dexa_link` (see its README for endpoints and messages).

## Install

```
software/deploy/pc/install_pc_companion.sh          # asks before each system change
software/deploy/pc/install_pc_companion.sh --help
```

It installs the helper packages (`ddcutil gammastep grim slurp zbar cliphist wl-clipboard libnotify git`),
builds and copies `dexa-companion` to `~/.local/bin`, writes a `.desktop` entry and the user unit
`dexa-companion.service`, and sets up Sunshine for game streaming (AUR `sunshine-bin`). Manual build:
`cargo build --release -p pc_companion`.

## Config

`~/.config/dexa-companion/config.toml` (mode 600) is created on first start. Set the key `token`
to the same pairing token as on the HomePod (`openssl rand -hex 24`). The companion needs no open
port: it connects to the HomePod on port 8080 (USB-C `http://10.55.0.1:8080` first, then `lan_url`).

* `[[macro]] id, label, command = [argv...]`: the macro deck. The HomePod sends only an id. Built-in ids:
  `lock`, `audio_switch`, `screenshot_to_qr` (needs `slurp grim zbar`), `restart` (`systemctl reboot`,
  refused unless `[restart] enabled = true`). A `[[macro]]` with a built-in id replaces its command.
* `[monitor.outputs.DP-4]` / `[monitor.outputs.HDMI-A-2]`: set `display = N` (or `bus = N`) from
  `ddcutil detect`. Without a number brightness is refused.
* `[clipboard] sync` (PC to HomePod) and `receive` (the HomePod may put text on this clipboard with `wl-copy`; on by default).
* `[open_url] enabled` (default on): the HomePod may open `http`/`https` links here with `xdg-open` (QR scanner "Open on PC", the `#later` / `#desktop` queue). Other schemes are refused and a notification is shown every time.
* `[mic_watch] enabled, interval_secs = 4, ignore = [...]`: tells the HomePod when an application records the microphone (`pw-dump`, or `pactl list source-outputs` as fallback); the HomePod's call sign follows it. Only metadata is read.
* `[screenshot] enabled`, `[notes] inbox = "~/Notes/Inbox"`.
* `[[repo]] path, auto_pull = false, auto_push = false`: checked with `git fetch` + `git status -sb` when the
  USB-C link appears. Pull is `--ff-only`; push is never forced.

Clipboard history needs `cliphist` to be fed by your session (`wl-paste --watch cliphist store`, usually in
the Hyprland config).

## Run

`dexa-companion` (window + tray), `dexa-companion --start-hidden` (tray only, what the service does),
`--headless` (no window), `--no-tray`. Closing the window hides it when the tray works, otherwise quits.

## Long-job notification

`dexa-companion notify -- <command...>` runs the command, passes its exit status through and tells the
HomePod the exit code and duration. If the HomePod is unreachable it only prints a short warning.

Fish (`~/.config/fish/conf.d/dexa.fish`):

```fish
function dx; dexa-companion notify -- $argv; end   # usage: dx cargo build --release
```

Bash/zsh: `alias dx='dexa-companion notify --'`. Automatic reporting of every long command is not built in (first version); use `dx` for the jobs you care about.

## Game streaming (Sunshine)

The script installs and enables Sunshine. Pair once: open `https://localhost:47990`, create the admin
user, start Moonlight on the HomePod, enter its PIN under "PIN". Allow from the HomePod only:
TCP 47984, 47989, 47990, 48010 and UDP 47998, 47999, 48000, 48002, 48010.

## Security

HTTP to the HomePod is unencrypted: the token, clipboard text and screenshots travel in clear text on
the LAN. Prefer USB-C or Tailscale. The token is never logged. Everything the HomePod can trigger is
defined in this config file; it can never send a command line.
