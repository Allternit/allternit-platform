#!/bin/sh
# Start the local model server and pick its backend (plan step 152). POSIX sh; init runs it with
# /usr/bin/dash as the `model` service, with the llama-server arguments as its own arguments.
#   model-start.sh -m /state/model/model.gguf --host 127.0.0.1 --port 8080 ...
# Logs one line on the console: `model backend=<vulkan|cpu> device=<name>`.
# Backend: Vulkan when llama-server-vulkan lists a real Vulkan device (`--list-devices`, so no
# vulkaninfo). A software-only device (llvmpipe, Mesa's lavapipe) is NOT picked: the static CPU build
# is faster there. CI boots with allternit.ci=1 on the kernel command line and then lavapipe counts,
# which is how the gate proves the Vulkan path without a GPU. Anything else (no binary, no device,
# the probe fails) falls back to the static CPU build.
# Env for tests/overrides: ALLTERNIT_MODEL_DIR (default /usr/lib/allternit), ALLTERNIT_MODEL_BACKEND=cpu|vulkan,
# ALLTERNIT_MODEL_CMDLINE (default /proc/cmdline).
#
# Step 155, the model pack: when /state/models/registry.json exists (written by `allternit-pack switch`,
# env ALLTERNIT_MODEL_REGISTRY) the ONE llama-server runs in ROUTER mode (llama.cpp b12823):
#   llama-server --models-preset <ini> --models-max 4 --host .. --port 8080 ...   (the caller's -m is dropped)
# The preset has one section per pack role (router, router.fast, embedder, judge, coder, ...), named by
# the role, so a request says `"model": "router"`. The resident roles (registry `resident: true`; one
# per weights file, so judge, which shares the router file, stays on demand) get load-on-startup = true
# and are loaded at start; the others are listed and load on the first request that names them. The
# embedder section sets `embedding = true`. Readiness is proved by the shell (`pack: slot <role> ok`).
# No registry, or a router mode that failed 3 starts this boot: the baked Qwen2.5-0.5B, exactly as before.
set -u
DIR=${ALLTERNIT_MODEL_DIR:-/usr/lib/allternit}
CPU_BIN="$DIR/llama-server"
VK_BIN="$DIR/llama-server-vulkan"

# First Vulkan device name from `llama-server-vulkan --list-devices`, e.g.
#   Vulkan0: llvmpipe (LLVM 19.1.7, 256 bits) (7912 MiB, 7912 MiB free)  ->  llvmpipe
#   Vulkan0: AMD Radeon RX 7600 (RADV NAVI33) (8176 MiB, ...)           ->  AMD Radeon RX 7600
vulkan_device() {
  [ -x "$VK_BIN" ] || return 1
  out=$(timeout 60 "$VK_BIN" --list-devices 2>/dev/null) || return 1
  printf '%s\n' "$out" | sed -n 's/^ *Vulkan[0-9][0-9]*: \(.*\) ([0-9][0-9]* MiB.*/\1/p' | head -n1 \
    | sed 's/ (.*//'
}

ci_forces_vulkan() {
  grep -qw 'allternit.ci=1' "${ALLTERNIT_MODEL_CMDLINE:-/proc/cmdline}" 2>/dev/null
}

# Sets BACKEND and DEVICE.
pick_backend() {
  BACKEND=cpu; DEVICE=cpu
  [ "${ALLTERNIT_MODEL_BACKEND:-}" = cpu ] && return 0
  dev=$(vulkan_device) || dev=""
  [ -n "$dev" ] || return 0
  case "$dev" in
    llvmpipe*|*lavapipe*)
      if ci_forces_vulkan || [ "${ALLTERNIT_MODEL_BACKEND:-}" = vulkan ]; then BACKEND=vulkan; DEVICE=$dev; fi ;;
    *) BACKEND=vulkan; DEVICE=$dev ;;
  esac
}

# The one place the server is started. $1 is the binary, the rest the llama-server arguments
# (in router mode they already start with --models-preset ...).
run_server() {
  bin=$1; shift
  if [ "$bin" = "$VK_BIN" ]; then exec "$bin" -ngl 99 "$@"; fi
  exec "$bin" "$@"
}

REGISTRY=${ALLTERNIT_MODEL_REGISTRY:-/state/models/registry.json}
PRESET=${ALLTERNIT_MODEL_PRESET:-${TMPDIR:-/tmp}/allternit-models.ini}
TRIES=${ALLTERNIT_MODEL_TRIES:-${TMPDIR:-/tmp}/allternit-model-router-tries}

# Prints "<rank> <role> <path> <resident 0|1>" per registry role, resident roles of the
# CI/base set first (router.fast, router, embedder), then by name. Roles and paths are checked.
registry_roles() {
  awk '
    /^  "roles": \{/ { inr = 1; next }
    inr && /^  \}/ { inr = 0 }
    inr && /^    "[^"]+": \{/ { role = $0; sub(/^    "/, "", role); sub(/".*/, "", role); next }
    inr && /"path": "/ { p = $0; sub(/.*"path": "/, "", p); sub(/".*/, "", p); path[role] = p; order[role] = 1 }
    inr && /"resident": / { res[role] = ($0 ~ /true/) ? 1 : 0 }
    END {
      for (r in order) {
        if (r !~ /^[a-z0-9._-]+$/ || path[r] !~ /^\/[A-Za-z0-9._\/-]+$/) continue
        rank = (r == "router.fast") ? 0 : (r == "router") ? 1 : (r == "embedder") ? 2 : 9
        print rank, r, path[r], res[r] + 0
      }
    }' "$REGISTRY" | sort -k1,1n -k2,2
}

# Writes the router preset from the registry; returns 1 when it has no usable resident model.
write_preset() {
  rows=$(registry_roles) || return 1
  [ -n "$rows" ] || return 1
  {
    echo "version = 1"
    echo
    seen=" "
    printf '%s\n' "$rows" | while read -r _rank role path res; do
      [ -r "$path" ] || continue
      echo "[$role]"
      echo "model = $path"
      case "$role" in *embed*) echo "embedding = true" ;; esac
      case "$seen" in
        *" $path "*) ;;
        *) [ "$res" = 1 ] && echo "load-on-startup = true" ;;
      esac
      [ "$res" = 1 ] && seen="$seen$path "
      echo
    done
  } > "$PRESET" || return 1
  grep -q '^load-on-startup = true' "$PRESET"
}

# Caller arguments without -m FILE (router mode takes its models from the preset).
without_model_arg() {
  skip=0
  for a in "$@"; do
    if [ "$skip" = 1 ]; then skip=0; continue; fi
    case "$a" in -m|--model) skip=1 ;; *) printf '%s\n' "$a" ;; esac
  done
}

use_router=0
if [ -f "$REGISTRY" ]; then
  n=$(cat "$TRIES" 2>/dev/null || echo 0)
  if [ "$n" -ge 3 ] 2>/dev/null; then
    echo "pack: router mode failed $n starts, falling back to the baked model"
  elif write_preset; then
    echo $((n + 1)) > "$TRIES" 2>/dev/null || true
    use_router=1
  else
    echo "pack: registry has no usable resident model, using the baked model"
  fi
fi

pick_backend
echo "model backend=$BACKEND device=$DEVICE"
if [ "$use_router" = 1 ]; then
  echo "pack: router mode preset=$PRESET registry=$REGISTRY"
  # shellcheck disable=SC2046
  set -- $(without_model_arg "$@")
  if [ "$BACKEND" = vulkan ]; then run_server "$VK_BIN" --models-preset "$PRESET" --models-max 4 "$@"; fi
  run_server "$CPU_BIN" --models-preset "$PRESET" --models-max 4 "$@"
fi
if [ "$BACKEND" = vulkan ]; then run_server "$VK_BIN" "$@"; fi
run_server "$CPU_BIN" "$@"
