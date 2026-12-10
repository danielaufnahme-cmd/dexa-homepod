#!/usr/bin/env bash
# Reads the chosen power-menu entry on stdin (from fuzzel --dmenu) and performs it.
set -u
read -r choice || exit 0
case "$choice" in
  Lock) exec swaylock ;;
  Logout) exec pkill -TERM -x mango ;;
  Reboot) exec systemctl reboot ;;
  "Power off") exec systemctl poweroff ;;
  "Stop desktop"*) exec /usr/local/bin/homepod-start ;;
esac
