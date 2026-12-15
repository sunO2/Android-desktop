#!/usr/bin/env bash
# Build the on-device app metadata helper and stage it for Tauri bundling.
#
# The helper is a tiny dex run as the shell user via `app_process` (the same
# mechanism scrcpy uses). It prints launchable apps with label, version and a
# rendered 128x128 icon as JSON. It does not need root or Shizuku.
set -euo pipefail

cd "$(dirname "$0")/.."

find_sdk() {
  for candidate in \
    "${ANDROID_HOME:-}" \
    "${ANDROID_SDK_ROOT:-}" \
    "$HOME/develop/android/sdk" \
    "$HOME/Android/Sdk" \
    "$HOME/android-sdk"; do
    if [ -n "$candidate" ] && [ -d "$candidate/build-tools" ]; then
      echo "$candidate"
      return 0
    fi
  done
  return 1
}

if ! SDK="$(find_sdk)"; then
  echo "error: Android SDK not found (set ANDROID_HOME)" >&2
  exit 1
fi

BUILD_TOOLS_DIR="$(find "$SDK/build-tools" -maxdepth 1 -mindepth 1 -type d | sort -V | tail -1)"
[ -f "$BUILD_TOOLS_DIR/lib/d8.jar" ] || { echo "error: d8.jar not found in $BUILD_TOOLS_DIR" >&2; exit 1; }
ANDROID_JAR="$SDK/platforms/android-33/android.jar"
if [ ! -f "$ANDROID_JAR" ]; then
  PLATFORM_DIR="$(find "$SDK/platforms" -maxdepth 1 -mindepth 1 -type d | sort -V | tail -1)"
  ANDROID_JAR="$PLATFORM_DIR/android.jar"
fi
[ -f "$ANDROID_JAR" ] || { echo "error: android.jar not found under $SDK/platforms" >&2; exit 1; }

OUT="target/helper"
rm -rf "$OUT"
mkdir -p "$OUT/classes" "$OUT/dex"

javac --release 11 -Xlint:-options \
  -cp "$ANDROID_JAR" \
  -d "$OUT/classes" \
  $(find helper/src -name '*.java')

java -cp "$BUILD_TOOLS_DIR/lib/d8.jar" com.android.tools.r8.D8 \
  --release --min-api 26 --lib "$ANDROID_JAR" \
  --output "$OUT/dex" \
  $(find "$OUT/classes" -name '*.class')

mkdir -p assets app/src-tauri/resources
cp "$OUT/dex/classes.dex" assets/android-desktop-helper.dex
cp "$OUT/dex/classes.dex" app/src-tauri/resources/android-desktop-helper.dex

echo "==> helper dex staged: assets/android-desktop-helper.dex"
ls -l assets/android-desktop-helper.dex
HASH="$(sha256sum assets/android-desktop-helper.dex | awk '{print $1}')"
echo "sha256: $HASH"
python3 - "$HASH" <<'PY'
import re
import sys
from pathlib import Path

path = Path("app/src-tauri/src/lib.rs")
text = path.read_text()
updated, count = re.subn(
    r'const HELPER_SHA256: &str = "[0-9a-f]{64}";',
    f'const HELPER_SHA256: &str = "{sys.argv[1]}";',
    text,
    count=1,
)
if count != 1:
    raise SystemExit("error: could not find HELPER_SHA256 in app/src-tauri/src/lib.rs")
path.write_text(updated)
print(f"==> HELPER_SHA256 updated in app/src-tauri/src/lib.rs")
PY
