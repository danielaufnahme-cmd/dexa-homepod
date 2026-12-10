#!/usr/bin/env bash
# Commit and push everything:  scripts/commit.sh "message" [--no-test]
# Steps: show changes, secret check, quick tests, git add -A, git commit, git push.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

MSG=""
RUN_TESTS=1
for arg in "$@"; do
  case "$arg" in
    --no-test) RUN_TESTS=0 ;;
    -h|--help) echo 'usage: scripts/commit.sh "message" [--no-test]'; exit 0 ;;
    *) if [ -z "$MSG" ]; then MSG="$arg"; else echo "Only one message allowed (put it in quotes)." >&2; exit 1; fi ;;
  esac
done

if [ -z "${MSG//[[:space:]]/}" ]; then
  echo "Refusing: the commit message is empty." >&2
  echo 'usage: scripts/commit.sh "message" [--no-test]' >&2
  exit 1
fi

# First-run check: the secret-check hook must be enabled.
if [ "$(git config --get core.hooksPath || true)" != ".githooks" ]; then
  echo "One-time setup needed. Run this once, then run commit.sh again:" >&2
  echo "  git config core.hooksPath .githooks" >&2
  exit 1
fi

echo "== Changes"
if [ -z "$(git status --porcelain)" ]; then
  echo "Nothing to commit."
  exit 0
fi
git status --short | sed -n '1,40p'
git diff --stat | tail -n 5

echo "== Secret check"
scripts/check-secrets.sh --changed

if [ "$RUN_TESTS" -eq 1 ]; then
  echo "== Tests (cargo test --workspace)"
  (cd software && cargo test --workspace)
else
  echo "== Tests skipped (--no-test)"
fi

echo "== Commit and push"
git add -A
git commit -m "$MSG"
git push
echo "Done."
