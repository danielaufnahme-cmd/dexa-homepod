#!/usr/bin/env bash
# Dexa HomePod power helper. Installed as /usr/local/bin/homepod-power.
#
# The root-only switches of the battery saver, School Carry Mode and Carry Mode. The Homepot service (user "homepot")
# runs these as root through sudo, with exactly these argument forms and no others (/etc/sudoers.d/homepod-power,
# written by deploy/lib.sh). The arguments are checked strictly here as well: anything else exits 2 before any
# command runs. Every switch is a no-op when its hardware or tool is missing (exit 0), so a partial build still works.
#
#   homepod-power cpu full|battery|school       governor + frequency cap of every core
#   homepod-power cores 2|4                     CPU cores 2-3 offline / online
#   homepod-power wifi on|powersave|block       rfkill + `iw … set power_save`
#   homepod-power bluetooth block|unblock
#   homepod-power ethernet up|down
#   homepod-power tailscale up|down
#   homepod-power gadget up|down                USB-C gadget network (usb0)
#   homepod-power hdmi on|off                   Micro-HDMI transmitters
#   homepod-power leds on|off                   the Pi's PWR / ACT LEDs
#   homepod-power aspm powersave|default        PCIe (NVMe) link power policy
#   homepod-power poweroff                      sync, then systemctl poweroff
#
# Frequency caps come from /etc/homepot/power.env (shell syntax, root-owned), all optional:
#   CPU_FULL_KHZ=2400000   CPU_BATTERY_KHZ=1500000 (1200000-1500000)   CPU_SCHOOL_KHZ=1000000
#   WIFI_IFACE=wlan0   ETH_IFACE=eth0   USB_IFACE=usb0
#
# The display refresh rate is never touched: the screen stays at 60 Hz in every mode.
set -euo pipefail
umask 022
# A clean PATH: this script runs as root on behalf of another user.
PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
export PATH

CPU_FULL_KHZ=2400000
CPU_BATTERY_KHZ=1500000
CPU_SCHOOL_KHZ=1000000
WIFI_IFACE=wlan0
ETH_IFACE=eth0
USB_IFACE=usb0
ENV_FILE=/etc/homepot/power.env
# Only a root-owned file that group and others cannot write may change the values.
if [[ -f "$ENV_FILE" ]] && find "$ENV_FILE" -maxdepth 0 -user root ! -perm /022 2>/dev/null | grep -q .; then
  # shellcheck disable=SC1090
  . "$ENV_FILE"
fi

die() { echo "homepod-power: $*" >&2; exit 2; }
is_khz() { [[ "$1" =~ ^[0-9]{6,7}$ ]] && (( $1 >= 600000 && $1 <= 2400000 )); }
is_iface() { [[ "$1" =~ ^[a-z0-9]{2,15}$ ]]; }
is_khz "$CPU_FULL_KHZ" || CPU_FULL_KHZ=2400000
is_khz "$CPU_SCHOOL_KHZ" || CPU_SCHOOL_KHZ=1000000
{ is_khz "$CPU_BATTERY_KHZ" && (( CPU_BATTERY_KHZ >= 1200000 && CPU_BATTERY_KHZ <= 1500000 )); } || CPU_BATTERY_KHZ=1500000
is_iface "$WIFI_IFACE" || WIFI_IFACE=wlan0
is_iface "$ETH_IFACE" || ETH_IFACE=eth0
is_iface "$USB_IFACE" || USB_IFACE=usb0

have() { command -v "$1" >/dev/null 2>&1; }
# Write a value to a sysfs file if it exists and takes it; never fails the script.
put() { [[ -w "$2" ]] && echo "$1" >"$2" 2>/dev/null || true; }

set_cpu() {
  local governor="$1" khz="$2" d
  for d in /sys/devices/system/cpu/cpu[0-9]*/cpufreq; do
    [[ -d "$d" ]] || continue
    # Raise the cap before a faster governor, lower it after a slower one: either order is safe, both are written.
    put "$khz" "$d/scaling_max_freq"
    put "$governor" "$d/scaling_governor"
    put "$khz" "$d/scaling_max_freq"
  done
}

[[ $# -ge 1 && $# -le 2 ]] || die "usage: homepod-power <verb> [argument]"
verb="$1"; arg="${2:-}"

case "$verb" in
  cpu)
    case "$arg" in
      full)    set_cpu ondemand "$CPU_FULL_KHZ" ;;
      battery) set_cpu powersave "$CPU_BATTERY_KHZ" ;;
      school)  set_cpu powersave "$CPU_SCHOOL_KHZ" ;;
      *) die "cpu full|battery|school" ;;
    esac ;;
  cores)
    case "$arg" in
      2) put 0 /sys/devices/system/cpu/cpu2/online; put 0 /sys/devices/system/cpu/cpu3/online ;;
      4) put 1 /sys/devices/system/cpu/cpu2/online; put 1 /sys/devices/system/cpu/cpu3/online ;;
      *) die "cores 2|4" ;;
    esac ;;
  wifi)
    case "$arg" in
      on)        have rfkill && rfkill unblock wifi || true; have iw && iw dev "$WIFI_IFACE" set power_save off 2>/dev/null || true ;;
      powersave) have rfkill && rfkill unblock wifi || true; have iw && iw dev "$WIFI_IFACE" set power_save on 2>/dev/null || true ;;
      block)     have rfkill && rfkill block wifi || true ;;
      *) die "wifi on|powersave|block" ;;
    esac ;;
  bluetooth)
    case "$arg" in
      block)   have rfkill && rfkill block bluetooth || true ;;
      unblock) have rfkill && rfkill unblock bluetooth || true ;;
      *) die "bluetooth block|unblock" ;;
    esac ;;
  ethernet)
    case "$arg" in
      up|down) ip link set "$ETH_IFACE" "$arg" 2>/dev/null || true ;;
      *) die "ethernet up|down" ;;
    esac ;;
  tailscale)
    case "$arg" in
      up)   have tailscale && tailscale up 2>/dev/null || true ;;
      down) have tailscale && tailscale down 2>/dev/null || true ;;
      *) die "tailscale up|down" ;;
    esac ;;
  gadget)
    case "$arg" in
      up|down) ip link set "$USB_IFACE" "$arg" 2>/dev/null || true ;;
      *) die "gadget up|down" ;;
    esac ;;
  hdmi)
    # Forcing a connector "off" powers its transmitter down; "detect" hands it back to hot-plug detection.
    case "$arg" in
      on)  for c in /sys/class/drm/card*-HDMI-A-*/status; do put detect "$c"; done ;;
      off) for c in /sys/class/drm/card*-HDMI-A-*/status; do put off "$c"; done ;;
      *) die "hdmi on|off" ;;
    esac ;;
  leds)
    case "$arg" in
      on)
        put default-on /sys/class/leds/PWR/trigger
        put mmc0 /sys/class/leds/ACT/trigger ;;
      off)
        for l in PWR ACT; do put none "/sys/class/leds/$l/trigger"; put 0 "/sys/class/leds/$l/brightness"; done ;;
      *) die "leds on|off" ;;
    esac ;;
  aspm)
    case "$arg" in
      powersave) put powersupersave /sys/module/pcie_aspm/parameters/policy ;;
      default)   put default /sys/module/pcie_aspm/parameters/policy ;;
      *) die "aspm powersave|default" ;;
    esac ;;
  poweroff)
    [[ -z "$arg" ]] || die "poweroff takes no argument"
    sync
    systemctl poweroff ;;
  *) die "unknown verb" ;;
esac
