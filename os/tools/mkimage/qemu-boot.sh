#!/bin/sh
# Boot the image built by mkimage.sh in QEMU and judge the serial log (gate G2a).
#   qemu-boot.sh [--out DIR]                    good boot: exit 0 only if the log has every required line
#   qemu-boot.sh [--out DIR] --corrupt-slot a   dm-verity negative case (steps 30a/30b)
#   qemu-boot.sh [--out DIR] --bad-update       bad update falls back to the old slot (step 30b)
#   qemu-boot.sh [--out DIR] --refused-update   allternit-update refuses unsigned/mismatched updates (step 31)
#   qemu-boot.sh [--out DIR] --unsigned-uki     enforcing Secure Boot refuses an unsigned UKI (step 31)
#   qemu-boot.sh [--out DIR] --disk-bus ahci|nvme|usb|virtio   PC image only (boot.env TARGET=pc, step 32)
#   qemu-boot.sh [--out DIR] --net-update       allternit-update --fetch over http, boots b, refuses a rollback (step 149)
#   qemu-boot.sh [--out DIR] --desktop          mkimage --desktop image: READY, then a screendump (step 121)
#   qemu-boot.sh [--out DIR] --crash-desktop    desktop image with allternit.test.crash=desktop: heal falls back to the Gizzi TUI (step 161)
#   qemu-boot.sh [--out DIR] --enforce          desktop --ci image + CI seed: money DENY, approval token flow, receipt chain verify (step 163)
#   qemu-boot.sh [--out DIR] --install [--install-model GGUF]   live USB -> NVMe install + TPM gates (steps 143, 147)
#
# PC image (mkimage --target pc): the good boot runs on emulated PC hardware instead of virtio:
# q35, the disk on AHCI (default) or NVMe or a USB stick, an e1000e NIC, qemu-xhci + usb-kbd +
# usb-mouse, std VGA, 4 GB, OVMF with Secure Boot enforcing like the vm image. PID 1 finds the
# GPT partitions by name and prints "init: partition state: /dev/vda4 -> /dev/<real device>"
# (required, right after "secureboot: enabled"); then the same lines as below. The disk is
# booted from a copy, so one image can be run once per bus. The negative cases stay on the vm
# image (the PC image changes the drivers, not the slot, update or Secure Boot code).
#
# Good boot, required lines in this order (the UKI disk; direct boot needs only the three
# marked *):
#   secureboot: enabled           OVMF ran with Secure Boot enforcing, the test keys enrolled (step 31)
#   slot: booting slot=a          PID 1 read the ESP boot state (fresh image: a, unconfirmed)
#   manifest: ok slot=a version=  the slot's signed manifest verified (step 31)
#   verity: ok slot=a             system-a opened through dm-verity (step 30a)
#   state: luks digest ok         the key matched the LUKS2 digest (step 31)
#   state: luks open ok           LUKS2 state opened with dm-crypt (step 30b, TEST ONLY key)
#   kernel-check ok *             the authority answered one allow + one deny (step 27)
#   ALLTERNIT-OS READY kernel-interface=1 *
#   shell-tool-call ok *          the local model made one shell tool call (step 29, gate G2c)
#   slot: confirmed slot=a        the health check confirmed the slot in the boot state (30b)
# tok/s is printed as "model tok/s=" and goes to the job summary.
#
# --corrupt-slot X boots a copy of the disk with one byte flipped inside slot X's data and
# the boot state set to "X active, confirmed". Pass: "verity: FAIL slot=X", then
# "slot: fallback from=X to=Y reason=verity", "verity: ok slot=Y", "state: luks open ok" and
# READY on Y; never "verity: ok slot=X" (the corrupted slot never boots).
#
# --bad-update copies the disk, sets the boot state to "a active, confirmed", takes slot B's
# image out of the disk, flips one byte in it, and installs it with the real updater
# (allternit-update --image ... --tries 3: B active, unconfirmed). Pass: "slot: booting
# slot=b", "verity: FAIL slot=b", "slot: fallback from=b to=a reason=verity", "verity: ok
# slot=a", "state: luks open ok", READY, "shell-tool-call ok", "slot: confirmed slot=a", in
# that order, never "verity: ok slot=b", and the boot state left on the disk says a, confirmed.
#
# --refused-update needs no VM: it runs the real updater three times (image that does not match
# its manifest, a manifest changed after signing, a manifest signed by another key) and passes
# only if each is refused with a reason and the boot state is untouched.
#
# --unsigned-uki replaces the UKI on a copy of the disk with the unsigned build and boots it
# under enforcing OVMF. Pass: firmware prints "Access Denied", PID 1 never starts ("slot:
# booting" never appears).
#
# --desktop (step 121) boots the mkimage --desktop disk (boot.env DESKTOP=1) with a screen:
# virtio-vga + virtio keyboard and tablet on vm (the PC image keeps std VGA + USB input),
# -display none, 4 GB, 4 vCPUs, and a QMP socket. Required lines: the good-boot lines up to and
# including READY (no shell-tool-call or slot confirm). Then it waits up to DESKTOP_WAIT seconds
# (default 180) and takes a QMP screendump every 5 s; it stops early when the screen has more
# than 128 colours, or 30 s after the console shows the first xdg toplevel (wlroots
# debug log). The last screendump is OUT/d2-screendump.png (the CI job judges its colours);
# the log is OUT/serial-desktop.log. "desktop: window shown" is reported, not required (it comes
# with plan step 124's Desktop build). Fails when READY is missing or no screendump was taken.
#
# Network gates (step 128b; QEMU user net gives the guest 10.0.2.15): after READY the script waits
# up to NET_WAIT seconds (default 60) for `net: up iface=<i> addr=10.0.2.15` (gates: a missing line
# fails the run), then up to TIME_WAIT seconds (default 60) for `time: synced`. `time: synced`
# needs outbound NTP (UDP 123) from the runner, which is not known to be open, so it is reported
# (net_time=) and gates only with REQUIRE_TIME_SYNC=1.
# Step 141 (hardware gates, vm target): the desktop VM also has intel-hda + hda-duplex (audio), a
# two-head virtio-vga (max_outputs=2), and an swtpm TPM 2.0 (tpm-tis; swtpm must be installed).
# The image is built with `mkimage --desktop --ci`, so init suspends once 10 s after READY. Gates,
# in order: QMP system_wakeup until `power: resumed`; the head 0 screendump (above) and a head 1
# screendump (OUT/d2-screendump-head1.png), both with more than 128 colours (judged by the CI job);
# the serial lines `hw: audio cards=1`, `hw: drm outputs=2`, `hw: input keyboard=1 pointer=1`,
# `hw: tpm present=1`; last QMP system_powerdown, which must print `init: power key`.
#
# --install (steps 143 + 147; needs mkimage --target pc --live --ci-install --mkfs-ext4 F; boot.env
# LIVE=1) boots the live image as a usb-storage disk beside a blank NVMe disk and an swtpm TPM 2.0,
# Secure Boot enforcing, in four steps (the internal --install-phase 1|2|3 re-runs this script):
#   1  live boot, kernel command line allternit.live=1 allternit.ci=1 allternit.install=auto: the
#      live state is a tmpfs (`state: tmpfs ok`); the installer service must print `install: done target=/dev/nvme0n1`, then init powers off.
#   host  `cryptsetup luksDump` on the installed state partition (LUKS2, argon2id keyslot), then the
#      GGUF (--install-model) is copied into the opened state, so the shell can confirm the slot.
#   2  boot the NVMe disk alone, same OVMF keys and same swtpm: `slot: booting slot=a`, manifest and
#      verity ok, `state: tpm unseal ok`, `state: luks open ok`, READY, `shell-tool-call ok`,
#      `slot: confirmed slot=a`; never `state: tpm policy mismatch`. The installed UKI carries
#      allternit.ci=1 (without it a recovery try waits 120 s).
#   3  negative: a copy of the NVMe disk, OVMF enrolled with a different PK/KEK/db, the UKI re-signed
#      with that db key (so it boots, PCR 7 differs): `state: tpm policy mismatch`, `state: recovery
#      passphrase needed`, `state: recovery FAIL`; never `state: luks open ok`.
# Real hardware TPMs and USB sticks: not checked (QEMU + swtpm only).
#
# KVM when /dev/kvm is usable (timeout 300 s), else TCG (timeout 1500 s).
set -u
SCRIPT_DIR=$(cd "$(dirname "$0")" && pwd)
OUT="$SCRIPT_DIR/../../target/image"
CORRUPT=""
BAD_UPDATE=0
REFUSED=0
UNSIGNED=0
BUS=""
DESKTOP_RUN=0
CRASH_RUN=0
ENFORCE_RUN=0
NET_UPDATE=0
NET_PHASE=""
INSTALL_RUN=0
INSTALL_PHASE=""
INSTALL_MODEL=""
while [ $# -gt 0 ]; do
  case "$1" in
    --out) OUT=$2; shift 2 ;;
    --corrupt-slot) CORRUPT=$2; shift 2 ;;
    --bad-update) BAD_UPDATE=1; shift ;;
    --refused-update) REFUSED=1; shift ;;
    --unsigned-uki) UNSIGNED=1; shift ;;
    --disk-bus) BUS=$2; shift 2 ;;
    --desktop) DESKTOP_RUN=1; shift ;;
    --crash-desktop) DESKTOP_RUN=1; CRASH_RUN=1; shift ;;
    --enforce) DESKTOP_RUN=1; ENFORCE_RUN=1; shift ;;
    --net-update) NET_UPDATE=1; shift ;;
    --net-phase) NET_PHASE=$2; shift 2 ;;
    --install) INSTALL_RUN=1; shift ;;
    --install-phase) INSTALL_PHASE=$2; shift 2 ;;
    --install-model) INSTALL_MODEL=$2; shift 2 ;;
    *) echo "unknown flag $1" >&2; exit 2 ;;
  esac
done
OUT=$(cd "$OUT" && pwd)
LOG="$OUT/serial.log"
# shellcheck disable=SC1091
. "$OUT/boot.env"
: "${MODE:?missing MODE in boot.env}"
export MTOOLS_SKIP_CHECK=1
MIB=1048576

# The ESP inside a disk image, for mtools.
esp() { echo "$1@@$((ESP_OFF_MB * MIB))"; }

# set_state DISK SLOT TRIES CONFIRMED: write the A/B boot state on the disk's ESP.
set_state() {
  printf '# set by qemu-boot.sh\nactive=%s\ntries=%s\nconfirmed=%s\n' "$2" "$3" "$4" > "$OUT/bootstate.tmp"
  mcopy -o -i "$(esp "$1")" "$OUT/bootstate.tmp" ::/allternit/bootstate || { echo "boot: could not write the boot state" >&2; exit 2; }
  rm -f "$OUT/bootstate.tmp"
}

# get_state DISK: print the boot state on the disk's ESP.
get_state() {
  rm -f "$OUT/bootstate.tmp"
  mcopy -i "$(esp "$1")" ::/allternit/bootstate "$OUT/bootstate.tmp" 2>/dev/null && cat "$OUT/bootstate.tmp"
  rm -f "$OUT/bootstate.tmp"
}

# flip_byte FILE OFFSET: invert one byte in place.
flip_byte() {
  B=$(od -An -tu1 -j "$2" -N1 "$1" | tr -d ' ')
  NB=$(( B ^ 255 ))
  # shellcheck disable=SC2059
  printf "$(printf '\\%03o' "$NB")" | dd of="$1" bs=1 seek="$2" conv=notrunc 2>/dev/null
  echo "boot: flipped byte at $2 in $1: $B -> $NB"
}

copy_disk() {
  cp --sparse=always "$DISK" "$1" 2>/dev/null || cp "$DISK" "$1"
}

FORBID=""
IMG_TARGET=${TARGET:-vm}
PCLINE=""
if [ "$IMG_TARGET" = pc ]; then
  [ "$MODE" = uki ] || { echo "the PC image needs the UKI disk (MODE=uki)" >&2; exit 2; }
  [ -n "$BUS" ] || BUS=ahci
  PCLINE="init: partition state: /dev/vda4 -> /dev/|"
elif [ -n "$BUS" ]; then
  echo "--disk-bus is for the PC image (mkimage --target pc)" >&2; exit 2
fi
# Step 31: on the UKI disk OVMF runs with Secure Boot enforcing, and PID 1 says so first.
SB=""
[ "${SECUREBOOT:-0}" = 1 ] && [ "$MODE" = uki ] && SB="secureboot: enabled|"
KEYS_PUB="${KEYS_DIR:-$OUT/keys}/public"
if [ "$DESKTOP_RUN" -eq 1 ]; then
  if ! [ "$MODE" = uki ] || ! [ "${DESKTOP:-0}" = 1 ]; then
    echo "--desktop needs the mkimage --desktop disk (boot.env MODE=uki, DESKTOP=1)" >&2; exit 2
  fi
  if [ -n "$CORRUPT" ] || ! [ "$BAD_UPDATE" -eq 0 ] || ! [ "$REFUSED" -eq 0 ] || ! [ "$UNSIGNED" -eq 0 ]; then
    echo "--desktop is a good boot only" >&2; exit 2
  fi
  command -v python3 >/dev/null 2>&1 || { echo "--desktop needs python3 (QMP screendump, PNG)" >&2; exit 2; }
fi
if [ "$CRASH_RUN" -eq 1 ]; then
  # Step 161: the disk of the mkimage --desktop --ci build, with the second UKI (command line adds
  # allternit.test.crash=desktop) put on a copy of its ESP. vm target only.
  [ "${TARGET:-vm}" = vm ] || { echo "--crash-desktop is for the vm image" >&2; exit 2; }
  [ -s "$OUT/allternit-os-crash.efi" ] || { echo "--crash-desktop needs allternit-os-crash.efi (mkimage --desktop --ci, not --release)" >&2; exit 2; }
fi

# Step 163 (--enforce): the mkimage --desktop --ci disk (allternit.ci=1 on the UKI command line),
# booted from a fresh copy whose ESP carries the CI seed /allternit/ci-enforce (the device passcode
# for the CI account). The init table always runs the authority with --enforce and the Desktop's
# allternit-api with ALLTERNIT_KERNEL_CHECK=enforce; the seed only switches on the in-guest probe
# (os/authority/src/probe.rs, uid 903), which refuses to run on a release image. Gate: the probe's
# lines, in order (ENFORCE_LINES below). Report only: the D2 screendump while the approval is open
# (OUT/d2-approval-card.png) and, with ENFORCE_UI=1, the passcode typed into the card over QMP.
if [ "$ENFORCE_RUN" -eq 1 ]; then
  [ "${TARGET:-vm}" = vm ] || { echo "--enforce is for the vm image" >&2; exit 2; }
  [ "$CRASH_RUN" -eq 0 ] || { echo "--enforce and --crash-desktop are separate boots" >&2; exit 2; }
fi
QMP_DRIVE="$(cd "$(dirname "$0")" && pwd)/qmp-drive.py"
# The CI device passcode (CI only; never a real account). 4-256 printable bytes.
ENFORCE_PASSCODE=${ENFORCE_PASSCODE:-246813}

# --refused-update: three updates the updater must refuse. No VM.
if [ "$REFUSED" -eq 1 ]; then
  [ "$MODE" = uki ] || { echo "--refused-update needs the UKI disk" >&2; exit 2; }
  WORK="$OUT/refuse-work"; rm -rf "$WORK"; mkdir -p "$WORK"
  copy_disk "$WORK/disk.img"
  get_state "$WORK/disk.img" > "$WORK/bootstate"
  cp "$WORK/bootstate" "$WORK/bootstate.orig"
  # An "update" image for slot B that no longer matches the manifest of slot B.
  dd if="$DISK" of="$WORK/new-b.img" bs=1M skip="$SYS_B_OFF_MB" count="$SLOT_MB" 2>/dev/null
  flip_byte "$WORK/new-b.img" "$MIB"
  openssl genpkey -algorithm ED25519 -out "$WORK/other.pem" 2>/dev/null
  cp "$PROV_DIR/manifest-b.json" "$WORK/changed.json"; printf ' ' >> "$WORK/changed.json"
  openssl pkeyutl -sign -inkey "$WORK/other.pem" -rawin -in "$PROV_DIR/manifest-b.json" -out "$WORK/other.sig"
  FAILED=0
  try() { # NAME MANIFEST SIG EXPECT
    "$UPDATE_BIN" --image "$WORK/new-b.img" --manifest "$2" --sig "$3" --pubkey "$KEYS_PUB/update-pub.key" \
      --tries 3 --state "$WORK/bootstate" --device "$WORK/disk.img" \
      --offset $((SYS_B_OFF_MB * MIB)) --slot-bytes $((SLOT_MB * MIB)) > "$WORK/out.txt" 2>&1
    rc=$?
    cat "$WORK/out.txt"
    if [ "$rc" -ne 0 ] && grep -qF "$4" "$WORK/out.txt" && cmp -s "$WORK/bootstate" "$WORK/bootstate.orig"; then
      echo "refused: $1 ($4)"
    else
      echo "NOT refused as expected: $1 (rc=$rc, wanted \"$4\")"; FAILED=1
    fi
  }
  try "image does not match the signed manifest" "$PROV_DIR/manifest-b.json" "$PROV_DIR/manifest-b.sig" "does not match the manifest"
  try "manifest changed after signing" "$WORK/changed.json" "$PROV_DIR/manifest-b.sig" "signature does not match"
  try "manifest signed by another key" "$PROV_DIR/manifest-b.json" "$WORK/other.sig" "signature does not match"
  # No signature at all: the updater refuses before reading anything.
  if "$UPDATE_BIN" --image "$WORK/new-b.img" --state "$WORK/bootstate" > "$WORK/out.txt" 2>&1; then
    echo "NOT refused as expected: no manifest at all"; FAILED=1
  else
    cat "$WORK/out.txt"
    if grep -qF "refusing an unsigned update" "$WORK/out.txt"; then
      echo "refused: no manifest at all"
    else
      echo "wrong refusal message"; FAILED=1
    fi
  fi
  rm -rf "$WORK"
  echo "boot: refused-update verdict=$([ "$FAILED" -eq 0 ] && echo ok || echo FAIL)"
  [ -z "${GITHUB_STEP_SUMMARY:-}" ] || echo "### os-image refused update (step 31): $([ "$FAILED" -eq 0 ] && echo ok || echo FAIL)" >> "$GITHUB_STEP_SUMMARY"
  exit "$FAILED"
fi

# --net-update (step 149): the image was built with `mkimage --ci-net-update http://10.0.2.2:PORT
# --version 1` (boot.env NETUPDATE_URL). The runner serves a channel "ci" with python http.server on
# 127.0.0.1:PORT (QEMU user networking reaches it as 10.0.2.2). N+1 is slot B as built (so its
# dm-verity root, already on the UKI command line, still matches) with the manifest version raised
# to 2 and re-signed with the TEST update key, zstd-compressed and split into parts. Three boots of
# one disk copy (internal --net-phase 1|2|3):
#   1  a active + confirmed: init runs the fetch once after READY ("update: fetched version=2"),
#      reboots; QEMU exits (-no-reboot)
#   2  boots b ("slot: booting slot=b", verity ok, "slot: confirmed slot=b"); the channel still
#      serves 2, so the boot's own fetch is a no-op refusal
#   3  the channel now serves version 1, lower than the running 2: "update: refused reason=rollback"
if [ "$NET_UPDATE" -eq 1 ]; then
  [ "$MODE" = uki ] || { echo "--net-update needs the UKI disk" >&2; exit 2; }
  [ -n "${NETUPDATE_URL:-}" ] || { echo "--net-update needs an image built with mkimage --ci-net-update (boot.env NETUPDATE_URL)" >&2; exit 2; }
  for t in zstd split jq openssl python3 curl; do
    command -v "$t" >/dev/null 2>&1 || { echo "--net-update needs $t" >&2; exit 2; }
  done
  PORT=${NETUPDATE_URL##*:}; PORT=${PORT%%/*}
  case "$PORT" in ''|*[!0-9]*) echo "cannot read a port from NETUPDATE_URL=$NETUPDATE_URL" >&2; exit 2 ;; esac
  NDISK="$OUT/allternit-os-net-update.img"
  NWORK="$OUT/net-update-work"; SRV="$NWORK/srv"; CH="$SRV/ci"
  rm -rf "$NWORK"; mkdir -p "$CH"
  copy_disk "$NDISK"
  set_state "$NDISK" a 0 1
  NEW_B="$NWORK/system-b.img"
  dd if="$DISK" of="$NEW_B" bs=1M skip="$SYS_B_OFF_MB" count="$SLOT_MB" 2>/dev/null
  truncate -s "$(jq -r .image_bytes "$PROV_DIR/manifest-b.json")" "$NEW_B"
  IMG_SHA=$(sha256sum "$NEW_B" | cut -d' ' -f1)
  [ "$IMG_SHA" = "$(jq -r .image_sha256 "$PROV_DIR/manifest-b.json")" ] || { echo "boot: slot B on the disk does not match manifest-b.json" >&2; exit 2; }
  # Signed manifest, version 2 (the built one is version 1; mkimage --version 1).
  jq -Sc '.version="2"' "$PROV_DIR/manifest-b.json" | tr -d '\n' > "$CH/manifest-b.json"
  openssl pkeyutl -sign -inkey "${KEYS_DIR:-$OUT/keys}/update-sign.pem" -rawin -in "$CH/manifest-b.json" -out "$CH/manifest-b.sig" \
    || { echo "boot: could not sign the version 2 manifest" >&2; exit 2; }
  zstd -q -c "$NEW_B" | split -b 67108864 -d -a 3 - "$CH/system-b.img.zst." || { echo "boot: zstd/split failed" >&2; exit 2; }
  rm -f "$NEW_B"
  PARTS="[]"
  for f in "$CH"/system-b.img.zst.*; do
    PARTS=$(printf '%s' "$PARTS" | jq -c --arg u "$(basename "$f")" --arg h "$(sha256sum "$f" | cut -d' ' -f1)" --argjson n "$(wc -c < "$f" | tr -d ' ')" '. + [{url:$u, sha256:$h, size:$n}]')
  done
  write_latest() { # VERSION
    jq -nc --argjson v "$1" --argjson p "$PARTS" '{version:$v, manifest_url:"manifest-b.json", sig_url:"manifest-b.sig", parts:$p}' > "$CH/latest.json"
  }
  write_latest 2
  echo "boot: net-update channel: $(find "$CH" -mindepth 1 -maxdepth 1 -printf "%f\n" | tr '\n' ' ')"
  python3 -m http.server "$PORT" --bind 127.0.0.1 --directory "$SRV" > "$NWORK/http.log" 2>&1 &
  HPID=$!
  T=0; until curl -fs "http://127.0.0.1:$PORT/ci/latest.json" >/dev/null 2>&1; do
    T=$((T + 1)); [ "$T" -lt 20 ] || { echo "boot: http.server did not come up on $PORT" >&2; kill "$HPID" 2>/dev/null; exit 2; }
    sleep 1
  done
  NFAIL=0
  sh "$0" --out "$OUT" --net-phase 1 || NFAIL=1
  [ "$NFAIL" -ne 0 ] || sh "$0" --out "$OUT" --net-phase 2 || NFAIL=1
  if [ "$NFAIL" -eq 0 ]; then
    write_latest 1
    sh "$0" --out "$OUT" --net-phase 3 || NFAIL=1
  fi
  kill "$HPID" 2>/dev/null; wait "$HPID" 2>/dev/null
  cp "$NWORK/http.log" "$OUT/net-update-http.log" 2>/dev/null
  rm -rf "$NWORK" "$NDISK"
  echo "boot: net-update verdict=$([ "$NFAIL" -eq 0 ] && echo ok || echo FAIL)"
  [ -z "${GITHUB_STEP_SUMMARY:-}" ] || echo "### os-image net update (step 149): $([ "$NFAIL" -eq 0 ] && echo ok || echo FAIL)" >> "$GITHUB_STEP_SUMMARY"
  exit "$NFAIL"
fi

# --install (steps 143, 147): see the header. The driver prepares the disks and swtpm, runs phase 1,
# the host-side state check and fill, phase 2 and the negative phase 3, each as a re-run of this
# script (--install-phase N) so every boot goes through the one judging loop below.
if [ "$INSTALL_RUN" -eq 1 ]; then
  if [ "$MODE" != uki ] || [ "$IMG_TARGET" != pc ] || [ "${LIVE:-0}" != 1 ] || [ "${CI_INSTALL:-0}" != 1 ]; then
    echo "--install needs mkimage --target pc --live --ci-install (boot.env LIVE=1 CI_INSTALL=1)" >&2; exit 2; fi
  [ "${SECUREBOOT:-0}" = 1 ] || { echo "--install needs the Secure Boot image (boot.env SECUREBOOT=1)" >&2; exit 2; }
  for t in swtpm sgdisk mcopy sbsign cryptsetup losetup sudo; do
    command -v "$t" >/dev/null 2>&1 || { echo "--install needs $t" >&2; exit 2; }
  done
  [ -f "${INSTALL_UKI_UNSIGNED:-}" ] || { echo "no unsigned installed-disk UKI (boot.env INSTALL_UKI_UNSIGNED)" >&2; exit 2; }
  [ -f "$INSTALL_MODEL" ] || { echo "--install needs --install-model GGUF (the shell confirms the slot only with the model)" >&2; exit 2; }
  IW="$OUT/install-work"
  sudo -n true 2>/dev/null || { echo "--install needs passwordless sudo (losetup, cryptsetup open)" >&2; exit 2; }
  rm -rf "$IW"; mkdir -p "$IW"
  ITPM_DIR=$(mktemp -d /tmp/allternit-install-tpm.XXXXXXXX) || exit 2
  export ITPM_DIR
  ITPM_PID=""
  stop_install_tpm() {
    if [ -n "$ITPM_PID" ]; then
      kill "$ITPM_PID" 2>/dev/null || :
      wait "$ITPM_PID" 2>/dev/null || :
      ITPM_PID=""
    fi
  }
  trap 'stop_install_tpm; rm -rf "$ITPM_DIR"' EXIT
  copy_disk "$IW/live.img"
  DISK_BYTES=$(wc -c < "$DISK" | tr -d ' '); MODEL_BYTES=$(wc -c < "$INSTALL_MODEL" | tr -d ' ')
  truncate -s $((DISK_BYTES + MODEL_BYTES + 1073741824)) "$IW/nvme.img"
  # QEMU shuts the emulator down when the VM exits. Keep its persistent state
  # across boots, but give each VM a fresh control socket and child process.
  install_boot() {
    rm -f "$ITPM_DIR/swtpm.sock"
    swtpm socket --tpm2 --tpmstate "dir=$ITPM_DIR" --ctrl "type=unixio,path=$ITPM_DIR/swtpm.sock" &
    ITPM_PID=$!
    tries=0
    until [ -S "$ITPM_DIR/swtpm.sock" ]; do
      if ! kill -0 "$ITPM_PID" 2>/dev/null || [ "$tries" -ge 50 ]; then
        echo "swtpm did not start" >&2
        stop_install_tpm
        return 1
      fi
      sleep 0.1
      tries=$((tries + 1))
    done
    status=0
    sh "$0" --out "$OUT" --install-phase "$1" || status=$?
    stop_install_tpm
    return "$status"
  }
  IFAIL=0; ISTEP=""
  inst_fail() { IFAIL=1; ISTEP=$1; echo "boot: install: FAILED at $1"; }
  # Step 143 phase 1: the installer runs from the live USB onto the blank NVMe.
  install_boot 1 || inst_fail "phase 1 (live install)"
  # Host side: the installed state is LUKS2 with the argon2id recovery keyslot; fill it with the model.
  if [ "$IFAIL" -eq 0 ]; then
    LOOPDEV=$(sudo -n losetup -f --show -P "$IW/nvme.img") || LOOPDEV=""
    if [ -z "$LOOPDEV" ]; then inst_fail "losetup"; else
      W=0; until [ -b "${LOOPDEV}p4" ] || [ "$W" -ge 10 ]; do sudo -n partx -a "$LOOPDEV" 2>/dev/null; sleep 1; W=$((W + 1)); done
      if [ ! -b "${LOOPDEV}p4" ]; then inst_fail "no state partition on the installed disk"; else
        # The runner owns the report. Only reading the loop device needs root.
        # shellcheck disable=SC2024
        sudo -n cryptsetup luksDump "${LOOPDEV}p4" > "$OUT/install-luksdump.txt" 2>&1
        cat "$OUT/install-luksdump.txt"
        if grep -Eq '^Version:[[:space:]]+2' "$OUT/install-luksdump.txt" && grep -q 'argon2id' "$OUT/install-luksdump.txt"; then
          echo "boot: install: luksDump ok (LUKS2, argon2id keyslot)"
        else inst_fail "luksDump (not LUKS2 with an argon2id keyslot)"; fi
        if [ "$IFAIL" -eq 0 ]; then
          MAPN="allternit-install-gate-$$"; MNT="$IW/mnt"; mkdir -p "$MNT"
          if printf '%s' 'allternit-ci-TEST-ONLY-install' | sudo -n cryptsetup open --type luks2 --key-file=- "${LOOPDEV}p4" "$MAPN" \
             && sudo -n mount "/dev/mapper/$MAPN" "$MNT"; then
            if sudo -n mkdir -p "$MNT/model" && sudo -n cp "$INSTALL_MODEL" "$MNT/model/model.gguf" && sudo -n chmod 644 "$MNT/model/model.gguf"
            then echo "boot: install: model copied into the installed state"
            else inst_fail "copying the model into the installed state"; fi
            sync; sudo -n umount "$MNT"; sudo -n cryptsetup close "$MAPN"
          else
            inst_fail "opening the installed state with the CI keyslot passphrase"
            sudo -n cryptsetup close "$MAPN" 2>/dev/null
          fi
        fi
      fi
      sudo -n losetup -d "$LOOPDEV"
    fi
  fi
  # Step 143 phase 2: boot the installed NVMe disk. Step 147: the TPM unseals the state key.
  [ "$IFAIL" -ne 0 ] || install_boot 2 || inst_fail "phase 2 (installed boot, tpm unseal)"
  # Step 147 negative: another Secure Boot db key changes PCR 7, so the sealed key must not release.
  if [ "$IFAIL" -eq 0 ]; then
    if sh "$PROV_SH" keygen "$IW/keys-alt" >/dev/null 2>&1; then
      cp --sparse=always "$IW/nvme.img" "$IW/nvme-neg.img" 2>/dev/null || cp "$IW/nvme.img" "$IW/nvme-neg.img"
      FIRST=$(sgdisk -i 1 "$IW/nvme-neg.img" | sed -n 's/^First sector: \([0-9]*\).*/\1/p')
      if [ -n "$FIRST" ] \
         && sbsign --key "$IW/keys-alt/db.key" --cert "$IW/keys-alt/public/db.crt" --output "$IW/alt-uki.efi" "$INSTALL_UKI_UNSIGNED" \
         && MTOOLS_SKIP_CHECK=1 mcopy -o -i "$IW/nvme-neg.img@@$((FIRST * 512))" "$IW/alt-uki.efi" ::/EFI/BOOT/BOOTX64.EFI; then
        install_boot 3 || inst_fail "phase 3 (negative boot, different db key)"
      else inst_fail "preparing the negative disk"; fi
    else inst_fail "keygen for the different db key"; fi
  fi
  rm -rf "$IW"
  echo "boot: install verdict=$([ "$IFAIL" -eq 0 ] && echo ok || echo "FAIL ($ISTEP)")"
  [ -z "${GITHUB_STEP_SUMMARY:-}" ] || echo "### os-image boot-install (steps 143, 147): $([ "$IFAIL" -eq 0 ] && echo ok || echo "FAIL ($ISTEP)")" >> "$GITHUB_STEP_SUMMARY"
  exit "$IFAIL"
fi

if [ "$UNSIGNED" -eq 1 ]; then
  if ! [ "$MODE" = uki ] || ! [ "${SECUREBOOT:-0}" = 1 ]; then
    echo "--unsigned-uki needs the UKI disk with Secure Boot (boot.env)" >&2; exit 2
  fi
  BAD="$OUT/allternit-os-unsigned-uki.img"
  copy_disk "$BAD"
  mcopy -o -i "$(esp "$BAD")" "$UKI_UNSIGNED" ::/EFI/BOOT/BOOTX64.EFI || { echo "boot: could not put the unsigned UKI on the ESP" >&2; exit 2; }
  DISK=$BAD
  LOG="$OUT/serial-unsigned-uki.log"
  REQUIRED="Access Denied"
  FORBID="slot: booting"
  SB=""
elif [ -n "$CORRUPT" ]; then
  [ "$MODE" = uki ] || { echo "--corrupt-slot needs the UKI disk (MODE=uki)" >&2; exit 2; }
  case "$CORRUPT" in
    a) OFF_MB=$SYS_A_OFF_MB; OTHER=b ;;
    b) OFF_MB=$SYS_B_OFF_MB; OTHER=a ;;
    *) echo "--corrupt-slot takes a or b" >&2; exit 2 ;;
  esac
  BAD="$OUT/allternit-os-bad-$CORRUPT.img"
  copy_disk "$BAD"
  # 1 MiB into the slot: inside the ext4 data area (the slot data is at least 8 MiB).
  flip_byte "$BAD" $(( (OFF_MB + 1) * MIB ))
  set_state "$BAD" "$CORRUPT" 0 1
  DISK=$BAD
  LOG="$OUT/serial-bad-$CORRUPT.log"
  REQUIRED="${SB}verity: FAIL slot=$CORRUPT|slot: fallback from=$CORRUPT to=$OTHER reason=verity|verity: ok slot=$OTHER|state: luks open ok|ALLTERNIT-OS READY kernel-interface=1"
  FORBID="verity: ok slot=$CORRUPT"
elif [ -n "$INSTALL_PHASE" ]; then
  # Internal: one boot of the --install flow (disks are in OUT/install-work).
  IW="$OUT/install-work"
  LOG="$OUT/serial-install-$INSTALL_PHASE.log"
  case "$INSTALL_PHASE" in
    1) DISK="$IW/live.img"
       REQUIRED="${SB}${PCLINE}slot: booting slot=a|state: tmpfs ok|install: done target=/dev/nvme0n1"
       FORBID="install: FAIL" ;;
    2) DISK="$IW/nvme.img"
       REQUIRED="${SB}${PCLINE}slot: booting slot=a|manifest: ok slot=a|verity: ok slot=a|state: tpm unseal ok|state: luks digest ok|state: luks open ok|kernel-check ok|ALLTERNIT-OS READY kernel-interface=1|shell-tool-call ok|slot: confirmed slot=a"
       FORBID="state: tpm policy mismatch" ;;
    3) DISK="$IW/nvme-neg.img"
       KEYS_DIR="$IW/keys-alt"
       REQUIRED="${SB}${PCLINE}slot: booting slot=a|state: tpm policy mismatch|state: recovery passphrase needed|state: recovery FAIL"
       FORBID="state: luks open ok" ;;
    *) echo "--install-phase takes 1, 2 or 3" >&2; exit 2 ;;
  esac
elif [ -n "$NET_PHASE" ]; then
  # Internal: one boot of the --net-update disk (the disk persists between phases).
  DISK="$OUT/allternit-os-net-update.img"
  LOG="$OUT/serial-net-update-$NET_PHASE.log"
  case "$NET_PHASE" in
    1) REQUIRED="${SB}slot: booting slot=a|ALLTERNIT-OS READY kernel-interface=1|update: fetched version=2|ci: network update installed, rebooting" ;;
    2) REQUIRED="${SB}slot: booting slot=b|manifest: ok slot=b|verity: ok slot=b|state: luks open ok|ALLTERNIT-OS READY kernel-interface=1|slot: confirmed slot=b" ;;
    3) REQUIRED="${SB}slot: booting slot=b|ALLTERNIT-OS READY kernel-interface=1|update: refused reason=rollback" ;;
    *) echo "--net-phase takes 1, 2 or 3" >&2; exit 2 ;;
  esac
  FORBID="verity: FAIL"
elif [ "$BAD_UPDATE" -eq 1 ]; then
  [ "$MODE" = uki ] || { echo "--bad-update needs the UKI disk (MODE=uki)" >&2; exit 2; }
  [ -x "${UPDATE_BIN:-}" ] || { echo "no allternit-update at ${UPDATE_BIN:-<unset>} (boot.env UPDATE_BIN)" >&2; exit 2; }
  BAD="$OUT/allternit-os-bad-update.img"
  copy_disk "$BAD"
  set_state "$BAD" a 0 1
  # The "new" system image: slot B as built, with one byte flipped, so it no longer matches
  # B's root hash on the UKI command line.
  NEW_B="$OUT/system-b-bad.img"
  dd if="$DISK" of="$NEW_B" bs=1M skip="$SYS_B_OFF_MB" count="$SLOT_MB" 2>/dev/null
  flip_byte "$NEW_B" "$MIB"
  get_state "$BAD" > "$OUT/bootstate.update"
  # The update is VALIDLY SIGNED (a manifest for these exact bytes, re-signed with the test
  # key) but its dm-verity root is still the original one, so the updater accepts it and
  # dm-verity rejects it at boot. An update that does not match its manifest is a different
  # case (--refused-update).
  WORK="$OUT/update-work"; rm -rf "$WORK"; mkdir -p "$WORK"
  NEW_SHA=$(sha256sum "$NEW_B" | cut -d' ' -f1); NEW_BYTES=$(wc -c < "$NEW_B" | tr -d ' ')
  sh "$PROV_SH" retarget "$PROV_DIR/manifest-b.json" "${KEYS_DIR:-$OUT/keys}/update-sign.pem" "$WORK/manifest-b" "$NEW_SHA" "$NEW_BYTES" || exit 1
  mv "$OUT/bootstate.update" "$WORK/bootstate"
  "$UPDATE_BIN" --image "$NEW_B" --manifest "$WORK/manifest-b.json" --sig "$WORK/manifest-b.sig" \
    --pubkey "$KEYS_PUB/update-pub.key" --tries 3 --state "$WORK/bootstate" \
    --device "$BAD" --offset $((SYS_B_OFF_MB * MIB)) --slot-bytes $((SLOT_MB * MIB)) \
    || { echo "boot: allternit-update failed" >&2; exit 1; }
  mv "$WORK/bootstate" "$OUT/bootstate.update"
  # The updater installed the new manifest next to the boot state; put it on the ESP too.
  mcopy -o -i "$(esp "$BAD")" "$WORK/manifest-b.json" ::/allternit/manifest-b.json || exit 2
  mcopy -o -i "$(esp "$BAD")" "$WORK/manifest-b.sig" ::/allternit/manifest-b.sig || exit 2
  rm -rf "$WORK"
  if ! grep -q '^active=b' "$OUT/bootstate.update" || ! grep -q '^confirmed=0' "$OUT/bootstate.update"; then
    echo "boot: updater did not set b active + unconfirmed" >&2; cat "$OUT/bootstate.update"; exit 1
  fi
  mcopy -o -i "$(esp "$BAD")" "$OUT/bootstate.update" ::/allternit/bootstate || exit 2
  rm -f "$NEW_B" "$OUT/bootstate.update"
  DISK=$BAD
  LOG="$OUT/serial-bad-update.log"
  REQUIRED="${SB}slot: booting slot=b|manifest: ok slot=b|verity: FAIL slot=b|slot: fallback from=b to=a reason=verity|verity: ok slot=a|state: luks open ok|ALLTERNIT-OS READY kernel-interface=1|shell-tool-call ok|slot: confirmed slot=a"
  FORBID="verity: ok slot=b"
elif [ "$MODE" = uki ]; then
  if [ "$IMG_TARGET" = pc ]; then
    # boot a copy: each bus run starts from a fresh image (unconfirmed slot a, 3 tries)
    BAD="$OUT/allternit-os-pc-$BUS.img"
    copy_disk "$BAD"
    DISK=$BAD
    LOG="$OUT/serial-pc-$BUS.log"
  fi
  REQUIRED="${SB}${PCLINE}slot: booting slot=a|manifest: ok slot=a|verity: ok slot=a|state: luks digest ok|state: luks open ok|kernel-check ok|ALLTERNIT-OS READY kernel-interface=1|shell-tool-call ok|slot: confirmed slot=a"
  if [ "$DESKTOP_RUN" -eq 1 ]; then
    # Step 121: gate on READY; the screen is judged after it.
    REQUIRED="${SB}${PCLINE}slot: booting slot=a|manifest: ok slot=a|verity: ok slot=a|state: luks digest ok|state: luks open ok|kernel-check ok|ALLTERNIT-OS READY kernel-interface=1"
    LOG="$OUT/serial-desktop${BUS:+-$BUS}.log"
  fi
  if [ "$CRASH_RUN" -eq 1 ]; then
    # A fresh copy of the disk (unconfirmed slot a, 3 tries) booting the crash UKI.
    CRASH_DISK="$OUT/allternit-os-crash.img"
    copy_disk "$CRASH_DISK"
    mcopy -o -i "$(esp "$CRASH_DISK")" "$OUT/allternit-os-crash.efi" ::/EFI/BOOT/BOOTX64.EFI || { echo "boot: could not put the crash UKI on the ESP" >&2; exit 2; }
    set_state "$CRASH_DISK" a 3 0
    DISK=$CRASH_DISK
    LOG="$OUT/serial-crash.log"
  fi
  if [ "$ENFORCE_RUN" -eq 1 ]; then
    # A fresh copy of the disk (unconfirmed slot a, 3 tries, empty state: no device account yet)
    # with the CI seed on its ESP. The seed never goes on the disk mkimage wrote.
    ENF_DISK="$OUT/allternit-os-enforce.img"
    copy_disk "$ENF_DISK"
    SEED="$OUT/ci-enforce.seed"
    printf '# CI only: qemu-boot.sh --enforce (plan step 163)\npasscode=%s\n' "$ENFORCE_PASSCODE" > "$SEED"
    mcopy -o -i "$(esp "$ENF_DISK")" "$SEED" ::/allternit/ci-enforce || { rm -f "$SEED"; echo "boot: could not put the CI seed on the ESP" >&2; exit 2; }
    rm -f "$SEED"
    set_state "$ENF_DISK" a 3 0
    DISK=$ENF_DISK
    LOG="$OUT/serial-enforce.log"
  fi
else
  # Direct boot has no disk: no slots, no boot state, no state partition.
  REQUIRED="kernel-check ok|ALLTERNIT-OS READY kernel-interface=1|shell-tool-call ok"
fi

if [ -r /dev/kvm ] && [ -w /dev/kvm ]; then
  ACCEL="-accel kvm -cpu host"; LIMIT=300; echo "boot: KVM, ${LIMIT}s limit"
else
  ACCEL="-accel tcg -cpu max"; LIMIT=1500; echo "boot: TCG (no usable /dev/kvm), ${LIMIT}s limit"
fi

MACHINE="q35"
SBFLAGS=""
MEM=2G
# Disk and NIC. vm: virtio. pc: emulated PC hardware, so the built-in PC drivers are what runs.
DEVS="-drive if=virtio,format=raw,file=$DISK -netdev user,id=n0 -device virtio-net-pci,netdev=n0"
if [ "$IMG_TARGET" = pc ]; then
  MEM=4G
  case "$BUS" in
    ahci) DISKDEV="-device ide-hd,drive=d0,bus=ide.0" ;;
    nvme) DISKDEV="-device nvme,drive=d0,serial=allternit0" ;;
    usb) DISKDEV="-device usb-storage,drive=d0,bootindex=0" ;;
    virtio) DISKDEV="-device virtio-blk-pci,drive=d0" ;;
    *) echo "--disk-bus takes ahci, nvme, usb or virtio" >&2; exit 2 ;;
  esac
  DEVS="-drive if=none,id=d0,format=raw,file=$DISK $DISKDEV -netdev user,id=n0 -device e1000e,netdev=n0 -device qemu-xhci -device usb-kbd -device usb-mouse -vga std"
fi
if [ -n "$INSTALL_PHASE" ]; then
  # Steps 143/147: live USB + blank NVMe (phase 1) or the NVMe alone (2, 3), always the swtpm TPM
  # the driver started, so the sealed key survives from the install boot to the next boots.
  MEM=4G
  IW="$OUT/install-work"
  INET="-netdev user,id=n0 -device e1000e,netdev=n0 -device usb-kbd,bus=xhci.0 -device usb-mouse,bus=xhci.0 -vga std"
  ITPM="-chardev socket,id=chrtpm,path=$ITPM_DIR/swtpm.sock -tpmdev emulator,id=tpm0,chardev=chrtpm -device tpm-tis,tpmdev=tpm0"
  NVME="-drive if=none,id=nv0,format=raw,file=$IW/nvme.img -device nvme,drive=nv0,serial=allternit1"
  [ "$INSTALL_PHASE" != 3 ] || NVME="-drive if=none,id=nv0,format=raw,file=$IW/nvme-neg.img -device nvme,drive=nv0,serial=allternit1"
  case "$INSTALL_PHASE" in
    1) DEVS="-device qemu-xhci,id=xhci -drive if=none,id=d0,format=raw,file=$IW/live.img -device usb-storage,bus=xhci.0,drive=d0,bootindex=0 $NVME $INET $ITPM" ;;
    *) DEVS="-device qemu-xhci,id=xhci $NVME $INET $ITPM" ;;
  esac
fi
DISPLAYOPT="-nographic"
SMP=2
QMP_SOCK="$OUT/qmp.sock"
if [ "$DESKTOP_RUN" -eq 1 ]; then
  # Step 121: a screen and input for cage, no window on the host, QMP for the screendump.
  MEM=4G; SMP=4
  DISPLAYOPT="-display none -qmp unix:$QMP_SOCK,server=on,wait=off"
  [ "$IMG_TARGET" = pc ] || DEVS="$DEVS -vga none -device virtio-vga,id=display0,max_outputs=2 -device virtio-keyboard-pci -device virtio-tablet-pci"
  rm -f "$QMP_SOCK"
  # The enforce boot keeps the desktop boot's screendumps (the job uploads them at the end).
  [ "$ENFORCE_RUN" -eq 1 ] || rm -f "$OUT/d2-screendump.png" "$OUT/d2-screendump.ppm" "$OUT/d2-screendump.txt" \
    "$OUT/d2-screendump-head1.png" "$OUT/d2-screendump-head1.ppm"
  [ "$ENFORCE_RUN" -eq 0 ] || rm -f "$OUT/d2-approval-card.png" "$OUT/d2-approval-card.ppm"
  if [ "$IMG_TARGET" != pc ]; then
    # Step 141: audio card, and a TPM 2.0 from swtpm.
    command -v swtpm >/dev/null 2>&1 || { echo "--desktop needs swtpm (apt install swtpm)" >&2; exit 2; }
    # Ubuntu confines swtpm to supported state and socket directories.
    TPM_DIR=$(mktemp -d /tmp/allternit-swtpm.XXXXXXXX) || exit 2
    TPM_SOCK="$TPM_DIR/swtpm.sock"
    trap 'if [ -s "$TPM_DIR/swtpm.pid" ]; then kill "$(cat "$TPM_DIR/swtpm.pid")" 2>/dev/null || :; fi; rm -rf "$TPM_DIR"' EXIT
    swtpm socket --tpm2 --tpmstate "dir=$TPM_DIR" --ctrl "type=unixio,path=$TPM_SOCK" \
      --daemon --pid "file=$TPM_DIR/swtpm.pid" || { echo "swtpm did not start" >&2; exit 2; }
    DEVS="$DEVS -audiodev none,id=snd0 -device intel-hda -device hda-duplex,audiodev=snd0"
    DEVS="$DEVS -chardev socket,id=chrtpm,path=$TPM_SOCK -tpmdev emulator,id=tpm0,chardev=chrtpm -device tpm-tis,tpmdev=tpm0"
  fi
fi
if [ "$MODE" = uki ]; then
  CODE=""
  if [ "${SECUREBOOT:-0}" = 1 ]; then
    # Enforcing: the Secure Boot capable OVMF code (SMM on, secure pflash), vars with the TEST
    # PK/KEK/db enrolled. Only the UKI signed with the db key boots.
    for f in /usr/share/OVMF/OVMF_CODE_4M.secboot.fd /usr/share/OVMF/OVMF_CODE.secboot.fd; do
      [ -f "$f" ] && { CODE=$f; break; }
    done
    [ -n "$CODE" ] || { echo "no Secure Boot capable OVMF code (OVMF_CODE_4M.secboot.fd) found" >&2; exit 2; }
  else
    for f in /usr/share/OVMF/OVMF_CODE_4M.fd /usr/share/OVMF/OVMF_CODE.fd /usr/share/ovmf/OVMF.fd; do
      [ -f "$f" ] && { CODE=$f; break; }
    done
    [ -n "$CODE" ] || { echo "no OVMF firmware found" >&2; exit 2; }
  fi
  VARS_SRC=""
  for f in /usr/share/OVMF/OVMF_VARS_4M.fd /usr/share/OVMF/OVMF_VARS.fd; do
    [ -f "$f" ] && { VARS_SRC=$f; break; }
  done
  if [ "${SECUREBOOT:-0}" = 1 ]; then
    [ -n "$VARS_SRC" ] || { echo "no OVMF_VARS to enroll the test keys into" >&2; exit 2; }
    sh "$PROV_SH" enroll "$VARS_SRC" "$OUT/OVMF_VARS_sb.fd" "${KEYS_DIR:-$OUT/keys}" || exit 2
    MACHINE="q35,smm=on"
    SBFLAGS="-global driver=cfi.pflash01,property=secure,value=on"
    FW="-drive if=pflash,format=raw,unit=0,readonly=on,file=$CODE -drive if=pflash,format=raw,unit=1,file=$OUT/OVMF_VARS_sb.fd"
  elif [ -n "$VARS_SRC" ]; then
    cp "$VARS_SRC" "$OUT/OVMF_VARS.fd"
    FW="-drive if=pflash,format=raw,readonly=on,file=$CODE -drive if=pflash,format=raw,file=$OUT/OVMF_VARS.fd"
  else
    FW="-bios $CODE"
  fi
  # With virtio input already attached, omit the emulated PS/2 pair.
  if [ "$DESKTOP_RUN" -eq 1 ] && [ "$IMG_TARGET" != pc ]; then MACHINE="$MACHINE,i8042=off"; fi
  # shellcheck disable=SC2086
  set -- qemu-system-x86_64 -machine "$MACHINE" $SBFLAGS $ACCEL -m $MEM -smp $SMP $DISPLAYOPT -serial mon:stdio -no-reboot \
    $FW $DEVS
else
  # shellcheck disable=SC2086
  set -- qemu-system-x86_64 -machine q35 $ACCEL -m 2G -smp 2 -nographic -serial mon:stdio -no-reboot \
    -kernel "$KERNEL" -append "$CMDLINE" -netdev user,id=n0 -device virtio-net-pci,netdev=n0
fi
[ "$UNSIGNED" -eq 1 ] && [ "$LIMIT" -gt 240 ] && LIMIT=240

# 0 when every required line is in the log, in order; 1 otherwise.
judged_ok() {
  last=0
  OLDIFS=$IFS; IFS='|'
  for line in $REQUIRED; do
    n=$(grep -nF "$line" "$LOG" | head -1 | cut -d: -f1)
    if [ -z "$n" ] || [ "$n" -lt "$last" ]; then IFS=$OLDIFS; return 1; fi
    last=$n
  done
  IFS=$OLDIFS
}

# The first required line that is missing or out of order (for the verdict).
first_missing() {
  last=0
  OLDIFS=$IFS; IFS='|'
  for line in $REQUIRED; do
    n=$(grep -nF "$line" "$LOG" | head -1 | cut -d: -f1)
    if [ -z "$n" ]; then echo "missing: $line"; break; fi
    if [ "$n" -lt "$last" ]; then echo "out of order: $line"; break; fi
    last=$n
  done
  IFS=$OLDIFS
}

forbidden() { [ -n "$FORBID" ] && grep -qF "$FORBID" "$LOG"; }

# Step 121: QMP screendump (PPM), colour count, PPM -> PNG. python3 stdlib only.
write_shot_helper() {
  cat > "$1" <<'SHOT_EOF'
import json, socket, struct, sys, zlib

def qmp(sock_path, execute, arguments=None):
    s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    s.settimeout(30)
    s.connect(sock_path)
    f = s.makefile("rwb")
    def send(m):
        f.write((json.dumps(m) + "\n").encode())
        f.flush()
    def reply():
        while True:
            line = f.readline()
            if not line:
                sys.exit("qmp: connection closed")
            m = json.loads(line)
            if "event" not in m:
                return m
    json.loads(f.readline())  # greeting
    send({"execute": "qmp_capabilities"})
    reply()
    m = {"execute": execute}
    if arguments:
        m["arguments"] = arguments
    send(m)
    r = reply()
    s.close()
    return r

def shot(sock_path, out, head=None):
    args = {"filename": out}
    if head is not None:
        args["device"] = "display0"
        args["head"] = head
    r = qmp(sock_path, "screendump", args)
    if "error" in r:
        sys.exit("qmp: screendump failed: %s" % r["error"])

def read_ppm(path):
    data = open(path, "rb").read()
    tok, i = [], 0
    while len(tok) < 4:
        while data[i:i + 1].isspace():
            i += 1
        j = i
        while not data[j:j + 1].isspace():
            j += 1
        tok.append(data[i:j])
        i = j
    i += 1
    if tok[0] != b"P6" or int(tok[3]) != 255:
        sys.exit("not an 8-bit P6 ppm: %s" % path)
    w, h = int(tok[1]), int(tok[2])
    return w, h, data[i:i + w * h * 3]

def colours(px):
    return len({px[k:k + 3] for k in range(0, len(px), 3)})

def png(w, h, px, out):
    def chunk(t, d):
        return struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)
    raw = b"".join(b"\x00" + px[y * w * 3:(y + 1) * w * 3] for y in range(h))
    with open(out, "wb") as f:
        f.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0))
                + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b""))

if sys.argv[1] == "cmd":
    r = qmp(sys.argv[2], sys.argv[3], json.loads(sys.argv[4]) if len(sys.argv) > 4 else None)
    if "error" in r:
        sys.exit("qmp: %s failed: %s" % (sys.argv[3], r["error"]))
elif sys.argv[1] == "shot":
    shot(sys.argv[2], sys.argv[3], int(sys.argv[4]) if len(sys.argv) > 4 else None)
    w, h, px = read_ppm(sys.argv[3])
    print("%d %dx%d" % (colours(px), w, h))
elif sys.argv[1] == "png":
    w, h, px = read_ppm(sys.argv[2])
    png(w, h, px, sys.argv[3])
SHOT_EOF
}

# Step 121: after READY, wait for the Desktop's window and take the screendump.
TOPLEVEL_RE='new xdg_surface|xdg_toplevel|desktop: window shown'
D_COLOURS=0; D_SIZE=""; D_SEEN=""
NET_UP=no; TIME_SYNCED=no
# Wait up to $2 s for the fixed string $1 in the log; stop early on a panic or a dead QEMU.
wait_log() {
  W=0
  while [ "$W" -lt "$2" ]; do
    grep -qF "$1" "$LOG" && return 0
    grep -q 'Kernel panic' "$LOG" && return 1
    kill -0 "$QPID" 2>/dev/null || return 1
    sleep 1; W=$((W + 1))
  done
  grep -qF "$1" "$LOG"
}
net_phase() {
  if wait_log 'addr=10.0.2.15' "${NET_WAIT:-60}" && grep -E 'net: up iface=[^ ]+ addr=10\.0\.2\.15' "$LOG" >/dev/null; then
    NET_UP=yes; echo "boot: net: up with addr=10.0.2.15"
  else
    echo "boot: net: no 'net: up iface=... addr=10.0.2.15' line"
  fi
  if wait_log 'time: synced' "${TIME_WAIT:-60}"; then TIME_SYNCED=yes; echo "boot: time: synced"
  else echo "boot: time: not synced (reported; gates only with REQUIRE_TIME_SYNC=1)"; fi
}
desktop_phase() {
  net_phase
  HELPER="$OUT/d2-shot.py"; PPM="$OUT/d2-screendump.ppm"
  write_shot_helper "$HELPER"
  WAIT=${DESKTOP_WAIT:-180}; T2=0; SEEN=-1
  echo "boot: desktop: READY; waiting up to ${WAIT}s for the window (screendump every 5 s)"
  while [ "$T2" -le "$WAIT" ]; do
    kill -0 "$QPID" 2>/dev/null || { echo "boot: desktop: QEMU exited during the wait"; break; }
    if grep -q 'Kernel panic' "$LOG"; then break; fi
    if [ "$SEEN" -lt 0 ] && grep -qE "$TOPLEVEL_RE" "$LOG"; then
      SEEN=$T2; D_SEEN="${T2}s after READY"
      echo "boot: desktop: first xdg toplevel on the console ${D_SEEN}"
    fi
    if [ $((T2 % 5)) -eq 0 ]; then
      if SHOT=$(python3 "$HELPER" shot "$QMP_SOCK" "$PPM" 2>&1); then
        D_COLOURS=${SHOT%% *}; D_SIZE=${SHOT#* }
        echo "boot: desktop: screendump +${T2}s: $D_COLOURS colours, $D_SIZE"
        if [ "$D_COLOURS" -gt 128 ]; then break; fi
      else
        echo "boot: desktop: screendump failed at +${T2}s: $SHOT"
      fi
    fi
    # The page gets 30 s to paint after its first toplevel.
    if [ "$SEEN" -ge 0 ] && [ $((T2 - SEEN)) -ge 30 ]; then break; fi
    sleep 1; T2=$((T2 + 1))
  done
  # The final screendump (the last one above when QEMU is gone).
  if kill -0 "$QPID" 2>/dev/null && SHOT=$(python3 "$HELPER" shot "$QMP_SOCK" "$PPM" 2>&1); then
    D_COLOURS=${SHOT%% *}; D_SIZE=${SHOT#* }
    echo "boot: desktop: final screendump: $D_COLOURS colours, $D_SIZE"
  fi
  if [ -s "$PPM" ] && python3 "$HELPER" png "$PPM" "$OUT/d2-screendump.png"; then
    rm -f "$PPM"
  else
    echo "boot: desktop: no screendump"
  fi
}

# Step 141 gates. Each runs only while RESULT is ok and sets RESULT to the failure otherwise.
# Waits for a line in the serial log: wait_line TEXT SECONDS.
wait_line() {
  W=0
  while [ "$W" -lt "$2" ]; do
    grep -qF "$1" "$LOG" && return 0
    kill -0 "$QPID" 2>/dev/null || return 1
    grep -q 'Kernel panic' "$LOG" && return 1
    sleep 1; W=$((W + 1))
  done
  return 1
}

SUSPEND_GATE=skipped; HEAD1_COLOURS=0; HEAD1_SIZE=""; HW_GATE=skipped; POWER_GATE=skipped
suspend_gate() {
  echo "boot: hw: waiting for init's CI suspend (10 s after READY)"
  if ! wait_line 'power: suspending' 90; then
    SUSPEND_GATE="no power: suspending"; RESULT="no 'power: suspending' (is the image built with --ci?)"; return
  fi
  sleep 3
  W=0
  while [ "$W" -lt 90 ]; do
    grep -qF 'power: resumed' "$LOG" && break
    kill -0 "$QPID" 2>/dev/null || break
    # s2idle may not leave QEMU's "suspended" state, where system_wakeup reports an error: then a
    # key press is the wake event.
    if ! python3 "$HELPER" cmd "$QMP_SOCK" system_wakeup >/dev/null 2>&1; then
      python3 "$HELPER" cmd "$QMP_SOCK" send-key '{"keys":[{"type":"qcode","data":"shift"}]}' >/dev/null 2>&1 || true
    fi
    sleep 5; W=$((W + 5))
  done
  if grep -qF 'power: resumed' "$LOG"; then SUSPEND_GATE=ok; echo "boot: hw: power: resumed after a QMP wakeup"
  else SUSPEND_GATE="no power: resumed"; RESULT="no 'power: resumed' after system_wakeup"; fi
}

# The second head: a screendump of head 1, judged like head 0.
head1_shot() {
  P1="$OUT/d2-screendump-head1.ppm"
  if SHOT=$(python3 "$HELPER" shot "$QMP_SOCK" "$P1" 1 2>&1); then
    HEAD1_COLOURS=${SHOT%% *}; HEAD1_SIZE=${SHOT#* }
    echo "boot: hw: head 1 screendump: $HEAD1_COLOURS colours, $HEAD1_SIZE"
    python3 "$HELPER" png "$P1" "$OUT/d2-screendump-head1.png" && rm -f "$P1"
  else
    echo "boot: hw: head 1 screendump failed: $SHOT"
  fi
}

hw_lines_gate() {
  HW_GATE=ok
  for l in 'hw: audio cards=1' 'hw: drm outputs=2' 'hw: input keyboard=1 pointer=1' 'hw: tpm present=1'; do
    if grep -qF "$l" "$LOG"; then echo "boot: hw: $l: yes"
    else echo "boot: hw: $l: MISSING"; HW_GATE="missing: $l"; fi
  done
  [ "$HW_GATE" = ok ] || RESULT="$HW_GATE"
}

# Step 157: the boot shell's `open files` reaches the Desktop through allternit-api. The shell prints
# `shell: opening view=<id> in 90s` (CI image), a screendump is taken, then `shell-tool-call ok
# action=open view=<id>` follows, and a second screendump must differ from the first. `d2: shell open
# view=` is reported, not gated, until allternit-ai prints it (follow-up in the PR).
OPEN_GATE=skipped
open_gate() {
  if ! wait_line 'shell: opening view=' 900; then OPEN_GATE="no shell: opening line"; RESULT="no 'shell: opening view=' line (desktop mode of the shell)"; return; fi
  PRE="$OUT/d2-pre-open.ppm"; POST="$OUT/d2-post-open.ppm"
  python3 "$HELPER" shot "$QMP_SOCK" "$PRE" >/dev/null 2>&1 || { OPEN_GATE="no pre-open screendump"; RESULT="$OPEN_GATE"; return; }
  if ! wait_line 'shell-tool-call ok action=open view=' 180; then OPEN_GATE="no shell-tool-call ok action=open view="; RESULT="$OPEN_GATE"; return; fi
  sleep 8
  python3 "$HELPER" shot "$QMP_SOCK" "$POST" >/dev/null 2>&1 || { OPEN_GATE="no post-open screendump"; RESULT="$OPEN_GATE"; return; }
  python3 "$HELPER" png "$POST" "$OUT/d2-screendump-open.png" || true
  if [ "$(cksum < "$PRE")" = "$(cksum < "$POST")" ]; then OPEN_GATE="screendump unchanged after open"; RESULT="$OPEN_GATE"
  else OPEN_GATE=ok; echo "boot: shell: open changed the screen (d2-screendump-open.png)"; fi
  rm -f "$PRE" "$POST"
}

# Last: the ACPI power button over QMP; init's power key thread must see it.
power_key_gate() {
  if python3 "$HELPER" cmd "$QMP_SOCK" system_powerdown >/dev/null 2>&1 && wait_line 'init: power key' 60; then
    POWER_GATE=ok; echo "boot: hw: init: power key after system_powerdown"
  else
    POWER_GATE="no init: power key"; RESULT="no 'init: power key' after system_powerdown"
  fi
}

: > "$LOG"
"$@" < /dev/null > "$LOG" 2>&1 &
QPID=$!
T=0; RESULT=timeout
while [ "$T" -lt "$LIMIT" ]; do
  if grep -q 'Kernel panic' "$LOG"; then RESULT=panic; break; fi
  if forbidden; then RESULT=forbidden; break; fi
  if judged_ok; then RESULT=ok; break; fi
  kill -0 "$QPID" 2>/dev/null || { RESULT=exited; break; }
  sleep 1; T=$((T + 1))
done
if [ "$NET_PHASE" = 1 ] && [ "$RESULT" = ok ]; then
  # init is rebooting into b: QEMU (-no-reboot) must exit by itself, so the boot state is final.
  W=0; while kill -0 "$QPID" 2>/dev/null && [ "$W" -lt 90 ]; do sleep 1; W=$((W + 1)); done
  kill -0 "$QPID" 2>/dev/null && RESULT="guest did not reboot after the update"
fi
if [ -n "$INSTALL_PHASE" ]; then
  if [ "$RESULT" = ok ] && [ "$INSTALL_PHASE" = 1 ]; then
    # The installer service powers the guest off after `install: done`; QEMU (-no-reboot) exits.
    W=0; while kill -0 "$QPID" 2>/dev/null && [ "$W" -lt 120 ]; do sleep 1; W=$((W + 1)); done
    kill -0 "$QPID" 2>/dev/null && RESULT="guest did not power off after the install"
  fi
fi
# Step 161: the desktop exits 1 at once (allternit.test.crash=desktop); the heal loop must see three
# crashes, hold the desktop, start the recovery TUI on tty1 and the TUI must print gizzi-code's
# version. PID 1 prints the line `heal: desktop fallback tty1` itself; the version line is read from
# the VT by PID 1 in CI (`ci: tty1: <row>`, init ci_mirror_vt), in that order.
GIZZI_VERSION_RE='ci: tty1: .*[0-9]+\.[0-9]+\.[0-9]+'
crash_gate() {
  echo "boot: crash: waiting for 'heal: desktop fallback tty1'"
  if ! wait_line 'heal: desktop fallback tty1' 150; then
    RESULT="no 'heal: desktop fallback tty1' (desktop did not crash 3 times in 5 min, or heal did not act)"; return
  fi
  HN=$(grep -nF 'heal: desktop fallback tty1' "$LOG" | head -1 | cut -d: -f1)
  echo "boot: crash: fallback line at log line $HN; waiting for gizzi-code's version on tty1"
  W=0
  while [ "$W" -lt 90 ]; do
    VN=$(grep -nE "$GIZZI_VERSION_RE" "$LOG" | head -1 | cut -d: -f1)
    [ -z "$VN" ] || break
    kill -0 "$QPID" 2>/dev/null || break
    sleep 1; W=$((W + 1))
  done
  if [ -z "$VN" ]; then RESULT="no gizzi-code version line on tty1 after the fallback"; return; fi
  [ "$VN" -gt "$HN" ] || RESULT="gizzi version line (log line $VN) is before the fallback line ($HN)"
  grep -E "$GIZZI_VERSION_RE" "$LOG" | head -3
}
# Step 163: the probe's lines, in this order. The first two are the authority's own start lines.
ENFORCE_LINES='authority: mode enforce|authority: tokens on (ttl 300 s, max 900 s), receipts chain ok|enforce: money DENY receipt osr_|enforce: approval_required action=ci.enforce.write class=file_write receipt osr_|enforce: approval card waiting|enforce: ci account acct_|enforce: passcode ok, proof bound ci.enforce.write|enforce: token minted ost_|enforce: action ran ci.enforce.write (redeemed|enforce: replay DENY token_replayed receipt osr_|enforce: verify ok lines|enforce: done ok'
ENFORCE_GATE=skipped; CARD_SHOT=none; UI_TYPED=off
enforce_gate() {
  echo "boot: enforce: waiting for the probe's approval_required line"
  if ! wait_line 'enforce: approval card waiting' 240; then
    ENFORCE_GATE="no approval_required line"
    RESULT="enforce: no 'enforce: approval card waiting' (last: $(grep -E 'enforce(-probe)?:' "$LOG" | tail -1))"; return
  fi
  # Report only: the D2 screen while the approval is open. The released Desktop (os/desktop/DESKTOP)
  # predates the os_passcode card, so the gate is the probe; this is the picture for the record.
  CARD_SHOT=$(python3 "$QMP_DRIVE" "$QMP_SOCK" shot "$OUT/d2-approval-card.png" 2>&1) || CARD_SHOT="failed: $CARD_SHOT"
  rm -f "$OUT/d2-approval-card.ppm"
  echo "boot: enforce: approval card screendump: $CARD_SHOT (report only)"
  if [ "${ENFORCE_UI:-0}" = 1 ]; then
    UI_TYPED=$(python3 "$QMP_DRIVE" "$QMP_SOCK" type "$ENFORCE_PASSCODE" 2>&1 && python3 "$QMP_DRIVE" "$QMP_SOCK" key ret 2>&1 | tail -1) \
      || UI_TYPED="failed: $UI_TYPED"
    echo "boot: enforce: passcode typed into the card over QMP: $UI_TYPED (report only)"
  fi
  if ! wait_line 'enforce: done' 240; then
    ENFORCE_GATE="the probe did not finish"; RESULT="enforce: no 'enforce: done'"; return
  fi
  if grep -qF 'enforce: FAILED' "$LOG"; then
    ENFORCE_GATE=failed; RESULT="enforce: $(grep -F 'enforce: FAILED' "$LOG" | head -1)"; return
  fi
  last=0; OLDIFS=$IFS; IFS='|'
  for line in $ENFORCE_LINES; do
    n=$(grep -nF "$line" "$LOG" | head -1 | cut -d: -f1)
    if [ -z "$n" ] || [ "$n" -lt "$last" ]; then
      IFS=$OLDIFS; ENFORCE_GATE="missing or out of order: $line"; RESULT="enforce: $ENFORCE_GATE"; return
    fi
    last=$n
  done
  IFS=$OLDIFS
  ENFORCE_GATE=ok
  grep -E '^(authority: (mode|tokens|token\.|verify)|enforce: )' "$LOG"
}
if [ "$RESULT" = ok ] && [ "$ENFORCE_RUN" -eq 1 ]; then
  HELPER="$OUT/d2-shot.py"; write_shot_helper "$HELPER"
  # The --ci image suspends once 10 s after READY; wake it, then judge the probe.
  suspend_gate
  [ "$RESULT" != ok ] || enforce_gate
  rm -f "$HELPER"
  [ -z "${TPM_DIR:-}" ] || { [ ! -f "$TPM_DIR/swtpm.pid" ] || kill "$(cat "$TPM_DIR/swtpm.pid")" 2>/dev/null; }
elif [ "$RESULT" = ok ] && [ "$CRASH_RUN" -eq 1 ]; then
  crash_gate
  [ -z "${TPM_DIR:-}" ] || { [ ! -f "$TPM_DIR/swtpm.pid" ] || kill "$(cat "$TPM_DIR/swtpm.pid")" 2>/dev/null; }
elif [ "$RESULT" = ok ] && [ "$DESKTOP_RUN" -eq 1 ]; then
  HELPER="$OUT/d2-shot.py"; write_shot_helper "$HELPER"
  # Suspend first (the screens are taken after the resume), the power key last.
  [ "$IMG_TARGET" = pc ] || suspend_gate
  if [ "$IMG_TARGET" != pc ] && [ "$RESULT" = ok ]; then
    # Deliver real tablet activity to prompt a repaint on each resumed scanout.
    for x in 28000 1200; do
      python3 "$HELPER" cmd "$QMP_SOCK" input-send-event "{\"events\":[{\"type\":\"abs\",\"data\":{\"axis\":\"x\",\"value\":$x}},{\"type\":\"abs\",\"data\":{\"axis\":\"y\",\"value\":2400}}]}" || exit 1
      sleep 1
    done
  fi
  desktop_phase
  if [ "$IMG_TARGET" != pc ]; then
    [ "$RESULT" != ok ] || open_gate
    [ "$RESULT" != ok ] || head1_shot
    [ "$RESULT" != ok ] || hw_lines_gate
    [ "$RESULT" != ok ] || power_key_gate
  fi
  rm -f "$HELPER"

fi
kill "$QPID" 2>/dev/null; sleep 1; kill -9 "$QPID" 2>/dev/null; wait "$QPID" 2>/dev/null
cat "$LOG"
echo "boot: result=$RESULT after ${T}s"
# a final recheck: the process may have exited (powered off) right after printing
if [ "$RESULT" = exited ] && judged_ok; then RESULT=ok; fi
grep -q 'Kernel panic' "$LOG" && RESULT=panic
forbidden && RESULT="forbidden ($FORBID)"
[ "$RESULT" = ok ] || echo "boot: $(first_missing)"

if [ -n "$INSTALL_PHASE" ]; then
  echo "boot: install phase $INSTALL_PHASE verdict=$RESULT"
  [ -z "${GITHUB_STEP_SUMMARY:-}" ] || {
    echo "### os-image boot-install phase $INSTALL_PHASE (steps 143, 147)"; echo; echo "- result: $RESULT after ${T}s";
    grep -E 'secureboot:|install:|slot:|manifest:|verity:|state:|tpm:' "$LOG" | sed 's/^/- /'; } >> "$GITHUB_STEP_SUMMARY"
  [ "$RESULT" = ok ]
  exit
fi
if [ -n "$NET_PHASE" ]; then
  if [ "$RESULT" = ok ]; then
    AFTER=$(get_state "$DISK"); echo "boot: boot state after phase $NET_PHASE:"; echo "$AFTER"
    case "$NET_PHASE" in
      1) echo "$AFTER" | grep -q '^active=b' && echo "$AFTER" | grep -q '^confirmed=0' || RESULT="boot state not b active + unconfirmed" ;;
      *) echo "$AFTER" | grep -q '^active=b' && echo "$AFTER" | grep -q '^confirmed=1' || RESULT="boot state not b active + confirmed" ;;
    esac
  fi
  echo "boot: net-update phase $NET_PHASE verdict=$RESULT"
  [ -z "${GITHUB_STEP_SUMMARY:-}" ] || {
    echo "### os-image net update phase $NET_PHASE (step 149)"; echo; echo "- result: $RESULT after ${T}s";
    grep -E 'secureboot:|manifest:|slot:|verity:|update:|ci:' "$LOG" | sed 's/^/- /'; } >> "$GITHUB_STEP_SUMMARY"
  [ "$RESULT" = ok ]
  exit
fi
if [ -n "$CORRUPT" ] || [ "$BAD_UPDATE" -eq 1 ] || [ "$UNSIGNED" -eq 1 ]; then
  if [ "$BAD_UPDATE" -eq 1 ] && [ "$RESULT" = ok ]; then
    AFTER=$(get_state "$DISK")
    echo "boot: boot state after the run:"; echo "$AFTER"
    echo "$AFTER" | grep -q '^active=a' && echo "$AFTER" | grep -q '^confirmed=1' \
      || RESULT="boot state not back on a + confirmed"
  fi
  NAME=${CORRUPT:+corrupt slot $CORRUPT}
  [ "$UNSIGNED" -eq 1 ] && NAME="unsigned UKI refused"
  NAME=${NAME:-bad update}
  rm -f "$DISK"
  echo "boot: $NAME verdict=$RESULT"
  [ -z "${GITHUB_STEP_SUMMARY:-}" ] || {
    echo "### os-image $NAME (steps 30b, 31)"; echo; echo "- result: $RESULT after ${T}s";
    grep -E 'secureboot:|manifest:|slot:|verity:|state:|Access Denied' "$LOG" | sed 's/^/- /'; } >> "$GITHUB_STEP_SUMMARY"
  [ "$RESULT" = ok ]
  exit
fi
if [ "$ENFORCE_RUN" -eq 1 ]; then
  rm -f "$DISK"
  echo "boot: enforce verdict=$RESULT"
  [ -z "${GITHUB_STEP_SUMMARY:-}" ] || {
    echo "### os-image enforce in the image (step 163)"; echo; echo "- result: $RESULT after ${T}s to READY";
    echo "- gated path: in-guest probe (uid 903): $ENFORCE_GATE";
    echo "- approval card screendump (report only): $CARD_SHOT"; echo "- passcode typed into the card (report only, ENFORCE_UI=1): $UI_TYPED";
    grep -E '^(authority: (mode|tokens|token\.|verify)|enforce(-probe)?: )' "$LOG" | sed 's/^/- /'; } >> "$GITHUB_STEP_SUMMARY"
  [ "$RESULT" = ok ]
  exit
fi
if [ "$CRASH_RUN" -eq 1 ]; then
  rm -f "$DISK"
  echo "boot: crash-desktop verdict=$RESULT"
  [ -z "${GITHUB_STEP_SUMMARY:-}" ] || {
    echo "### os-image boot-desktop crash fallback (step 161)"; echo; echo "- result: $RESULT after ${T}s to READY";
    grep -E 'heal: |ci: tty1|ci: desktop|started |exited|failed to start' "$LOG" | head -40 | sed 's/^/- /'; } >> "$GITHUB_STEP_SUMMARY"
  [ "$RESULT" = ok ]
  exit
fi
if [ "$DESKTOP_RUN" -eq 1 ]; then
  # Step 121: colours are judged by the CI job; here only "a screendump exists".
  [ "$RESULT" != ok ] || [ -s "$OUT/d2-screendump.png" ] || RESULT="no screendump"
  [ "$RESULT" != ok ] || [ "$NET_UP" = yes ] || RESULT="no net: up addr=10.0.2.15"
  [ "$RESULT" != ok ] || [ "${REQUIRE_TIME_SYNC:-0}" != 1 ] || [ "$TIME_SYNCED" = yes ] || RESULT="no time: synced"
  [ "$RESULT" != ok ] || [ "$IMG_TARGET" = pc ] || [ -s "$OUT/d2-screendump-head1.png" ] || RESULT="no head 1 screendump"
  SHOWN=no; grep -qF 'desktop: window shown' "$LOG" && SHOWN=yes
  printf 'colours=%s\nsize=%s\ntoplevel=%s\nwindow_shown=%s\nresult=%s\nhead1_colours=%s\nhead1_size=%s\nnet_up=%s\nnet_time=%s\n' \
    "$D_COLOURS" "${D_SIZE:-none}" "${D_SEEN:-not seen}" "$SHOWN" "$RESULT" "$HEAD1_COLOURS" "${HEAD1_SIZE:-none}" "$NET_UP" "$TIME_SYNCED" > "$OUT/d2-screendump.txt"
  echo "boot: desktop: $(tr '\n' ' ' < "$OUT/d2-screendump.txt")"
  [ -z "${GITHUB_STEP_SUMMARY:-}" ] || {
    echo "### os-image boot-desktop (step 121)"; echo; echo "- result: $RESULT after ${T}s to READY";
    echo "- screendump: $D_COLOURS colours, ${D_SIZE:-none}"; echo "- head 1 screendump: $HEAD1_COLOURS colours, ${HEAD1_SIZE:-none}";
    echo "- suspend/wakeup (\`power: resumed\`): $SUSPEND_GATE"; echo "- hw lines (audio, drm outputs, input, tpm): $HW_GATE"; echo "- power key (\`init: power key\`): $POWER_GATE"; echo "- shell open (step 157): $OPEN_GATE; \`d2: shell open view=\` $(grep -cF 'd2: shell open view=' "$LOG") (reported)";
    echo "- battery, backlight, real Bluetooth, speakers: not checked (no PC)"; echo "- first xdg toplevel: ${D_SEEN:-not seen}";
    echo "- \`desktop: window shown\`: $SHOWN (reported, not gated until the step 124 Desktop build)";
    echo "- \`net: up ... addr=10.0.2.15\`: $NET_UP (gated); \`time: synced\`: $TIME_SYNCED (reported)";
    grep -E 'secureboot:|manifest:|slot:|verity:|state:|coldplug:|net:|time:|started |exited|failed to start|^hw: |^power: |^init: power' "$LOG" | sed 's/^/- /'; } >> "$GITHUB_STEP_SUMMARY"
fi
[ "$IMG_TARGET" != pc ] || rm -f "$DISK"
TPS=$(grep -o 'model tok/s=[0-9.]*' "$LOG" | tail -1)
echo "boot: ${TPS:-model tok/s=unknown}"
[ -z "${GITHUB_STEP_SUMMARY:-}" ] || {
  echo "### os-image boot (steps 29, 30a, 30b, 31${BUS:+, 32: pc/$BUS})"; echo; echo "- result: $RESULT after ${T}s"; echo "- ${TPS:-model tok/s=unknown}";
  grep -E 'secureboot:|partition |manifest:|slot:|verity:|state:|shell-tool-call' "$LOG" | sed 's/^/- /'; } >> "$GITHUB_STEP_SUMMARY"
[ "$RESULT" = ok ]
