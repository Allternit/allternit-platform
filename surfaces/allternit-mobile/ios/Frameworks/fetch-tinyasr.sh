#!/usr/bin/env bash
# Fetch TinyAsr.xcframework (voice: TinyASR, the on-device recognizer).
#
# Built from services/voice/tinyasr-ffi by .github/workflows/tinyasr-artifacts.yml
# and hosted on runtime.allternit.com. Static: linked in, no embed phase.
#
# Apache-2.0. The zip is verified against a pinned sha256 before unpacking.
# Idempotent: re-running replaces the previous copy.
set -euo pipefail

cd "$(dirname "$0")"

# THE PIN. Both lines change together: VERSION is the crate version, SHA256 is the
# sha256 of the uploaded TinyAsr.xcframework.zip.
VERSION="0.1.0"
SHA256="" # not uploaded yet: fill this in from the uploaded file

ASSET="TinyAsr.xcframework.zip"
URL="https://runtime.allternit.com/tinyasr-ffi/v${VERSION}/${ASSET}"
OUT="TinyAsr.xcframework"

if [[ ! "$SHA256" =~ ^[0-9a-f]{64}$ ]]; then
  echo "fetch-tinyasr: no sha256 is pinned for tinyasr-ffi/v${VERSION}/; nothing was downloaded." >&2
  echo "Once $URL is uploaded, set SHA256 in $0 to its sha256." >&2
  exit 1
fi

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

curl -fsSL -o "$TMP/$ASSET" "$URL"
echo "$SHA256  $TMP/$ASSET" | shasum -a 256 -c -
unzip -q -o "$TMP/$ASSET" -d "$TMP"
rm -rf "$OUT"
mv "$TMP/$OUT" "$OUT"
echo "Fetched TinyASR ${VERSION}: $(pwd)/$OUT"
