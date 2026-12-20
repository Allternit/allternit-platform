#!/bin/sh
# CI only (plan step 155): download the pack's CI subset on the runner into DIR, hash-checked against
# base.toml, so mkimage --pack-models DIR can install it into /state/models/a.
#   ci-fetch.sh DIR [ROLE,ROLE,..]      default roles: router,router.fast,embedder (what
#                                       `allternit-pack --only router,embedder` selects)
# It reads the same [[model]] rows allternit-pack does (file, source, sha256, size), pulls the
# models whose `roles` list holds one of the roles, and stops on any size or sha256 mismatch.
# A file already in DIR with the right sha256 is kept (actions/cache restores DIR). Nothing is
# signed or admitted here: mkimage signs base.toml with the image's key and runs allternit-pack.
set -eu
DIR=${1:?usage: ci-fetch.sh DIR [roles]}
ROLES=${2:-router,router.fast,embedder}
HERE=$(cd "$(dirname "$0")" && pwd)
MANIFEST=${PACK_MANIFEST:-$HERE/base.toml}
mkdir -p "$DIR"

rows=$(awk -v want="$ROLES" '
  BEGIN { n = split(want, w, ",") }
  function flush() {
    if (file != "" && hit) print file, sha, size, source
    file = sha = size = source = ""; hit = 0
  }
  /^\[\[model\]\]/ { flush(); next }
  /^roles = / { for (i = 1; i <= n; i++) if (index($0, "\"" w[i] "\"")) hit = 1 }
  /^file = / { v = $0; sub(/^file = "/, "", v); sub(/".*/, "", v); file = v }
  /^sha256 = / { v = $0; sub(/^sha256 = "/, "", v); sub(/".*/, "", v); sha = v }
  /^size = / { v = $0; sub(/^size = /, "", v); size = v }
  /^source = / { v = $0; sub(/^source = "/, "", v); sub(/".*/, "", v); source = v }
  END { flush() }
' "$MANIFEST")
[ -n "$rows" ] || { echo "ci-fetch: no models for roles $ROLES in $MANIFEST" >&2; exit 1; }

echo "$rows" | while read -r file sha size source; do
  if [ -f "$DIR/$file" ] && [ "$(sha256sum "$DIR/$file" | cut -d' ' -f1)" = "$sha" ]; then
    echo "ci-fetch: have $file ($size bytes, sha256 ok)"; continue
  fi
  echo "ci-fetch: download $file ($size bytes) from $source"
  curl -fsSL --retry 3 -o "$DIR/$file.part" "$source"
  [ "$(wc -c < "$DIR/$file.part" | tr -d ' ')" = "$size" ] || { echo "ci-fetch: $file is not $size bytes" >&2; exit 1; }
  [ "$(sha256sum "$DIR/$file.part" | cut -d' ' -f1)" = "$sha" ] || { echo "ci-fetch: $file sha256 mismatch" >&2; exit 1; }
  mv "$DIR/$file.part" "$DIR/$file"
done
echo "$rows" | awk '{ t += $3 } END { print "ci-fetch: subset " NR " files " t " bytes" }'
