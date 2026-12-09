#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
APP_ROOT="$ROOT_DIR/apps/macos/JarvisLine"
APP_PATH="$APP_ROOT/dist/Jarvis Line.app"
DMG_PATH="$APP_ROOT/dist/JarvisLine-macOS.dmg"
MOUNT_DIR="$(mktemp -d "${TMPDIR:-/tmp}/jarvis-line-dmg.XXXXXX")"
ATTACHED=0

cleanup() {
  if [[ "$ATTACHED" -eq 1 ]]; then
    hdiutil detach "$MOUNT_DIR" -quiet || true
  fi
  rmdir "$MOUNT_DIR" 2>/dev/null || true
}
trap cleanup EXIT

"$APP_ROOT/scripts/package-app.sh"
plutil -lint "$APP_PATH/Contents/Info.plist"
test -x "$APP_PATH/Contents/MacOS/JarvisLine"
codesign --verify --deep --strict "$APP_PATH"

SKIP_APP_BUILD=1 "$APP_ROOT/scripts/package-dmg.sh"
test -s "$DMG_PATH"
test -s "$DMG_PATH.sha256"
hdiutil attach "$DMG_PATH" -nobrowse -readonly -mountpoint "$MOUNT_DIR" -quiet
ATTACHED=1

APP_COUNT="$(find "$MOUNT_DIR" -maxdepth 1 -type d -name '*.app' | wc -l | tr -d ' ')"
if [[ "$APP_COUNT" != "1" || ! -d "$MOUNT_DIR/Jarvis Line.app" ]]; then
  echo "Expected exactly one Jarvis Line.app in the DMG, found $APP_COUNT." >&2
  exit 1
fi
codesign --verify --deep --strict "$MOUNT_DIR/Jarvis Line.app"
RUNTIME="$MOUNT_DIR/Jarvis Line.app/Contents/Resources/runtime"
test -f "$RUNTIME/.jarvis-line-bundled"
test -f "$RUNTIME/.jarvis-line-native-plugin-hook"
test -s "$RUNTIME/licenses/native/metadata.json"
CLI="$RUNTIME/bin/jarvis-line"
for binary in "$CLI" "$RUNTIME/bin/jarvis-play" "$RUNTIME/lib/libonnxruntime.dylib" "$RUNTIME/lib/libespeak-ng.dylib"; do
  lipo "$binary" -verify_arch "$(uname -m)"
  codesign --verify --strict "$binary"
done
test -z "$(find "$RUNTIME" \( -iname 'python*' -o -iname 'libpython*' -o -name '*.py' -o -name '*.pyc' -o -name 'site-packages' \) -print -quit)"
if otool -L "$CLI" | grep -qi python; then echo "Linked interpreter in native runtime" >&2; exit 1; fi
version="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$APP_PATH/Contents/Info.plist")"
test "$("$CLI" -V)" = "jarvis-line $version"
python3 -IB "$ROOT_DIR/scripts/verify-macos-setup.py" "$CLI"
python3 -IB "$ROOT_DIR/scripts/verify-bundled-sessions.py" "$CLI"
if [[ -n "${JARVIS_TEST_KOKORO_MODEL:-}${JARVIS_TEST_KOKORO_VOICES:-}${JARVIS_TEST_PIPER_MODEL:-}" ]]; then
  python3 -IB "$ROOT_DIR/scripts/verify-native-voices.py" "$CLI" \
    --kokoro-model "${JARVIS_TEST_KOKORO_MODEL:?}" --kokoro-voices "${JARVIS_TEST_KOKORO_VOICES:?}" \
    --piper-model "${JARVIS_TEST_PIPER_MODEL:?}"
fi

hdiutil detach "$MOUNT_DIR" -quiet
ATTACHED=0
(
  cd "$(dirname "$DMG_PATH")"
  shasum -a 256 -c "$(basename "$DMG_PATH").sha256"
)

echo "macos_artifacts_ok"
