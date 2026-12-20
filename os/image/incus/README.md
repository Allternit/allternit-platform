# Incus test VM for AllternitOS (gate G2b)

`aos-test.sh` boots the disk built by `os/tools/mkimage/mkimage.sh` (`allternit-os.img`, a GPT raw
disk with the UKI on the ESP) in a throwaway Incus VM and checks the serial log for
`kernel-check ok` and `ALLTERNIT-OS READY kernel-interface=1`. This is gate G2b (plan D11, step 116):
the real-hypervisor boot that CI's QEMU run does not give us.

## Who runs it

The main session, on standby, never a builder. Steps:

1. Copy the artifact (`allternit-os.img`, or a `.qcow2`, or `.raw.zst`) and these files to
   `/root/aos-test/` on standby.
2. `./aos-test.sh --dry-run up allternit-os.img` and read the commands.
3. `./aos-test.sh up allternit-os.img`, then `./aos-test.sh log` (polls up to `AOS_LOG_WAIT`
   seconds, default 180; exit 0 only when both lines are present), then `./aos-test.sh down`.
4. Check `incus project list` has no `allternit-os-test` and the `down` output says the instance
   count is unchanged.

`--dry-run` works for every subcommand and prints only commands (each incus call carries
`--project allternit-os-test`).

## Safety rules (hard-coded)

- Project `allternit-os-test` only; the script refuses if the project variable is anything else.
  The default project holds production `allternit-user-*` VMs and is never addressed.
- Only the instance name `aos-test-1`; any other `aos-test-*` name is refused.
- No host sysctl, network or bridge changes. The project's own default profile uses the existing
  `incusbr0` as a NIC and the `default` (dir) pool. Standby once lost `incusbr0` networking.
- Project limits: 1 instance, 2 vCPU, 4 GiB RAM, 20 GiB disk. Root disk is 12 GiB.
- Precheck: free space (Incus dir and work dir) >= 3x image size + 5 GB, or refuse.
- Prints `incus list --all-projects -f csv -c n | wc -l` before `up` (recorded in
  `/root/aos-test/count-before`) and after `down`; `down` fails loudly if they differ.
- `up` installs a trap: a failure part way runs `down`.

## Import method

Split VM image: a metadata tarball (`metadata.yaml`, filled with the creation date and packed
as `metadata.tar.gz`) plus the disk as qcow2, imported with
`incus image import metadata.tar.gz rootfs.img --alias aosimg`. Raw disks are converted with
`qemu-img convert -f raw -O qcow2` first (needs `qemu-img` on standby). Docs:
<https://linuxcontainers.org/incus/docs/main/reference/image_format/> (VM images are
`metadata.tar.xz` plus `rootfs.img` in qcow2) and
<https://linuxcontainers.org/incus/docs/main/howto/images_create/> (`incus image import`).
The VM is launched with `--vm`, `security.secureboot=false` (Incus enrolls Microsoft keys; our
UKI is signed with CI test keys), and the root disk override `io.bus=virtio-blk`.

## Unverified (as of writing)

Nothing here has run against Incus 6.0.0. In particular: that `io.bus` is accepted on the root
disk in 6.0.0 (if it is not, stop; step 118's `CONFIG_SCSI_VIRTIO=y` covers virtio-scsi, the
Incus default), that gzip metadata is accepted, that a raw-origin qcow2 with GPT grows cleanly to
12 GiB, and that the VM's serial log survives the guest powering itself off.
