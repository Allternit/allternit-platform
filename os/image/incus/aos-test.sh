#!/bin/sh
# aos-test.sh: boot the AllternitOS disk image in a throwaway Incus VM (gate G2b, plan D11).
#
# Usage: aos-test.sh [--dry-run] up <disk.qcow2|disk.raw[.zst]> | log | down
#
# Safety: runs only in the Incus project allternit-os-test and only on the instance aos-test-1.
# Never touches the default project (production allternit-user-* VMs live there), host
# sysctls, networks or bridges. The main session runs this on standby; builders never do.
set -eu

PROJECT=allternit-os-test
VM=aos-test-1
IMG_ALIAS=aosimg
NETWORK=incusbr0
POOL=default
WORK=${AOS_WORK:-/root/aos-test/work}
STATE=${AOS_STATE:-/root/aos-test/count-before}
INCUS_STORE=${AOS_INCUS_DIR:-/var/lib/incus}
HERE=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
DRY=0

die() { echo "aos-test: $*" >&2; exit 1; }

guard() {
    [ "$PROJECT" = allternit-os-test ] || die "refusing: project is '$PROJECT', not allternit-os-test"
    [ "$VM" = aos-test-1 ] || die "refusing: instance is '$VM', not aos-test-1"
}

# Every incus call goes through here and carries --project. Instance names other than
# aos-test-1 are refused.
inc() {
    guard
    for a in "$@"; do
        case $a in
            aos-test-*) [ "$a" = "$VM" ] || die "refusing instance name '$a'" ;;
        esac
    done
    if [ "$DRY" = 1 ]; then
        echo "+ incus $* --project $PROJECT"
    else
        incus "$@" --project "$PROJECT"
    fi
}

# Non-incus side effects (files on the host work dir).
run() {
    if [ "$DRY" = 1 ]; then echo "+ $*"; else "$@"; fi
}

all_count() { incus list --all-projects -f csv -c n | wc -l | tr -d ' '; }

own_count() {
    # Instances in our own project (0 when the project does not exist).
    if incus project show "$PROJECT" --project "$PROJECT" >/dev/null 2>&1; then
        incus list --project "$PROJECT" -f csv -c n | wc -l | tr -d ' '
    else
        echo 0
    fi
}

free_kb() { df -Pk "$1" | awk 'NR==2 {print $4}'; }

precheck_disk() {
    src=$1
    case $src in
        *.zst) bytes=$(zstd -dc "$src" | wc -c) ;;
        *) bytes=$(wc -c <"$src") ;;
    esac
    bytes=$(echo "$bytes" | tr -d ' ')
    need_kb=$(( (bytes * 3 + 5 * 1024 * 1024 * 1024) / 1024 ))
    for d in "$INCUS_STORE" "$(dirname -- "$WORK")"; do
        [ -d "$d" ] || continue
        have=$(free_kb "$d")
        if [ "$have" -lt "$need_kb" ]; then
            die "refusing: $d has ${have} KiB free, need ${need_kb} KiB (3x image + 5 GB)"
        fi
    done
    echo "disk precheck ok: image $bytes bytes, need ${need_kb} KiB free"
}

cmd_down() {
    guard
    echo "== down: removing VM, image and project ($PROJECT)"
    if [ "$DRY" = 1 ]; then
        inc delete "$VM" --force
        inc image delete "$IMG_ALIAS"
        echo "+ incus project delete $PROJECT --project $PROJECT"
        echo "# would compare: incus list --all-projects -f csv -c n | wc -l   (must equal the count recorded by up)"
        return 0
    fi
    if incus project show "$PROJECT" --project "$PROJECT" >/dev/null 2>&1; then
        if incus info "$VM" --project "$PROJECT" >/dev/null 2>&1; then
            inc delete "$VM" --force || echo "aos-test: VM delete failed" >&2
        fi
        if incus image show "$IMG_ALIAS" --project "$PROJECT" >/dev/null 2>&1; then
            inc image delete "$IMG_ALIAS" || echo "aos-test: image delete failed" >&2
        fi
        incus project delete "$PROJECT" --project "$PROJECT" || die "project delete failed; check by hand: incus project show $PROJECT"
    else
        echo "project $PROJECT not present"
    fi
    rm -rf "$WORK"
    after=$(all_count)
    echo "instances (all projects) after: $after"
    if [ -f "$STATE" ]; then
        before=$(cat "$STATE")
        if [ "$after" != "$before" ]; then
            die "INSTANCE COUNT CHANGED: before=$before after=$after. Investigate on standby NOW."
        fi
        echo "instance count unchanged ($before)"
        rm -f "$STATE"
    else
        echo "WARNING: no recorded before-count at $STATE; compare by hand" >&2
    fi
}

on_exit() {
    if [ "$1" -ne 0 ]; then
        echo "aos-test: up failed (rc=$1), running down" >&2
        cmd_down || true
    fi
}

cmd_up() {
    [ $# -eq 1 ] || die "usage: aos-test.sh up <disk.qcow2|disk.raw[.zst]>"
    src=$1
    guard
    case $src in
        *.qcow2|*.raw|*.raw.zst|*.img|*.img.zst) ;;
        *) die "unsupported image '$src' (want .qcow2, .raw, .img, optionally .zst)" ;;
    esac
    if [ "$DRY" = 0 ]; then
        [ -f "$src" ] || die "no such file: $src"
        precheck_disk "$src"
        before=$(all_count)
        echo "instances (all projects) before: $before"
        mkdir -p "$(dirname -- "$STATE")" "$WORK"
        if [ -f "$STATE" ]; then die "$STATE exists: a run is already in progress; run 'down' first"; fi
        if incus project show "$PROJECT" --project "$PROJECT" >/dev/null 2>&1; then
            die "project $PROJECT already exists: run 'down' first"
        fi
        echo "$before" >"$STATE"
        # A failure part way still tears everything down.
        trap 'on_exit $?' EXIT
    else
        echo "# would check: free disk >= 3x image + 5 GB; print: incus list --all-projects -f csv -c n | wc -l"
        echo "+ mkdir -p $WORK"
    fi

    # Project with limits and its own default profile (pool + the existing bridge; no new network).
    if [ "$DRY" = 1 ]; then
        echo "+ incus project create $PROJECT -c features.images=true -c features.profiles=true -c limits.instances=1 -c limits.cpu=2 -c limits.memory=4GiB -c limits.disk=20GiB --project $PROJECT"
    else
        incus project create "$PROJECT" \
            -c features.images=true -c features.profiles=true \
            -c limits.instances=1 -c limits.cpu=2 -c limits.memory=4GiB -c limits.disk=20GiB --project "$PROJECT"
    fi
    inc profile device add default root disk path=/ pool="$POOL"
    inc profile device add default eth0 nic network="$NETWORK" name=eth0

    # Import method: split VM image (metadata tarball + qcow2 rootfs), Incus 6.0 image format.
    # https://linuxcontainers.org/incus/docs/main/reference/image_format/ (VM: metadata.tar.xz + rootfs.img qcow2)
    # https://linuxcontainers.org/incus/docs/main/howto/images_create/ (incus image import <metadata> <rootfs>)
    qcow=$src
    case $src in
        *.zst) run sh -c "zstd -dc '$src' >'$WORK/disk.raw'"; raw=$WORK/disk.raw ;;
        *.qcow2) raw="" ;;
        *) raw=$src ;;
    esac
    if [ -n "$raw" ]; then
        qcow=$WORK/rootfs.img
        run qemu-img convert -f raw -O qcow2 "$raw" "$qcow"
    fi
    run sh -c "sed 's/@CREATION_DATE@/$(date +%s)/' '$HERE/metadata.yaml' >'$WORK/metadata.yaml'"
    run tar -C "$WORK" -czf "$WORK/metadata.tar.gz" metadata.yaml
    inc image import "$WORK/metadata.tar.gz" "$qcow" --alias "$IMG_ALIAS"

    # Root disk on virtio-blk (the guest expects /dev/vda); Incus 6.0 disk device key io.bus.
    inc launch "$IMG_ALIAS" "$VM" --vm \
        -c security.secureboot=false -c limits.cpu=2 -c limits.memory=4GiB \
        -d root,io.bus=virtio-blk,size=12GiB

    if [ "$DRY" = 0 ]; then
        trap - EXIT
        echo "up ok: run 'aos-test.sh log' (VM powers itself off after the shell answers), then 'aos-test.sh down'"
    fi
}

cmd_log() {
    guard
    if [ "$DRY" = 1 ]; then
        inc console "$VM" --show-log
        echo "+ grep -F 'kernel-check ok' and grep -F 'ALLTERNIT-OS READY kernel-interface=1' (both required)"
        return 0
    fi
    wait_s=${AOS_LOG_WAIT:-180}
    waited=0
    while :; do
        out=$(inc console "$VM" --show-log 2>&1 || true)
        if printf '%s\n' "$out" | grep -qF 'kernel-check ok' &&
           printf '%s\n' "$out" | grep -qF 'ALLTERNIT-OS READY kernel-interface=1'; then
            break
        fi
        [ "$waited" -ge "$wait_s" ] && break
        sleep 5
        waited=$((waited + 5))
    done
    printf '%s\n' "$out"
    ok=0
    for pat in 'kernel-check ok' 'ALLTERNIT-OS READY kernel-interface=1'; do
        if printf '%s\n' "$out" | grep -qF "$pat"; then
            echo "FOUND: $pat"
        else
            echo "MISSING: $pat"
            ok=1
        fi
    done
    return "$ok"
}

while [ $# -gt 0 ]; do
    case $1 in
        --dry-run) DRY=1; shift ;;
        *) break ;;
    esac
done
[ $# -ge 1 ] || die "usage: aos-test.sh [--dry-run] up <disk> | log | down"
sub=$1; shift
case $sub in
    up) cmd_up "$@" ;;
    log) cmd_log ;;
    down) cmd_down ;;
    *) die "unknown subcommand '$sub'" ;;
esac
