#!/usr/bin/env bash
set -euo pipefail

# Dexa HomePod setup for Raspberry Pi 5 (4 GB) on Raspberry Pi OS Bookworm (64-bit).
# Run as root: sudo ./install.sh [--models] [--wake-model PATH] [--with-agy] [--build-mango]
#   --wake-model P copy the "Dexa" wake model P (+ P.json) to /var/lib/homepod/models/dexa.tflite.
#                  Without it the installer looks for dexa.tflite next to itself (deploy/, deploy/models/,
#                  listener/, listener/models/) or in $DEXA_WAKE_MODEL, and warns if none is found.
#   --models       download efficientdet_lite0.tflite into /var/lib/homepod/models/
#   --with-agy     also install the Antigravity "agy" CLI (runs the vendor install script)
#   --build-mango  build MangoWC from source if no apt package exists
# Safe to run again: every step checks what is already there.

if [[ $EUID -ne 0 ]]; then
  echo "Please run as root (sudo $0)" >&2
  exit 1
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SOFTWARE_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
# shellcheck source=lib.sh
source "$SCRIPT_DIR/lib.sh"

DO_MODELS=0; DO_AGY=0; DO_MANGO_BUILD=0; WAKE_MODEL_SRC="${DEXA_WAKE_MODEL:-}"
while [[ $# -gt 0 ]]; do
  arg="$1"; shift
  case "$arg" in
    --wake-model)
      [[ $# -gt 0 ]] || { echo "--wake-model needs a file path" >&2; exit 1; }
      WAKE_MODEL_SRC="$1"; shift ;;
    --wake-model=*) WAKE_MODEL_SRC="${arg#--wake-model=}" ;;
    --models) DO_MODELS=1 ;;
    --with-agy) DO_AGY=1 ;;
    --build-mango) DO_MANGO_BUILD=1 ;;
    *) echo "Unknown option: $arg" >&2; echo "Usage: $0 [--models] [--wake-model PATH] [--with-agy] [--build-mango]" >&2; exit 1 ;;
  esac
done

# Copy the trained "Dexa" wake model (and its .json manifest) to where config.toml's wake_model points.
# $1 = explicit path (may be empty). Returns 1 with a clear message when no model is found.
install_wake_model() {
  local src="${1:-}" dest_dir=/var/lib/homepod/models c
  if [[ -n "$src" ]]; then
    [[ -f "$src" ]] || { echo "    Wake model not found: $src" >&2; return 1; }
  else
    for c in "$SCRIPT_DIR/dexa.tflite" "$SCRIPT_DIR/models/dexa.tflite" \
             "$SOFTWARE_DIR/listener/dexa.tflite" "$SOFTWARE_DIR/listener/models/dexa.tflite"; do
      [[ -f "$c" ]] && { src="$c"; break; }
    done
  fi
  if [[ -z "$src" ]]; then
    if [[ -s "$dest_dir/dexa.tflite" ]]; then
      echo "    Already installed: $dest_dir/dexa.tflite"; return 0
    fi
    echo "    No wake model shipped with this checkout. Train/copy dexa.tflite (+ dexa.tflite.json) and re-run with" >&2
    echo "    --wake-model /path/to/dexa.tflite (or put it next to install.sh)." >&2
    return 1
  fi
  [[ -s "$src" ]] || { echo "    Wake model is empty: $src" >&2; return 1; }
  mkdir -p "$dest_dir"
  install -m 0644 -o homepod -g homepod "$src" "$dest_dir/dexa.tflite"
  [[ -f "$src.json" ]] && install -m 0644 -o homepod -g homepod "$src.json" "$dest_dir/dexa.tflite.json"
  echo "    Installed $src -> $dest_dir/dexa.tflite"
}

echo "==> Installing system packages..."
apt-get update
apt-get install -y --no-install-recommends \
  alsa-utils bluez bluez-alsa-utils pipewire pipewire-alsa wireplumber \
  python3 python3-venv python3-pip yt-dlp ffmpeg ca-certificates curl gnupg \
  network-manager

echo "==> GPU renderer (Slint on the Pi 5 GPU through GBM/EGL/GLES; SLINT_BACKEND=linuxkms-software forces software)..."
# Runtime libraries, and the headers for building the app on the device (update.sh runs cargo build).
apt_required libgbm1 libegl1 libegl-mesa0 libgles2 libgbm-dev libegl-dev libgles-dev

echo "==> Installing Pi 5 hardware and desktop packages (each optional one may fail)..."
apt_required i2c-tools
for pkg in python3-picamera2 mpv uhubctl dnsmasq zram-tools foot fuzzel cliphist grim slurp \
           samba swaylock wl-clipboard brightnessctl playerctl pcmanfm chromium wlr-randr \
           libgpiod-dev iw rfkill wireless-tools rpi-eeprom usbmuxd ipheth-utils; do
  apt_optional "$pkg"
done

echo "==> Packages for the newer features (each optional)..."
install_new_code_packages

echo "==> Optional apt repositories (log2ram, moonlight-qt)..."
add_log2ram_repo || warn "log2ram repository setup failed"
apt_optional log2ram
add_moonlight_repo || warn "moonlight-qt repository setup failed"
apt_optional moonlight-qt

echo "==> MangoWC (Desktop Mode compositor)..."
install_mangowc "$DO_MANGO_BUILD" || warn "MangoWC not installed; Desktop Mode will not start (see desktop/README.md)"

echo "==> Creating service user 'homepod'..."
if ! id -u homepod >/dev/null 2>&1; then
  useradd --system --home-dir /var/lib/homepod --create-home homepod
fi
# Add groups that exist on this system (i2c, spi, gpio need Raspberry Pi OS; render = the GPU render node for the
# GPU renderer, also in the unit's SupplementaryGroups)
for g in audio video input gpio bluetooth i2c spi dialout render; do
  getent group "$g" >/dev/null 2>&1 && usermod -aG "$g" homepod
done

mkdir -p /etc/homepod /var/lib/homepod /opt/homepod /var/lib/homepod/models \
         /var/lib/homepod/Movies /var/lib/homepod/Series /opt/homepod/bin
chown -R homepod:homepod /var/lib/homepod

echo "==> Checking ReSpeaker 2-Mic HAT (WM8960)..."
if aplay -l 2>/dev/null | grep -qiE "seeed|wm8960|respeaker"; then
  echo "    ReSpeaker / WM8960 audio device detected."
else
  warn "ReSpeaker 2-Mic HAT (WM8960) not seen in 'aplay -l'. Add dtoverlay=seeed-2mic-voicecard (see below) and reboot."
fi

echo "==> Setting up Python listener sidecar venv..."
if [[ -d "$SOFTWARE_DIR/listener" ]]; then
  cp -r "$SOFTWARE_DIR/listener" /opt/homepod/
  python3 -m venv /opt/homepod/listener/.venv
  /opt/homepod/listener/.venv/bin/pip install --upgrade pip
  if [[ -f /opt/homepod/listener/requirements.txt ]]; then
    /opt/homepod/listener/.venv/bin/pip install -r /opt/homepod/listener/requirements.txt
  fi
  chown -R homepod:homepod /opt/homepod/listener
else
  echo "    Note: $SOFTWARE_DIR/listener not found; skipping venv install."
fi

echo "==> Setting up vision venv (/opt/homepod/vision/.venv, system site packages for picamera2)..."
setup_vision_venv || warn "vision venv setup failed"

if [[ $DO_MODELS -eq 1 ]]; then
  echo "==> Downloading efficientdet_lite0.tflite..."
  download_models || warn "model download failed"
fi

echo "==> Installing the Dexa wake-word model..."
install_wake_model "$WAKE_MODEL_SRC" || warn "wake-word model not installed: the listener will not start until /var/lib/homepod/models/dexa.tflite exists"

echo "==> Configuring 4 GB zram..."
configure_zram || warn "zram setup failed"

echo "==> Installing helper commands..."
install -m 0755 "$SCRIPT_DIR/hotspot.sh" /usr/local/bin/homepod-hotspot
install -m 0755 "$SCRIPT_DIR/desktop/homepod-start" /usr/local/bin/homepod-start
install -m 0755 "$SCRIPT_DIR/desktop/homepod-desktop" /usr/local/bin/homepod-desktop
install_desktop_files
echo "==> Hotspot sudoers rule (the service may run only the listed homepod-hotspot commands)..."
prepare_hotspot_dirs
install_hotspot_sudoers || warn "hotspot sudoers rule not installed: ad-block and exit-node switches in the panel will not work"

echo "==> Power helper (battery saver, carry modes, POWER button) and its sudoers rule..."
install -m 0755 "$SCRIPT_DIR/power.sh" /usr/local/bin/homepod-power
install_power_sudoers || warn "power sudoers rule not installed: the battery saver cannot change the CPU, radios, ports or power off"

echo "==> Battery life: NVMe sleep (ASPM, 10 min write-back) and 0.01 W shutdown (POWER_OFF_ON_HALT=1)..."
install -d -m 0755 /etc/homepod
configure_power_saving || warn "power saving setup did not finish"

echo "==> Installing config & secrets templates..."
if [[ ! -f /etc/homepod/config.toml ]]; then
  cp "$SCRIPT_DIR/config.example.toml" /etc/homepod/config.toml
  chown root:homepod /etc/homepod/config.toml
  chmod 0640 /etc/homepod/config.toml
fi

if [[ ! -f /etc/homepod/secrets.toml ]]; then
  cat > /etc/homepod/secrets.toml <<'EOT'
# Dexa HomePod secrets (chmod 0600, owned by homepod)
ANTHROPIC_API_KEY = ""
ELEVENLABS_API_KEY = ""
DEEPGRAM_API_KEY = ""
IMAP_PASSWORD = ""
CALENDAR_PASSWORD = ""
DEXA_LINK_TOKEN = ""
ELEVENLABS_VOICE_ID = ""
MUSIC_SERVER_PASSWORD = ""
DHL_API_KEY = ""
AVIATIONSTACK_API_KEY = ""
MATRIX_ACCESS_TOKEN = ""
MATRIX_USER_ID = ""
MATRIX_HOMESERVER = ""
NTFY_TOKEN = ""
NTFY_TOPIC = ""
MATRIX_CMD_PASSWORD_HASH = ""
EOT
  chown homepod:homepod /etc/homepod/secrets.toml
  chmod 0600 /etc/homepod/secrets.toml
fi

echo "==> Installing binary (if built) and systemd service..."
BIN_CANDIDATE="$SOFTWARE_DIR/target/release/homepod"
if [[ -f "$BIN_CANDIDATE" ]]; then
  install -m 0755 "$BIN_CANDIDATE" /usr/local/bin/homepod
else
  echo "    Note: Build first with 'cargo build --release --features pi --no-default-features'"
  echo "    and copy target/release/homepod to /usr/local/bin/homepod."
fi

cp "$SCRIPT_DIR/homepod.service" /etc/systemd/system/homepod.service
systemctl daemon-reload
systemctl enable homepod.service

if [[ $DO_AGY -eq 1 ]]; then
  echo "==> Installing agy CLI (explicit --with-agy)..."
  install_agy || warn "agy install failed"
fi

print_boot_config
echo
echo "==> Done! Edit /etc/homepod/config.toml and /etc/homepod/secrets.toml, then run:"
echo "    sudo systemctl start homepod"
if [[ ${#WARNINGS[@]} -gt 0 ]]; then
  echo
  echo "Warnings (${#WARNINGS[@]}):"
  printf '  - %s\n' "${WARNINGS[@]}"
fi
