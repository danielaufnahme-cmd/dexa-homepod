#!/usr/bin/env bash
# Started by MangoWC (exec_once= in mango.conf) when Desktop Mode begins. Installed in /opt/homepod/desktop/.
set -u

# Clipboard history for cliphist (Super+V)
if command -v wl-paste >/dev/null 2>&1 && command -v cliphist >/dev/null 2>&1; then
  wl-paste --type text --watch cliphist store &
  wl-paste --type image --watch cliphist store &
fi

# Optional helpers from the desktop setup, only when installed
for app in waybar dunst; do
  command -v "$app" >/dev/null 2>&1 && "$app" &
done

# External monitor on a Micro-HDMI port: give the aux deck (touch keyboard, touchpad, control deck) the built-in DSI screen.
# `--output DSI-1` asks for fullscreen on that output; see README.md for the MangoWC window rule as a fallback.
AUX=/opt/homepod/bin/homepod-aux
hdmi_connected() {
  local f
  for f in /sys/class/drm/card*-HDMI-A-*/status; do
    [[ -r "$f" ]] && [[ "$(cat "$f")" == "connected" ]] && return 0
  done
  return 1
}
if [[ -x "$AUX" ]] && hdmi_connected; then
  # Wait a moment for the compositor to publish its outputs
  sleep 2
  "$AUX" --output DSI-1 &
fi

wait
