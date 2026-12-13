#!/usr/bin/env bash
# Builds the native Mac host ("Allternit Native.app") from the AllternitMac
# target in the iOS Xcode project, signs it with Developer ID when present
# (hardened runtime, timestamp, entitlements) and copies it to ./build/.
# Spike (native-mac PLAN step 1): Debug build, no notarization.
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
REPO="$(cd "$HERE/../../../.." && pwd)"
IOS="$REPO/surfaces/allternit-mobile/ios"
DD="$REPO/.dd-mac"
OUT="$HERE/build/Allternit Native.app"
ENTITLEMENTS="$IOS/AllternitMac/AllternitMac.entitlements"

xcodebuild -project "$IOS/Allternit.xcodeproj" -scheme AllternitMac -configuration Debug \
  -derivedDataPath "$DD" build

BUILT="$DD/Build/Products/Debug/Allternit.app"
[ -d "$BUILT/Contents/Resources/Metadata.appintents" ] || { echo "missing Metadata.appintents" >&2; exit 1; }
[ -d "$BUILT/Contents/PlugIns/AllternitMacWidget.appex" ] || { echo "missing AllternitMacWidget.appex" >&2; exit 1; }

rm -rf "$OUT"
mkdir -p "$HERE/build"
ditto "$BUILT" "$OUT"

IDENTITY="$(security find-identity -v -p codesigning | sed -n 's/.*"\(Developer ID Application: [^"]*\)".*/\1/p' | head -1)"
if [ -n "$IDENTITY" ]; then
  echo "Signing with: $IDENTITY"
  # Inside-out: the sandboxed "Allternit Today" widget first, with its own entitlements.
  for APPEX in "$OUT"/Contents/PlugIns/*.appex; do
    [ -d "$APPEX" ] || continue
    codesign --force --options runtime --timestamp --entitlements "$IOS/AllternitMacWidget/AllternitMacWidget.entitlements" --sign "$IDENTITY" "$APPEX"
  done
  codesign --force --options runtime --timestamp --entitlements "$ENTITLEMENTS" --sign "$IDENTITY" "$OUT"
else
  echo "No Developer ID Application identity; keeping the ad-hoc signature (socket team check is off)."
fi
codesign --verify --strict --verbose=2 "$OUT"
echo "Built: $OUT"
