#!/usr/bin/env bash
# Wake the gaming PC (Wake-on-LAN), wait for Sunshine, then stream with Moonlight at 1080p60.
# Reads [desktop] pc_mac and sunshine_host from /etc/homepot/config.toml (HOMEPOT_CONFIG overrides).
# Usage: game-stream.sh [app]      (default app: Desktop)
set -euo pipefail

CONFIG="${HOMEPOT_CONFIG:-/etc/homepot/config.toml}"
APP="${1:-Desktop}"
PORT=47989                      # Sunshine HTTP port
TIMEOUT="${GAME_STREAM_TIMEOUT:-90}"

read_cfg() {   # read_cfg <key> : value of [desktop] <key>
  python3 -I - "$CONFIG" "$1" <<'PY'
import sys, tomllib
try:
    with open(sys.argv[1], "rb") as f:
        print(tomllib.load(f).get("desktop", {}).get(sys.argv[2], ""))
except OSError:
    print("")
PY
}

MAC="$(read_cfg pc_mac)"
HOST="$(read_cfg sunshine_host)"
[[ -n "$HOST" ]] || { echo "Set sunshine_host in the [desktop] section of $CONFIG." >&2; exit 1; }

wake() {
  [[ -n "$MAC" ]] || { echo "pc_mac is empty: skipping Wake-on-LAN."; return 0; }
  python3 -I - "$MAC" <<'PY'
import socket, sys
mac = bytes.fromhex(sys.argv[1].replace(":", "").replace("-", ""))
pkt = b"\xff" * 6 + mac * 16
s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
s.setsockopt(socket.SOL_SOCKET, socket.SO_BROADCAST, 1)
for _ in range(3):
    s.sendto(pkt, ("255.255.255.255", 9))
PY
  echo "Wake-on-LAN sent to $MAC."
}

port_open() { timeout 2 bash -c ":</dev/tcp/$HOST/$PORT" 2>/dev/null; }

wake
echo "Waiting for Sunshine on $HOST:$PORT (up to ${TIMEOUT}s)..."
end=$((SECONDS + TIMEOUT))
until port_open; do
  if (( SECONDS >= end )); then
    echo "Sunshine did not answer on $HOST:$PORT in ${TIMEOUT}s." >&2
    exit 1
  fi
  sleep 3
done

exec moonlight-qt stream "$HOST" "$APP" --1080 --fps 60
