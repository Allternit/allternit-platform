#!/bin/sh
# AllternitOS image builder (plan step 27). POSIX sh plus common tools.
#
#   mkimage.sh [--target vm|pc] [--out DIR] [--kernel-src DIR] [--skip-kernel] [--release] [--llama F --model F]
#              [--desktop --userland DIR --desktop-dir DIR]
#
# Steps: static musl build of os/ -> initramfs file list -> kernel (tinyconfig +
# image/kernel/x86_64-vm.config, initramfs embedded) -> two read-only system slot images
# (ext4 + dm-verity hash tree, steps 30a/30b: same tree, each with its own salt and root
# hash) -> UKI with ukify when present, both slots' verity params on its command line (else
# bzImage is booted directly) -> GPT raw disk (UKI path only):
#   p1 esp (UKI + A/B boot state /allternit/bootstate) | p2 system-a | p3 system-b
#   | p4 state (LUKS2, TEST ONLY key baked into the initramfs; step 30b; not with --release)
#
# Step 31 (provenance, Secure Boot, reproducibility):
#   - TEST keys are generated fresh in OUT/keys by os/provenance/provenance.sh keygen (Ed25519
#     update-signing key + Secure Boot PK/KEK/db). Private halves never leave OUT/keys and are
#     never committed or uploaded; OUT/provenance/ holds only public files.
#   - the UKI is signed with sbsign (db key); there is ONE UKI. The slots' dm-verity roots live
#     in per-slot signed manifests (OUT/provenance/manifest-{a,b}.json + .sig, installed on the
#     ESP in allternit/), verified by PID 1 and by allternit-update with the public key baked
#     into the initramfs and the slot.
#   - SOURCE_DATE_EPOCH comes from the git commit; fs UUIDs, hash seeds, verity salts and GPT
#     GUIDs derive from the commit, so the same commit + same key builds identical slot
#     images. The slot is built twice and compared (--skip-repro-check turns that off).
#   - the SBOM (SPDX 2.3 JSON) is OUT/provenance/sbom.spdx.json.
#
# Step 32 (--target vm|pc, default vm): vm is the virtio-only image above. pc uses
# image/kernel/x86_64-pc.config (the VM config plus NVMe/SATA/USB/NIC/Wi-Fi/KMS drivers, all
# built in, no modules) and carries the linux-firmware blobs listed in image/firmware/MANIFEST
# (pinned tag + sha256, fetched by image/firmware/fetch.sh): xz-compressed in /lib/firmware of
# the initramfs (built-in drivers probe before the slot is mounted) and of the system slot
# (later loads). Their licences go in /usr/share/licenses/linux-firmware and the SBOM. The
# kernel console is tty0 + ttyS0 (userland logs stay on the serial line); the ESP is sized to
# the UKI. The same UKI, A/B, dm-verity, LUKS2, manifest and Secure Boot path as vm.
#
# Step 121 (--desktop, UKI path only): both system slots also carry the pinned Debian userland
# (os/userland/resolve.sh OUTDIR: OUTDIR/tree + OUTDIR/packages.lock), the released Desktop
# tree and gizzi-code (os/desktop/fetch.sh OUTDIR: OUTDIR/desktop, OUTDIR/gizzi; gizzi goes to
# /opt/gizzi-code). /etc/allternit/init.toml in the slot is os/desktop/init.desktop.toml (pc:
# without --disable-gpu and WLR_RENDERER=pixman). mkimage writes /etc/passwd and /etc/group
# (no maintainer script ran in the userland): video 44, audio 29 (Debian static ids), input
# 105, seat 106, netdev 108, messagebus 107, services 900-903 (desktop = 903, in video/input/audio/seat).
# Every slot inode is root:root with its set-id bits restored (the trees are copied as root,
# handed to the build user for mke2fs -d, then fixed with debugfs). The slot is sized from the
# tree: du + 1/8 + 64 MiB, inodes = files + 1/4 + 1024. The state partition gets 3072 MiB more
# and /desktop (uid 903, 0700) for the Desktop's HOME. The SBOM gains the userland lock rows
# and the Desktop and gizzi-code pins. Without --desktop nothing here changes.
#
# Outputs in --out (default os/target/image):
#   bzImage  allternit-os.efi (UKI, if ukify)  allternit-os.img (GPT disk, if UKI)  boot.env
#   boot.env says MODE=uki or MODE=direct; qemu-boot.sh reads it. The UKI path needs
#   veritysetup and cryptsetup (cryptsetup-bin), mke2fs, and root or passwordless sudo
#   (cryptsetup open fills the LUKS2 state through dm-crypt); it never writes an
#   unverified slot or an unencrypted state partition.
#
#   --target T      vm (default) or pc
#   --out DIR       output directory
#   --kernel-src D  use an existing, already-extracted kernel source tree (skips download)
#   --llama FILE    static llama-server (os/model/build-llama.sh). With --model it is put in the image.
#   --model FILE    the GGUF named in os/model/MODEL (sha256 checked); goes on the state partition.
#   --skip-repro-check  do not build slot A twice to compare sha256
#   --release       step 146: do NOT bake the TEST ONLY state key into the initramfs; write
#                   /etc/allternit/release instead, so PID 1 never takes the TEST key path. The
#                   state then opens only with the TPM-sealed key or the recovery passphrase
#                   that allternit-install writes (the image's own state stays closed). Dev and
#                   CI images (no --release) keep the TEST key. Not with --skip-kernel.
#   --skip-kernel   do not run make; reuse OUT/bzImage from an earlier run. Valid only
#                   when the initramfs contents are unchanged (the initramfs is embedded).
#   --llama-vulkan F step 152 (--desktop only): dynamic Vulkan llama-server (os/model/build-llama-vulkan.sh),
#                   installed beside the CPU build with os/model/model-start.sh, which picks the backend
#   --pack-models D step 155 (--desktop only): D holds the pack's GGUFs named as in os/model/pack/base.toml
#                   (os/model/pack/ci-fetch.sh). They are checked and installed into /state/models/a
#                   with `allternit-pack install --no-admit` (only --pack-only roles, default
#                   router,embedder) and the registry is switched to slot a, so the model service
#                   runs the pack. CI images only: a release image never carries models.
#   --pack-only R   roles for --pack-models (comma list, default router,embedder)
#   --desktop       step 121: userland + Desktop + gizzi in both slots (needs the two below)
#   --userland DIR  os/userland/resolve.sh output (DIR/tree, DIR/packages.lock)
#   --desktop-dir D os/desktop/fetch.sh output (D/desktop, D/gizzi)
#   --ci            step 141: put allternit.ci=1 allternit.ci.suspend=1 on the UKI command line (init
#                   suspends once, 10 s after READY, so the QEMU gates can wake it). CI images only.
#   --ci-net-update URL  step 149: put allternit.ci=1 allternit.ci.netupdate=URL on the UKI command
#                   line (no suspend). Init runs `allternit-update --fetch ci --base URL` once after
#                   READY and reboots on success. CI images only; qemu-boot.sh --net-update.
#   --live          step 143: the live-medium image (needs --target pc). UKI command line gets
#                   allternit.live=1 allternit.state=tmpfs (a tmpfs at /state, no state partition is
#                   opened: nothing persists on the medium). The installer + a second UKI for the installed
#                   disk (allternit/install/BOOTX64.EFI on the ESP; same command line without the
#                   live switches) are on the medium; boot.env gets LIVE=1.
#   --ci-install    step 143/147, with --live: CI only. Live UKI gets allternit.ci=1
#                   allternit.install=auto and the service table runs `allternit-install auto`
#                   (powers off when it prints install: done); the installed-disk UKI gets
#                   allternit.ci=1 (short recovery waits). Never a user image.
#   --mkfs-ext4 F   a STATIC mke2fs (the installer needs mkfs.ext4); put in the slot as
#                   /usr/lib/allternit/mkfs.ext4 and linked at /usr/sbin/mkfs.ext4.
#   --version N     the manifest version as a monotonic integer (default os-<commit>, which
#                   `allternit-update --fetch` cannot compare; the net-update image needs N).
set -eu

SCRIPT_DIR=$(cd "$(dirname "$0")" && pwd)
OS_DIR=$(cd "$SCRIPT_DIR/../.." && pwd)
OUT="$OS_DIR/target/image"
KSRC=""
SKIP_KERNEL=0
RELEASE=0
REPRO_CHECK=1
LLAMA=""
LLAMA_VULKAN=""
MODEL=""
PACK_MODELS=""
PACK_ONLY="router,embedder"
DESKTOP=0
USERLAND=""
DESKTOP_DIR=""
CI_FLAGS=0
LIVE=0
CI_INSTALL=0
MKFS_EXT4=""
NETUPDATE_URL=""
VERSION_OPT=""
TARGET=x86_64-unknown-linux-musl
IMG_TARGET=vm
CMDLINE="console=ttyS0,115200 rdinit=/sbin/init panic=-1 loglevel=4"

die() { echo "mkimage: $*" >&2; exit 1; }
say() { echo "mkimage: $*"; }

while [ $# -gt 0 ]; do
  case "$1" in
    --out) [ $# -ge 2 ] || die "--out needs a value"; OUT=$2; shift 2 ;;
    --target) [ $# -ge 2 ] || die "--target needs vm or pc"; IMG_TARGET=$2; shift 2 ;;
    --kernel-src) [ $# -ge 2 ] || die "--kernel-src needs a value"; KSRC=$2; shift 2 ;;
    --llama) [ $# -ge 2 ] || die "--llama needs a value"; LLAMA=$2; shift 2 ;;
    --llama-vulkan) [ $# -ge 2 ] || die "--llama-vulkan needs a value"; LLAMA_VULKAN=$2; shift 2 ;;
    --model) [ $# -ge 2 ] || die "--model needs a value"; MODEL=$2; shift 2 ;;
    --pack-models) [ $# -ge 2 ] || die "--pack-models needs a value"; PACK_MODELS=$2; shift 2 ;;
    --pack-only) [ $# -ge 2 ] || die "--pack-only needs a value"; PACK_ONLY=$2; shift 2 ;;
    --skip-kernel) SKIP_KERNEL=1; shift ;;
    --release) RELEASE=1; shift ;;
    --skip-repro-check) REPRO_CHECK=0; shift ;;
    --desktop) DESKTOP=1; shift ;;
    --ci) CI_FLAGS=1; shift ;;
    --live) LIVE=1; shift ;;
    --ci-install) CI_INSTALL=1; shift ;;
    --mkfs-ext4) [ $# -ge 2 ] || die "--mkfs-ext4 needs a value"; MKFS_EXT4=$2; shift 2 ;;
    --ci-net-update) NETUPDATE_URL=${2:?--ci-net-update needs a URL}; shift 2 ;;
    --version) VERSION_OPT=${2:?--version needs an integer}; shift 2 ;;
    --userland) [ $# -ge 2 ] || die "--userland needs a value"; USERLAND=$2; shift 2 ;;
    --desktop-dir) [ $# -ge 2 ] || die "--desktop-dir needs a value"; DESKTOP_DIR=$2; shift 2 ;;
    -h|--help) sed -n '2,82p' "$0"; exit 0 ;;
    *) die "unknown flag: $1" ;;
  esac
done

case "$IMG_TARGET" in vm|pc) ;; *) die "--target takes vm or pc, got $IMG_TARGET" ;; esac
# --skip-kernel reuses a bzImage whose embedded initramfs may carry the TEST key.
[ -z "$PACK_MODELS" ] || { [ "$DESKTOP" -eq 1 ] && [ "$RELEASE" -eq 0 ] && [ -d "$PACK_MODELS" ]; } \
  || die "--pack-models DIR is for --desktop CI images (not --release) and DIR must exist"
[ "$RELEASE" = 0 ] || [ "$SKIP_KERNEL" = 0 ] || die "--release cannot reuse a kernel (--skip-kernel): its initramfs may hold the TEST key"
# pc: tty0 (screen) and ttyS0 (serial); the last console= is /dev/console, so PID 1 and the
# services log to the serial line when there is one, else to the screen.
[ "$IMG_TARGET" != pc ] || CMDLINE="console=tty0 console=ttyS0,115200 rdinit=/sbin/init panic=-1 loglevel=4"
[ "$CI_FLAGS" -eq 0 ] || CMDLINE="$CMDLINE allternit.ci=1 allternit.ci.suspend=1 mem_sleep_default=deep video=Virtual-2:1280x800e"
if [ -n "$NETUPDATE_URL" ]; then
  [ "$CI_FLAGS" -eq 0 ] || die "--ci and --ci-net-update are separate CI images; use one"
  case "$NETUPDATE_URL" in http://*) ;; *) die "--ci-net-update takes an http:// URL (the runner at 10.0.2.2)" ;; esac
  CMDLINE="$CMDLINE ip=10.0.2.15::10.0.2.2:255.255.255.0::eth0:off allternit.ci=1 allternit.ci.netupdate=$NETUPDATE_URL"
fi
# Step 143: the live medium. INST_CMDLINE is the command line of the UKI for the installed disk.
INST_CMDLINE="$CMDLINE"
[ "$CI_INSTALL" -eq 0 ] || [ "$LIVE" -eq 1 ] || die "--ci-install needs --live"
if [ "$LIVE" -eq 1 ]; then
  [ "$IMG_TARGET" = pc ] || die "--live needs --target pc (NVMe and USB drivers)"
  [ "$DESKTOP" -eq 0 ] || die "--live and --desktop are separate images"
  if [ "$CI_FLAGS" -ne 0 ] || [ -n "$NETUPDATE_URL" ]; then die "--live cannot be combined with --ci or --ci-net-update"; fi
  CMDLINE="$CMDLINE allternit.live=1 allternit.state=tmpfs"
  if [ "$CI_INSTALL" -eq 1 ]; then
    CMDLINE="$CMDLINE allternit.ci=1 allternit.install=auto"
    INST_CMDLINE="$INST_CMDLINE allternit.ci=1"
  fi
fi
[ -z "$MKFS_EXT4" ] || [ -x "$MKFS_EXT4" ] || die "no mke2fs at $MKFS_EXT4"
case "$VERSION_OPT" in *[!0-9]*) die "--version takes a non-negative integer" ;; esac
mkdir -p "$OUT"
OUT=$(cd "$OUT" && pwd)
[ -z "$KSRC" ] || KSRC=$(cd "$KSRC" && pwd)

# Step 121: ids the desktop image uses. init.desktop.toml names the same numbers; checked below.
DESKTOP_UID=903
GID_AUDIO=29; GID_VIDEO=44; GID_INPUT=105; GID_SEAT=106; ID_MESSAGEBUS=107; GID_NETDEV=108; ID_CHRONY=109
DESKTOP_TOML="$OS_DIR/desktop/init.desktop.toml"
if [ "$DESKTOP" -eq 1 ]; then
  if [ -z "$USERLAND" ] || ! [ -d "$USERLAND/tree" ] || ! [ -f "$USERLAND/packages.lock" ]; then
    die "--desktop needs --userland DIR (os/userland/resolve.sh output: DIR/tree, DIR/packages.lock)"
  fi
  if [ -z "$DESKTOP_DIR" ] || ! [ -d "$DESKTOP_DIR/desktop" ] || ! [ -d "$DESKTOP_DIR/gizzi" ]; then
    die "--desktop needs --desktop-dir DIR (os/desktop/fetch.sh output: DIR/desktop, DIR/gizzi)"
  fi
  USERLAND=$(cd "$USERLAND" && pwd); DESKTOP_DIR=$(cd "$DESKTOP_DIR" && pwd)
  # Pin files are KEY=VALUE, not sourced (INSTALL_DIR has a space).
  DESK_INSTALL=$(sed -n 's/^INSTALL_DIR=//p' "$OS_DIR/desktop/DESKTOP" | head -n1)
  DESK_BIN=$(sed -n 's/^BINARY=//p' "$OS_DIR/desktop/DESKTOP" | head -n1)
  GIZZI_BIN=$(sed -n 's/^BINARY=//p' "$OS_DIR/desktop/GIZZI" | head -n1)
  [ -x "$DESKTOP_DIR/desktop/$DESK_INSTALL/$DESK_BIN" ] || die "no Desktop binary at $DESKTOP_DIR/desktop/$DESK_INSTALL/$DESK_BIN"
  [ -x "$DESKTOP_DIR/gizzi/$GIZZI_BIN" ] || die "no gizzi-code binary at $DESKTOP_DIR/gizzi/$GIZZI_BIN"
  [ -f "$DESKTOP_TOML" ] || die "no $DESKTOP_TOML"
  # The service table and this script must agree on the binary, the uid and the groups.
  grep -qF "\"/$DESK_INSTALL/$DESK_BIN\"" "$DESKTOP_TOML" || die "init.desktop.toml does not start /$DESK_INSTALL/$DESK_BIN"
  if ! grep -qx "uid = 904" "$DESKTOP_TOML" || ! grep -qx 'groups = \["903"\]' "$DESKTOP_TOML"; then
    die "init.desktop.toml has no loops service (uid 904, groups 903)"
  fi
  if ! grep -qx 'name = "recovery-tui"' "$DESKTOP_TOML" || ! grep -qx 'manual = true' "$DESKTOP_TOML"; then
    die "init.desktop.toml has no manual recovery-tui service"
  fi
  grep -qx "uid = $DESKTOP_UID" "$DESKTOP_TOML" || die "init.desktop.toml has no uid = $DESKTOP_UID"
  grep -qxF "groups = [\"$GID_VIDEO\", \"$GID_INPUT\", \"$GID_AUDIO\", \"$GID_SEAT\"]" "$DESKTOP_TOML" \
    || die "init.desktop.toml groups are not video/input/audio/seat = $GID_VIDEO/$GID_INPUT/$GID_AUDIO/$GID_SEAT"
  # Step 128b: the net services and the files they run.
  for n in dbus dhcpcd iwd chrony time-console; do
    grep -qx "name = \"$n\"" "$DESKTOP_TOML" || die "init.desktop.toml has no service $n"
  done
  for f in dhcpcd.conf iwd.conf chrony.conf net-console time-console net-prep dbus-allternit.conf; do
    [ -f "$OS_DIR/net/$f" ] || die "no $OS_DIR/net/$f (step 128a, 128b)"
  done
fi
ROOT="$OUT/initramfs-root"
LIST="$OUT/initramfs.list"
KB="$OUT/kbuild"
JOBS=$(nproc 2>/dev/null || sysctl -n hw.ncpu 2>/dev/null || echo 2)

# --- 0. reproducibility inputs (step 31) -------------------------------------
COMMIT=$(git -C "$OS_DIR" rev-parse HEAD 2>/dev/null || echo unknown)
if [ -z "${SOURCE_DATE_EPOCH:-}" ]; then
  SOURCE_DATE_EPOCH=$(git -C "$OS_DIR" log -1 --format=%ct 2>/dev/null || echo 0)
fi
export SOURCE_DATE_EPOCH
# mke2fs timestamps, kernel build banner, rustc paths: no wall clock, no build path, no host.
export E2FSPROGS_FAKE_TIME="$SOURCE_DATE_EPOCH"
export KBUILD_BUILD_TIMESTAMP
KBUILD_BUILD_TIMESTAMP=$(date -u -d "@$SOURCE_DATE_EPOCH" 2>/dev/null || date -u -r "$SOURCE_DATE_EPOCH")
export KBUILD_BUILD_USER=allternit KBUILD_BUILD_HOST=allternit-build
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$OS_DIR=/build/os --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo"
# derive NAME HEXLEN: a stable hex id from the commit (UUIDs, hash seeds, verity salts).
derive() { printf 'allternit-os:%s:%s' "$COMMIT" "$1" | sha256sum | cut -c1-"$2"; }
uuid_for() { h=$(derive "$1" 32); echo "$(echo "$h" | cut -c1-8)-$(echo "$h" | cut -c9-12)-$(echo "$h" | cut -c13-16)-$(echo "$h" | cut -c17-20)-$(echo "$h" | cut -c21-32)"; }
say "SOURCE_DATE_EPOCH=$SOURCE_DATE_EPOCH commit=$COMMIT"
PROV_SH="$OS_DIR/provenance/provenance.sh"
KEYS="$OUT/keys"
PROV_OUT="$OUT/provenance"

# --- 1. static userland -----------------------------------------------------
# The repo's .cargo/config.toml sets target-dir, so ask cargo where output goes.
TARGET_DIR=$(cargo metadata --manifest-path "$OS_DIR/Cargo.toml" --no-deps --format-version 1 \
  | sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')
[ -n "$TARGET_DIR" ] || TARGET_DIR="$OS_DIR/target"
BIN="$TARGET_DIR/$TARGET/release"
say "building os/ for $TARGET (release)"
cargo build --manifest-path "$OS_DIR/Cargo.toml" --target "$TARGET" --release
[ -x "$BIN/init" ] || die "missing $BIN/init"
[ -x "$BIN/authority" ] || die "missing $BIN/authority"
[ -x "$BIN/shell" ] || die "missing $BIN/shell"
[ -x "$BIN/allternit-update" ] || die "missing $BIN/allternit-update"
[ -x "$BIN/hwcheck" ] || die "missing $BIN/hwcheck"
[ -x "$BIN/allternit-install" ] || die "missing $BIN/allternit-install"
[ "$DESKTOP" -eq 0 ] || [ -x "$BIN/allternit-loops" ] || die "missing $BIN/allternit-loops"
[ -z "$LLAMA_VULKAN" ] || [ "$DESKTOP" -eq 1 ] || die "--llama-vulkan is for --desktop only"
[ -z "$LLAMA_VULKAN" ] || [ -x "$LLAMA_VULKAN" ] || die "no llama-server-vulkan at $LLAMA_VULKAN"
if [ -n "$LLAMA" ]; then
  [ -x "$LLAMA" ] || die "no llama-server at $LLAMA"
  if command -v file >/dev/null 2>&1; then
    file "$LLAMA" | grep -qi 'statically linked' || die "llama-server is not static: $(file "$LLAMA")"
  fi
fi
if [ -n "$MODEL" ]; then
  [ -n "$LLAMA" ] || die "--model needs --llama"
  [ -f "$MODEL" ] || die "no model file at $MODEL"
  # shellcheck disable=SC1091
  . "$OS_DIR/model/MODEL"
  if command -v sha256sum >/dev/null 2>&1; then MSUM=$(sha256sum "$MODEL" | cut -d' ' -f1)
  else MSUM=$(shasum -a 256 "$MODEL" | cut -d' ' -f1); fi
  [ "$MSUM" = "$MODEL_SHA256" ] || die "model sha256 mismatch: got $MSUM want $MODEL_SHA256"
fi
if command -v file >/dev/null 2>&1; then
  file "$BIN/init" | grep -qi 'static' || die "init is not statically linked: $(file "$BIN/init")"
fi

# --- 2. initramfs layout ----------------------------------------------------
rm -rf "$ROOT"
mkdir -p "$ROOT/sbin" "$ROOT/usr/lib/allternit" "$ROOT/etc/allternit"
cp "$BIN/init" "$ROOT/sbin/init"
cp "$BIN/authority" "$ROOT/usr/lib/allternit/authority"
# init.toml = compiled-in default from config.rs with the authority path moved.
awk '/DEFAULT_CONFIG: &str = r#"/{f=1;next} f&&/^"#;/{exit} f' "$OS_DIR/init/src/config.rs" \
  | sed 's#/usr/bin/authority#/usr/lib/allternit/authority#' > "$ROOT/etc/allternit/init.toml"
grep -q '/usr/lib/allternit/authority' "$ROOT/etc/allternit/init.toml" || die "could not derive init.toml"
cp "$BIN/shell" "$ROOT/usr/lib/allternit/shell"
cp "$BIN/allternit-update" "$ROOT/usr/lib/allternit/allternit-update"
cp "$BIN/hwcheck" "$ROOT/usr/lib/allternit/hwcheck"
# Step 143: the installer is in every slot (PID 1's install verb runs it); mkfs.ext4 comes from
# --mkfs-ext4 (a static mke2fs). Both are slot files only: the initramfs list does not name them.
cp "$BIN/allternit-install" "$ROOT/usr/lib/allternit/allternit-install"
chmod 755 "$ROOT/usr/lib/allternit/allternit-install"
if [ -n "$MKFS_EXT4" ]; then
  if command -v file >/dev/null 2>&1; then
    file "$MKFS_EXT4" | grep -Eqi 'statically linked|static-pie linked' || die "mke2fs is not static: $(file "$MKFS_EXT4")"
  fi
  cp "$MKFS_EXT4" "$ROOT/usr/lib/allternit/mkfs.ext4"
  chmod 755 "$ROOT/usr/lib/allternit/mkfs.ext4"
fi
# CI install image: the service table also runs the installer once. In the installed disk's boots
# `auto` refuses (no allternit.install=auto on that command line), exits non-zero and stays down.
if [ "$CI_INSTALL" -eq 1 ]; then
  [ -n "$MKFS_EXT4" ] || die "--ci-install needs --mkfs-ext4 (the installer formats the state with it)"
  cat >> "$ROOT/etc/allternit/init.toml" <<'INSTALLER_TOML_EOF'

# Step 143 (CI only): install onto the one blank internal disk, then power off.
[[service]]
name = "installer"
path = "/usr/lib/allternit/allternit-install"
args = ["auto"]
uid = 0
gid = 0
env = ["PATH=/usr/lib/allternit"]
restart = "never"
after = ["authority"]
poweroff_on_clean_exit = true
INSTALLER_TOML_EOF
fi
# TEST ONLY: LUKS2 volume key of the state partition, baked into dev/CI initramfs images so
# PID 1 can open the state with dm-crypt. Anyone with the image has it. Step 31 checks the key
# against the LUKS2 digest in PID 1. Kept across runs so --skip-kernel (which reuses
# the bzImage with its embedded initramfs) still matches the state partition.
# Step 146: --release leaves it out of the initramfs (it still formats this image's state, which
# a release install replaces with a fresh key sealed to the TPM) and writes the release marker.
STATE_KEY="$OUT/TEST-ONLY-state.key"
if [ ! -s "$STATE_KEY" ] || [ "$(wc -c < "$STATE_KEY")" -ne 64 ]; then
  dd if=/dev/urandom of="$STATE_KEY" bs=64 count=1 2>/dev/null
fi
if [ "$RELEASE" = 1 ]; then
  echo "release" > "$ROOT/etc/allternit/release"
  say "release: no TEST ONLY state key in the initramfs"
else
  cp "$STATE_KEY" "$ROOT/etc/allternit/TEST-ONLY-state.key"
  chmod 400 "$ROOT/etc/allternit/TEST-ONLY-state.key"
fi
# Step 31: TEST signing keys (fresh per OUT, kept across runs so --skip-kernel still matches
# the bzImage's embedded initramfs). The public half goes into the initramfs (PID 1 checks the
# slot manifests with it; Secure Boot signs it into the UKI) and into the slot image.
if command -v openssl >/dev/null 2>&1 && command -v jq >/dev/null 2>&1; then
  if ! [ -s "$KEYS/update-sign.pem" ] || ! [ -s "$KEYS/db.key" ]; then
    sh "$PROV_SH" keygen "$KEYS"
  fi
  cp "$KEYS/public/update-pub.key" "$ROOT/etc/allternit/update-pub.key"
  chmod 444 "$ROOT/etc/allternit/update-pub.key"
else
  say "openssl or jq missing: no update public key in the image (the UKI path will stop)"
fi
[ -z "$LLAMA" ] || cp "$LLAMA" "$ROOT/usr/lib/allternit/llama-server"
chmod 755 "$ROOT/sbin/init" "$ROOT/usr/lib/allternit/authority" "$ROOT/usr/lib/allternit/shell" \
  "$ROOT/usr/lib/allternit/allternit-update" "$ROOT/usr/lib/allternit/hwcheck"

# Step 32: PC firmware. Pinned linux-firmware blobs, xz-compressed, in /lib/firmware of the
# initramfs: the built-in drivers (iwlwifi, mt7921e, amdgpu, i915, r8169) probe before PID 1
# mounts the slot, so a copy only in the slot would be missed. The slot gets the same tree.
FW="$OUT/firmware"
if [ "$IMG_TARGET" = pc ]; then
  sh "$OS_DIR/image/firmware/fetch.sh" "$FW" "$OUT/cache" || die "firmware fetch failed"
  mkdir -p "$ROOT/lib" "$ROOT/usr/share/licenses"
  cp -R "$FW/lib-firmware" "$ROOT/lib/firmware"
  cp -R "$FW/licenses" "$ROOT/usr/share/licenses/linux-firmware"
fi

# Stable mtimes: gen_init_cpio copies them into the archive.
find "$ROOT" -exec touch -h -d "@$SOURCE_DATE_EPOCH" {} + 2>/dev/null || true

# File list for the kernel's gen_init_cpio (fixed order, so the cpio is reproducible): no root needed for device nodes.
cat > "$LIST" <<LIST_EOF
dir /dev 755 0 0
nod /dev/console 600 0 0 c 5 1
nod /dev/null 666 0 0 c 1 3
dir /proc 555 0 0
dir /sys 555 0 0
dir /run 755 0 0
dir /sysroot 755 0 0
dir /state 755 0 0
dir /tmp 1777 0 0
dir /sbin 755 0 0
file /sbin/init $ROOT/sbin/init 755 0 0
dir /usr 755 0 0
dir /usr/bin 755 0 0
dir /usr/lib 755 0 0
dir /usr/lib/allternit 755 0 0
file /usr/lib/allternit/authority $ROOT/usr/lib/allternit/authority 755 0 0
file /usr/lib/allternit/shell $ROOT/usr/lib/allternit/shell 755 0 0
file /usr/lib/allternit/allternit-update $ROOT/usr/lib/allternit/allternit-update 755 0 0
file /usr/lib/allternit/hwcheck $ROOT/usr/lib/allternit/hwcheck 755 0 0
dir /etc 755 0 0
dir /etc/allternit 755 0 0
file /etc/allternit/init.toml $ROOT/etc/allternit/init.toml 644 0 0
LIST_EOF
if [ "$RELEASE" = 1 ]; then
  echo "file /etc/allternit/release $ROOT/etc/allternit/release 444 0 0" >> "$LIST"
  ! grep -q 'TEST-ONLY-state.key' "$LIST" || die "release initramfs list names the TEST key"
else
  echo "file /etc/allternit/TEST-ONLY-state.key $ROOT/etc/allternit/TEST-ONLY-state.key 400 0 0" >> "$LIST"
fi
[ ! -f "$ROOT/etc/allternit/update-pub.key" ] || \
  echo "file /etc/allternit/update-pub.key $ROOT/etc/allternit/update-pub.key 444 0 0" >> "$LIST"
if [ "$IMG_TARGET" = pc ]; then
  # dirs before their files (sorted, so parents come first), then the blobs and licences.
  {
    echo "dir /lib 755 0 0"
    echo "dir /usr/share 755 0 0"
    echo "dir /usr/share/licenses 755 0 0"
    for top in lib/firmware usr/share/licenses/linux-firmware; do
      ( cd "$ROOT" && find "$top" -type d | LC_ALL=C sort ) | while IFS= read -r d; do echo "dir /$d 755 0 0"; done
      ( cd "$ROOT" && find "$top" -type f | LC_ALL=C sort ) | while IFS= read -r f; do echo "file /$f $ROOT/$f 644 0 0"; done
    done
  } >> "$LIST"
fi
# llama-server goes in only when the image carries a model (step 29).
if [ -n "$LLAMA" ]; then
  chmod 755 "$ROOT/usr/lib/allternit/llama-server"
  echo "file /usr/lib/allternit/llama-server $ROOT/usr/lib/allternit/llama-server 755 0 0" >> "$LIST"
fi

# --- 3. kernel --------------------------------------------------------------
if [ "$SKIP_KERNEL" -eq 1 ]; then
  [ -f "$OUT/bzImage" ] || die "--skip-kernel but $OUT/bzImage does not exist"
  say "skipping kernel build, reusing $OUT/bzImage"
else
  # shellcheck disable=SC1091
  . "$OS_DIR/image/kernel/VERSION"
  if [ -z "$KSRC" ]; then
    DL="$OUT/cache"
    mkdir -p "$DL"
    TARBALL="$DL/linux-$KERNEL_VERSION.tar.xz"
    if [ ! -f "$TARBALL" ]; then
      say "downloading $KERNEL_URL"
      curl -fsSL -o "$TARBALL.part" "$KERNEL_URL"
      mv "$TARBALL.part" "$TARBALL"
    fi
    if command -v sha256sum >/dev/null 2>&1; then SUM=$(sha256sum "$TARBALL" | cut -d' ' -f1)
    else SUM=$(shasum -a 256 "$TARBALL" | cut -d' ' -f1); fi
    [ "$SUM" = "$KERNEL_SHA256" ] || { rm -f "$TARBALL"; die "kernel tarball sha256 mismatch: got $SUM want $KERNEL_SHA256"; }
    KSRC="$DL/linux-$KERNEL_VERSION"
    if [ ! -f "$KSRC/Makefile" ]; then
      say "extracting kernel source"
      tar -C "$DL" -xf "$TARBALL"
    fi
  fi
  [ -f "$KSRC/Makefile" ] || die "no kernel source at $KSRC"

  mkdir -p "$KB"
  FRAG="$OUT/kernel.frag"
  KCONF_SRC="$OS_DIR/image/kernel/x86_64-$IMG_TARGET.config"
  if [ "$IMG_TARGET" = pc ]; then
    # The PC config is the VM config plus drivers: no VM line may be dropped or changed,
    # except VT (the PC needs the console on).
    grep '^CONFIG_' "$OS_DIR/image/kernel/x86_64-vm.config" | grep -v '^CONFIG_VT=' | while IFS= read -r l; do
      grep -qxF "$l" "$KCONF_SRC" || { echo "mkimage: x86_64-pc.config lacks the VM line: $l" >&2; exit 1; }
    done || exit 1
  fi
  cp "$KCONF_SRC" "$FRAG"
  echo "CONFIG_INITRAMFS_SOURCE=\"$LIST\"" >> "$FRAG"
  say "configuring kernel (tinyconfig + x86_64-$IMG_TARGET.config)"
  make -C "$KSRC" O="$KB" ARCH=x86_64 tinyconfig >/dev/null
  "$KSRC/scripts/kconfig/merge_config.sh" -m -O "$KB" "$KB/.config" "$FRAG" >/dev/null
  make -C "$KSRC" O="$KB" ARCH=x86_64 olddefconfig >/dev/null
  # merge_config does not fail on options that lose a dependency: check the ones we need.
  for opt in VIRTIO_PCI VIRTIO_BLK VIRTIO_NET VIRTIO_CONSOLE SERIAL_8250_CONSOLE DEVTMPFS \
             TMPFS EXT4_FS NET_NS USER_NS UNIX EFI_STUB EFIVAR_FS BLK_DEV_INITRD ACPI BINFMT_ELF \
             MD BLK_DEV_DM DM_VERITY CRYPTO_SHA256 DM_CRYPT CRYPTO_AES CRYPTO_XTS \
             FAT_FS VFAT_FS NLS_CODEPAGE_437 NLS_ISO8859_1; do
    grep -q "^CONFIG_$opt=y" "$KB/.config" || die "CONFIG_$opt is not =y after merge (missing dependency?)"
  done
  if [ "$IMG_TARGET" = pc ]; then
    for opt in VT FRAMEBUFFER_CONSOLE DRM DRM_SIMPLEDRM DRM_I915 DRM_AMDGPU BLK_DEV_NVME ATA SATA_AHCI BLK_DEV_SD \
               USB USB_XHCI_PCI USB_EHCI_PCI USB_STORAGE USB_HID INPUT_EVDEV E1000E IGB R8169 \
               CFG80211 MAC80211 IWLWIFI IWLMVM MT7921E FW_LOADER_COMPRESS_XZ; do
      grep -q "^CONFIG_$opt=y" "$KB/.config" || die "CONFIG_$opt is not =y after merge (missing dependency?)"
    done
  fi
  grep -q '^CONFIG_MODULES=y' "$KB/.config" && die "modules must be off"
  say "building kernel with $JOBS jobs"
  make -C "$KSRC" O="$KB" ARCH=x86_64 -j"$JOBS" bzImage
  cp "$KB/arch/x86/boot/bzImage" "$OUT/bzImage"
fi

# --- 4. system slots (ext4 + dm-verity) + UKI + LUKS2 state + GPT disk -------
# Plan steps 30a/30b. A slot image is the userland as a read-only ext4 image with its
# dm-verity hash tree appended (veritysetup --no-superblock), so the tree starts at block
# <data blocks>. Slot B is built from the same tree as A but is its own ext4 image with its
# own salt, so each slot has its own root hash on the UKI command line. PID 1 picks the slot
# from the ESP boot state, opens it through dm-verity, reads it once (any bad block fails
# it and PID 1 falls back to the other slot), then switches root into it.
rm -f "$OUT/allternit-os.efi" "$OUT/allternit-os.img"
if command -v ukify >/dev/null 2>&1 && command -v sgdisk >/dev/null 2>&1 \
   && command -v mkfs.vfat >/dev/null 2>&1 && command -v mcopy >/dev/null 2>&1; then
  command -v mke2fs >/dev/null 2>&1 || die "mke2fs not found (e2fsprogs): needed for the system and state partitions"
  command -v veritysetup >/dev/null 2>&1 || die "veritysetup not found (cryptsetup-bin): the system slots must carry dm-verity"
  command -v cryptsetup >/dev/null 2>&1 || die "cryptsetup not found (cryptsetup-bin): the state partition is LUKS2"
  command -v sbsign >/dev/null 2>&1 || die "sbsign not found (sbsigntool): the UKI is signed for Secure Boot (step 31)"
  command -v jq >/dev/null 2>&1 || die "jq not found: the SBOM and manifests need it (step 31)"
  if ! [ -s "$KEYS/update-sign.pem" ] || ! [ -s "$KEYS/public/update-pub.key" ]; then
    die "no TEST signing keys in $KEYS (openssl missing?)"
  fi
  SUDO=""
  if [ "$(id -u)" -ne 0 ]; then
    sudo -n true 2>/dev/null || die "the LUKS2 state needs root or passwordless sudo (cryptsetup open)"
    SUDO="sudo -n"
  fi

  # 4a. the slot tree
  SEED="$OUT/system-seed"
  [ "$DESKTOP" -eq 0 ] || $SUDO rm -rf "$SEED"
  rm -rf "$SEED"
  SETID_LIST="$OUT/desktop-setid.tsv"
  if [ "$DESKTOP" -eq 1 ]; then
    # Step 121: userland, then Desktop, then gizzi-code. resolve.sh runs as root, so its tree is
    # root-owned and may hold files only root can read: copy as root, list the set-id files
    # (chown clears those bits), then hand the copy to the build user for mke2fs -d.
    # desktop_owner_fixups puts every inode back to root:root with these modes.
    say "desktop: copying userland ($USERLAND/tree), Desktop and gizzi-code into the slot tree"
    mkdir -p "$SEED"
    $SUDO cp -a "$USERLAND/tree/." "$SEED/"
    $SUDO cp -a "$DESKTOP_DIR/desktop/." "$SEED/"
    $SUDO mkdir -p "$SEED/opt/gizzi-code"
    $SUDO cp -a "$DESKTOP_DIR/gizzi/." "$SEED/opt/gizzi-code/"
    ( cd "$SEED" && $SUDO find . \( -type f -o -type d \) -perm /6000 -printf '%y\t%#m\t/%P\n' ) \
      | LC_ALL=C sort -t "$(printf '\t')" -k3 > "$SETID_LIST"
    $SUDO chown -R "$(id -u):$(id -g)" "$SEED"
    say "desktop: $(wc -l < "$SETID_LIST" | tr -d ' ') set-id files and dirs to restore"
    # merged /usr: the top-level links come from base-files, which may not be in the closure.
    for d in bin sbin lib; do
      if [ ! -e "$SEED/$d" ] && [ ! -L "$SEED/$d" ] && [ -d "$SEED/usr/$d" ]; then ln -s "usr/$d" "$SEED/$d"; fi
    done
    [ -f "$SEED/usr/lib/x86_64-linux-gnu/ld-linux-x86-64.so.2" ] || die "userland has no dynamic loader (libc6 missing?)"
    if [ ! -e "$SEED/usr/lib64/ld-linux-x86-64.so.2" ] && [ ! -L "$SEED/usr/lib64/ld-linux-x86-64.so.2" ]; then
      mkdir -p "$SEED/usr/lib64"
      ln -s ../lib/x86_64-linux-gnu/ld-linux-x86-64.so.2 "$SEED/usr/lib64/ld-linux-x86-64.so.2"
    fi
    [ -e "$SEED/lib64" ] || [ -L "$SEED/lib64" ] || ln -s usr/lib64 "$SEED/lib64"
    [ -e "$SEED/usr/bin/sh" ] || [ -L "$SEED/usr/bin/sh" ] || ln -s dash "$SEED/usr/bin/sh"
    for b in usr/bin/dash usr/bin/cage usr/bin/dbus-run-session usr/sbin/seatd usr/bin/dbus-daemon usr/bin/python3 \
             usr/sbin/dhcpcd usr/libexec/iwd usr/sbin/chronyd usr/bin/chronyc; do
      [ -x "$SEED/$b" ] || die "userland lacks /$b"
    done
    # The API and PID 1 independently require live mode and person approval.
    install -m 0755 "$BIN/allternit-install" "$SEED/usr/bin/allternit-install"
    ln -sf "/opt/gizzi-code/$GIZZI_BIN" "$SEED/usr/bin/$GIZZI_BIN"
    # Accounts: no maintainer script ran, so the ids are written here (see the header).
    mkdir -p "$SEED/etc" "$SEED/var/lib/dbus"
    cat > "$SEED/etc/passwd" <<PASSWD_EOF
root:x:0:0:root:/root:/usr/sbin/nologin
_chrony:x:$ID_CHRONY:$ID_CHRONY:chrony:/nonexistent:/usr/sbin/nologin
messagebus:x:$ID_MESSAGEBUS:$ID_MESSAGEBUS:system bus:/nonexistent:/usr/sbin/nologin
authority:x:900:900:allternit authority:/nonexistent:/usr/sbin/nologin
model:x:901:901:allternit model:/nonexistent:/usr/sbin/nologin
shell:x:902:902:allternit shell:/state/shell:/usr/sbin/nologin
desktop:x:$DESKTOP_UID:$DESKTOP_UID:allternit desktop:/state/desktop:/usr/sbin/nologin
loops:x:904:904:allternit loops:/nonexistent:/usr/sbin/nologin
nobody:x:65534:65534:nobody:/nonexistent:/usr/sbin/nologin
PASSWD_EOF
    cat > "$SEED/etc/group" <<GROUP_EOF
root:x:0:
audio:x:$GID_AUDIO:desktop
video:x:$GID_VIDEO:desktop
input:x:$GID_INPUT:desktop
seat:x:$GID_SEAT:desktop
netdev:x:$GID_NETDEV:desktop
messagebus:x:$ID_MESSAGEBUS:
_chrony:x:$ID_CHRONY:
authority:x:900:
model:x:901:
shell:x:902:
desktop:x:$DESKTOP_UID:loops
loops:x:904:
nogroup:x:65534:
GROUP_EOF
    printf 'passwd: files\ngroup: files\nshadow: files\nhosts: files dns\n' > "$SEED/etc/nsswitch.conf"
    printf '127.0.0.1\tlocalhost allternit-os\n::1\tlocalhost\n' > "$SEED/etc/hosts"
    # libell and other clients can use the legacy system bus socket path.
    if [ ! -e "$SEED/var/run" ] && [ ! -L "$SEED/var/run" ]; then ln -s ../run "$SEED/var/run"; fi
    # Per-device machine id (dbus, Chromium): net-prep creates /state/machine-id on the first boot
    # and copies it to /run/allternit/machine-id. The image only holds the links, so no two
    # devices share an id and the commit is not part of it.
    ln -sf /run/allternit/machine-id "$SEED/etc/machine-id"
    ln -sf /etc/machine-id "$SEED/var/lib/dbus/machine-id"
    # Step 128b: os/net configs (see os/net/README.md), the bus policy, the resolver link.
    [ -d "$OS_DIR/net" ] || die "no $OS_DIR/net"
    mkdir -p "$SEED/etc/iwd" "$SEED/etc/chrony" "$SEED/usr/lib/allternit" "$SEED/usr/share/dbus-1/system.d" "$SEED/var/lib"
    cp "$OS_DIR/net/dhcpcd.conf" "$SEED/etc/dhcpcd.conf"
    cp "$OS_DIR/net/iwd.conf" "$SEED/etc/iwd/main.conf"
    cp "$OS_DIR/net/chrony.conf" "$SEED/etc/chrony/chrony.conf"
    cp "$OS_DIR/net/dbus-allternit.conf" "$SEED/usr/share/dbus-1/system.d/allternit.conf"
    for f in net-console time-console net-prep; do
      cp "$OS_DIR/net/$f" "$SEED/usr/lib/allternit/$f"
      chmod 755 "$SEED/usr/lib/allternit/$f"
    done
    chmod 644 "$SEED/etc/dhcpcd.conf" "$SEED/etc/iwd/main.conf" "$SEED/etc/chrony/chrony.conf" "$SEED/usr/share/dbus-1/system.d/allternit.conf"
    rm -rf "$SEED/etc/resolv.conf"; ln -s /run/allternit/resolv.conf "$SEED/etc/resolv.conf"
    # dhcpcd keeps its leases and DUID under /var/lib/dhcpcd; the root is read-only, so use /run.
    rm -rf "$SEED/var/lib/dhcpcd"; ln -s /run/dhcpcd "$SEED/var/lib/dhcpcd"
    chmod 644 "$SEED/etc/passwd" "$SEED/etc/group" "$SEED/etc/nsswitch.conf" "$SEED/etc/hosts"
  fi
  # Mountpoints init moves its mounts onto (/proc /sys /dev /run) or mounts (/state /tmp).
  mkdir -p "$SEED/proc" "$SEED/sys" "$SEED/dev" "$SEED/run" "$SEED/state" "$SEED/tmp" \
           "$SEED/usr/bin" "$SEED/usr/lib/allternit" "$SEED/etc/allternit"
  cp -p "$ROOT/usr/lib/allternit/"* "$SEED/usr/lib/allternit/"
  if [ "$DESKTOP" -eq 1 ]; then
    # Step 152: the model service runs model-start, which prefers the Vulkan build when a device exists.
    cp "$OS_DIR/model/model-start.sh" "$SEED/usr/lib/allternit/model-start"
    chmod 755 "$SEED/usr/lib/allternit/model-start"
    # Step 161: the heal/improve/learn loops (uid 904) and the fixed eval suite `improve` reads
    # (the binary also embeds it; the file is for --suite and for people).
    cp "$BIN/allternit-loops" "$SEED/usr/lib/allternit/allternit-loops"
    # Step 155: the pack manager and the pack manifest, signed with the update-signing key (the TEST
    # key on CI images; --release signs with the release key in OUT/keys, same as the slot manifests).
    # Raw Ed25519 over the file's bytes, base.toml.sig beside it, checked against update-pub.key.
    [ -x "$BIN/allternit-pack" ] || die "missing $BIN/allternit-pack"
    cp "$BIN/allternit-pack" "$SEED/usr/lib/allternit/allternit-pack"
    chmod 755 "$SEED/usr/lib/allternit/allternit-pack"
    mkdir -p "$SEED/etc/allternit/pack"
    cp "$OS_DIR/model/pack/base.toml" "$SEED/etc/allternit/pack/base.toml"
    openssl pkeyutl -sign -inkey "$KEYS/update-sign.pem" -rawin -in "$OS_DIR/model/pack/base.toml" \
      -out "$SEED/etc/allternit/pack/base.toml.sig" || die "could not sign base.toml"
    chmod 644 "$SEED/etc/allternit/pack/base.toml" "$SEED/etc/allternit/pack/base.toml.sig"
    mkdir -p "$SEED/usr/lib/allternit/evals"
    cp "$OS_DIR/model/pack/evals/base.jsonl" "$SEED/usr/lib/allternit/evals/base.jsonl"
    chmod 755 "$SEED/usr/lib/allternit/allternit-loops" "$SEED/usr/lib/allternit/evals"
    chmod 644 "$SEED/usr/lib/allternit/evals/base.jsonl"
    if [ -n "$LLAMA_VULKAN" ]; then
      cp "$LLAMA_VULKAN" "$SEED/usr/lib/allternit/llama-server-vulkan"
      chmod 755 "$SEED/usr/lib/allternit/llama-server-vulkan"
    fi
  fi
  if [ "$DESKTOP" -eq 1 ]; then
    # The desktop service table. It is written for the vm target (virtio-gpu 2D has no render
    # node); real GPUs take wlroots' GLES2 renderer and Electron's GPU process.
    if [ "$IMG_TARGET" = pc ]; then
      sed -e 's/, "--disable-gpu"//' -e 's/"WLR_RENDERER=pixman", //' "$DESKTOP_TOML" > "$SEED/etc/allternit/init.toml"
      ! grep -v '^#' "$SEED/etc/allternit/init.toml" | grep -qE 'disable-gpu|WLR_RENDERER' || die "could not drop the vm-only flags for pc"
    else
      cp "$DESKTOP_TOML" "$SEED/etc/allternit/init.toml"
    fi
    chmod 644 "$SEED/etc/allternit/init.toml"
  else
    cp -p "$ROOT/etc/allternit/init.toml" "$SEED/etc/allternit/init.toml"
  fi
  cp "$KEYS/public/update-pub.key" "$SEED/etc/allternit/update-pub.key"
  chmod 444 "$SEED/etc/allternit/update-pub.key"
  # Step 143: where control.rs (/usr/bin) and the installer's mkfs search (/usr/sbin) look.
  [ -e "$SEED/usr/bin/allternit-install" ] || ln -s ../lib/allternit/allternit-install "$SEED/usr/bin/allternit-install"
  if [ -n "$MKFS_EXT4" ]; then
    mkdir -p "$SEED/usr/sbin"
    [ -e "$SEED/usr/sbin/mkfs.ext4" ] || [ -L "$SEED/usr/sbin/mkfs.ext4" ] || ln -s ../lib/allternit/mkfs.ext4 "$SEED/usr/sbin/mkfs.ext4"
  fi
  if [ "$IMG_TARGET" = pc ]; then
    mkdir -p "$SEED/lib" "$SEED/usr/share/licenses"
    cp -R "$FW/lib-firmware" "$SEED/lib/firmware"
    cp -R "$FW/licenses" "$SEED/usr/share/licenses/linux-firmware"
    if [ "$DESKTOP" -eq 1 ]; then
      # Only the firmware trees: the userland's own modes stay as packaged.
      find "$SEED/lib/firmware/" "$SEED/usr/share/licenses/linux-firmware" -type d -exec chmod 755 {} +
      find "$SEED/lib/firmware/" "$SEED/usr/share/licenses/linux-firmware" -type f -exec chmod 644 {} +
    else
      find "$SEED/lib" "$SEED/usr/share" -type d -exec chmod 755 {} +
      find "$SEED/lib" "$SEED/usr/share" -type f -exec chmod 644 {} +
    fi
  fi
  # Same mtimes everywhere (mke2fs -d copies them), so the image does not depend on the clock.
  find "$SEED" -exec touch -h -d "@$SOURCE_DATE_EPOCH" {} + 2>/dev/null || true
  chmod 755 "$SEED" "$SEED/usr" "$SEED/usr/bin" "$SEED/usr/lib" "$SEED/usr/lib/allternit" "$SEED/etc" "$SEED/etc/allternit"
  chmod 1777 "$SEED/tmp"
  SEED_MB=$(du -sm "$SEED" | cut -f1)
  DATA_MB=$((SEED_MB + SEED_MB / 10 + 8))
  MKE2FS_EXTRA=""
  if [ "$DESKTOP" -eq 1 ]; then
    # Step 121: sized from the tree. du counts used blocks; + 1/8 + 64 MiB covers ext4
    # metadata (inode tables for the -N below, directories, bitmaps). -N: the default inode
    # ratio is too low for a tree of many small files (icons, locales, fonts).
    SEED_FILES=$(find "$SEED" | wc -l | tr -d ' ')
    DATA_MB=$((SEED_MB + SEED_MB / 8 + 64))
    MKE2FS_EXTRA="-N $((SEED_FILES + SEED_FILES / 4 + 1024))"
    say "desktop: slot tree $SEED_MB MiB, $SEED_FILES entries -> $DATA_MB MiB data per slot"
  fi

  # 4b. one slot image per slot: build_slot a|b writes $OUT/system-<x>.img and sets
  # VERITY_<x> (<root>:<salt>:<data blocks>), ROOT_<x> and SLOT_MB_<x>.
  normalize_inode_times() {
    _img=$1; _cmds="$OUT/debugfs-times.txt"; : > "$_cmds"
    ( cd "$SEED" && find . -mindepth 0 | LC_ALL=C sort ) | while IFS= read -r _p; do
      _p=${_p#.}; [ -n "$_p" ] || _p=/
      for _f in atime ctime mtime crtime; do
        printf 'set_inode_field "%s" %s @%s\n' "$_p" "$_f" "$SOURCE_DATE_EPOCH" >> "$_cmds"
        printf 'set_inode_field "%s" %s_extra 0\n' "$_p" "$_f" >> "$_cmds"
      done
    done
    for _f in mtime wtime lastcheck mkfs_time; do
      printf 'set_super_value %s @%s\n' "$_f" "$SOURCE_DATE_EPOCH" >> "$_cmds"
    done
    debugfs -w -f "$_cmds" "$_img" >/dev/null 2>"$OUT/debugfs-times.err" \
      || { cat "$OUT/debugfs-times.err" >&2; die "debugfs could not pin inode times on $_img"; }
    rm -f "$_cmds" "$OUT/debugfs-times.err"
  }

  # Step 121: every inode root:root, then the set-id modes listed before the chown.
  desktop_owner_fixups() {
    _img=$1; _cmds="$OUT/debugfs-owners.txt"; : > "$_cmds"
    ( cd "$SEED" && find . -mindepth 0 | LC_ALL=C sort ) | while IFS= read -r _p; do
      _p=${_p#.}; [ -n "$_p" ] || _p=/
      printf 'set_inode_field "%s" uid 0\nset_inode_field "%s" gid 0\n' "$_p" "$_p" >> "$_cmds"
    done
    while IFS="$(printf '\t')" read -r _t _m _p; do
      [ -n "$_p" ] || continue
      case "$_t" in f) _type=32768 ;; d) _type=16384 ;; *) continue ;; esac
      # _m is octal with a leading 0 (find %#m); full mode = type bits + permission bits.
      printf 'set_inode_field "%s" mode 0%o\n' "$_p" "$((_type + _m))" >> "$_cmds"
    done < "$SETID_LIST"
    debugfs -w -f "$_cmds" "$_img" >/dev/null 2>"$OUT/debugfs-owners.err" \
      || { cat "$OUT/debugfs-owners.err" >&2; die "debugfs could not set owners on $_img"; }
    if grep -qi 'not found\|error' "$OUT/debugfs-owners.err"; then
      head -20 "$OUT/debugfs-owners.err" >&2; die "debugfs reported errors while setting owners on $_img"
    fi
    rm -f "$_cmds" "$OUT/debugfs-owners.err"
  }

  build_slot() {
    n=$1
    data="$OUT/system-$n-data.img"; hash="$OUT/system-$n-hash.img"; img="$OUT/system-$n.img"
    rm -f "$data" "$hash" "$img"
    truncate -s "${DATA_MB}M" "$data"
    # No journal: the slot is never written. Contents keep the build user's uid; files are
    # 755/644 and the device is read-only, so the services (uid 900-902) can run them.
    # Fixed UUID + directory hash seed derived from the commit, E2FSPROGS_FAKE_TIME for the
    # superblock times: the same tree gives the same bytes.
    # shellcheck disable=SC2086  # MKE2FS_EXTRA is empty or "-N <count>"
    mke2fs -q -t ext4 -b 4096 -O ^has_journal -L "system-$n" -U "$(uuid_for "slot-$n-uuid")" \
      -E "root_owner=0:0,hash_seed=$(uuid_for "slot-$n-hashseed")" $MKE2FS_EXTRA -d "$SEED" "$data"
    # mke2fs -d (e2fsprogs 1.47.0) copies atime and ctime from the source tree. ctime is the
    # wall clock of the last touch, and the first mke2fs read updates atime (relatime), so a
    # second build differs. Pin every inode's times to SOURCE_DATE_EPOCH after the copy.
    normalize_inode_times "$data"
    [ "$DESKTOP" -eq 0 ] || desktop_owner_fixups "$data"
    blocks=$(( $(wc -c < "$data") / 4096 ))
    # Hash tree: about blocks/127 blocks; give the file room so veritysetup never has to
    # grow it. Slack past the tree is ignored (the kernel table names the exact layout).
    truncate -s $(( (blocks / 127 + 16) * 4096 )) "$hash"
    salt=$(derive "slot-$n-verity-salt" 64)
    say "dm-verity: slot $n, formatting the hash tree ($blocks data blocks)"
    veritysetup format --no-superblock --hash=sha256 --data-block-size=4096 --hash-block-size=4096 \
      --data-blocks="$blocks" --salt="$salt" "$data" "$hash" > "$OUT/verity-$n.txt"
    root=$(sed -n 's/^Root hash:[[:space:]]*//p' "$OUT/verity-$n.txt" | tr -d ' \r')
    [ ${#root} -eq 64 ] || die "veritysetup printed no sha256 root hash: $(cat "$OUT/verity-$n.txt")"
    veritysetup verify --no-superblock --hash=sha256 --data-block-size=4096 --hash-block-size=4096 \
      --data-blocks="$blocks" --salt="$salt" "$data" "$hash" "$root" \
      || die "veritysetup verify failed on the fresh slot $n image"
    hash_mb=$(( ($(wc -c < "$hash") + 1048575) / 1048576 ))
    cat "$data" "$hash" > "$img"
    rm -f "$data" "$hash" "$OUT/verity-$n.txt"
    isha=$(sha256sum "$img" | cut -d' ' -f1); ibytes=$(wc -c < "$img" | tr -d ' ')
    case "$n" in
      a) VERITY_a="$root:$salt:$blocks"; ROOT_a=$root; SLOT_MB_a=$((DATA_MB + hash_mb)); SHA_a=$isha; BYTES_a=$ibytes ;;
      b) VERITY_b="$root:$salt:$blocks"; ROOT_b=$root; SLOT_MB_b=$((DATA_MB + hash_mb)); SHA_b=$isha; BYTES_b=$ibytes ;;
      *) die "unexpected image slot $n" ;;
    esac
    say "dm-verity: slot $n root hash $root"
  }
  build_slot a
  build_slot b
  mkdir -p "$PROV_OUT"
  if [ "$REPRO_CHECK" -eq 1 ]; then
    # Reproducibility check: build slot A a second time from the same tree and compare.
    FIRST_SHA=$SHA_a
    build_slot a
    if [ "$SHA_a" = "$FIRST_SHA" ]; then
      say "reproducible: slot a built twice, identical sha256 $SHA_a"
      printf 'reproducible=yes\nslot_a_sha256=%s\nsource_date_epoch=%s\ncommit=%s\n' "$SHA_a" "$SOURCE_DATE_EPOCH" "$COMMIT" > "$PROV_OUT/reproducibility.txt"
    else
      printf 'reproducible=NO\nfirst=%s\nsecond=%s\n' "$FIRST_SHA" "$SHA_a" > "$PROV_OUT/reproducibility.txt"
      # Not a boot gate: report it and keep building so the Secure Boot and manifest checks
      # still run. REPRO_STRICT=1 makes it fatal again.
      if [ "${REPRO_STRICT:-0}" = 1 ]; then
        die "slot a is NOT reproducible: $FIRST_SHA vs $SHA_a (see $PROV_OUT/reproducibility.txt)"
      fi
      say "WARNING: slot a is NOT reproducible: $FIRST_SHA vs $SHA_a (see $PROV_OUT/reproducibility.txt)"
    fi
  fi
  rm -rf "$SEED"
  [ "$ROOT_a" != "$ROOT_b" ] || die "slots a and b got the same root hash (salt not applied?)"
  SLOT_MB=$SLOT_MB_a
  [ "$SLOT_MB_b" -le "$SLOT_MB" ] || SLOT_MB=$SLOT_MB_b

  # 4c. ONE UKI, Secure Boot signed. The slots' verity parameters are in the per-slot signed
  # manifests (below), not on the command line, so a new slot image needs no new UKI.
  # allternit.slot=a is only the default when the ESP has no boot state.
  UKI_CMDLINE="$CMDLINE allternit.slot=a"
  say "making UKI with ukify"
  ukify build --linux "$OUT/bzImage" --cmdline "$UKI_CMDLINE" --output "$OUT/allternit-os-unsigned.efi"
  # TEST db key: OVMF enrolled with the matching cert (qemu-boot.sh) accepts only this file.
  sbsign --key "$KEYS/db.key" --cert "$KEYS/public/db.crt" --output "$OUT/allternit-os.efi" "$OUT/allternit-os-unsigned.efi" \
    || die "sbsign failed"
  # Step 161 (CI only): a second signed UKI whose command line adds allternit.test.crash=desktop
  # (and drops the one-shot suspend), for qemu-boot.sh --crash-desktop to put on a copy of the
  # disk. Only --ci images get it; --release never does, and init ignores the switch on a release
  # image anyway.
  rm -f "$OUT/allternit-os-crash.efi" "$OUT/allternit-os-crash-unsigned.efi"
  if [ "$DESKTOP" -eq 1 ] && [ "$CI_FLAGS" -ne 0 ] && [ "$RELEASE" = 0 ]; then
    CRASH_CMDLINE="$(printf '%s' "$UKI_CMDLINE" | sed 's/ allternit\.ci\.suspend=1//') allternit.test.crash=desktop"
    ukify build --linux "$OUT/bzImage" --cmdline "$CRASH_CMDLINE" --output "$OUT/allternit-os-crash-unsigned.efi"
    sbsign --key "$KEYS/db.key" --cert "$KEYS/public/db.crt" --output "$OUT/allternit-os-crash.efi" "$OUT/allternit-os-crash-unsigned.efi" \
      || die "sbsign failed (crash UKI)"
    rm -f "$OUT/allternit-os-crash-unsigned.efi"
  fi
  if [ "$LIVE" -eq 1 ]; then
    # Step 143: the UKI the installer puts on the installed disk (no live switches). Same slot
    # manifests, so it needs no new verity data. The unsigned copy stays for qemu-boot.sh --install
    # (step 147 re-signs it with a second db key).
    ukify build --linux "$OUT/bzImage" --cmdline "$INST_CMDLINE allternit.slot=a" --output "$OUT/allternit-os-install-unsigned.efi"
    sbsign --key "$KEYS/db.key" --cert "$KEYS/public/db.crt" --output "$OUT/allternit-os-install.efi" "$OUT/allternit-os-install-unsigned.efi" \
      || die "sbsign failed (installed-disk UKI)"
  fi

  # 4c2. provenance: SBOM + one signed manifest per slot (image sha256, verity root, UKI and
  # SBOM sha256, version). Public files only go in OUT/provenance (that folder is uploaded).
  VERSION_ID="os-$(printf '%s' "$COMMIT" | cut -c1-12)"
  [ -z "$VERSION_OPT" ] || VERSION_ID=$VERSION_OPT
  FW_ARG=""; [ "$IMG_TARGET" != pc ] || FW_ARG="$FW"
  if [ "$DESKTOP" -eq 1 ]; then
    # Step 121: plus one row per userland lock line and the Desktop + gizzi-code pins.

    sh "$PROV_SH" sbom "$PROV_OUT/sbom.spdx.json" --os-dir "$OS_DIR" --bin-dir "$BIN" \
      --target "$IMG_TARGET" ${KB:+--kconfig "$KB/.config"} ${LLAMA:+--llama "$LLAMA"} ${MODEL:+--model "$MODEL"} \
      ${FW_ARG:+--firmware "$FW_ARG"} --userland-lock "$USERLAND/packages.lock" \
      --desktop-pin "$OS_DIR/desktop/DESKTOP" --gizzi-pin "$OS_DIR/desktop/GIZZI"
  else
    sh "$PROV_SH" sbom "$PROV_OUT/sbom.spdx.json" --os-dir "$OS_DIR" --bin-dir "$BIN" \
      --target "$IMG_TARGET" ${KB:+--kconfig "$KB/.config"} ${LLAMA:+--llama "$LLAMA"} ${MODEL:+--model "$MODEL"} \
      ${FW_ARG:+--firmware "$FW_ARG"}
  fi
  sh "$PROV_SH" manifest "$PROV_OUT" "$KEYS/update-sign.pem" "$VERSION_ID" "$OUT/allternit-os.efi" \
    "$PROV_OUT/sbom.spdx.json" "$VERITY_a" "$SHA_a" "$BYTES_a" "$VERITY_b" "$SHA_b" "$BYTES_b"
  cp "$KEYS/public/"* "$PROV_OUT/"
  for n in a b; do
    sh "$PROV_SH" verify "$KEYS/public/update-pub.pem" "$PROV_OUT/manifest-$n.json" "$PROV_OUT/manifest-$n.sig"
  done

  # 4d. GPT disk. The GGUF lives on the state partition (plan step 29), so the disk grows with
  # the model. The state partition is LUKS2: a 16 MiB header, then the encrypted ext4.
  ESP_MB=64; LUKS_MB=16; STATE_DATA_MB=64
  # pc: the UKI carries the firmware, so the ESP is its size plus room for A/B state and a
  # second UKI during an update.
  [ "$IMG_TARGET" != pc ] || ESP_MB=$(( $(wc -c < "$OUT/allternit-os.efi") * 2 / 1048576 + 64 ))
  # Live media also carries the staged installed UKI. Atomic replacement needs a third copy.
  if [ "$LIVE" -eq 1 ]; then
    ESP_MB=$((ESP_MB + $(wc -c < "$OUT/allternit-os-install.efi") / 1048576 + 1))
  fi
  if [ -n "$MODEL" ]; then
    MODEL_MB=$(( ($(wc -c < "$MODEL") / 1048576) + 1 ))
    STATE_DATA_MB=$((MODEL_MB + 128))
  fi
  # Step 121: the Desktop's HOME (Electron profile, caches, allternit-api data) is on the state.
  [ "$DESKTOP" -eq 0 ] || STATE_DATA_MB=$((STATE_DATA_MB + 3072))
  # Step 155: the pack subset (about 2.45 GB for router + router.fast + embedder) plus slack for the ext4 overhead.
  if [ -n "$PACK_MODELS" ]; then
    PACK_MB=$(( $(cat "$PACK_MODELS"/*.gguf | wc -c) / 1048576 + 1 ))
    STATE_DATA_MB=$((STATE_DATA_MB + PACK_MB + 256))
  fi
  STATE_MB=$((STATE_DATA_MB + LUKS_MB))
  DISK="$OUT/allternit-os.img"
  ESP_OFF_MB=1
  SYS_A_OFF_MB=$((ESP_OFF_MB + ESP_MB))
  SYS_B_OFF_MB=$((SYS_A_OFF_MB + SLOT_MB))
  STATE_OFF_MB=$((SYS_B_OFF_MB + SLOT_MB))
  TOTAL=$((STATE_OFF_MB + STATE_MB + 1))
  truncate -s "${TOTAL}M" "$DISK"
  # p1 ESP (1 MiB..) = vda1, p2 system-a = vda2, p3 system-b = vda3, p4 state = vda4 (init default)
  sgdisk -o "$DISK" >/dev/null
  # GUIDs derived from the commit (a random GPT would differ on every build).
  sgdisk -U "$(uuid_for gpt-disk)" -u "1:$(uuid_for gpt-esp)" -u "2:$(uuid_for gpt-system-a)" \
         -u "3:$(uuid_for gpt-system-b)" -u "4:$(uuid_for gpt-state)" "$DISK" >/dev/null 2>&1 || true
  sgdisk -n "1:2048:+${ESP_MB}M" -t 1:ef00 -c 1:esp \
         -n "2:0:+${SLOT_MB}M" -t 2:8300 -c 2:system-a \
         -n "3:0:+${SLOT_MB}M" -t 3:8300 -c 3:system-b \
         -n "4:0:+${STATE_MB}M" -t 4:8300 -c 4:state "$DISK" >/dev/null

  # ESP: the UKI plus the A/B boot state (os/init/src/slot.rs). A fresh image boots slot a
  # unconfirmed with 3 tries; the first healthy boot confirms it.
  ESP_IMG="$OUT/esp.img"; STATE_IMG="$OUT/state.img"; PLAIN_IMG="$OUT/state-plain.img"
  rm -f "$ESP_IMG" "$STATE_IMG" "$PLAIN_IMG"
  truncate -s "${ESP_MB}M" "$ESP_IMG"
  mkfs.vfat -F 32 -n ESP -i "$(derive esp-volume-id 8)" "$ESP_IMG" >/dev/null
  mmd -i "$ESP_IMG" ::/EFI ::/EFI/BOOT ::/allternit
  mcopy -i "$ESP_IMG" "$OUT/allternit-os.efi" ::/EFI/BOOT/BOOTX64.EFI
  if [ "$LIVE" -eq 1 ]; then
    mmd -i "$ESP_IMG" ::/allternit/install
    mcopy -i "$ESP_IMG" "$OUT/allternit-os-install.efi" ::/allternit/install/BOOTX64.EFI
  fi
  printf '# AllternitOS A/B boot state (plan step 30b). Written by PID 1 and allternit-update.\nactive=a\ntries=3\nconfirmed=0\n' \
    > "$OUT/bootstate"
  mcopy -i "$ESP_IMG" "$OUT/bootstate" ::/allternit/bootstate
  for n in a b; do
    mcopy -i "$ESP_IMG" "$PROV_OUT/manifest-$n.json" "::/allternit/manifest-$n.json"
    mcopy -i "$ESP_IMG" "$PROV_OUT/manifest-$n.sig" "::/allternit/manifest-$n.sig"
  done
  rm -f "$OUT/bootstate"
  dd if="$ESP_IMG" of="$DISK" bs=1M seek="$ESP_OFF_MB" conv=notrunc 2>/dev/null
  dd if="$OUT/system-a.img" of="$DISK" bs=1M seek="$SYS_A_OFF_MB" conv=notrunc 2>/dev/null
  dd if="$OUT/system-b.img" of="$DISK" bs=1M seek="$SYS_B_OFF_MB" conv=notrunc 2>/dev/null
  rm -f "$OUT/system-a.img" "$OUT/system-b.img"

  # State: plaintext ext4 first (mke2fs -d needs no root), then LUKS2 around it.
  truncate -s "${STATE_DATA_MB}M" "$PLAIN_IMG"
  if [ -n "$MODEL" ] || [ "$DESKTOP" -eq 1 ]; then
    SEED="$OUT/state-seed"
    rm -rf "$SEED"; mkdir -p "$SEED"
    if [ -n "$MODEL" ]; then
      # The GGUF is 644 so the model service (uid 901) reads it.
      mkdir -p "$SEED/model"
      cp "$MODEL" "$SEED/model/model.gguf"
      chmod 644 "$SEED/model/model.gguf"
    fi
    [ "$DESKTOP" -eq 0 ] || mkdir -m 700 "$SEED/desktop"
    if [ -n "$PACK_MODELS" ]; then
      # Step 155 (CI): the pack subset, installed like a first-setup download would (allternit-pack
      # finds each file present and hash-checks it instead of fetching), then switched to slot a.
      say "pack: installing $PACK_ONLY from $PACK_MODELS into /state/models/a"
      mkdir -p "$SEED/models/a"
      for f in "$PACK_MODELS"/*.gguf; do [ -f "$f" ] && cp "$f" "$SEED/models/a/"; done
      PM="$PROV_OUT/../pack-install"; rm -rf "$PM"; mkdir -p "$PM"
      cp "$OS_DIR/model/pack/base.toml" "$PM/base.toml"
      openssl pkeyutl -sign -inkey "$KEYS/update-sign.pem" -rawin -in "$PM/base.toml" -out "$PM/base.toml.sig"
      "$BIN/allternit-pack" install --manifest "$PM/base.toml" --sig "$PM/base.toml.sig" \
        --pubkey "$KEYS/public/update-pub.key" --root "$SEED/models" --only "$PACK_ONLY" --slot a \
        --no-admit --fallback /state/model/model.gguf || die "allternit-pack install failed"
      # The registry was written with the build-time root; the model service reads /state/models.
      sed -i "s#$SEED/models#/state/models#g" "$SEED/models/registry.json"
      ! grep -q "$SEED" "$SEED/models/registry.json" || die "registry.json still names the build path"
      chmod -R a+rX "$SEED/models"
      rm -rf "$PM"
    fi
    mke2fs -q -t ext4 -L state -E root_owner=0:0 -d "$SEED" "$PLAIN_IMG"
    rm -rf "$SEED"
    if [ "$DESKTOP" -eq 1 ]; then
      # init makes HOME only for the shell service: /desktop (= /state/desktop) belongs to uid 903.
      printf 'set_inode_field /desktop uid %s\nset_inode_field /desktop gid %s\nset_inode_field /desktop mode 040700\n' \
        "$DESKTOP_UID" "$DESKTOP_UID" > "$OUT/debugfs-state.txt"
      debugfs -w -f "$OUT/debugfs-state.txt" "$PLAIN_IMG" >/dev/null 2>"$OUT/debugfs-state.err" \
        || { cat "$OUT/debugfs-state.err" >&2; die "debugfs could not set /desktop on the state"; }
      ! grep -qi 'not found\|error' "$OUT/debugfs-state.err" || { cat "$OUT/debugfs-state.err" >&2; die "debugfs: /desktop on the state"; }
      rm -f "$OUT/debugfs-state.txt" "$OUT/debugfs-state.err"
    fi
  else
    mke2fs -q -t ext4 -L state "$PLAIN_IMG"
  fi
  truncate -s "${STATE_MB}M" "$STATE_IMG"
  # aes-xts-plain64, 512-byte sectors, data at 16 MiB. The TEST ONLY key is both the volume
  # key (what PID 1 loads into dm-crypt) and keyslot 0's passphrase (for host tools). The
  # keyslot PBKDF is cheap on purpose: the key is public anyway (step 31 replaces it).
  say "LUKS2: formatting the state partition (TEST ONLY key)"
  $SUDO cryptsetup luksFormat --batch-mode --type luks2 --cipher aes-xts-plain64 --key-size 512 \
    --sector-size 512 --offset $((LUKS_MB * 2048)) --pbkdf pbkdf2 --pbkdf-force-iterations 1000 \
    --volume-key-file "$STATE_KEY" --key-file "$STATE_KEY" "$STATE_IMG" \
    || die "cryptsetup luksFormat failed"
  MAP="allternit-mkimage-state-$$"
  # Open with the volume key, the way PID 1 does: cryptsetup checks it against the LUKS2 digest.
  $SUDO cryptsetup open --type luks2 --volume-key-file "$STATE_KEY" "$STATE_IMG" "$MAP" \
    || die "cryptsetup open with the volume key failed"
  if ! $SUDO dd if="$PLAIN_IMG" of="/dev/mapper/$MAP" bs=1M conv=fsync 2>/dev/null; then
    $SUDO cryptsetup close "$MAP"; die "could not fill the LUKS2 state"
  fi
  $SUDO cryptsetup close "$MAP" || die "cryptsetup close failed"
  rm -f "$PLAIN_IMG"
  dd if="$STATE_IMG" of="$DISK" bs=1M seek="$STATE_OFF_MB" conv=notrunc 2>/dev/null
  rm -f "$ESP_IMG" "$STATE_IMG"
  printf 'TARGET=%s\nMODE=uki\nDISK=%s\nSLOT_MB=%s\nESP_OFF_MB=%s\nSYS_A_OFF_MB=%s\nSYS_B_OFF_MB=%s\nSTATE_OFF_MB=%s\nROOT_HASH=%s\nROOT_HASH_B=%s\nUPDATE_BIN=%s\nSECUREBOOT=1\nKEYS_DIR=%s\nPROV_DIR=%s\nPROV_SH=%s\nUKI_UNSIGNED=%s\n' \
    "$IMG_TARGET" "$OUT/allternit-os.img" "$SLOT_MB" "$ESP_OFF_MB" "$SYS_A_OFF_MB" "$SYS_B_OFF_MB" "$STATE_OFF_MB" \
    "$ROOT_a" "$ROOT_b" "$BIN/allternit-update" "$KEYS" "$PROV_OUT" "$PROV_SH" "$OUT/allternit-os-unsigned.efi" > "$OUT/boot.env"
  [ "$DESKTOP" -eq 0 ] || printf 'DESKTOP=1\n' >> "$OUT/boot.env"
  [ "$LIVE" -eq 0 ] || printf 'LIVE=1\nCI_INSTALL=%s\nINSTALL_UKI_UNSIGNED=%s\n' "$CI_INSTALL" "$OUT/allternit-os-install-unsigned.efi" >> "$OUT/boot.env"
  [ -z "$NETUPDATE_URL" ] || printf 'NETUPDATE_URL=%s\n' "$NETUPDATE_URL" >> "$OUT/boot.env"
  say "UKI path: wrote $OUT/allternit-os.img"
else
  [ "$DESKTOP" -eq 0 ] || die "--desktop needs the UKI disk path (ukify, sgdisk, mkfs.vfat, mcopy)"
  [ "$LIVE" -eq 0 ] || die "--live needs the UKI disk path (ukify, sgdisk, mkfs.vfat, mcopy)"
  say "ukify/sgdisk/mkfs.vfat/mcopy not all available: FALLBACK, no UKI and no disk image."
  say "no system slot either: init runs the userland from the initramfs (no dm-verity)."
  say "the bzImage (initramfs embedded) is booted directly with: -kernel bzImage -append '$CMDLINE'"
  printf 'TARGET=%s\nMODE=direct\nKERNEL=%s\nCMDLINE=%s\n' "$IMG_TARGET" "$OUT/bzImage" "$CMDLINE" > "$OUT/boot.env"
fi
cat "$OUT/boot.env"
say "done: $OUT"
