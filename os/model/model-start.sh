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

# The one place the server is started: step 155 adds the router flags (--models-dir,
# --models-preset, --models-max) here. $1 is the binary, the rest the llama-server arguments.
run_server() {
  bin=$1; shift
  if [ "$bin" = "$VK_BIN" ]; then exec "$bin" -ngl 99 "$@"; fi
  exec "$bin" "$@"
}

pick_backend
echo "model backend=$BACKEND device=$DEVICE"
if [ "$BACKEND" = vulkan ]; then run_server "$VK_BIN" "$@"; fi
run_server "$CPU_BIN" "$@"
