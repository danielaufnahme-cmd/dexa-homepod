#!/usr/bin/env bash
# Shared helpers for install.sh and update.sh (sourced, not run). Raspberry Pi OS Bookworm.
# Every function is idempotent. Optional steps record a warning and return non-zero instead of stopping.

WARNINGS=()
warn() { echo "    WARNING: $*" >&2; WARNINGS+=("$*"); }

apt_required() { apt-get install -y --no-install-recommends "$@"; }

apt_optional() {
  local pkg="$1"
  if dpkg -s "$pkg" >/dev/null 2>&1; then return 0; fi
  apt-get install -y --no-install-recommends "$pkg" >/dev/null 2>&1 || warn "optional package '$pkg' not installed"
  return 0
}

# log2ram: documented repo at azlux.fr (https://github.com/azlux/log2ram)
add_log2ram_repo() {
  [[ -f /etc/apt/sources.list.d/azlux.list ]] && return 0
  curl -fsSL https://azlux.fr/repo.gpg -o /usr/share/keyrings/azlux-archive-keyring.gpg
  echo "deb [signed-by=/usr/share/keyrings/azlux-archive-keyring.gpg] http://packages.azlux.fr/debian/ bookworm main" \
    >/etc/apt/sources.list.d/azlux.list
  apt-get update
}

# moonlight-qt: documented Raspberry Pi repo from the Moonlight project
# (https://github.com/moonlight-stream/moonlight-docs/wiki/Installing-Moonlight-Qt)
add_moonlight_repo() {
  [[ -f /etc/apt/sources.list.d/moonlight-game-streaming-moonlight-qt.list ]] && return 0
  curl -1sLf 'https://dl.cloudsmith.io/public/moonlight-game-streaming/moonlight-qt/setup.deb.sh' | bash
}

# MangoWC: use an apt package when one exists, else (with --build-mango) build it.
install_mangowc() {
  local build="${1:-0}"
  command -v mango >/dev/null 2>&1 && return 0
  if apt-cache show mangowc >/dev/null 2>&1; then
    apt-get install -y --no-install-recommends mangowc && return 0
  fi
  if [[ "$build" == "1" ]]; then build_mangowc; return $?; fi
  echo "    No 'mangowc' apt package. Re-run with --build-mango to build it from source."
  return 1
}

# Build recipe. Source: https://github.com/mangowm/mango (the project moved here from DreamMaoMao/mangowc; the
# URL was checked once on 2026-12-09). Needs wlroots 0.19 and scenefx, which Bookworm does not ship, so they are
# built first. mango.conf uses the snake_case option names of MangoWC >= 0.18.0: a checkout older than that
# needs the old names (see desktop/README.md). The build steps are the Meson ones from the project's installation
# guide (https://mangowm.github.io); untested on the Pi 5: check that guide if a step fails.
build_mangowc() {
  apt-get install -y --no-install-recommends git build-essential meson ninja-build pkg-config \
    cmake libwayland-dev wayland-protocols libxkbcommon-dev libinput-dev libdrm-dev libpixman-1-dev \
    libseat-dev libudev-dev libxcb-composite0-dev libxcb-ewmh-dev libxcb-icccm4-dev libxcb-render-util0-dev \
    libxcb-xfixes0-dev libxcb-res0-dev libxcb-errors-dev libxcb-dri3-dev libegl-dev libgles-dev \
    libgbm-dev libvulkan-dev glslang-tools hwdata libdisplay-info-dev libliftoff-dev xwayland \
    libpcre2-dev libxcb-present-dev libxcb-xinput-dev libxcb-image0-dev libxcb-cursor-dev libxcb-util-dev || return 1
  local work; work="$(mktemp -d)"
  (
    set -e
    cd "$work"
    git clone --depth 1 -b 0.19.2 https://gitlab.freedesktop.org/wlroots/wlroots.git
    (cd wlroots && meson setup build -Dprefix=/usr/local && ninja -C build && ninja -C build install)
    git clone --depth 1 https://github.com/wlrfx/scenefx.git
    (cd scenefx && meson setup build -Dprefix=/usr/local && ninja -C build && ninja -C build install)
    git clone --depth 1 https://github.com/mangowm/mango.git
    (cd mango && meson setup build -Dprefix=/usr/local && ninja -C build && ninja -C build install)
    ldconfig
  ) || { rm -rf "$work"; return 1; }
  rm -rf "$work"
  # The config names need >= 0.18.0.
  local v; v="$(mango -v 2>/dev/null | grep -Eo '[0-9]+\.[0-9]+\.[0-9]+' | head -n1)"
  if [[ -n "$v" && "$(printf '%s\n0.18.0\n' "$v" | sort -V | head -n1)" != "0.18.0" ]]; then
    warn "MangoWC $v is older than 0.18.0: desktop/mango.conf uses the newer option names"
  fi
}

setup_vision_venv() {
  mkdir -p /opt/homepot/vision
  if [[ ! -x /opt/homepot/vision/.venv/bin/python ]]; then
    python3 -m venv --system-site-packages /opt/homepot/vision/.venv
  fi
  /opt/homepot/vision/.venv/bin/pip install --upgrade pip
  /opt/homepot/vision/.venv/bin/pip install opencv-python-headless mediapipe numpy
  chown -R homepot:homepot /opt/homepot/vision 2>/dev/null || true
}

download_models() {
  local dir=/var/lib/homepot/models
  mkdir -p "$dir"
  [[ -s "$dir/efficientdet_lite0.tflite" ]] && return 0
  curl -fsSL -o "$dir/efficientdet_lite0.tflite" \
    https://storage.googleapis.com/mediapipe-models/object_detector/efficientdet_lite0/float32/latest/efficientdet_lite0.tflite
  chown homepot:homepot "$dir/efficientdet_lite0.tflite" 2>/dev/null || true
}

# 4 GB zram swap through zram-tools (/etc/default/zramswap). SIZE is in MiB.
configure_zram() {
  [[ -f /etc/default/zramswap ]] || return 1
  if grep -q '^SIZE=4096' /etc/default/zramswap && grep -q '^ALGO=zstd' /etc/default/zramswap; then return 0; fi
  sed -i -e '/^#\?\s*ALGO=/d' -e '/^#\?\s*PERCENT=/d' -e '/^#\?\s*SIZE=/d' /etc/default/zramswap
  printf 'ALGO=zstd\nSIZE=4096\nPRIORITY=100\n' >>/etc/default/zramswap
  systemctl restart zramswap 2>/dev/null || true
}

# Desktop Mode files and the sudo rule that lets the desktop user stop/start homepot.
install_desktop_files() {
  local src="$SCRIPT_DIR/desktop" dst=/opt/homepot/desktop
  mkdir -p "$dst"
  install -m 0644 "$src/mango.conf" "$dst/mango.conf"
  install -m 0755 "$src/autostart.sh" "$src/game-stream.sh" "$src/powermenu-action.sh" "$src/focused-output.sh" "$dst/"
  install -m 0755 "$src/homepod-screenshot-qr" /usr/local/bin/homepod-screenshot-qr
  local u="${SUDO_USER:-}"
  if [[ -n "$u" && "$u" != root ]]; then
    local f=/etc/sudoers.d/homepod-desktop tmp
    tmp="$(mktemp)"
    printf '%s ALL=(root) NOPASSWD: /usr/bin/systemctl start homepot, /usr/bin/systemctl stop homepot, /usr/bin/openvt\n' "$u" >"$tmp"
    if visudo -cf "$tmp" >/dev/null 2>&1; then install -m 0440 "$tmp" "$f"; else warn "sudoers rule for $u not installed"; fi
    rm -f "$tmp"
    printf '%s\n' "$u" >"$dst/user" && chmod 0644 "$dst/user"
    usermod -aG video,input,render "$u" 2>/dev/null || true
  else
    echo "    Note: run install.sh with sudo from your login user to enable passwordless homepod-desktop."
  fi
  install_desktop_service_sudoers || true
  install_aux_deck
}

# Tools -> Desktop in the speaker UI: the homepot service user may run exactly one command as root,
# `/usr/local/bin/homepod-desktop --from-service`, and nothing else. Checked with visudo -cf, mode 0440 root:root.
# Needs NoNewPrivileges=false in homepot.service (see install_hotspot_sudoers).
install_desktop_service_sudoers() {
  local f=/etc/sudoers.d/homepod-desktop-service tmp
  command -v visudo >/dev/null 2>&1 || { warn "visudo not found: Desktop Mode sudoers rule not installed"; return 1; }
  tmp="$(mktemp)"
  {
    echo "# Written by deploy/lib.sh. The homepot service user may start Desktop Mode, nothing else."
    echo "homepot ALL=(root) NOPASSWD: /usr/local/bin/homepod-desktop --from-service"
  } >"$tmp"
  if visudo -cf "$tmp" >/dev/null 2>&1; then
    install -m 0440 -o root -g root "$tmp" "$f"
  else
    warn "Desktop Mode sudoers rule failed visudo -cf; not installed"
    rm -f "$tmp"
    return 1
  fi
  rm -f "$tmp"
}

# Packages that the newer code calls (all optional: a missing one disables just that feature).
#   kiwix-tools (kiwix-serve, offline wiki packs), udisks2 (USB eject), pipewire-bin (pw-dump, pw-cli: mixer and the
#   microphone watch), pulseaudio-utils (pactl), ddcutil (monitor brightness), gammastep (night light), rsync
#   (music server sync and the Tailscale backup), man-db (man pages in the wiki), qrencode (screenshot QR window),
#   libnotify-bin (notify-send), python3-opencv + python3-pyzbar (QR scanner, optional), tailscale is installed by hand.
install_new_code_packages() {
  local pkg
  for pkg in kiwix-tools udisks2 pipewire-bin pulseaudio-utils ddcutil gammastep rsync man-db qrencode libnotify-bin \
             python3-opencv python3-pyzbar; do
    apt_optional "$pkg"
  done
  # llama.cpp (offline AI, `[offline_ai]`) has no Debian Bookworm package: build it yourself (cmake, then
  # `llama-server` on the PATH or `[offline_ai] llama_server = "/path/to/llama-server"`). Skipped here on purpose.
  command -v llama-server >/dev/null 2>&1 || echo "    Note: llama-server (llama.cpp) not found; offline AI stays off until you build it (see config.example.toml [offline_ai])."
}

# Aux touch deck (homepod-aux): build it (as the login user, so target/ stays theirs) when cargo is there and the
# binary is missing or older than the sources, install it, and open /dev/uinput for the `input` group.
build_aux_deck() {
  local sw="${SOFTWARE_DIR:-$SCRIPT_DIR/..}" u="${SUDO_USER:-}"
  local bin="$sw/target/release/homepod-aux"
  [[ -d "$sw/aux_deck" ]] || return 0
  if [[ -n "$u" && "$u" != root ]] && sudo -u "$u" bash -lc 'command -v cargo' >/dev/null 2>&1; then
    if [[ ! -f "$bin" || -n "$(find "$sw/aux_deck/src" -newer "$bin" -print -quit 2>/dev/null)" ]]; then
      echo "    Building homepod-aux (cargo build --release -p aux_deck)..."
      sudo -u "$u" bash -lc "cd '$sw' && cargo build --release -p aux_deck" || warn "aux deck build failed"
    fi
  else
    echo "    Note: cargo not found for the login user; build the aux deck yourself: cargo build --release -p aux_deck"
  fi
}

install_aux_deck() {
  local bin="${SOFTWARE_DIR:-$SCRIPT_DIR/..}/target/release/homepod-aux"
  mkdir -p /opt/homepot/bin
  build_aux_deck
  if [[ -f "$bin" ]]; then
    install -m 0755 "$bin" /opt/homepot/bin/homepod-aux
  else
    echo "    Note: aux deck not built (cargo build --release -p aux_deck); /opt/homepot/bin/homepod-aux not installed."
  fi
  printf 'KERNEL=="uinput", GROUP="input", MODE="0660", OPTIONS+="static_node=uinput"\n' >/etc/udev/rules.d/99-homepod-uinput.rules
  printf 'uinput\n' >/etc/modules-load.d/homepod-uinput.conf
  modprobe uinput 2>/dev/null || true
  udevadm control --reload-rules 2>/dev/null || true
  udevadm trigger --name-match=uinput 2>/dev/null || true
}

# The Homepot service may run exactly these homepod-hotspot commands as root, nothing else (exact argument forms).
# The rule is checked with visudo -cf on a temporary file before it is installed (mode 0440, root:root).
# Needs NoNewPrivileges=false in homepot.service (sudo is a setuid program); see deploy/README.md.
install_hotspot_sudoers() {
  local f=/etc/sudoers.d/homepod-hotspot tmp bin=/usr/local/bin/homepod-hotspot
  command -v visudo >/dev/null 2>&1 || { warn "visudo not found: hotspot sudoers rule not installed"; return 1; }
  tmp="$(mktemp)"
  {
    echo "# Written by deploy/lib.sh. The homepot service user may run these homepod-hotspot commands as root."
    printf 'homepot ALL=(root) NOPASSWD: %s status, \\\n' "$bin"
    printf '    %s adblock on, %s adblock off, %s adblock refresh, \\\n' "$bin" "$bin" "$bin"
    printf '    %s exit-node on, %s exit-node off\n' "$bin" "$bin"
  } >"$tmp"
  if visudo -cf "$tmp" >/dev/null 2>&1; then
    install -m 0440 -o root -g root "$tmp" "$f"
  else
    warn "hotspot sudoers rule failed visudo -cf; not installed"
    rm -f "$tmp"
    return 1
  fi
  rm -f "$tmp"
}

# Root-owned folder of the ad-block list (outside /var/lib/homepot, which the homepot user owns).
prepare_hotspot_dirs() {
  install -d -m 0755 -o root -g root /var/lib/homepod-adblock
}

# The Homepot service may run exactly these homepod-power commands as root, nothing else (see deploy/power.sh).
# Same rules as the hotspot helper: visudo -cf on a temporary file first, mode 0440, root:root.
install_power_sudoers() {
  local f=/etc/sudoers.d/homepod-power tmp bin=/usr/local/bin/homepod-power c first=1
  local cmds=(
    "cpu full" "cpu battery" "cpu school"
    "cores 2" "cores 4"
    "wifi on" "wifi powersave" "wifi block"
    "bluetooth block" "bluetooth unblock"
    "ethernet up" "ethernet down"
    "tailscale up" "tailscale down"
    "gadget up" "gadget down"
    "hdmi on" "hdmi off"
    "leds on" "leds off"
    "aspm powersave" "aspm default"
    "poweroff"
  )
  command -v visudo >/dev/null 2>&1 || { warn "visudo not found: power sudoers rule not installed"; return 1; }
  tmp="$(mktemp)"
  {
    echo "# Written by deploy/lib.sh. The homepot service user may run these homepod-power commands as root."
    printf 'homepot ALL=(root) NOPASSWD: '
    for c in "${cmds[@]}"; do
      if [[ $first -eq 1 ]]; then first=0; else printf ', \\\n    '; fi
      printf '%s %s' "$bin" "$c"
    done
    printf '\n'
  } >"$tmp"
  if visudo -cf "$tmp" >/dev/null 2>&1; then
    install -m 0440 -o root -g root "$tmp" "$f"
  else
    warn "power sudoers rule failed visudo -cf; not installed"
    rm -f "$tmp"
    return 1
  fi
  rm -f "$tmp"
}

# Battery life settings that live outside the service:
#  * sysctl: dirty pages are written back every 10 minutes (dirty_writeback_centisecs = 60000), so the NVMe sleeps
#  * kernel command line: pcie_aspm=force (the NVMe link may enter ASPM L1.2, about 0.05 W asleep)
#  * bootloader EEPROM: POWER_OFF_ON_HALT=1 (about 0.01 W after a shutdown instead of about 1.3 W)
# Each step is skipped when it is already in place or its file / tool is missing. cmdline.txt and the EEPROM config are
# copied to a .bak-homepot file before the first change. log2ram itself is installed by install.sh (apt).
configure_power_saving() {
  local sysctl_file=/etc/sysctl.d/90-homepot-power.conf cmdline="" f cur tmp
  printf '# Dexa HomePod: let the NVMe sleep (write dirty pages back every 10 minutes).\nvm.dirty_writeback_centisecs = 60000\n' >"$sysctl_file"
  sysctl -q -p "$sysctl_file" 2>/dev/null || warn "sysctl dirty_writeback not applied now (it applies at the next boot)"

  for f in /boot/firmware/cmdline.txt /boot/cmdline.txt; do
    [[ -f "$f" ]] && { cmdline="$f"; break; }
  done
  if [[ -z "$cmdline" ]]; then
    warn "cmdline.txt not found: add pcie_aspm=force to the kernel command line yourself"
  elif grep -qw 'pcie_aspm=force' "$cmdline"; then
    echo "    pcie_aspm=force is already on the kernel command line"
  else
    [[ -f "$cmdline.bak-homepot" ]] || cp -p "$cmdline" "$cmdline.bak-homepot"
    # cmdline.txt is ONE line: append to it, keep everything else as it is.
    tmp="$(mktemp)"
    { tr -d '\n' <"$cmdline"; printf ' pcie_aspm=force\n'; } >"$tmp"
    if [[ "$(wc -l <"$tmp")" -eq 1 ]] && grep -q 'root=' "$tmp"; then
      cat "$tmp" >"$cmdline"
      echo "    added pcie_aspm=force to $cmdline (backup: $cmdline.bak-homepot); it applies at the next boot"
    else
      warn "$cmdline does not look like a kernel command line: left alone, add pcie_aspm=force yourself"
    fi
    rm -f "$tmp"
  fi

  if ! command -v rpi-eeprom-config >/dev/null 2>&1; then
    warn "rpi-eeprom-config not found: set POWER_OFF_ON_HALT=1 in the bootloader yourself (sudo rpi-eeprom-config --edit)"
    return 0
  fi
  cur="$(rpi-eeprom-config 2>/dev/null || true)"
  if [[ -z "$cur" ]]; then
    warn "could not read the bootloader config: set POWER_OFF_ON_HALT=1 yourself (sudo rpi-eeprom-config --edit)"
  elif grep -q '^POWER_OFF_ON_HALT=1' <<<"$cur"; then
    echo "    POWER_OFF_ON_HALT=1 is already set in the bootloader"
  else
    [[ -f /etc/homepot/eeprom.conf.bak-homepot ]] || printf '%s\n' "$cur" >/etc/homepot/eeprom.conf.bak-homepot
    tmp="$(mktemp)"
    { grep -v '^POWER_OFF_ON_HALT=' <<<"$cur"; echo 'POWER_OFF_ON_HALT=1'; } >"$tmp"
    if rpi-eeprom-config --apply "$tmp" >/dev/null 2>&1; then
      echo "    bootloader: POWER_OFF_ON_HALT=1 set (backup: /etc/homepot/eeprom.conf.bak-homepot); it applies at the next boot"
    else
      warn "rpi-eeprom-config --apply failed: set POWER_OFF_ON_HALT=1 yourself (sudo rpi-eeprom-config --edit)"
    fi
    rm -f "$tmp"
  fi
}

# Antigravity CLI helper: only runs when the user passed --with-agy.
install_agy() {
  curl -fsSL https://antigravity.google/cli/install.sh | bash
}

# Printed, never applied: /boot/firmware/config.txt is the user's to edit.
print_boot_config() {
  cat <<'TXT'

==> Add these lines to /boot/firmware/config.txt yourself (under [all]), then reboot.
    (config.txt does not allow comments after a value, so the notes are on their own lines.)

    # USB-C gadget (CDC-NCM, 10.55.0.1/24). If usb0 does not appear, also add modules-load=dwc2 to cmdline.txt.
    dtoverlay=dwc2
    # ReSpeaker 2-Mic HAT (WM8960); needs the seeed-voicecard driver.
    dtoverlay=seeed-2mic-voicecard
    # INA219 on I2C 0x40 and the APA102 LEDs on SPI.
    dtparam=i2c_arm=on,spi=on
    # LD2410C radar on /dev/ttyAMA0.
    enable_uart=1
    # Touch Display 2 (DSI), landscape 1280x720. On Raspberry Pi 5 the panel is auto-detected, so
    # no overlay is needed for it to light up. Add this explicit line only when it is NOT detected
    # or you want the 90 degree rotation set in firmware instead of by the compositor:
    dtoverlay=vc4-kms-dsi-ili9881-7inch,rotation=90

    # Battery: install.sh already set pcie_aspm=force (cmdline.txt), POWER_OFF_ON_HALT=1 (bootloader EEPROM) and the
    # 10 minute write-back. Optional hardware switches, both off until wired and set in [power]:
    #   amp_mute_gpio = 13   (pin 33 -> PAM8610 SD/MUTE)      radar_power_gpio = 4   (pin 7 -> LD2410C supply switch)

    Then check /etc/homepot/config.toml has [display] width = 1280, height = 720 (the rotation itself is the dtoverlay above or the compositor; there is no dsi_rotate key).
TXT
}
