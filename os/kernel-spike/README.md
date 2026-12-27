# AllternitOS kernel spike (Stage 3, plan step 34)

Boots our Stage 2 userland (init, authority stub, shell, static llama-server, Qwen2.5-0.5B
GGUF) on the Asterinas kernel instead of the pinned Linux. It decides gate G3.

## Gate G3

- **Adopt Asterinas** if the serial log shows `kernel-check ok` and
  `ALLTERNIT-OS READY kernel-interface=1` AND the model produces at least one inference
  token (`shell-tool-call ok`, then `model tok/s=`).
- **Otherwise stay on Linux** and file the gap list (what failed, from the serial log).

READY alone is progress: the CI job "Boot and check READY" gates on it. The "Model lines"
step is `continue-on-error`. If it fails, that is information for the gap list, not a
blocker for this PR.

## Run

CI: `.github/workflows/os-kernel-spike.yml` (workflow_dispatch, or a PR touching
`os/kernel-spike/**`). It builds the userland, llama-server and GGUF with the same cache keys as
`os-image.yml`, clones Asterinas at the tag in `ASTERINAS` (v0.18.0; the step 33 findings read v0.19.0, whose Docker dev image is not published), and boots in the
`asterinas/asterinas:<DOCKER_IMAGE_VERSION>` dev image (the version file at the root of that tag).
The serial log is the `os-kernel-spike-serial-log` artifact.

By hand (OSDK needs Ubuntu x86_64, so use the Asterinas Docker image), after building
`os/` for `x86_64-unknown-linux-musl`, plus `os/target/llama/llama-server` and
`os/target/model/model.gguf`:

    fakeroot sh os/kernel-spike/run-asterinas.sh initramfs
    git clone --depth 1 --branch v0.18.0 https://github.com/asterinas/asterinas os/target/asterinas
    # inside the dev image:
    sh os/kernel-spike/run-asterinas.sh boot
    sh os/kernel-spike/run-asterinas.sh judge

## What differs from the Linux image (fixes B1 and B2)

- The GGUF is inside the initramfs at `/model/model.gguf`. No ext4 state partition; the Linux
  image and `mkimage.sh` are unchanged.
- `init.toml` is derived from the compiled-in default with `state_device` removed, the model
  path moved, and the shell HOME on tmpfs. The kernel args `allternit.state=none` and
  `allternit.model=/model/model.gguf` (handled in `os/init/src/cmdline.rs`) say the same
  thing when `/proc/cmdline` exists. Without them init behaves exactly as before.
- Kernel args also carry `rdinit=/sbin/init init=/sbin/init`.

## Boot findings (CI run 50610425564, train/20261220-0206; run 50606255531 same result)

Round 1 read of the first boot that got as far as QEMU. The artifact `serial.log` held only the
cargo build and QEMU TCG warnings; `run-asterinas: boot result=exited after 96s` (about 66 s of
that is the kernel compile), then `none of the G3 lines are in the log`.

| # | Syscall / feature | Evidence line | Status |
|---|---|---|---|
| 1 | `cargo osdk run` flags (`--initramfs`, `--kcmd-args`, `--boot-method qemu-direct`) | `Finished dev profile ... in 1m 06s`, then QEMU started | Accepted by OSDK 0.18.0. Closed. |
| 2 | OSDK accepts the 490 MB initramfs | QEMU launched, no cpio error | Closed (loads; guest read of it not yet seen). |
| 3 | Guest serial output missing from the job log | last line is `qemu-system-x86_64: warning: TCG doesn't support requested feature: CPUID[eax=0Dh,ecx=01h].EAX.xsavec [bit 1]`, no `[kernel]` or init line | Fixed round 1: `run-asterinas.sh boot` now prints the tail of `serial.log` and of QEMU's own `qemu.log` (copied to `OUT/qemu.log`) into the job log and says whether any guest line exists. |
| 4 | Kernel log is off by default | `ostd/src/log/mod.rs`: `ostd.log_level` unset gives `LevelFilter::Off`; the Asterinas Makefile always passes it | Fixed round 1: default kernel args now start with `ostd.log_level=info`. The next log should show boot, mount and init-exit lines. |
| 5 | Network namespaces (`unshare(CLONE_NEWNET)`) | not reached in the log | `netns` is already false for every service in the compiled-in default (`os/init/src/config.rs`, test `default_users_and_netns`, ADR-0006 TODO), so the Asterinas initramfs `init.toml` inherits `netns = false`; no init change needed. Open until a log shows init reaching service start. |
| 6 | `exited` after ~30 s of guest time with no output | `boot result=exited after 96s` | Open: the cause (kernel power-off after init exit, or a QEMU quit) needs the round 2 log with `ostd.log_level=info`. |

Not changed: the CI workflow uploads only `serial.log` (the `qemu.log` copy is in the job log tail).

## Gaps still open (FINDINGS-stage3.md)

- Not verified: whether the static glibc llama-server starts on Asterinas; mmap of a ~490 MB
  GGUF from the initramfs; the token rate under TCG.
- Asterinas may lack `/proc/cmdline`, devtmpfs, or the netlink/ioctl pieces init uses
  (loopback up, chown, setuid). The round 2 log lists them.
- The OSDK.toml `[run.boot]` also appends `init_args = ["sh", "-l"]` and `PATH=/bin:/benchmark`
  env words; init ignores both today, to be confirmed from the log.
- QEMU memory and KVM come from OSDK defaults (`tools/qemu_args.sh normal`: 8G); the container only passes `/dev/kvm` through.
- B3 is handled by the Docker image, not removed: any host without it cannot run OSDK.
- The step 30a verity code (PR #3292) is not involved here.
