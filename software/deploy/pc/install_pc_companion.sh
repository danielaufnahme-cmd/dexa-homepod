#!/usr/bin/env bash
# Install the Dexa companion on this Arch Linux PC (user-level; sudo only for pacman).
# Never run by the build or by tests. Every system-changing step asks first unless --yes.
#
#   ./install_pc_companion.sh [--yes] [--no-deps] [--no-sunshine] [--no-service] [--help]
set -euo pipefail

YES=0 DEPS=1 SUNSHINE=1 SERVICE=1
for a in "$@"; do
  case "$a" in
    --yes|-y) YES=1 ;;
    --no-deps) DEPS=0 ;;
    --no-sunshine) SUNSHINE=0 ;;
    --no-service) SERVICE=0 ;;
    -h|--help) sed -n '2,5p' "$0"; exit 0 ;;
    *) echo "unknown option: $a" >&2; exit 2 ;;
  esac
done

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
WORKSPACE="$(cd "$HERE/../.." && pwd)"
BIN_DIR="$HOME/.local/bin"
UNIT_DIR="$HOME/.config/systemd/user"
APP_DIR="$HOME/.local/share/applications"

say() { printf '==> %s\n' "$*"; }
warn() { printf 'WARNING: %s\n' "$*" >&2; }

ask() { # ask "question"  -> 0 if yes
  [[ "$YES" == 1 ]] && return 0
  local r; read -r -p "$1 [y/N] " r || return 1
  [[ "$r" == [yY]* ]]
}

# ---- 1. Packages -----------------------------------------------------------
PKGS=(ddcutil gammastep grim slurp zbar cliphist wl-clipboard libnotify git)
if [[ "$DEPS" == 1 ]]; then
  missing=()
  for p in "${PKGS[@]}"; do pacman -Qi "$p" >/dev/null 2>&1 || missing+=("$p"); done
  if ((${#missing[@]})); then
    say "Missing packages: ${missing[*]}"
    if ask "Install them with 'sudo pacman -S --needed'?"; then
      sudo pacman -S --needed "${missing[@]}"
    else
      warn "skipped; features that need them (brightness, night light, screenshots, clipboard) will not work"
    fi
  else
    say "All helper packages are installed (${PKGS[*]})"
  fi
fi
command -v cargo >/dev/null 2>&1 || { echo "cargo (Rust) is required: sudo pacman -S rust" >&2; exit 1; }

# ---- 2. Build and install the binary ---------------------------------------
say "Building dexa-companion (release) in $WORKSPACE"
(cd "$WORKSPACE" && cargo build --release -p pc_companion)
mkdir -p "$BIN_DIR"
install -m 755 "$WORKSPACE/target/release/dexa-companion" "$BIN_DIR/dexa-companion"
say "Installed $BIN_DIR/dexa-companion"
case ":$PATH:" in *":$BIN_DIR:"*) ;; *) warn "$BIN_DIR is not in PATH" ;; esac

# ---- 3. Desktop entry -------------------------------------------------------
mkdir -p "$APP_DIR"
cat > "$APP_DIR/dexa-companion.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Dexa companion
Comment=Link this PC with the Dexa HomePod
Exec=$BIN_DIR/dexa-companion
Icon=audio-speakers
Categories=Utility;AudioVideo;
Terminal=false
DESKTOP
say "Wrote $APP_DIR/dexa-companion.desktop"

# ---- 4. User service --------------------------------------------------------
if [[ "$SERVICE" == 1 ]]; then
  mkdir -p "$UNIT_DIR"
  cat > "$UNIT_DIR/dexa-companion.service" <<UNIT
[Unit]
Description=Dexa HomePod companion
After=graphical-session.target
PartOf=graphical-session.target

[Service]
ExecStart=$BIN_DIR/dexa-companion --start-hidden
Restart=on-failure
RestartSec=5

[Install]
WantedBy=graphical-session.target
UNIT
  say "Wrote $UNIT_DIR/dexa-companion.service"
  systemctl --user daemon-reload
  if ask "Enable and start dexa-companion.service now?"; then
    systemctl --user enable --now dexa-companion.service
  else
    say "Not enabled. Later: systemctl --user enable --now dexa-companion.service"
  fi
fi

# ---- 5. ddcutil access ------------------------------------------------------
if command -v ddcutil >/dev/null 2>&1; then
  if ! id -nG | tr ' ' '\n' | grep -qx i2c; then
    warn "you are not in the 'i2c' group, so ddcutil may need root. To fix:"
    echo "    sudo usermod -aG i2c \$USER   (then log out and in), and: echo i2c-dev | sudo tee /etc/modules-load.d/i2c-dev.conf"
  fi
  echo "    Find the display numbers with: ddcutil detect   (put them into config.toml [monitor.outputs.*])"
fi

# ---- 6. Sunshine (game streaming to the HomePod's Moonlight) -----------------
if [[ "$SUNSHINE" == 1 ]]; then
  if ! command -v sunshine >/dev/null 2>&1; then
    # Package source: the AUR packages 'sunshine' (builds from LizardByte/Sunshine) or
    # 'sunshine-bin' (their release binary). Docs: https://docs.lizardbyte.dev/projects/sunshine/
    helper=""
    for h in paru yay; do command -v "$h" >/dev/null 2>&1 && { helper="$h"; break; }; done
    if [[ -n "$helper" ]] && ask "Install Sunshine from the AUR with $helper (package: sunshine-bin)?"; then
      "$helper" -S --needed sunshine-bin
    else
      warn "Sunshine not installed. Install the AUR package 'sunshine-bin' (or 'sunshine') yourself, then re-run this script."
    fi
  fi
  if command -v sunshine >/dev/null 2>&1; then
    if ask "Enable the Sunshine user service (systemctl --user enable --now sunshine)?"; then
      systemctl --user enable --now sunshine.service
    fi
    cat <<'SUN'

Sunshine pairing with the HomePod's Moonlight:
  1. Open https://localhost:47990 once, create the Sunshine admin user.
  2. On the HomePod start Moonlight and add this PC; it shows a 4-digit PIN.
  3. In the Sunshine web UI open "PIN" and enter it.
  4. Allow these ports from the HomePod only (USB-C 10.55.0.0/24 or your LAN):
       TCP 47984 47989 47990 48010      UDP 47998 47999 48000 48002 48010
     e.g. with ufw:  sudo ufw allow from 10.55.0.0/24 to any port 47984,47989,47990,48010 proto tcp
                     sudo ufw allow from 10.55.0.0/24 to any port 47998,47999,48000,48002,48010 proto udp
  5. Sunshine needs access to /dev/uinput for input; see its docs if the mouse/keyboard do not work.
SUN
  fi
fi

cat <<DONE

Next steps:
  1. Start the app once (or log in again): it creates ~/.config/dexa-companion/config.toml (mode 600).
  2. Put the same pairing token into that file (key 'token') and on the HomePod. Make one with: openssl rand -hex 24
  3. The companion needs no open port: it connects to the HomePod (port 8080) itself.
DONE
