#!/bin/bash
# Builds the Dock icon reader into native/dock-spot/build/DockSpot, universal
# arm64 + x86_64.
#
# Run by `npm run prepare:dock-spot`, which is part of build:electron,
# build:electron:dmg, pack and dist. electron-builder's mac extraResources
# copies the binary to Contents/Resources/native/dock-spot/ and mac.binaries
# signs it. Desktop runs it from there (src/main/dock-spot.ts).
#
# Not macOS: prints a note and exits 0.
set -euo pipefail

if [ "$(uname -s)" != "Darwin" ]; then
  echo "[dock-spot] Not macOS: nothing to build."
  exit 0
fi

HERE="$(cd "$(dirname "$0")" && pwd)"
SRC="$HERE/DockSpot.swift"
OUT="$HERE/build"
BIN="$OUT/DockSpot"
SDK="$(xcrun --sdk macosx --show-sdk-path)"
MIN_MACOS=12.0
ARCHS="${ALLTERNIT_DOCK_SPOT_ARCHS:-arm64 x86_64}"

if [ -f "$BIN" ] && [ "$BIN" -nt "$SRC" ] && [ "$BIN" -nt "$0" ]; then
  echo "[dock-spot] Up to date."
  exit 0
fi

rm -rf "$OUT"
mkdir -p "$OUT"
inputs=()
for arch in $ARCHS; do
  xcrun swiftc -sdk "$SDK" -swift-version 5 -O -whole-module-optimization \
    -target "$arch-apple-macos$MIN_MACOS" \
    -framework AppKit -framework ApplicationServices \
    "$SRC" -o "$OUT/DockSpot-$arch"
  inputs+=("$OUT/DockSpot-$arch")
done
lipo -create "${inputs[@]}" -output "$BIN"
rm -f "${inputs[@]}"
chmod 755 "$BIN"
echo "[dock-spot] Built $BIN ($(lipo -archs "$BIN"))"
