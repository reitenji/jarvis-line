#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
APP_NAME="Jarvis Line"
PRODUCT_NAME="JarvisLine"
CONFIGURATION="${CONFIGURATION:-release}"
ROOT="$(cd "$ROOT_DIR/../../.." && pwd)"
BUILD_DIR="$ROOT_DIR/.build/desktop"
MANIFEST="$ROOT/apps/desktop/Cargo.toml"
DIST_DIR="$ROOT_DIR/dist"
APP_DIR="$DIST_DIR/$APP_NAME.app"

cd "$ROOT"
export MACOSX_DEPLOYMENT_TARGET=13.0
flags=(--locked --manifest-path "$MANIFEST" --features gpui_platform/runtime_shaders --target-dir "$BUILD_DIR")
case "$CONFIGURATION" in
  release) flags+=(--release) ;;
  debug) ;;
  *) echo "Unknown configuration" >&2; exit 1 ;;
esac
cargo test "${flags[@]}"
cargo build "${flags[@]}" --bins

rm -rf "$APP_DIR" "$DIST_DIR/JarvisLine.app"
mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Resources"

cp "$ROOT_DIR/Resources/Info.plist" "$APP_DIR/Contents/Info.plist"
cp "$ROOT_DIR/Resources/AppIcon.icns" "$APP_DIR/Contents/Resources/AppIcon.icns"
cp "$ROOT_DIR/Resources/BrandMark.png" "$APP_DIR/Contents/Resources/BrandMark.png"
cp "$BUILD_DIR/$CONFIGURATION/$PRODUCT_NAME" "$APP_DIR/Contents/MacOS/$PRODUCT_NAME"
chmod +x "$APP_DIR/Contents/MacOS/$PRODUCT_NAME"
bash "$ROOT_DIR/scripts/bundle-runtime.sh" "$APP_DIR/Contents/Resources/runtime"
install -m 755 "$BUILD_DIR/$CONFIGURATION/jarvis-play" "$APP_DIR/Contents/Resources/runtime/bin/jarvis-play"
pwsh -NoProfile -NonInteractive -File "$ROOT/scripts/desktop-preview-notices.ps1" \
  -Target "$(rustc -vV | awk '/^host: / { print $2 }')" -Destination "$APP_DIR/Contents/Resources/runtime/licenses/desktop"
codesign --force --sign - "$APP_DIR/Contents/Resources/runtime/bin/jarvis-play"

if command -v codesign >/dev/null 2>&1; then
  codesign --force --deep --sign - "$APP_DIR" >/dev/null
fi

if [[ "${GITHUB_ACTIONS:-}" == "true" ]]; then
  JARVIS_DESKTOP_TEST_CLI="$APP_DIR/Contents/Resources/runtime/bin/jarvis-line" \
    cargo test "${flags[@]}" --bin JarvisLine packaged_runtime_reports_desktop_state -- --ignored
fi

echo "Created: $APP_DIR"
echo "Open with: open '$APP_DIR'"
