#!/usr/bin/env bash
# Refuse a commit that contains key patterns or secret files.
#
#   scripts/check-secrets.sh                scan the files staged for commit (index content)
#   scripts/check-secrets.sh --changed      scan changed and new files in the working tree
#   scripts/check-secrets.sh --files A B..  scan exactly these files (no git needed; for tests)
#
# Exit 0 = clean, 1 = something found. Matches are printed masked, never in full.
# Deliberate fake values (tests) are listed in scripts/secrets-allowlist.txt as "<path>::<text>".
set -u

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ALLOW="$HERE/secrets-allowlist.txt"
ROOT="$(cd "$HERE/.." && pwd)"

# name|extended regex (a prefix alone, as written in source code, is not a hit: a body must follow)
PATTERNS=(
  'Anthropic key|sk-ant-[A-Za-z0-9_-]{8,}'
  'GitHub token|ghp_[A-Za-z0-9]{20,}'
  'GitHub fine-grained token|github_pat_[A-Za-z0-9_]{20,}'
  'Slack bot token|xoxb-[A-Za-z0-9-]{10,}'
  'AWS access key id|AKIA[0-9A-Z]{16}'
  'Private key|-----BEGIN ([A-Z0-9]+ )*PRIVATE KEY-----'
  'Matrix token|syt_[A-Za-z0-9_-]{10,}'
)

MODE=staged
FILES=()
case "${1:-}" in
  --files)   MODE=files; shift; FILES=("$@") ;;
  --changed) MODE=changed ;;
  "")        ;;
  *) echo "usage: $0 [--changed | --files FILE...]" >&2; exit 2 ;;
esac
if [ "$MODE" = files ] && [ ${#FILES[@]} -eq 0 ]; then
  echo "--files needs at least one file" >&2; exit 2
fi

# Path relative to the repo root, without a leading ./
norm() {
  local p="$1"
  p="${p#"$ROOT"/}"
  p="${p#./}"
  printf '%s' "$p"
}

if [ "$MODE" = staged ]; then
  cd "$ROOT" || exit 2
  while IFS= read -r -d '' f; do FILES+=("$f"); done \
    < <(git diff --cached --name-only --diff-filter=ACMR -z)
elif [ "$MODE" = changed ]; then
  cd "$ROOT" || exit 2
  while IFS= read -r -d '' f; do FILES+=("$f"); done \
    < <(git ls-files -m -o --exclude-standard -z)
fi

allowed() { # path text
  [ -f "$ALLOW" ] && grep -qxF -- "$1::$2" "$ALLOW"
}

mask() { # show only the first 8 characters of a match
  local s="$1"
  if [ ${#s} -gt 8 ]; then printf '%s...' "${s:0:8}"; else printf '%s' "$s"; fi
}

TMP="$(mktemp)"
trap 'rm -f "$TMP"' EXIT
BAD=0
COUNT=0

for f in "${FILES[@]}"; do
  rel="$(norm "$f")"
  [ "$rel" = "scripts/secrets-allowlist.txt" ] && continue
  base="${rel##*/}"
  COUNT=$((COUNT + 1))

  if [ "$base" = "secrets.toml" ] || [ "$base" = ".env" ]; then
    echo "REFUSED: $rel is a secrets file name; keep it out of git"
    BAD=1
    continue
  fi

  if [ "$MODE" = staged ]; then
    git show ":$f" > "$TMP" 2>/dev/null || continue
  else
    [ -f "$f" ] || continue
    cat -- "$f" > "$TMP"
  fi

  for entry in "${PATTERNS[@]}"; do
    name="${entry%%|*}"
    re="${entry#*|}"
    while IFS= read -r hit; do
      [ -n "$hit" ] || continue
      line="${hit%%:*}"
      text="${hit#*:}"
      allowed "$rel" "$text" && continue
      echo "REFUSED: $rel:$line looks like a $name ($(mask "$text"))"
      BAD=1
    done < <(grep -aonE -e "$re" "$TMP")
  done
done

if [ "$BAD" -ne 0 ]; then
  echo "Secret check FAILED. Remove the value, or for a deliberate fake add it to scripts/secrets-allowlist.txt."
  exit 1
fi
echo "Secret check ok ($COUNT files)."
