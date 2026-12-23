#!/bin/sh
# Build llama-server with the Vulkan backend (plan step 152). POSIX sh.
#   build-llama-vulkan.sh [--out DIR]      writes DIR/llama-server-vulkan (default os/target/llama-vulkan)
# Unlike build-llama.sh this binary is dynamic: it must run against the userland's glibc and
# libvulkan.so.1 (os/userland, pinned Debian trixie snapshot), so it is built inside a debian:trixie
# container whose apt sources are the SAME snapshot (SNAPSHOT in os/userland/PACKAGES). libstdc++ and
# libgcc are linked statically (the userland does not carry libstdc++); the only shared libraries
# left must be libvulkan, libc, libm and the loader, and the script fails otherwise.
# The container only runs this script's --inner half. NVIDIA: nothing here (held, gate G-legal).
set -eu
SCRIPT_DIR=$(cd "$(dirname "$0")" && pwd)
OUT="$SCRIPT_DIR/../target/llama-vulkan"
INNER=0
while [ $# -gt 0 ]; do
  case "$1" in
    --out) [ $# -ge 2 ] || { echo "build-llama-vulkan: --out needs a value" >&2; exit 2; }; OUT=$2; shift 2 ;;
    --inner) INNER=1; shift ;;
    *) echo "build-llama-vulkan: unknown flag $1" >&2; exit 2 ;;
  esac
done
# shellcheck disable=SC1091
. "$SCRIPT_DIR/LLAMA"

if [ "$INNER" -eq 0 ]; then
  SNAPSHOT=$(sed -n 's/^SNAPSHOT=//p' "$SCRIPT_DIR/../userland/PACKAGES" | head -n1)
  [ -n "$SNAPSHOT" ] || { echo "build-llama-vulkan: no SNAPSHOT in os/userland/PACKAGES" >&2; exit 1; }
  mkdir -p "$OUT"
  OUT=$(cd "$OUT" && pwd)
  docker run --rm -v "$SCRIPT_DIR:/model:ro" -v "$SCRIPT_DIR/../userland:/userland:ro" -v "$OUT:/out" \
    -e SNAPSHOT="$SNAPSHOT" debian:trixie sh /model/build-llama-vulkan.sh --inner --out /out
  [ -x "$OUT/llama-server-vulkan" ] || { echo "build-llama-vulkan: no $OUT/llama-server-vulkan" >&2; exit 1; }
  echo "build-llama-vulkan: $OUT/llama-server-vulkan ($LLAMA_TAG)"
  ls -l "$OUT/llama-server-vulkan"
  exit 0
fi

# --- inside the container (root, debian:trixie) ---
: "${SNAPSHOT:?SNAPSHOT not set}"
rm -f /etc/apt/sources.list /etc/apt/sources.list.d/*
printf 'deb [signed-by=/usr/share/keyrings/debian-archive-keyring.gpg] http://snapshot.debian.org/archive/debian/%s/ trixie main\n' \
  "$SNAPSHOT" > /etc/apt/sources.list
apt() { apt-get -o Acquire::Check-Valid-Until=false -o Acquire::Retries=5 "$@"; }
apt update
# The disposable base image can contain a newer libc than the signed snapshot.
# Select matching runtime and development packages from the sole configured source.
printf '%s\n' 'Package: *' 'Pin: origin snapshot.debian.org' 'Pin-Priority: 1001' > /etc/apt/preferences.d/os-snapshot
DEBIAN_FRONTEND=noninteractive apt install -y --allow-downgrades --no-install-recommends libc6 libc-bin \
  build-essential cmake git ca-certificates binutils libvulkan-dev glslc spirv-headers
SRC="$OUT/src-$LLAMA_TAG"
if [ ! -f "$SRC/CMakeLists.txt" ]; then
  git clone --quiet --depth 1 --branch "$LLAMA_TAG" https://github.com/ggml-org/llama.cpp "$SRC"
fi
GOT=$(git -C "$SRC" rev-parse HEAD)
[ "$GOT" = "$LLAMA_COMMIT" ] || { echo "build-llama-vulkan: $LLAMA_TAG is $GOT, expected $LLAMA_COMMIT" >&2; exit 1; }
JOBS=$(nproc 2>/dev/null || echo 2)
cmake -S "$SRC" -B "$OUT/build" -DCMAKE_BUILD_TYPE=Release \
  -DBUILD_SHARED_LIBS=OFF -DGGML_BACKEND_DL=OFF -DGGML_NATIVE=OFF -DGGML_OPENMP=OFF \
  -DGGML_VULKAN=ON -DGGML_CUDA=OFF -DGGML_METAL=OFF -DGGML_BLAS=OFF \
  -DLLAMA_CURL=OFF -DLLAMA_OPENSSL=OFF \
  -DLLAMA_BUILD_TESTS=OFF -DLLAMA_BUILD_EXAMPLES=OFF -DLLAMA_BUILD_SERVER=ON \
  -DCMAKE_EXE_LINKER_FLAGS="-static-libstdc++ -static-libgcc"
cmake --build "$OUT/build" --target llama-server -j"$JOBS"
BIN="$OUT/build/bin/llama-server"
[ -x "$BIN" ] || { echo "build-llama-vulkan: no $BIN" >&2; exit 1; }
strip "$BIN"
# The userland carries libc6 and libvulkan1 (mesa-vulkan-drivers); nothing else may be needed.
NEEDED=$(readelf -d "$BIN" | sed -n 's/.*(NEEDED).*\[\(.*\)\]/\1/p')
echo "build-llama-vulkan: NEEDED: $(echo "$NEEDED" | tr '\n' ' ')"
for n in $NEEDED; do
  case "$n" in
    libvulkan.so.1|libc.so.6|libm.so.6|libdl.so.2|libpthread.so.0|librt.so.1|ld-linux-x86-64.so.2) ;;
    *) echo "build-llama-vulkan: unexpected shared library $n (not in the userland)" >&2; exit 1 ;;
  esac
done
echo "$NEEDED" | grep -qx 'libvulkan.so.1' || { echo "build-llama-vulkan: not linked to libvulkan.so.1" >&2; exit 1; }
cp "$BIN" "$OUT/llama-server-vulkan"
# Leave only the binary behind: the source and build trees are large.
rm -rf "$OUT/build" "$SRC"
