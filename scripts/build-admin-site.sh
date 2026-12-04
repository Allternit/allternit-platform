#!/usr/bin/env bash
# Builds admin.allternit.com: the company admin SPA (surfaces/admin.allternit.com/app) at /,
# and the dependency map of allternit-platform + allternit-ai main at /map/.
#
# Cloudflare Pages project "allternit-admin" is Git-connected to the private allternit-ai repo,
# so every allternit-ai merge to main rebuilds it. This repo is public, so the build clones it
# without credentials. Merges here trigger the same build through infrastructure/admin-site-hook.
#
# Pages settings: root directory `docs` (no package.json there, so Pages installs nothing),
# output directory `admin-dist` (relative to that root), build command:
#   git clone -q --depth 1 https://github.com/Allternit/allternit-platform.git /tmp/platform &&
#   OUT=$PWD/admin-dist PAGES_ROOT=$PWD AI_DIR=$(git rev-parse --show-toplevel) bash /tmp/platform/scripts/build-admin-site.sh
# The command runs in the root directory, so $PWD is <allternit-ai checkout>/docs: OUT lands in the
# output directory, PAGES_ROOT gets the generated wrangler.toml, and AI_DIR is the checkout root.
#
# The SPA's dependencies install inside this script with `npm ci` in the app folder, from its own
# package-lock.json. The app is excluded from the pnpm workspace on purpose: a pnpm install here
# would resolve the whole monorepo lockfile (patches, overrides, hundreds of packages) in a
# clone that only needs one small Vite app, and npm ships with every Node image Pages uses.
#
# The dependency map lists every file in the private allternit-ai repo. It is served only through
# the Access-checking worker in surfaces/admin.allternit.com/_worker.js; never commit it or deploy
# it anywhere else.
#
# Env:
#   AI_DIR                       allternit-ai checkout (Pages: the build's own checkout)
#   ALLTERNIT_AI_READ_TOKEN      alternative for local runs: clone allternit-ai main with this token
#   OUT                          output folder (default dist/admin-site under this repo)
#   VITE_CLERK_PUBLISHABLE_KEY   Clerk publishable key for the SPA sign-in (the console's key; set
#                                it as a build variable on the allternit-admin Pages project).
#                                NEXT_PUBLIC_CLERK_PUBLISHABLE_KEY is accepted as a fallback. On
#                                Pages (CF_PAGES=1) the build fails without it; elsewhere the SPA
#                                builds and shows "Sign-in is not set up".
#   VITE_ALLTERNIT_CLOUD_API_URL default https://api.allternit.com
#   ADMIN_SKIP_SPA=1             build only the map (no Node needed)
set -euo pipefail
OUT="$(mkdir -p "${OUT:-$(dirname "$0")/../dist/admin-site}" && cd "${OUT:-$(dirname "$0")/../dist/admin-site}" && pwd)"
cd "$(dirname "$0")/.."


PY=""
for candidate in python3.13 python3.12 python3.11 python3; do
  if command -v "$candidate" >/dev/null && "$candidate" -c 'import sys; sys.exit(sys.version_info < (3, 11))'; then
    PY=$candidate; break
  fi
done
[ -n "$PY" ] || { echo "build-admin-site: Python 3.11+ is required (set PYTHON_VERSION=3.11 in the Pages project)" >&2; exit 1; }

if [ -z "${AI_DIR:-}" ]; then
  TMP="$(mktemp -d)"; AI_DIR="$TMP/allternit-ai"
  if [ -n "${ALLTERNIT_AI_READ_TOKEN:-}" ]; then
    git clone --quiet --depth 1 --branch main \
      "https://x-access-token:${ALLTERNIT_AI_READ_TOKEN}@github.com/Allternit/allternit-ai.git" "$AI_DIR"
  else
    echo "build-admin-site: set AI_DIR to an allternit-ai checkout, or ALLTERNIT_AI_READ_TOKEN" >&2; exit 1
  fi
fi

find "$OUT" -mindepth 1 -delete

# 1. The admin SPA at the root of the output.
if [ "${ADMIN_SKIP_SPA:-}" != "1" ]; then
  command -v npm >/dev/null || { echo "build-admin-site: Node/npm is required for the admin SPA (or set ADMIN_SKIP_SPA=1)" >&2; exit 1; }
  export VITE_CLERK_PUBLISHABLE_KEY="${VITE_CLERK_PUBLISHABLE_KEY:-${NEXT_PUBLIC_CLERK_PUBLISHABLE_KEY:-}}"
  export VITE_ALLTERNIT_CLOUD_API_URL="${VITE_ALLTERNIT_CLOUD_API_URL:-https://api.allternit.com}"
  if [ -z "$VITE_CLERK_PUBLISHABLE_KEY" ]; then
    if [ "${CF_PAGES:-}" = "1" ]; then
      echo "build-admin-site: VITE_CLERK_PUBLISHABLE_KEY is not set on the allternit-admin Pages project; refusing to ship an admin with no sign-in" >&2; exit 1
    fi
    echo "build-admin-site: warning: no VITE_CLERK_PUBLISHABLE_KEY; the SPA will show 'Sign-in is not set up'" >&2
  fi
  APP=surfaces/admin.allternit.com/app
  (cd "$APP" && npm ci --no-audit --no-fund --loglevel=error && npx --no-install vite build --outDir "$OUT" --emptyOutDir false)
fi

# 2. The dependency map under /map/ (index.html with the graph inlined, plus graph.json).
"$PY" scripts/dependency-map.py --ai "$AI_DIR" --out "$OUT/map" --built "$(date -u +%Y-%m-%d\ %H:%M\ UTC)"

# Access guard: Pages runs _worker.js in front of every request (advanced mode).
cp -R surfaces/admin.allternit.com/_worker.js "$OUT/_worker.js"
"$PY" -c 'import json,sys; c=json.load(open(sys.argv[1])); print("export default " + json.dumps({"teamDomain": c["teamDomain"], "aud": c["aud"]}) + ";")' \
  surfaces/admin.allternit.com/access.json > "$OUT/_worker.js/config.js"

# allternit-ai has its own wrangler.toml (for ai.allternit.com) that Pages would otherwise find
# by searching upward. A config in the Pages root directory wins and points at our output.
if [ -n "${PAGES_ROOT:-}" ]; then
  "$PY" -c 'import os,sys; print("name = \"allternit-admin\"\npages_build_output_dir = \"%s\"\ncompatibility_date = \"2025-01-01\"" % os.path.relpath(sys.argv[1], sys.argv[2]))' "$OUT" "$PAGES_ROOT" > "$PAGES_ROOT/wrangler.toml"
fi

# Defence in depth behind Access: keep it out of search engines, caches and other sites' frames.
# SAMEORIGIN (not DENY) so the SPA's Dependency map page can frame /map/.
cat > "$OUT/_headers" <<'HEADERS'
/*
  X-Robots-Tag: noindex, nofollow
  Cache-Control: private, no-store
  X-Frame-Options: SAMEORIGIN
  Content-Security-Policy: frame-ancestors 'self'
  Referrer-Policy: no-referrer
HEADERS
printf 'User-agent: *\nDisallow: /\n' > "$OUT/robots.txt"
echo "build-admin-site: wrote $OUT"
