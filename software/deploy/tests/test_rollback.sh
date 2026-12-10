#!/usr/bin/env bash
# Tests for deploy/rollback.sh (the update safety net). Runs in a scratch directory with a stub `systemctl` and
# `curl` first in PATH: nothing on this machine is installed, started or changed.
#   bash deploy/tests/test_rollback.sh
set -u
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROLLBACK="$HERE/../rollback.sh"

SANDBOXES=()
trap 'for d in "${SANDBOXES[@]}"; do rm -rf "$d"; done' EXIT   # only the scratch dirs this script made
PASS=0; FAIL=0
ok()   { PASS=$((PASS + 1)); echo "  ok   - $1"; }
bad()  { FAIL=$((FAIL + 1)); echo "  FAIL - $1"; }
check() { # check "name" command...
  local name="$1"; shift
  if "$@" >/dev/null 2>&1; then ok "$name"; else bad "$name"; fi
}

# A fresh sandbox: fake bin dir with stubs, fake install paths, and a state dir the stubs read.
new_sandbox() {
  SB="$(mktemp -d)"; SANDBOXES+=("$SB")
  mkdir -p "$SB/bin" "$SB/state" "$SB/inst" "$SB/data/health"
  : > "$SB/log"
  cat > "$SB/bin/systemctl" <<'STUB'
#!/usr/bin/env bash
# state files: active (service is running), start_fails, new_is_broken (running only while the OLD binary is installed)
S="$SANDBOX/state"
echo "systemctl $*" >> "$SANDBOX/log"
case "$1" in
  is-active) shift; [[ -f "$S/active" ]] ;;
  start)
    if [[ -f "$S/start_fails" ]]; then rm -f "$S/active"; exit 1; fi
    if [[ -f "$S/broken_marker" ]] && grep -q "$(cat "$S/broken_marker")" "$HOMEPOT_BIN_DEST" 2>/dev/null; then
      rm -f "$S/active"          # a binary with the "broken" text crashes at once
    else
      touch "$S/active"
      # a healthy app writes its ready marker shortly after start
      if [[ -f "$S/writes_marker" ]]; then ( sleep 0.3; echo ready > "$HOMEPOT_READY_MARKER" ) & fi
    fi ;;
  stop) rm -f "$S/active" ;;
  *) : ;;
esac
exit 0
STUB
  cat > "$SB/bin/curl" <<'STUB'
#!/usr/bin/env bash
echo "curl $*" >> "$SANDBOX/log"
[[ -f "$SANDBOX/state/api_ok" ]] && [[ -f "$SANDBOX/state/active" ]]
STUB
  chmod +x "$SB/bin/systemctl" "$SB/bin/curl"
  export SANDBOX="$SB"
  export PATH="$SB/bin:$PATH"
  export HOMEPOT_BIN_DEST="$SB/inst/homepot"
  export HOMEPOT_UNIT_DEST="$SB/inst/homepot.service"
  export HOMEPOT_ROLLBACK_DIR="$SB/rollback"
  export HOMEPOT_READY_MARKER="$SB/data/health/ready"
  export HOMEPOT_HEALTH_URL="http://127.0.0.1:1/api/status"
  export HOMEPOT_HEALTH_TIMEOUT=2
  export HOMEPOT_HEALTH_POLL=1
  # shellcheck source=../rollback.sh
  source "$ROLLBACK"
  # "installed before the update"
  printf 'OLD-BINARY\n' > "$HOMEPOT_BIN_DEST"; chmod 755 "$HOMEPOT_BIN_DEST"
  printf 'OLD-UNIT\n' > "$HOMEPOT_UNIT_DEST"
  touch "$SB/state/active"
}

# What update.sh does around the new install: snapshot, install the new files, start, verify.
simulate_update() {
  rb_snapshot >/dev/null
  systemctl stop homepot.service
  printf '%s\n' "${NEW_BIN:-NEW-BINARY}" > "$HOMEPOT_BIN_DEST"
  printf 'NEW-UNIT\n' > "$HOMEPOT_UNIT_DEST"
  systemctl daemon-reload
  local stamp; stamp="$(rb_new_stamp)"
  systemctl start homepot.service
  rb_verify_or_rollback "$stamp"
  local rc=$?
  rm -f "$stamp"
  return $rc
}

echo "1. snapshot keeps the installed binary and unit"
new_sandbox
rb_snapshot >/dev/null
check "previous binary kept" grep -q OLD-BINARY "$SB/rollback/homepot.prev"
check "previous unit kept" grep -q OLD-UNIT "$SB/rollback/homepot.service.prev"

echo "2. healthy new version (ready marker): stays installed, no rollback"
new_sandbox; touch "$SB/state/writes_marker"
OUT="$(simulate_update 2>&1)"; RC=$?
[[ $RC -eq 0 ]] && ok "returns 0" || bad "returns 0 (got $RC)"
check "new binary stays" grep -q NEW-BINARY "$HOMEPOT_BIN_DEST"
check "new unit stays" grep -q NEW-UNIT "$HOMEPOT_UNIT_DEST"
[[ "$OUT" != *ROLLED* ]] && ok "no rollback message" || bad "no rollback message"

echo "3. healthy new version (only /api/status answers): stays installed"
new_sandbox; touch "$SB/state/api_ok"
OUT="$(simulate_update 2>&1)"; RC=$?
[[ $RC -eq 0 ]] && ok "returns 0" || bad "returns 0 (got $RC)"
check "new binary stays" grep -q NEW-BINARY "$HOMEPOT_BIN_DEST"

echo "4. new version crashes at start: previous version is restored and started"
new_sandbox; echo "BROKEN" > "$SB/state/broken_marker"; touch "$SB/state/api_ok"
NEW_BIN="NEW-BINARY BROKEN" simulate_update >"$SB/out" 2>&1; RC=$?
[[ $RC -eq 2 ]] && ok "returns 2 (rolled back)" || bad "returns 2 (got $RC)"
check "old binary is back" grep -q '^OLD-BINARY$' "$HOMEPOT_BIN_DEST"
check "old unit is back" grep -q '^OLD-UNIT$' "$HOMEPOT_UNIT_DEST"
check "service was started again" test -f "$SB/state/active"
check "message says ROLLED BACK" grep -q "ROLLED BACK" "$SB/out"
check "message says UPDATE FAILED" grep -q "UPDATE FAILED" "$SB/out"
check "daemon-reload ran after the unit came back" bash -c "grep -c 'daemon-reload' '$SB/log' | grep -q '^[2-9]'"

echo "5. new version runs but never says ready (no marker, API down): rolled back"
new_sandbox   # active stays true, but neither marker nor api_ok
simulate_update >"$SB/out" 2>&1; RC=$?
[[ $RC -eq 3 ]] && ok "returns 3 (the old one is not healthy either in this sandbox)" || bad "returns 3 (got $RC)"
check "old binary is back" grep -q '^OLD-BINARY$' "$HOMEPOT_BIN_DEST"
check "message says ROLLBACK FAILED" grep -q "ROLLBACK FAILED" "$SB/out"

echo "6. new version never says ready but the old one does: rolled back cleanly"
new_sandbox
# The API answers only when the OLD binary is installed.
cat > "$SB/bin/curl" <<'STUB'
#!/usr/bin/env bash
grep -q '^OLD-BINARY$' "$HOMEPOT_BIN_DEST" && [[ -f "$SANDBOX/state/active" ]]
STUB
simulate_update >"$SB/out" 2>&1; RC=$?
[[ $RC -eq 2 ]] && ok "returns 2" || bad "returns 2 (got $RC)"
check "old binary is back" grep -q '^OLD-BINARY$' "$HOMEPOT_BIN_DEST"
check "message says ROLLED BACK" grep -q "ROLLED BACK" "$SB/out"

echo "7. service fails to start at all"
new_sandbox; touch "$SB/state/start_fails"
simulate_update >"$SB/out" 2>&1; RC=$?
[[ $RC -ne 0 ]] && ok "returns non-zero ($RC)" || bad "returns non-zero"
check "message says UPDATE FAILED" grep -q "UPDATE FAILED" "$SB/out"

echo "8. first install (nothing to go back to)"
new_sandbox; rm -f "$HOMEPOT_BIN_DEST" "$HOMEPOT_UNIT_DEST" "$SB/state/active"
simulate_update >"$SB/out" 2>&1; RC=$?
[[ $RC -eq 4 ]] && ok "returns 4" || bad "returns 4 (got $RC)"
check "message says no previous version" grep -q "No previous version" "$SB/out"

echo "9. manual --rollback (rb_manual_rollback)"
new_sandbox; touch "$SB/state/api_ok"
rb_snapshot >/dev/null
printf 'NEW-BINARY\n' > "$HOMEPOT_BIN_DEST"; printf 'NEW-UNIT\n' > "$HOMEPOT_UNIT_DEST"
rb_manual_rollback >"$SB/out" 2>&1; RC=$?
[[ $RC -eq 0 ]] && ok "returns 0" || bad "returns 0 (got $RC)"
check "old binary is back" grep -q '^OLD-BINARY$' "$HOMEPOT_BIN_DEST"
check "old unit is back" grep -q '^OLD-UNIT$' "$HOMEPOT_UNIT_DEST"
check "says rolled back" grep -q "Rolled back" "$SB/out"

echo "10. manual --rollback with nothing stored"
new_sandbox
rb_manual_rollback >"$SB/out" 2>&1; RC=$?
[[ $RC -eq 1 ]] && ok "returns 1" || bad "returns 1 (got $RC)"
check "says rollback impossible" grep -q "ROLLBACK IMPOSSIBLE" "$SB/out"

echo "11. update.sh is wired to the rollback logic"
UPDATE="$HERE/../update.sh"
check "update.sh parses" bash -n "$UPDATE"
check "update.sh knows --rollback" grep -q -- '--rollback) DO_ROLLBACK=1' "$UPDATE"
check "update.sh snapshots before installing" bash -c "grep -n 'rb_snapshot' '$UPDATE' | head -1 | cut -d: -f1 | xargs -I{} test {} -lt \$(grep -n 'install -m 0755 \"\$BIN_PATH\"' '$UPDATE' | head -1 | cut -d: -f1)"
check "update.sh verifies after start" grep -q 'rb_verify_or_rollback' "$UPDATE"

echo
echo "passed: $PASS  failed: $FAIL"
[[ $FAIL -eq 0 ]]
