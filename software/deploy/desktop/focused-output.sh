#!/usr/bin/env bash
# Prints the name of the output under the focused window / cursor, for "screenshot monitor".
# Uses wlr-randr (first enabled output) as a fallback because MangoWC has no query command that
# we could confirm; adjust here if MangoWC gains one.
set -u
if command -v wlr-randr >/dev/null 2>&1; then
  wlr-randr | awk '/^[^ ]/ {name=$1} /Enabled: yes/ {print name; exit}'
else
  echo "HDMI-A-1"
fi
