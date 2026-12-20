#!/bin/bash
# AllternitOS Desktop + gizzi-code fetcher (plan step 120, D1). CI or any Linux host; no root.
#
#   fetch.sh OUTDIR [CACHEDIR]
#     OUTDIR/desktop/       dpkg-deb -x of the pinned Desktop .deb ("opt/Allternit Desktop/..." inside)
#     OUTDIR/gizzi/         the pinned gizzi-code linux-x64 tarball, unpacked
#     OUTDIR/sizes.txt      size per top dir (and per dir under the install dir)
#     OUTDIR/fetch.txt      pinned vs actual size and sha256 for each file
#   Downloads go to CACHEDIR (default OUTDIR/cache) and are reused when the sha256 matches.
#   Exits 1 on a size or sha256 mismatch or a missing binary.
set -euo pipefail

HERE=$(cd "$(dirname "$0")" && pwd)
OUT=${1:?usage: fetch.sh OUTDIR [CACHEDIR]}
CACHE=${2:-$OUT/cache}
mkdir -p "$OUT" "$CACHE"
OUT=$(cd "$OUT" && pwd); CACHE=$(cd "$CACHE" && pwd)

kv() { sed -n "s/^$2=//p" "$1" | head -n1; }
sha() { sha256sum "$1" | cut -d' ' -f1; }
fsize() { stat -c %s "$1"; }

: > "$OUT/fetch.txt"
fail=0

# fetch_pin PINFILE -> echoes the verified file path on the last line of stdout
fetch_pin() {
  local pin=$1 name url size want file got gsize
  name=$(kv "$pin" NAME); url=$(kv "$pin" URL); size=$(kv "$pin" SIZE); want=$(kv "$pin" SHA256)
  if ! [ -n "$name" ] || ! [ -n "$url" ] || ! [ -n "$size" ] || ! [ -n "$want" ]; then
    echo "fetch.sh: bad pin $pin" >&2; exit 2
  fi
  file="$CACHE/$name"
  if [ -f "$file" ] && [ "$(sha "$file")" = "$want" ]; then
    echo "cache hit: $name" >&2
  else
    rm -f "$file"
    curl -fL --retry 3 --retry-delay 5 -o "$file" "$url" >&2
  fi
  got=$(sha "$file"); gsize=$(fsize "$file")
  printf '%s\tsize pinned=%s actual=%s\tsha256 pinned=%s actual=%s\n' "$name" "$size" "$gsize" "$want" "$got" >> "$OUT/fetch.txt"
  if [ "$gsize" != "$size" ] || [ "$got" != "$want" ]; then
    echo "fetch.sh: MISMATCH for $name (see fetch.txt)" >&2
    fail=1
    return 1
  fi
  echo "verified: $name sha256 $got size $gsize" >&2
  echo "$file"
}

# --- Desktop .deb ---
deb=$(fetch_pin "$HERE/DESKTOP") || { cat "$OUT/fetch.txt" >&2; exit 1; }
rm -rf "$OUT/desktop"; mkdir -p "$OUT/desktop"
if command -v dpkg-deb >/dev/null 2>&1; then
  dpkg-deb -x "$deb" "$OUT/desktop"
else
  # ar + tar fallback: data.tar.* member of the deb
  tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
  (cd "$tmp" && ar x "$deb")
  data=$(find "$tmp" -maxdepth 1 -name 'data.tar.*' | head -n1)
  [ -n "$data" ] || { echo "fetch.sh: no data.tar in deb" >&2; exit 1; }
  tar -C "$OUT/desktop" -xf "$data"
fi

# --- gizzi-code tarball ---
gz=$(fetch_pin "$HERE/GIZZI") || { cat "$OUT/fetch.txt" >&2; exit 1; }
rm -rf "$OUT/gizzi"; mkdir -p "$OUT/gizzi"
tar -C "$OUT/gizzi" -xzf "$gz"

# --- binary checks ---
idir=$(kv "$HERE/DESKTOP" INSTALL_DIR); bin=$(kv "$HERE/DESKTOP" BINARY)
if [ ! -x "$OUT/desktop/$idir/$bin" ]; then
  echo "fetch.sh: missing or not executable: $idir/$bin" >&2; fail=1
fi
gbin=$(kv "$HERE/GIZZI" BINARY)
if [ ! -x "$OUT/gizzi/$gbin" ]; then
  echo "fetch.sh: missing or not executable: gizzi/$gbin" >&2; fail=1
fi

# --- sizes ---
{
  echo "== desktop: size per top dir =="
  (cd "$OUT/desktop" && du -sk -- * | sort -rn | awk '{printf "%8.1f MB\t%s\n",$1/1024,$2}')
  echo "== desktop: size per dir under '$idir' =="
  (cd "$OUT/desktop/$idir" && du -sk -- * | sort -rn | head -25 | awk '{printf "%8.1f MB\t%s\n",$1/1024,$2}')
  echo "== gizzi =="
  (cd "$OUT/gizzi" && du -sk -- * | sort -rn | awk '{printf "%8.1f MB\t%s\n",$1/1024,$2}')
} > "$OUT/sizes.txt"
cat "$OUT/fetch.txt" "$OUT/sizes.txt"
[ "$fail" = 0 ] || exit 1
echo "fetch.sh: ok"
