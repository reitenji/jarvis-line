#!/usr/bin/env bash
# Both local and preview bundles need the layered catalog and the legacy icon.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
contents="${1:?app Contents directory required}"
catalog="$root/Resources/AppIcon.icon"
resources="$contents/Resources"
plist="$contents/Info.plist"
scratch="$(mktemp -d)"
trap 'rm -f "$scratch/icon.plist"; rmdir "$scratch"' EXIT
xcrun actool --platform macosx --target-device mac --minimum-deployment-target "$(plutil -extract LSMinimumSystemVersion raw "$plist")" \
  --app-icon AppIcon --compile "$resources" --output-partial-info-plist "$scratch/icon.plist" "$catalog"
test -s "$resources/Assets.car"
test -s "$resources/AppIcon.icns"
plutil -replace CFBundleIconName -string "$(plutil -extract CFBundleIconName raw "$scratch/icon.plist")" "$plist"
plutil -lint "$plist"
