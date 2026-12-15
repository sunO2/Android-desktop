#!/usr/bin/env bash
# Build the `player` binary and stage it as a Tauri sidecar.
#
# Tauri expects an external binary named `binaries/player-<target-triple>`
# (plus `.exe` on Windows). Run this before `npm run tauri build`, or use the
# `npm run tauri:build` helper which invokes it automatically.
#
# Usage:
#   scripts/build-sidecar.sh [--target <triple>]
#
# Without `--target` the host triple reported by rustc is used.

set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN_DIR="$ROOT_DIR/app/src-tauri/binaries"

TARGET_TRIPLE=""
while [[ $# -gt 0 ]]; do
    case "$1" in
        --target)
            TARGET_TRIPLE="${2:?--target requires a triple}"
            shift 2
            ;;
        -h|--help)
            sed -n '2,14p' "${BASH_SOURCE[0]}"
            exit 0
            ;;
        *)
            echo "error: unknown argument: $1" >&2
            exit 1
            ;;
    esac
done

if [[ -z "$TARGET_TRIPLE" ]]; then
    TARGET_TRIPLE="$(rustc -vV | sed -n 's/^host: //p')"
fi

if [[ -z "$TARGET_TRIPLE" ]]; then
    echo "error: could not determine the Rust host triple (rustc -vV)" >&2
    exit 1
fi

EXEEXT=""
case "$TARGET_TRIPLE" in
    *windows*) EXEEXT=".exe" ;;
    *darwin*)
        # SDL2 is built from source through CMake. CMake otherwise defaults to
        # the host macOS version for its object files, while Rust links for its
        # own (often older) deployment target, producing:
        #   "object file was built for newer 'macOS' version ... than being linked ..."
        # Keep the sidecar and the bundler on one target. Override by exporting
        # MACOSX_DEPLOYMENT_TARGET before invoking this script.
        export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-12.0}"
        echo "==> macOS deployment target: $MACOSX_DEPLOYMENT_TARGET"
        ;;
esac

BUILD_ARGS=(build --release -p player)
if [[ -n "${CARGO_BUILD_TARGET:-}" ]]; then
    BUILD_ARGS+=(--target "$CARGO_BUILD_TARGET")
fi

echo "==> building player (release, $TARGET_TRIPLE)"
( cd "$ROOT_DIR" && cargo "${BUILD_ARGS[@]}" )

if [[ -n "${CARGO_BUILD_TARGET:-}" ]]; then
    SOURCE="$ROOT_DIR/target/$CARGO_BUILD_TARGET/release/player$EXEEXT"
else
    SOURCE="$ROOT_DIR/target/release/player$EXEEXT"
fi

if [[ ! -f "$SOURCE" ]]; then
    echo "error: expected player binary not found at $SOURCE" >&2
    exit 1
fi

DEST="$BIN_DIR/player-$TARGET_TRIPLE$EXEEXT"
mkdir -p "$BIN_DIR"
cp -f "$SOURCE" "$DEST"
chmod +x "$DEST"

echo "==> sidecar staged: ${DEST#$ROOT_DIR/}"
echo "    $(du -h "$DEST" | cut -f1)"
