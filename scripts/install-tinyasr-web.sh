#!/usr/bin/env bash
# Put the browser build of TinyASR into an allternit-ai checkout, where it is committed: the vite build there serves
# tinyasr.wasm and tinyasr-relaxed.wasm from vite-plugins/voice-engine-build/, each checked against its pin.
#
# usage: scripts/build-tinyasr-artifacts.sh wasm
#        scripts/install-tinyasr-web.sh <allternit-ai checkout>
#
# Takes the files from target/tinyasr-artifacts and builds nothing. Writes, in the allternit-ai checkout:
#   vite-plugins/voice-engine-build/{tinyasr,tinyasr-relaxed}.wasm
#   vite-plugins/voice-engine-build/SOURCE.txt     its TinyASR section
#   src/lib/voice/local/tinyasr-pins.ts            bytes and sha256, measured from the installed files
#   src/lib/voice/local/vendor/NOTICES.txt         licence texts
# Running it again with the same files changes nothing. It stops before the first write when the files are missing or
# not built from the sources of this checkout, or when the loader differs from src/lib/voice/local/vendor/tinyasr.mjs.
set -euo pipefail

die() { echo "install-tinyasr-web: $*" >&2; exit 1; }

[ $# -eq 1 ] && [ "${1#-}" = "$1" ] || { sed -n '/^# usage:/,/^#$/s/^# \{0,1\}//p' "$0" >&2; exit 1; }
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
FROM="$ROOT/target/tinyasr-artifacts"
AI="$(cd "$1" 2>/dev/null && pwd)" || die "no such folder: $1"
BUILD="$AI/vite-plugins/voice-engine-build"
LOCAL="$AI/src/lib/voice/local"

command -v node >/dev/null || die "needs Node, to write the pins"
for f in "$BUILD/SOURCE.txt" "$LOCAL/tinyasr-pins.ts" "$LOCAL/vendor/tinyasr.mjs"; do
  [ -f "$f" ] || die "missing $f: is $AI an allternit-ai checkout with the TinyASR listener?"
done
"$ROOT/scripts/build-tinyasr-artifacts.sh" --check wasm
cmp "$FROM/tinyasr.mjs" "$LOCAL/vendor/tinyasr.mjs" ||
  die "the loader of this build is not the one in allternit-ai. Review the change, copy $FROM/tinyasr.mjs to $LOCAL/vendor/tinyasr.mjs (and update tinyasr.d.mts if the API changed), then run this again"

VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/services/voice/tinyasr-ffi/Cargo.toml" | head -1)"
node - "$FROM" "$BUILD" "$LOCAL" "$VERSION" <<'JS'
const fs = require('node:fs');
const path = require('node:path');
const { createHash } = require('node:crypto');
const [from, build, local, version] = process.argv.slice(2);
const fail = (message) => {
  console.error(`install-tinyasr-web: ${message}`);
  process.exit(1);
};

const files = ['tinyasr.wasm', 'tinyasr-relaxed.wasm'].map((name) => {
  const data = fs.readFileSync(path.join(from, name));
  return { name, data, bytes: data.length, sha256: createHash('sha256').update(data).digest('hex') };
});

const pinsPath = path.join(local, 'tinyasr-pins.ts');
let pins = fs.readFileSync(pinsPath, 'utf8');
for (const { name, bytes, sha256 } of files) {
  const line = new RegExp(`^  '${name.replace('.', '\\.')}': (?:null|\\{[^{}\\n]*\\}),$`, 'gm');
  if ((pins.match(line) ?? []).length !== 1) fail(`${pinsPath} has no single line for '${name}'; nothing was changed`);
  pins = pins.replace(line, `  '${name}': { bytes: ${bytes}, sha256: '${sha256}' },`);
}

const [begin, end] = ['---- TinyASR ----', '---- end of TinyASR ----'];
const section = [
  begin,
  `TinyASR speech recognition, tinyasr-ffi ${version} (WebAssembly), from https://github.com/dkaraush/tinyasr.`,
  'Not part of the sherpa-onnx file above and not under the GPL: Apache-2.0, licence texts in tinyasr-NOTICES.txt.',
  'Built by scripts/build-tinyasr-artifacts.sh in allternit-platform from services/voice/tinyasr-ffi.',
  `Hash of its sources: ${fs.readFileSync(path.join(from, '.wasm.sources'), 'utf8').trim()}`,
  ...files.map((f) => `${f.name}: ${f.bytes} bytes, sha256 ${f.sha256}`),
  end,
].join('\n');
const sourcePath = path.join(build, 'SOURCE.txt');
const source = fs.readFileSync(sourcePath, 'utf8');
const parts = source.split(begin);
if (parts.length > 2 || (parts.length === 2 && parts[1].split(end).length !== 2)) {
  fail(`the TinyASR section of ${sourcePath} is damaged; nothing was changed`);
}
const rest = parts.length === 2 ? parts[1].split(end)[1] : '\n';
const nextSource = `${parts[0].trimEnd()}\n\n${section}${rest}`;

for (const { name, data } of files) fs.writeFileSync(path.join(build, name), data);
fs.copyFileSync(path.join(from, 'NOTICES.txt'), path.join(local, 'vendor/NOTICES.txt'));
fs.writeFileSync(sourcePath, nextSource);
fs.writeFileSync(pinsPath, pins);
JS

# read back what was written
for f in tinyasr.wasm tinyasr-relaxed.wasm; do
  sha="$(shasum -a 256 "$BUILD/$f" | cut -d' ' -f1)"
  bytes="$(wc -c <"$BUILD/$f" | tr -d ' ')"
  grep -qF "'$f': { bytes: $bytes, sha256: '$sha' }," "$LOCAL/tinyasr-pins.ts" || die "the pin of $f does not match the file"
  grep -qF "$f: $bytes bytes, sha256 $sha" "$BUILD/SOURCE.txt" || die "SOURCE.txt does not match $f"
  echo "installed $f  $bytes bytes  $sha"
done
echo "Commit the changed files in $AI together: git -C $AI status --short"
