#!/usr/bin/env bash
# Signs every Resources/Shortcuts/*.shortcut.plist into a .shortcut file anyone can
# import (macOS `shortcuts sign --mode anyone`). The CLI only accepts input named
# *.shortcut, so each source is converted to binary plist under that name first.
# Needs macOS 12+ and network (signing is done by Apple's service).
#
# Signs 4 at a time and skips a file whose source has not changed since it was signed
# (the source hashes are in signed-sources.plist). FORCE=1 signs all of them again.
set -euo pipefail
dir="$(cd "$(dirname "$0")/../Resources/Shortcuts" && pwd)"

if [ "${1:-}" = --one ]; then
  src="$2"; work="$3"
  base="$(basename "${src%.shortcut.plist}")"
  hash="$(shasum -a 256 "$src" | cut -d' ' -f1)"
  tmp="$(mktemp -d "$work/XXXXXX")"
  plutil -convert binary1 -o "$tmp/in.shortcut" "$src"
  # Apple's signing service answers a transient HTTP 500 now and then: retry.
  for try in 1 2 3 4 5; do
    if shortcuts sign --mode anyone -i "$tmp/in.shortcut" -o "$tmp/out.shortcut" 2>"$tmp/err" && [ -s "$tmp/out.shortcut" ]; then
      mv "$tmp/out.shortcut" "$dir/$base.shortcut"
      printf '%s\t%s\n' "$hash" "$base" > "$tmp/done"
      echo "signed: $base.shortcut"
      exit 0
    fi
    sleep $((try * 2))
  done
  echo "signing failed for $base: $(tail -1 "$tmp/err")" >&2
  exit 1
fi

work="$(mktemp -d)"; trap 'rm -rf "$work"' EXIT
export FORCE="${FORCE:-}"
status=0
# Lists the sources to sign, NUL separated, and drops signed files with no source.
python3 - "$dir" list > "$work/todo" <<'PY'
import hashlib, os, pathlib, plistlib, sys
d = pathlib.Path(sys.argv[1]); m = d / "signed-sources.plist"
signed = plistlib.loads(m.read_bytes()) if m.exists() and not os.environ["FORCE"] else {}
sources = {p.name.removesuffix(".shortcut.plist"): p for p in sorted(d.glob("*.shortcut.plist"))}
if not sources: sys.exit(f"no sources found in {d}")
for f in d.glob("*.shortcut"):
    if f.stem not in sources: f.unlink()
for name, p in sources.items():
    if signed.get(name) != hashlib.sha256(p.read_bytes()).hexdigest() or not (d / f"{name}.shortcut").exists():
        sys.stdout.write(f"{p}\0")
PY
xargs -0 -P 4 -I{} "$0" --one {} "$work" < "$work/todo" || status=1
# Records what was signed, also after a failure, so the next run only does the rest.
python3 - "$dir" "$work" <<'PY'
import pathlib, plistlib, sys
d, work = map(pathlib.Path, sys.argv[1:]); m = d / "signed-sources.plist"
signed = plistlib.loads(m.read_bytes()) if m.exists() else {}
new = dict(reversed(f.read_text().rstrip("\n").split("\t")) for f in work.glob("*/done"))
signed = {k: v for k, v in {**signed, **new}.items() if (d / f"{k}.shortcut").exists()}
m.write_bytes(plistlib.dumps(signed))
print(f"signed {len(new)}, unchanged {len(signed) - len(new)}")
PY
exit $status
