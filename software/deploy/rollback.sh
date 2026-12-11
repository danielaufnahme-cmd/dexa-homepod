#!/usr/bin/env bash
# Update safety net for update.sh (sourced, not run): keep the previous binary and unit file, start the new
# version, wait until it is healthy, and put the previous version back when it is not. Also the manual
# `update.sh --rollback`.
#
# Healthy = the systemd service is active AND the app says so: either its "ready" marker file is newer than the
# restart (the app writes <data>/health/ready once its services are up) or GET /api/status answers.
#
# Every path can be redirected with an environment variable, so tests/test_rollback.sh runs the whole logic in a
# scratch directory with a stub `systemctl` and `curl` and changes nothing on the machine.

# UNVERIFIED on hardware (only the Pi can confirm): the real `systemctl is-active` / `start` behaviour with
# homepod.service (Restart=on-failure keeps a crashing binary "active" between restarts, so a crash loop is caught by
# the missing ready marker / API answer, not by is-active), `curl` to 127.0.0.1:8080/api/status passing the panel's
# source-address check, the app writing <HOMEPOD_DATA>/health/ready, and write rights on /var/lib/homepod/rollback.
RB_SERVICE="${HOMEPOD_SERVICE:-homepod.service}"
RB_BIN="${HOMEPOD_BIN_DEST:-/usr/local/bin/homepod}"
RB_UNIT="${HOMEPOD_UNIT_DEST:-/etc/systemd/system/homepod.service}"
RB_DIR="${HOMEPOD_ROLLBACK_DIR:-/var/lib/homepod/rollback}"
RB_READY="${HOMEPOD_READY_MARKER:-/var/lib/homepod/health/ready}"
RB_URL="${HOMEPOD_HEALTH_URL:-http://127.0.0.1:8080/api/status}"
RB_TIMEOUT="${HOMEPOD_HEALTH_TIMEOUT:-60}"   # seconds
RB_POLL="${HOMEPOD_HEALTH_POLL:-1}"          # seconds between looks

rb_say() { echo "==> $*"; }

# Keep what is installed now (call BEFORE the new binary and unit go in). Nothing installed = nothing to keep.
rb_snapshot() {
  mkdir -p "$RB_DIR"
  rm -f "$RB_DIR/homepod.prev" "$RB_DIR/homepod.service.prev" "$RB_DIR/prev.info"
  if [[ -f "$RB_BIN" ]]; then
    cp -p "$RB_BIN" "$RB_DIR/homepod.prev"
    [[ -f "$RB_UNIT" ]] && cp -p "$RB_UNIT" "$RB_DIR/homepod.service.prev"
    date '+kept %Y-%m-%d %H:%M:%S' > "$RB_DIR/prev.info"
    rb_say "Kept the previous version in $RB_DIR (for --rollback)"
  else
    rb_say "No previous version installed: nothing to keep"
  fi
}

# Is the service up and does the app say it is ready? `$1` = a file that was created just before the restart.
rb_healthy() {
  local stamp="$1"
  systemctl is-active --quiet "$RB_SERVICE" || return 1
  if [[ -f "$RB_READY" && "$RB_READY" -nt "$stamp" ]]; then return 0; fi
  curl -fsS --max-time 3 -o /dev/null "$RB_URL" 2>/dev/null
}

# Wait up to RB_TIMEOUT seconds for a healthy service. 0 = healthy.
rb_wait_healthy() {
  local stamp="$1" waited=0
  while true; do
    rb_healthy "$stamp" && return 0
    [[ "$waited" -ge "$RB_TIMEOUT" ]] && return 1
    sleep "$RB_POLL"
    waited=$((waited + RB_POLL))
  done
}

# A file whose time is "just before the restart": a ready marker newer than it comes from the new process.
# Also removes the old marker. Print the path; delete the file when done.
rb_new_stamp() {
  local stamp
  stamp="$(mktemp)"
  rm -f "$RB_READY"
  sleep 0.1
  touch "$stamp"
  sleep 0.1
  echo "$stamp"
}

# Start the service and wait. 0 = healthy.
rb_start_and_wait() {
  local stamp
  stamp="$(rb_new_stamp)"
  systemctl start "$RB_SERVICE" || true
  local rc=0
  rb_wait_healthy "$stamp" || rc=1
  rm -f "$stamp"
  return $rc
}

# Put the previous binary and unit back and start it. 0 = restored and healthy, 1 = nothing to restore,
# 2 = restored but not healthy either.
rb_restore() {
  if [[ ! -f "$RB_DIR/homepod.prev" ]]; then
    echo "ROLLBACK IMPOSSIBLE: no previous version is stored in $RB_DIR." >&2
    return 1
  fi
  rb_say "Restoring the previous version ($(cat "$RB_DIR/prev.info" 2>/dev/null || echo 'date unknown'))..."
  systemctl stop "$RB_SERVICE" || true
  install -m 0755 "$RB_DIR/homepod.prev" "$RB_BIN"
  if [[ -f "$RB_DIR/homepod.service.prev" ]]; then
    install -m 0644 "$RB_DIR/homepod.service.prev" "$RB_UNIT"
    systemctl daemon-reload
  fi
  if rb_start_and_wait; then
    return 0
  fi
  return 2
}

# After the new version was installed and started: wait for health, otherwise roll back.
# Returns 0 = new version healthy, 2 = new version failed and the old one runs again, 3 = rollback failed too,
# 4 = new version failed and there was no previous version to go back to.
rb_verify_or_rollback() {
  local stamp="$1"
  rb_say "Waiting up to ${RB_TIMEOUT}s for the new version to be healthy (service active and ready marker or $RB_URL)..."
  if rb_wait_healthy "$stamp"; then
    rb_say "The new version is healthy."
    return 0
  fi
  echo "UPDATE FAILED: the new version did not become healthy within ${RB_TIMEOUT}s." >&2
  local rc=0
  rb_restore || rc=$?
  case "$rc" in
    0) echo "ROLLED BACK: the previous version is installed and running again. The new build was NOT kept." >&2; return 2 ;;
    1) echo "No previous version to go back to. The new version is installed but not healthy: check 'journalctl -u $RB_SERVICE'." >&2; return 4 ;;
    *) echo "ROLLBACK FAILED: the previous version was put back but is not healthy either. Check 'journalctl -u $RB_SERVICE'." >&2; return 3 ;;
  esac
}

# `update.sh --rollback`
rb_manual_rollback() {
  local rc=0
  rb_restore || rc=$?
  case "$rc" in
    0) rb_say "Rolled back: the previous version is running." ;;
    1) return 1 ;;
    *) echo "The previous version was put back but is not healthy. Check 'journalctl -u $RB_SERVICE'." >&2; return 3 ;;
  esac
}
