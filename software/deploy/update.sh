#!/usr/bin/env bash
set -euo pipefail

# Dexa HomePod one-command OTA update for Raspberry Pi 5 (Raspberry Pi OS Bookworm).
# Usage: sudo ./update.sh [--no-pull] [--desktop] [--models] [--with-agy] [--build-mango] | --rollback
#   --desktop   build the desktop (winit) binary instead of the Pi DRM one
#   --rollback  put the previous version (kept by the last update) back and restart it; builds nothing
# The update keeps the previous binary and unit file (see rollback.sh), starts the new version and waits for it to
# be healthy; if it is not, the previous version is restored and started again, and the script says so.

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SOFTWARE_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
REPO_ROOT="$(cd "$SOFTWARE_DIR/.." && pwd)"
# shellcheck source=lib.sh
source "$SCRIPT_DIR/lib.sh"
# shellcheck source=rollback.sh
source "$SCRIPT_DIR/rollback.sh"

DO_ROLLBACK=0; DO_PULL=1; DO_MODELS=0; DO_AGY=0; DO_MANGO_BUILD=0
BUILD_FEATURES="--features pi --no-default-features"

for arg in "$@"; do
  case "$arg" in
    --no-pull) DO_PULL=0 ;;
    --desktop) BUILD_FEATURES="" ;;
    --models) DO_MODELS=1 ;;
    --with-agy) DO_AGY=1 ;;
    --build-mango) DO_MANGO_BUILD=1 ;;
    --rollback) DO_ROLLBACK=1 ;;
    *)
      echo "Unknown option: $arg" >&2
      echo "Usage: $0 [--no-pull] [--desktop] [--models] [--with-agy] [--build-mango] | --rollback" >&2
      exit 1
      ;;
  esac
done

if [[ $EUID -ne 0 ]]; then
  echo "Please run as root (sudo $0)" >&2
  exit 1
fi

if [[ $DO_ROLLBACK -eq 1 ]]; then
  rb_manual_rollback
  exit $?
fi

if [[ $DO_PULL -eq 1 ]] && [[ -d "$REPO_ROOT/.git" ]]; then
  echo "==> Pulling latest changes in $REPO_ROOT..."
  git -C "$REPO_ROOT" pull --ff-only
fi

echo "==> Building Homepot release binary ($SOFTWARE_DIR)..."
cd "$SOFTWARE_DIR"
if [[ -n "$BUILD_FEATURES" ]]; then
  # shellcheck disable=SC2086
  cargo build --release $BUILD_FEATURES
else
  cargo build --release
fi

BIN_PATH="$SOFTWARE_DIR/target/release/homepot"
if [[ ! -f "$BIN_PATH" ]]; then
  echo "Error: compiled binary not found at $BIN_PATH" >&2
  exit 1
fi

echo "==> Checking optional packages and repositories..."
for pkg in i2c-tools python3-picamera2 mpv uhubctl dnsmasq zram-tools foot fuzzel cliphist grim slurp \
           samba swaylock wl-clipboard brightnessctl playerctl pcmanfm chromium wlr-randr iw; do
  apt_optional "$pkg"
done
install_new_code_packages
add_log2ram_repo || warn "log2ram repository setup failed"
apt_optional log2ram
add_moonlight_repo || warn "moonlight-qt repository setup failed"
apt_optional moonlight-qt
install_mangowc "$DO_MANGO_BUILD" || warn "MangoWC not installed (see desktop/README.md)"

echo "==> Updating Python listener sidecar (if present)..."
if [[ -d "$SOFTWARE_DIR/listener" ]] && [[ -d /opt/homepot/listener ]]; then
  cp -r "$SOFTWARE_DIR/listener/"* /opt/homepot/listener/
  if [[ -x /opt/homepot/listener/.venv/bin/pip ]] && [[ -f /opt/homepot/listener/requirements.txt ]]; then
    /opt/homepot/listener/.venv/bin/pip install -q -r /opt/homepot/listener/requirements.txt
  fi
  if id -u homepot >/dev/null 2>&1; then
    chown -R homepot:homepot /opt/homepot/listener
  fi
fi

echo "==> Updating vision venv, zram and helper commands..."
setup_vision_venv || warn "vision venv setup failed"
[[ $DO_MODELS -eq 1 ]] && { download_models || warn "model download failed"; }
configure_zram || warn "zram setup failed"
mkdir -p /var/lib/homepot/Movies /var/lib/homepot/Series /var/lib/homepot/models /opt/homepot/bin
chown homepot:homepot /var/lib/homepot/Movies /var/lib/homepot/Series /var/lib/homepot/models 2>/dev/null || true
install -m 0755 "$SCRIPT_DIR/hotspot.sh" /usr/local/bin/homepod-hotspot
install -m 0755 "$SCRIPT_DIR/desktop/homepod-start" /usr/local/bin/homepod-start
install -m 0755 "$SCRIPT_DIR/desktop/homepod-desktop" /usr/local/bin/homepod-desktop
install_desktop_files
prepare_hotspot_dirs
install_hotspot_sudoers || warn "hotspot sudoers rule not installed"
[[ $DO_AGY -eq 1 ]] && { install_agy || warn "agy install failed"; }

echo "==> Installing binary and restarting homepot.service..."
RB_RESULT=0
if command -v systemctl >/dev/null 2>&1 && systemctl list-unit-files | grep -q '^homepot\.service'; then
  rb_snapshot   # keep the installed binary and unit for --rollback and for the automatic rollback below
  systemctl stop homepot.service || true
  install -m 0755 "$BIN_PATH" /usr/local/bin/homepot
  cp "$SCRIPT_DIR/homepot.service" /etc/systemd/system/homepot.service
  systemctl daemon-reload
  RB_STAMP="$(rb_new_stamp)"
  systemctl start homepot.service
  rb_verify_or_rollback "$RB_STAMP" || RB_RESULT=$?
  rm -f "$RB_STAMP"
  systemctl status --no-pager -l homepot.service || true
else
  rb_snapshot
  install -m 0755 "$BIN_PATH" /usr/local/bin/homepot
  echo "Installed $BIN_PATH to /usr/local/bin/homepot (systemd unit not active)."
fi

if [[ $RB_RESULT -ne 0 ]]; then
  echo "==> Update NOT applied (code $RB_RESULT): see the message above." >&2
  exit "$RB_RESULT"
fi

echo "==> Update complete."
if [[ ${#WARNINGS[@]} -gt 0 ]]; then
  echo "Warnings (${#WARNINGS[@]}):"
  printf '  - %s\n' "${WARNINGS[@]}"
fi
