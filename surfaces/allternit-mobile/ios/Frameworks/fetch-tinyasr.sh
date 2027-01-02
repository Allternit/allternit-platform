#!/usr/bin/env bash
# Put TinyAsr.xcframework here (voice: TinyASR, the on-device recognizer, Apache-2.0). Static: linked in, no embed phase.
# Run it before every app build: it replaces the previous copy and does nothing twice that is still current.
#
# SHA256 pinned: download the published file and verify it before unpacking.
# SHA256 empty:  use the framework built from this checkout (services/voice/tinyasr-ffi). target/tinyasr-artifacts is
#                reused when it was built from the same sources; otherwise it is built, which takes cargo, Xcode and
#                the Rust targets aarch64-apple-ios, aarch64-apple-ios-sim and x86_64-apple-ios.
# The last line says which of the two was used.
set -euo pipefail

cd "$(dirname "$0")"

# THE PIN. Both lines change together: VERSION is the crate version, SHA256 is the sha256 of the PUBLISHED
# TinyAsr.xcframework.zip, from https://runtime.allternit.com/tinyasr-ffi/v<VERSION>/SHA256SUMS (uploaded by
# .github/workflows/tinyasr-artifacts.yml). A build on this Mac can have other bytes: never pin its sha256.
VERSION="0.1.0"
SHA256=""

ASSET="TinyAsr.xcframework.zip"
URL="https://runtime.allternit.com/tinyasr-ffi/v${VERSION}/${ASSET}"
OUT="TinyAsr.xcframework"

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

if [[ "$SHA256" =~ ^[0-9a-f]{64}$ ]]; then
  curl -fsSL -o "$TMP/$ASSET" "$URL"
  echo "$SHA256  $TMP/$ASSET" | shasum -a 256 -c -
  ZIP="$TMP/$ASSET"
  FROM="published file $URL"
elif [[ -z "$SHA256" ]]; then
  ROOT="$(cd ../../../.. && pwd)"
  echo "fetch-tinyasr: no published file is pinned, so the framework comes from the source in $ROOT"
  # prints whether it reuses or builds
  "$ROOT/scripts/build-tinyasr-artifacts.sh" --if-changed apple
  ZIP="$ROOT/target/tinyasr-artifacts/$ASSET"
  FROM="built from source, $ZIP"
else
  echo "fetch-tinyasr: SHA256 in $0 is not a sha256" >&2
  exit 1
fi

unzip -q -o "$ZIP" -d "$TMP"
[[ -f "$TMP/$OUT/Info.plist" ]] || { echo "fetch-tinyasr: $ZIP has no $OUT" >&2; exit 1; }
rm -rf "$OUT" # only the link, when a worktree linked it from another checkout
mv "$TMP/$OUT" "$OUT"
echo "TinyASR ${VERSION} ($FROM): $(pwd)/$OUT"
