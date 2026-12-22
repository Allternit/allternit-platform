#!/bin/bash
set -uo pipefail

# Run one shared Maestro flow on the booted iOS simulator and the running Android
# emulator, collect takeScreenshot output, and write a side-by-side index.html.
# Usage: scripts/parity-shots.sh <flow>   (e.g. 02_home_chat or 02_home_chat.yaml)
# Needs Maestro 1.39+ (--test-output-dir). Platforms without a device are skipped.

[ $# -eq 1 ] || { echo "usage: $0 <flow>" >&2; exit 2; }
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
FLOW_NAME="$(basename "$1" .yaml)"
FLOW="$ROOT/maestro/audit/$FLOW_NAME.yaml"
[ -f "$FLOW" ] || { echo "no such flow: $FLOW" >&2; exit 2; }
OUT="$ROOT/maestro/shots/$FLOW_NAME"
MAESTRO="${MAESTRO:-$(command -v maestro || echo "$HOME/.maestro/bin/maestro")}"
[ -x "$MAESTRO" ] || { echo "maestro not installed (https://maestro.mobile.dev)" >&2; exit 1; }
if grep -Eq 'clearState:[[:space:]]*true' "$FLOW" && [ "${PARITY_DISPOSABLE:-}" != 1 ]; then
  echo 'This flow clears app data. Use disposable test devices with PARITY_DISPOSABLE=1.' >&2
  exit 2
fi
mkdir -p "$ROOT/maestro/shots" || exit 1
OUT="$(mktemp -d "${OUT}.XXXXXX")" || exit 1
mkdir -p "$OUT/ios" "$OUT/android"
failed=0

run() { # platform app_id [maestro device args...]
  local plat="$1" app="$2"; shift 2
  "$MAESTRO" "$@" test -e APP_ID="$app" --format junit --output "$OUT/$plat/report.xml" \
    --test-output-dir "$OUT/$plat/raw" "$FLOW" || { failed=1; echo "    $plat: flow FAILED (screenshots so far are kept)"; }
  find "$OUT/$plat/raw" -type f -name '*.png' -exec cp {} "$OUT/$plat/" \; 2>/dev/null
}

IOS_UDID="${UDID:-$(xcrun simctl list devices booted 2>/dev/null | grep -Eo '[0-9A-F]{8}-([0-9A-F]{4}-){3}[0-9A-F]{12}' | head -1)}"
if [ -n "$IOS_UDID" ]; then echo "==> iOS sim $IOS_UDID"; run ios com.allternit.mobile --device "$IOS_UDID"
else echo "==> SKIP iOS: no booted simulator (xcrun simctl boot <udid>)"; fi

. "$ROOT/scripts/native-audit-target.sh"
if select_native_android; then
  echo "==> Android $AND_SERIAL $AND_APP"
  run android "$AND_APP" --device "$AND_SERIAL"
else
  failed=1
fi

# index.html: one row per step name, iOS | Android
{
  echo "<!doctype html><meta charset=utf-8><title>$FLOW_NAME parity</title>"
  echo "<style>body{font:14px system-ui;margin:16px}td{vertical-align:top;padding:8px;border:1px solid #ccc}img{max-width:320px}</style>"
  echo "<h1>$FLOW_NAME</h1>"
  if [ "$failed" -ne 0 ]; then echo "<p>A device flow failed. Review the captured steps below.</p>"; fi
  echo "<table><tr><th>step</th><th>iOS</th><th>Android</th></tr>"
  names="$( (cd "$OUT/ios" && ls *.png 2>/dev/null; cd "$OUT/android" && ls *.png 2>/dev/null) | sort -u)"
  for f in $names; do
    s="${f%.png}"
    echo "<tr><td>$s</td>"
    for p in ios android; do
      if [ -f "$OUT/$p/$f" ]; then echo "<td><img src=\"$p/$f\" alt=\"$p $s\"></td>"; else failed=1; echo "<td>missing</td>"; fi
    done
    echo "</tr>"
  done
  echo "</table>"
} > "$OUT/index.html"
echo "==> $OUT/index.html"
for plat in ios android; do
  compgen -G "$OUT/$plat/*.png" >/dev/null || failed=1
done
exit "$failed"
