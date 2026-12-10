# Changelog

Versions are simple: 0.1, 0.2, and so on. Newest first.

## Unreleased

- GitHub Actions check on every push and pull request: format, lint, tests, the Pi build check and a Python syntax check.
- Secret check before every commit (`scripts/check-secrets.sh`, enabled through `.githooks/pre-commit`).
- `scripts/commit.sh` and `scripts/release.sh` for committing and releasing.
- `docs/ARCHITECTURE.md`: a diagram of the parts and how they talk.
- README: how to use your own wake word, and a "Working on it" section.

## 0.1.0 - 2026-12-10

First public version. Everything passes its tests on a desktop PC; nothing has run on the real hardware yet.

- HomePod app (Rust, Slint touch UI): voice assistant with the wake word "Dexa", music, timers and alarms, reminders, mail and calendar, parcels, notes, a study hub and a web panel.
- Wake word listener and camera helper (Python): microWakeWord detection, presence, gestures and QR codes. The "Dexa" wake model itself is not included.
- PC companion for Linux (tray app) and the `dexa_link` protocol between the PC and the HomePod.
- Aux deck: a touch keyboard, touchpad and control deck for Desktop Mode on the HomePod screen.
- Install and update scripts, a systemd service, Matrix and ntfy messages.
- 3D-printable folding enclosure (OpenSCAD files and STL files in `cad2/` and `out2/`).
