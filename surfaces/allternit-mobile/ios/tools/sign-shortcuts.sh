#!/usr/bin/env bash
# Signs every Resources/Shortcuts/*.shortcut.plist into a .shortcut file anyone can
# import (macOS `shortcuts sign --mode anyone`). The CLI only accepts input named
# *.shortcut, so each source is converted to binary plist under that name first.
# Needs macOS 12+ and network (signing is done by Apple's service).
set -euo pipefail
dir="$(cd "$(dirname "$0")/../Resources/Shortcuts" && pwd)"
tmp="$(mktemp -d)"; trap 'rm -rf "$tmp"' EXIT
shopt -s nullglob
n=0
for src in "$dir"/*.shortcut.plist; do
  base="$(basename "${src%.shortcut.plist}")"
  plutil -convert binary1 -o "$tmp/in.shortcut" "$src"
  # Apple's signing service answers a transient HTTP 500 now and then: retry.
  ok=0
  for try in 1 2 3 4; do
    if shortcuts sign --mode anyone -i "$tmp/in.shortcut" -o "$dir/$base.shortcut"; then ok=1; break; fi
    sleep 2
  done
  [ "$ok" = 1 ] || { echo "signing failed for $base" >&2; exit 1; }
  echo "signed: $base.shortcut"
  n=$((n+1))
done
[ "$n" -gt 0 ] || { echo "no sources found in $dir" >&2; exit 1; }
