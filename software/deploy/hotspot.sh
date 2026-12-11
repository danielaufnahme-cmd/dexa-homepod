#!/usr/bin/env bash
# Dexa HomePod Wi-Fi hotspot (NetworkManager). Installed as /usr/local/bin/homepod-hotspot.
#
# Access point on wlan0 that shares the wired uplink (eth0) through NetworkManager's
# "shared" mode (NAT + DHCP + DNS via its own dnsmasq).
#
#   hotspot.sh on [ssid] [password]   start the access point (192.168.4.1/24)
#   hotspot.sh off                    stop it
#   hotspot.sh status                 state and connected clients
#   hotspot.sh adblock on|off|refresh dnsmasq ad-block list for the hotspot (wlan0) and USB-C gadget (usb0)
#   hotspot.sh exit-node on|off       Tailscale exit node toggle
#   hotspot.sh up <ssid> <password>   legacy alias of "on" (used by the HomePod Wi-Fi setup)
#   hotspot.sh down                   legacy alias of "off"
#
# Defaults come from /etc/homepod/hotspot.env (shell syntax, chmod 0600), all optional:
#   HOTSPOT_SSID=Dexa-HomePod   HOTSPOT_PASS=<8-63 chars>   HOTSPOT_SECURITY=wpa2|wpa3
#   ADLIST_URL=https://...hosts   (hosts format: "0.0.0.0 domain")
#
# Only wlan0 (HOTSPOT_IFACE), eth0 (uplink, only read) and usb0 (USB_IFACE) are named here;
# no other interface is touched. All commands except the legacy up/down need root.
#
# The HomePod service (user "homepod") runs these as root through sudo, with exactly these argument
# forms and no others (/etc/sudoers.d/homepod-hotspot, installed by deploy/lib.sh):
#   homepod-hotspot status | adblock on|off|refresh | exit-node on|off
# So the arguments are checked strictly here as well: wrong count, unknown word, or anything else exits 2
# before any command runs.
set -euo pipefail
umask 022
# A clean PATH: this script may run as root on behalf of another user.
PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
export PATH

CON="homepod-setup"                      # NetworkManager profile of the access point
USB_CON="homepod-usb"                    # NetworkManager profile for the USB-C gadget (usb0)
IFACE="wlan0"
# Another Wi-Fi interface name can only come from the root-owned env file (HOTSPOT_IFACE), never from the
# caller's environment: this script runs as root for the homepod user.
USB_IFACE="usb0"
UPLINK="eth0"
ENV_FILE="/etc/homepod/hotspot.env"
# Root-owned and outside /var/lib/homepod (which the homepod user owns): a symlink swapped in there could make
# root write somewhere else.
ADBLOCK_DIR="/var/lib/homepod-adblock"
ADBLOCK_HOSTS="$ADBLOCK_DIR/hosts"
DNSMASQ_SHARED="/etc/NetworkManager/dnsmasq-shared.d/homepod-adblock.conf"
SYSCTL_EXIT="/etc/sysctl.d/99-homepod-exit-node.conf"

HOTSPOT_SSID="Dexa-HomePod"
HOTSPOT_PASS=""
HOTSPOT_SECURITY="wpa2"
ADLIST_URL="https://raw.githubusercontent.com/StevenBlack/hosts/master/hosts"
# The env file is shell code run as root: only when it belongs to root and nobody else can write it.
env_file_safe() {
  [[ -f "$ENV_FILE" && ! -L "$ENV_FILE" ]] || return 1
  [[ "$(stat -c '%u' "$ENV_FILE")" == "0" ]] || return 1
  local mode
  mode="$(printf '%03d' "$(stat -c '%a' "$ENV_FILE")")"
  mode="${mode: -3}"
  (( (${mode:1:1} & 2) == 0 && (${mode:2:1} & 2) == 0 ))
}
if [[ -e "$ENV_FILE" ]]; then
  if env_file_safe; then
    # shellcheck disable=SC1090
    . "$ENV_FILE"
  else
    echo "homepod-hotspot: ignoring $ENV_FILE (it must be a regular file owned by root and not writable by others)." >&2
  fi
fi
[[ -n "${HOTSPOT_IFACE:-}" ]] && IFACE="$HOTSPOT_IFACE"

# ---- validation of everything that came from outside (arguments and the env file)
die_usage() { echo "homepod-hotspot: $*" >&2; exit 2; }

# Interface names: lower-case letters and digits, 2-15 characters (wlan0, wlp1s0).
[[ "$IFACE" =~ ^[a-z][a-z0-9]{1,14}$ ]] || die_usage "invalid interface name"
[[ "$HOTSPOT_SECURITY" == "wpa2" || "$HOTSPOT_SECURITY" == "wpa3" ]] || die_usage "HOTSPOT_SECURITY must be wpa2 or wpa3"
# The ad-block list URL: http(s) only, no spaces, quotes or shell characters.
URL_RE='^https?://[A-Za-z0-9._~:/?#@%+=,&-]+$'
if [[ -n "$ADLIST_URL" && ! "$ADLIST_URL" =~ $URL_RE ]]; then die_usage "ADLIST_URL must be an http(s) URL"; fi
valid_ssid() { [[ -n "$1" && ${#1} -le 32 && "$1" != -* && "$1" =~ ^[[:print:]]+$ ]]; }
valid_pass() { [[ ${#1} -ge 8 && ${#1} -le 63 && "$1" =~ ^[[:print:]]+$ ]]; }
# Exactly N arguments after the subcommand.
need_args() { local want="$1"; shift; [[ $# -eq $want ]] || die_usage "wrong number of arguments (see: homepod-hotspot with no arguments)"; }

usage() {
  sed -n '2,19p' "$0" | sed 's/^# \{0,1\}//' >&2
  exit 2
}

need_root() {
  if [[ $EUID -ne 0 ]]; then
    echo "homepod-hotspot: run as root (sudo homepod-hotspot $*)" >&2
    exit 1
  fi
}

hotspot_on() {
  local ssid="${1:-$HOTSPOT_SSID}" pass="${2:-$HOTSPOT_PASS}"
  valid_ssid "$ssid" || die_usage "the network name must be 1-32 printable characters and must not start with a dash"
  if ! valid_pass "$pass"; then
    echo "Password must be 8-63 printable characters (argument or HOTSPOT_PASS in $ENV_FILE)." >&2
    exit 2
  fi
  nmcli connection delete "$CON" >/dev/null 2>&1 || true
  local sec=(wifi-sec.key-mgmt wpa-psk wifi-sec.proto rsn wifi-sec.pairwise ccmp wifi-sec.group ccmp)
  if [[ "$HOTSPOT_SECURITY" == "wpa3" ]]; then
    # WPA3-Personal (SAE). Needs a wpa_supplicant/driver that supports SAE in AP mode.
    sec=(wifi-sec.key-mgmt sae wifi-sec.pmf 3)
  fi
  nmcli connection add type wifi ifname "$IFACE" con-name "$CON" autoconnect no ssid "$ssid" \
    802-11-wireless.mode ap 802-11-wireless.band bg \
    ipv4.method shared ipv4.addresses 192.168.4.1/24 \
    "${sec[@]}" wifi-sec.psk "$pass" >/dev/null
  nmcli connection up "$CON" >/dev/null
  echo "Hotspot '$ssid' is on ($IFACE, 192.168.4.1/24, sharing the default uplink, normally $UPLINK)."
}

hotspot_off() {
  nmcli connection down "$CON" >/dev/null 2>&1 || true
  nmcli connection delete "$CON" >/dev/null 2>&1 || true
  echo "Hotspot is off."
}

hotspot_status() {
  if nmcli -t -f NAME connection show --active | grep -qx "$CON"; then
    echo "Hotspot: ON ($IFACE)"
  else
    echo "Hotspot: off"
  fi
  echo "Clients on $IFACE:"
  if command -v iw >/dev/null 2>&1 && iw dev "$IFACE" info >/dev/null 2>&1; then
    iw dev "$IFACE" station dump 2>/dev/null | awk '/^Station/ {print "  " $2}'
  fi
  # Third column: the host name from the NetworkManager DHCP leases ("-" when unknown).
  ip neigh show dev "$IFACE" 2>/dev/null | awk -v L="/var/lib/NetworkManager/dnsmasq-$IFACE.leases" '
    BEGIN { while ((getline l < L) > 0) { split(l, a, " "); n[tolower(a[2])] = a[4] } }
    $NF != "FAILED" { nm = n[tolower($5)]; if (nm == "") nm = "-"; print "  " $1 "  " $5 "  " nm }' || true
  if [[ -f "$DNSMASQ_SHARED" ]]; then
    echo "Ad-block: on ($(wc -l <"$ADBLOCK_HOSTS" 2>/dev/null || echo 0) entries)"
  else
    echo "Ad-block: off"
  fi
  if command -v tailscale >/dev/null 2>&1; then
    if tailscale debug prefs 2>/dev/null | grep -q '"0.0.0.0/0"'; then
      echo "Tailscale exit node: advertised"
    else
      echo "Tailscale exit node: not advertised"
    fi
  fi
}

adblock_refresh() {
  [[ -n "$ADLIST_URL" ]] || { echo "ADLIST_URL is empty." >&2; exit 2; }
  # Root-owned real directory only (never a link into somewhere else).
  [[ -L "$ADBLOCK_DIR" ]] && { echo "$ADBLOCK_DIR is a link; refusing." >&2; exit 1; }
  install -d -m 0755 -o root -g root "$ADBLOCK_DIR"
  local tmp
  tmp="$(mktemp "$ADBLOCK_DIR/hosts.XXXXXX")"
  if ! curl -fsSL --max-time 60 --max-filesize 67108864 --proto '=https,http' -o "$tmp.raw" -- "$ADLIST_URL"; then
    rm -f "$tmp" "$tmp.raw"
    echo "Could not download $ADLIST_URL; keeping the old list." >&2
    exit 1
  fi
  # Keep only "0.0.0.0 domain" / "127.0.0.1 domain" lines, never localhost entries.
  awk '($1=="0.0.0.0"||$1=="127.0.0.1") && $2!="" && $2!~/^(localhost|local|broadcasthost|0\.0\.0\.0)/ {print "0.0.0.0 " $2}' \
    "$tmp.raw" | sort -u >"$tmp"
  rm -f "$tmp.raw"
  if [[ ! -s "$tmp" ]]; then
    rm -f "$tmp"
    echo "Downloaded list had no usable entries; keeping the old list." >&2
    exit 1
  fi
  chmod 0644 "$tmp"
  mv "$tmp" "$ADBLOCK_HOSTS"
  echo "Ad-block list: $(wc -l <"$ADBLOCK_HOSTS") entries."
}

# Make the shared-mode dnsmasq of NetworkManager (used by wlan0 hotspot and usb0) read the list.
adblock_apply() {
  mkdir -p "$(dirname "$DNSMASQ_SHARED")"
  printf 'addn-hosts=%s\n' "$ADBLOCK_HOSTS" >"$DNSMASQ_SHARED"
  # Restart only the two profiles this script owns, if they are up.
  local c
  for c in "$CON" "$USB_CON"; do
    if nmcli -t -f NAME connection show --active | grep -qx "$c"; then
      nmcli connection down "$c" >/dev/null 2>&1 || true
      nmcli connection up "$c" >/dev/null 2>&1 || true
    fi
  done
}

# usb0 (USB-C gadget, 10.55.0.1/24) shares the same filtered DNS through NetworkManager shared mode.
usb_profile() {
  if ! nmcli -t -f NAME connection show | grep -qx "$USB_CON"; then
    nmcli connection add type ethernet ifname "$USB_IFACE" con-name "$USB_CON" autoconnect yes \
      ipv4.method shared ipv4.addresses 10.55.0.1/24 ipv6.method ignore >/dev/null
    echo "Created NetworkManager profile '$USB_CON' for $USB_IFACE (10.55.0.1/24)."
  fi
}

adblock_cmd() {
  case "${1:-}" in
    on)
      usb_profile
      adblock_refresh
      adblock_apply
      echo "Ad-block is on for $IFACE and $USB_IFACE. Refresh the list with: homepod-hotspot adblock refresh"
      ;;
    off)
      rm -f "$DNSMASQ_SHARED"
      adblock_apply
      echo "Ad-block is off."
      ;;
    refresh)
      adblock_refresh
      # dnsmasq re-reads addn-hosts on SIGHUP; NetworkManager's instances are per connection.
      pkill -HUP -f 'dnsmasq.*--conf-file=/dev/null.*NetworkManager' 2>/dev/null || adblock_apply
      ;;
    *) usage ;;
  esac
}

exit_node_cmd() {
  command -v tailscale >/dev/null 2>&1 || { echo "tailscale is not installed." >&2; exit 1; }
  case "${1:-}" in
    on)
      printf 'net.ipv4.ip_forward = 1\nnet.ipv6.conf.all.forwarding = 1\n' >"$SYSCTL_EXIT"
      sysctl -q -p "$SYSCTL_EXIT" >/dev/null
      tailscale set --advertise-exit-node=true
      echo "Exit node advertised. Approve it in the Tailscale admin console."
      ;;
    off)
      tailscale set --advertise-exit-node=false
      rm -f "$SYSCTL_EXIT"
      echo "Exit node is off."
      ;;
    *) usage ;;
  esac
}

# Dispatch: every command has an exact argument shape; nothing else is accepted.
case "${1:-}" in
  # Legacy commands: the HomePod Wi-Fi setup runs these as the unprivileged service user
  # through NetworkManager's polkit rules, so they do not require root.
  up)   need_args 3 "$@"; hotspot_on "$2" "$3" ;;
  down) need_args 1 "$@"; hotspot_off ;;
  on)   [[ $# -le 3 ]] || die_usage "on takes at most an SSID and a password"; need_root "$@"; hotspot_on "${2:-}" "${3:-}" ;;
  off)  need_args 1 "$@"; need_root "$@"; hotspot_off ;;
  status) need_args 1 "$@"; need_root "$@"; hotspot_status ;;
  adblock)
    need_args 2 "$@"
    case "$2" in on|off|refresh) ;; *) die_usage "adblock takes on, off or refresh" ;; esac
    need_root "$@"; adblock_cmd "$2" ;;
  exit-node)
    need_args 2 "$@"
    case "$2" in on|off) ;; *) die_usage "exit-node takes on or off" ;; esac
    need_root "$@"; exit_node_cmd "$2" ;;
  *) usage ;;
esac
