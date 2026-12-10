#!/usr/bin/env bash
# Make a release:  scripts/release.sh 0.2.0 [--no-test]     (0.2 is accepted and means 0.2.0)
# Bumps the workspace version, moves "Unreleased" in CHANGELOG.md under the new version,
# commits, tags vX.Y.Z and pushes the commit and the tag.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

VERSION=""
RUN_TESTS=1
for arg in "$@"; do
  case "$arg" in
    --no-test) RUN_TESTS=0 ;;
    -h|--help) echo "usage: scripts/release.sh X.Y.Z [--no-test]"; exit 0 ;;
    *) VERSION="$arg" ;;
  esac
done

if [[ "$VERSION" =~ ^[0-9]+\.[0-9]+$ ]]; then VERSION="$VERSION.0"; fi
if ! [[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "usage: scripts/release.sh X.Y.Z   (for example 0.2.0)" >&2
  exit 1
fi
TAG="v$VERSION"
DATE="$(date +%F)"

if [ "$(git config --get core.hooksPath || true)" != ".githooks" ]; then
  echo "One-time setup needed first:  git config core.hooksPath .githooks" >&2
  exit 1
fi
if [ -n "$(git status --porcelain)" ]; then
  echo "The working tree is not clean. Commit first (scripts/commit.sh)." >&2
  exit 1
fi
if git rev-parse -q --verify "refs/tags/$TAG" >/dev/null; then
  echo "Tag $TAG already exists." >&2
  exit 1
fi
if ! grep -q '^## Unreleased' CHANGELOG.md; then
  echo 'CHANGELOG.md has no "## Unreleased" section.' >&2
  exit 1
fi
# The Unreleased section must have at least one line of content.
if [ -z "$(awk '/^## Unreleased/{f=1;next} /^## /{f=0} f && NF' CHANGELOG.md)" ]; then
  echo 'The "Unreleased" section of CHANGELOG.md is empty. Write what changed first.' >&2
  exit 1
fi

CUR="$(awk '/^\[workspace.package\]/{f=1;next} /^\[/{f=0} f && /^version *=/{gsub(/[" ]/,"",$0); sub(/^version=/,"",$0); print; exit}' software/Cargo.toml)"
echo "Release: $CUR -> $VERSION ($TAG, $DATE)"

if [ "$RUN_TESTS" -eq 1 ]; then
  (cd software && cargo test --workspace)
fi

# 1. Workspace version (only the line inside [workspace.package]).
awk -v v="$VERSION" '
  /^\[workspace.package\]/ {f=1}
  /^\[/ && !/^\[workspace.package\]/ {f=0}
  f && /^version *=/ && !done {print "version = \"" v "\""; done=1; next}
  {print}' software/Cargo.toml > software/Cargo.toml.new
mv software/Cargo.toml.new software/Cargo.toml
(cd software && cargo update --workspace --offline)

# 2. Changelog: keep an empty Unreleased on top, the old content goes under the new version.
awk -v v="$VERSION" -v d="$DATE" '
  /^## Unreleased/ && !done {print; print ""; print "## " v " - " d; done=1; next}
  {print}' CHANGELOG.md > CHANGELOG.md.new
mv CHANGELOG.md.new CHANGELOG.md

# 3. Commit, tag, push.
git add software/Cargo.toml software/Cargo.lock CHANGELOG.md
git commit -m "Release $VERSION"
git tag -a "$TAG" -m "Dexa HomePod $VERSION"
git push
git push origin "$TAG"
echo "Released $TAG."
