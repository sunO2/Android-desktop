#!/usr/bin/env bash
#
# Local/CI smoke test for Android Desktop.
#
#   ./scripts/smoke-test.sh
#   SKIP_NPM=1 ./scripts/smoke-test.sh
#   SKIP_BUILD=1 ./scripts/smoke-test.sh
#
# Runs: rustfmt check, workspace tests, release build, frontend install/build,
# and `player --help`. It never needs a device or a display. A full end-to-end
# session is covered by docs/COMPATIBILITY.md.

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

SKIP_NPM="${SKIP_NPM:-0}"
SKIP_BUILD="${SKIP_BUILD:-0}"
SKIP_TESTS="${SKIP_TESTS:-0}"

step() {
  echo
  echo "==> $*"
}

need() {
  if ! command -v "$1" >/dev/null 2>&1; then
    echo "error: '$1' is required but was not found in PATH" >&2
    exit 1
  fi
}

step "Checking required tools"
need cargo
need rustc

if command -v rustup >/dev/null 2>&1 && \
   ! rustup component list --installed 2>/dev/null | grep -q '^rustfmt'; then
  echo "warning: rustfmt may not be installed; trying 'rustup component add rustfmt'" >&2
  rustup component add rustfmt >/dev/null 2>&1 || true
fi
if ! cargo fmt --version >/dev/null 2>&1; then
  echo "error: cargo fmt is unavailable; install the rustfmt component" >&2
  exit 1
fi

if command -v adb >/dev/null 2>&1; then
  echo "adb: $(command -v adb)"
else
  echo "warning: adb not found; unit tests and --help still run, but a real session would fail." >&2
fi

step "Rust formatting (cargo fmt --all -- --check)"
cargo fmt --all -- --check

if [[ "$SKIP_TESTS" != "1" ]]; then
  step "Workspace tests (cargo test --workspace --locked)"
  cargo test --workspace --locked
else
  echo "Skipping workspace tests (SKIP_TESTS=1)"
fi

if [[ "$SKIP_BUILD" != "1" ]]; then
  step "Release build (engine, probe, player)"
  cargo build --release --locked -p probe -p player
else
  echo "Skipping release build (SKIP_BUILD=1)"
fi

step "Player CLI smoke test"
PLAYER="target/release/player"
if [[ ! -x "$PLAYER" ]]; then
  # Fall back to a debug run when the release build was skipped.
  echo "release player not found; using 'cargo run -p player -- --help'"
  SDL_VIDEODRIVER=dummy cargo run --locked -p player -- --help >/dev/null
else
  SDL_VIDEODRIVER=dummy "$PLAYER" --help >/dev/null
fi
echo "player --help: ok"

if [[ "$SKIP_NPM" != "1" ]]; then
  step "Frontend install and build"
  need npm
  need node
  (
    cd app
    if [[ -f package-lock.json ]]; then
      npm ci --no-audit --no-fund
    else
      npm install --no-audit --no-fund
    fi
    npm run build
  )
else
  echo "Skipping frontend (SKIP_NPM=1)"
fi

step "License report (non-strict)"
if [[ -x scripts/check-licenses.sh ]]; then
  ./scripts/check-licenses.sh || echo "warning: license scan reported findings (see above)" >&2
else
  echo "warning: scripts/check-licenses.sh is missing or not executable" >&2
fi

step "Smoke test passed"
echo "Reminder: device, audio, clipboard, DRM, and installer checks are manual."
echo "See docs/COMPATIBILITY.md and docs/RELEASE_CHECKLIST.md."
