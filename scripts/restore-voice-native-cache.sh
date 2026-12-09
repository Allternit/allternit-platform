#!/usr/bin/env bash
# Restore sherpa native libraries pruned independently of Cargo build output.
# Only the locked sherpa dependency and its extracted native cache are removed.
set -euo pipefail
cd "$(dirname "$0")/.."
TARGET="${1:?usage: restore-voice-native-cache.sh <Rust target>}"
SHERPA_VERSION=$(awk '/^name = "sherpa-onnx-sys"$/ { found=1; next } found && /^version = / { gsub(/"/, "", $3); print $3; exit }' Cargo.lock)
[[ "$SHERPA_VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+([.-][0-9A-Za-z.-]+)?$ ]] || { echo "cannot resolve locked sherpa-onnx-sys version" >&2; exit 1; }
case "$TARGET" in
  x86_64-pc-windows-msvc) ARCHIVE_PLATFORM=win-x64-static-MT-Release-lib; PREFIX=; EXT=lib ;;
  x86_64-apple-darwin) ARCHIVE_PLATFORM=osx-x64-static-lib; PREFIX=lib; EXT=a ;;
  aarch64-apple-darwin) ARCHIVE_PLATFORM=osx-arm64-static-lib; PREFIX=lib; EXT=a ;;
  *) echo "unsupported native voice target: $TARGET" >&2; exit 1 ;;
esac
SHERPA_NATIVE_CACHE="${CARGO_TARGET_DIR:-target}/sherpa-onnx-prebuilt/sherpa-onnx-v$SHERPA_VERSION-$ARCHIVE_PLATFORM"
READY=true
for LIB in sherpa-onnx-c-api sherpa-onnx-core kaldi-decoder-core sherpa-onnx-kaldifst-core sherpa-onnx-fstfar sherpa-onnx-fst kaldi-native-fbank-core kissfft-float piper_phonemize espeak-ng ucd onnxruntime ssentencepiece_core; do
  if [ ! -f "$SHERPA_NATIVE_CACHE/lib/$PREFIX$LIB.$EXT" ]; then READY=false; break; fi
done
if [ "$READY" = false ]; then
  echo "Restaging missing sherpa-onnx $SHERPA_VERSION native libraries ($TARGET)"
  cargo clean --release --target "$TARGET" -p "sherpa-onnx-sys@$SHERPA_VERSION"
  rm -rf "$SHERPA_NATIVE_CACHE"
fi
