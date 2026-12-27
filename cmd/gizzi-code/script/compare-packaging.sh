#!/usr/bin/env bash
# CI only, from cmd/gizzi-code. All experimental outputs stay outside dist.
set -euo pipefail
out=.build/packaging
mkdir -p "$out"
bundle=.build/gizzi-code-bundle.js
binary=gizzi-code-linux-x64
probe() {
  local kind=$1 exe=$2 result=skipped home
  if [[ ${PROBE_CLI:-false} == true ]]; then
    home=$(mktemp -d)
    result=unsupported
    # Exercise the same embedded CLI switch as BunProc. Never install anything.
    if env -i HOME="$home" PATH=/usr/bin:/bin BUN_BE_BUN=1 \
      timeout -k 2s 15s "$exe" -e 'console.log("gizzi-bun-cli:" + Bun.version)' \
      | grep -Fx "gizzi-bun-cli:$(bun --version)" >/dev/null; then
      result=available
    fi
    rmdir "$home" 2>/dev/null || true
  fi
  printf '{"cli_eval":"%s"}\n' "$result" > "$out/$kind-cli.json"
}
probe standard "dist/$binary"
[[ $ARM == candidate ]] || exit 0

variant() {
  local kind=$1
  shift
  local dir="$out/$kind"
  mkdir -p "$dir"
  # Use identical output names and native assets. AOT can reject dynamic code.
  if ! env -i PATH="$PATH" HOME="$HOME" BUNFIG_PATH=/dev/null \
      timeout -k 10s 300s bun "$@" "$bundle" --outfile "$dir/$binary" >"$dir/log" 2>&1; then
    echo "::warning::Experimental $kind compilation failed"
    tail -c 1200 "$dir/log"
    printf '{"compiled":false}\n' > "$out/$kind.json"
    return
  fi
  python3 script/inspect-package.py "$dir/$binary" | tee "$out/$kind.json"
  tar -czf "$dir/engine.tar.gz" -C "$PWD/$dir" "$binary" -C "$PWD/dist" native-assets
  printf '{"archive_bytes":%s}\n' "$(stat -c %s "$dir/engine.tar.gz")" | tee "$out/$kind-archive.json"
  probe "$kind" "$dir/$binary"
}
variant compact build --compile --target=bun-linux-x64 --minify-whitespace
variant trimmed build --compile --target=bun-linux-x64 --trim
variant aot compile
