#!/usr/bin/env bash
set -euo pipefail

APP_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ROOT="$(cd "$APP_ROOT/../../.." && pwd)"
RUNTIME="${1:?runtime directory required}"
case "$(uname -m)" in
  arm64) TARGET=aarch64-apple-darwin ;;
  x86_64) TARGET=x86_64-apple-darwin ;;
  *) echo "Unsupported macOS architecture." >&2; exit 1 ;;
esac
BUILD="$APP_ROOT/.build/native"
cargo fetch --locked --manifest-path "$ROOT/native/Cargo.toml"
cargo build --locked --release --manifest-path "$ROOT/native/Cargo.toml" \
  --target "$TARGET" --target-dir "$BUILD" --bin jarvis-line
mkdir -p "$RUNTIME/bin" "$RUNTIME/licenses"
install -m 755 "$BUILD/$TARGET/release/jarvis-line" "$RUNTIME/bin/jarvis-line"
install -m 644 "$ROOT/LICENSE" "$RUNTIME/Jarvis-Line-LICENSE"
install -m 644 "$ROOT/THIRD_PARTY_NOTICES.md" "$RUNTIME/licenses/"
bash "$APP_ROOT/scripts/bundle-voice-libs.sh" "$RUNTIME" "$APP_ROOT/.build/runtime-cache"
cargo run --locked --manifest-path "$ROOT/tools/package/Cargo.toml" -- \
  marketplace "$RUNTIME/codex-plugin"
cargo run --locked --manifest-path "$ROOT/tools/package/Cargo.toml" -- \
  notices "$ROOT/native/Cargo.lock" "$RUNTIME/licenses/native"
codesign --force --sign - "$RUNTIME/bin/jarvis-line"
touch "$RUNTIME/.jarvis-line-bundled" "$RUNTIME/.jarvis-line-native-plugin-hook"
