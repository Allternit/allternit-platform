#!/usr/bin/env bash
# One-time data preparation; run only after deploy approval on the routing host.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")"
OSRM_IMAGE="${OSRM_IMAGE:-ghcr.io/project-osrm/osrm-backend:v5.27.1}"
mkdir -p data
# A separate staging dir prevents a download/preprocess failure from replacing
# the working graph. Stop osrm before publishing; never modify live mmap files.
if ! mkdir data/.prepare-lock 2>/dev/null; then
  echo 'Another prepare is active (or left data/.prepare-lock); inspect before retrying.' >&2
  exit 1
fi
stage="$(mktemp -d "$PWD/data/.prepare.XXXXXX")"
cleanup() { rm -rf -- "$stage"; rmdir data/.prepare-lock; }
trap cleanup EXIT
curl --fail --location --retry 3 --proto '=https' \
  https://download.geofabrik.de/north-america/us/minnesota-latest.osm.pbf \
  --output "$stage/minnesota-latest.osm.pbf"
for phase in extract partition customize; do
  case "$phase" in
    extract) args=(osrm-extract -p /opt/car.lua /data/minnesota-latest.osm.pbf) ;;
    partition) args=(osrm-partition /data/minnesota-latest.osrm) ;;
    customize) args=(osrm-customize /data/minnesota-latest.osrm) ;;
  esac
  docker run --rm --memory=6g --cpus=4 --volume "$stage:/data" "$OSRM_IMAGE" "${args[@]}"
done
# Use the same exported OSRM_IMAGE here and in Compose (see README).
if [ -n "$(docker compose ps --status running --quiet osrm)" ]; then
  echo 'Stop osrm before preparing/publishing its graph.' >&2
  exit 1
fi
for artifact in "$stage"/minnesota-latest.*; do mv -f -- "$artifact" data/; done
echo 'Minnesota car/MLD graph prepared. Start the approved routing stack and smoke-check it.'
