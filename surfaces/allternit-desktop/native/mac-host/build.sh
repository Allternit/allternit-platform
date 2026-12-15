#!/usr/bin/env bash
# Builds the native Mac host ("Allternit Native.app") from the AllternitMac
# target in the iOS Xcode project, signs it with Developer ID when present
# (hardened runtime, timestamp, entitlements) and copies it to ./build/.
# Release build by default (CONFIGURATION=Debug for a quick local build). Desktop
# runs it through scripts/prepare-mac-host.cjs; notarization happens with the app.
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
REPO="$(cd "$HERE/../../../.." && pwd)"
IOS="$REPO/surfaces/allternit-mobile/ios"
DD="$REPO/.dd-mac"
OUT="$HERE/build/Allternit Native.app"
ENTITLEMENTS="$IOS/AllternitMac/AllternitMac.entitlements"

CONFIGURATION="${CONFIGURATION:-Release}"

# The AllternitMac packages need Swift tools 6.2 (Xcode 26; markdownview 3.0.0).
# The Desktop release job stays on the macos-15 runner, whose default is Xcode
# 16.4 (Zig can't link against the macOS 26 SDK), so use the newest Xcode 26
# install for this build only. A Mac with just Xcode.app, or an explicit
# DEVELOPER_DIR, is left alone. Run 49278431228 failed without this.
if [ -z "${DEVELOPER_DIR:-}" ]; then
  XCODE26="$(ls -d /Applications/Xcode_26*.app 2>/dev/null | sort -V | tail -1 || true)"
  if [ -n "$XCODE26" ]; then
    export DEVELOPER_DIR="$XCODE26/Contents/Developer"
    echo "Using $XCODE26 for the Mac host build."
  fi
fi

xcodebuild -project "$IOS/Allternit.xcodeproj" -scheme AllternitMac -configuration "$CONFIGURATION" \
  -derivedDataPath "$DD" build

BUILT="$DD/Build/Products/$CONFIGURATION/Allternit.app"

rm -rf "$OUT"
mkdir -p "$HERE/build"
ditto "$BUILT" "$OUT"

IDENTITY="$(security find-identity -v -p codesigning | sed -n 's/.*"\(Developer ID Application: [^"]*\)".*/\1/p' | head -1)"
if [ -n "$IDENTITY" ]; then
  echo "Signing with: $IDENTITY"
  codesign --force --options runtime --timestamp --entitlements "$ENTITLEMENTS" --sign "$IDENTITY" "$OUT"
else
  echo "No Developer ID Application identity; keeping the ad-hoc signature (socket team check is off)."
fi
codesign --verify --strict --verbose=2 "$OUT"
echo "Built: $OUT"
