# AllternitOS boot image (Stage 2)

A bare Linux kernel plus our own Rust PID 1, no distro. This directory is a
standalone Cargo workspace (PLAN.md decision 10); the platform root
`Cargo.toml` excludes `os/`.

## What is here

- `init/` (crate `allternit-init`, binary `init`): PID 1. Linux only.
  `src/config.rs` holds the pure logic (config parser, service ordering,
  restart policy) and its unit tests; `src/verity.rs` holds the slot/dm-verity logic
  (command line, verity table, device-mapper ioctl buffer) and its tests; `src/slot.rs` the
  A/B boot state rules and `src/luks.rs` the LUKS2 header and dm-crypt table (both with
  tests); `src/linux.rs` holds the syscalls.
- `install/` (binary `allternit-install`, step 142): copies the running medium onto an internal
  disk with a new LUKS2 state. Pure logic and tests in `src/disk.rs`. See "Installer (step 142)".
- `update/` (binary `allternit-update`, step 30b): writes a system image into the inactive
  slot and sets it active, unconfirmed, with N tries. See "A/B slots and updates".
- `pack/` (binary `allternit-pack`, step 154): the signed model pack manager (verify, plan, resumable
  fetch into A/B model slots, switch). See "Model pack (step 154)". The pack manifest is
  `model/pack/base.toml`.
- `shell/` (binary `shell`): the boot shell loop. Waits for the model, sends one prompt with a
  `shell` tool, sends the tool call to the authority as a framed `check`, prints
  `shell-tool-call ok action=<a> decision=<d>` and `model tok/s=<n>`, exits 0.
- `model/`: `build-llama.sh` (static llama-server at the tag in `LLAMA`), `MODEL` (the baked
  GGUF: URL, size, sha256).
- `authority/` (crate `allternit-os-authority`, binary `authority`): the authority service. Decisions
  come from the `allternit-authority` crate (`domains/kernel/authority`, path dependency
  `../../domains/kernel/authority`, default features; pure Rust, so it builds for musl). It serves
  `check` and device accounts, on `/run/allternit/authority.sock`, in two protocols told apart by the first byte:
  init's JSON line check (`{"op":"check","class":...}`, answers `allow`/`deny`; an `ask` row is deny)
  and the contract section 2.0 framed envelope (answers `ALLOW`/`ASK`/`DENY`). Class comes from
  `extensions["x-os-v1"].action_class` (the older `os.v1` key is still read); a missing
  `autonomy_level` means `ask_first`. Human-only classes are always DENY on `check` (a token is spent with `token.redeem`, below);
  `app_install` is ASK at every level (G0). Every other call fails closed with `kernel_unavailable`.
  Device accounts (step 125, framed protocol only): `account.list`, `account.create` (the first
  account freely, later ones need a live person proof) and `account.verify` (argon2id passcode,
  wrong-passcode backoff 2 s doubling to 900 s). A correct passcode returns a 60 s Ed25519 person
  proof `osp1.<account_id>.<issued_at>.<expires_at>.<nonce>.<sig>`; allternit-api checks it with the
  public key in `/run/allternit/authority.pub` (schema: `spec/Contracts/os/v1/schemas/device-account.schema.json`).
  State lives in `/state/authority` (0700, uid 900, made by init; flag `--state`), the signing key in
  `signing.key` there (0600); `--pub` sets the public key path. Every connection's peer uid is read
  (`SO_PEERCRED`, start line `authority: peercred on`): account calls only from uid 903 (desktop) or
  0, else `DENY peer_not_allowed`. With no state partition it logs `device accounts off` and fails
  account calls closed. `account.verify` with `"bound":"os.install:<disk>"` returns a proof bound
  to that one action (its signed message gets a last line `bound:<value>`; it never verifies as a
  plain proof). **`admit`** (D10, framed, root peers only): body
  `{"action":"os.install:<disk>","person_proof":"osp1..."}` is ALLOW only for a proof signed by
  this authority, at most 60 s old, bound to exactly that action, from a known account, and never
  admitted before (single use; used nonces survive a restart through the receipts). Every `admit`,
  ALLOW or DENY, is first a signed, chained line in `/state/authority/receipts` (0600; each line
  signs the previous line's signature) and the answer carries its `receipt_id` (`osr_...`); when the
  receipt cannot be written nothing is admitted. **Approval tokens** (step 162, `tokens.rs`):
  `token.mint` (uid 0/903) takes `{action, action_class, [autonomy_level], subject, uid,
  [ttl_secs], [action_hash], [request_id], person_proof}`; it is ALLOW only for an `ask` or
  human-only class (an allow-class action gets `not_ask_class`) and a fresh, unused person proof
  bound to exactly `action`, and returns a single-use token
  `ost1.<base64url(JSON of ApprovalTokenV1 fields + Ed25519 signature)>` bound to action, class,
  subject, optional `action_hash` and the redeeming `uid` (0, 902, 903 or 904). TTL 300 s by
  default, `ttl_secs` clamped to 1-900 s (CONTRACT 12.1). The service about to act calls
  `token.redeem {token, action, action_class, subject, [action_hash]}` from that uid; DENY
  reasons `token_invalid`, `token_expired`, `token_replayed`, `hash_mismatch` (any binding
  differs), `token_wrong_peer`. Spent token ids come back from the receipts at start, so a replay
  is refused after a restart too. **`receipt`** (uid 904 only, `source` must start `os.loops.`)
  appends one os/loops record `{source, action, record (string, at most 8 KiB), ok}`; anything
  else is `DENY peer_not_allowed` / `source_not_allowed`. **`verify`** (uid 0, 903, the
  authority's own uid) walks `/state/authority/receipts` and answers
  `{ok, lines, first_bad: null|{line, seq, reason}}` (reasons `not_json`, `no_signature`,
  `receipt_id_mismatch`, `seq_gap`, `chain_broken`, `bad_signature`). The authority verifies the
  chain at start and serves no accounts, admissions or tokens when it is broken (it never extends
  a broken chain; `check` stays up). Every `token.mint`, `token.redeem` and `receipt` decision,
  ALLOW or DENY, is a receipt before the answer. Peer uids per op (`SO_PEERCRED`): `check` 0,
  900, 902, 903, 904 (and the authority's own uid); `account.*` 0, 903; `admit` 0;
  `token.mint` 0, 903; `token.redeem` 0, 902, 903, 904 and only the token's uid; `receipt` 904;
  `verify` 0, 903; anyone else gets `peer_not_allowed` (unknown peer included). The signing key
  `/state/authority/signing.key` (0600, made on first start) signs proofs, tokens and receipts
  under separate domain lines. On an installed disk `/state` is LUKS, so key, receipts and spent
  tokens persist; on a live boot with tmpfs `/state` all three are ephemeral and a reboot makes
  a new key. **Enforce mode** (step 163): `authority --enforce` (the desktop image's init table
  passes it; without the flag it is shadow, the code default) writes every framed `check` answer
  to the ledger first (`receipt_id` = that line, `mode: enforce`) and answers `kernel_unavailable`
  without state or when the write fails; it logs `authority: mode enforce (check receipts on, fail
  closed without state)` at start (`authority: mode shadow ...` without the flag). The decisions
  do not change with the mode: human-only (money, deploy, ...) is DENY, `ask` is ASK. `check` does
  not redeem tokens: the acting service redeems right before it acts (allternit-api does it inside
  its own check, see "Enforcement in the image" below). The line protocol (init's self-check) is
  unchanged. These ops are os-local like `admit`, not in
  `spec/Contracts/os/v1`. This replaced
  `authority-stub/` (PR #3275); the directory was renamed because nothing outside `os/Cargo.toml`
  referenced it (init and mkimage use the binary name `authority`, unchanged).

## Boot sequence

1. Mount `/proc`, `/sys`, `/dev` (devtmpfs), `/run` (tmpfs).
2. Open `/dev/console` as stdio and set `ttyS0` to 115200 8N1.
2b. System slot (steps 30a, 30b). If the kernel command line names `allternit.slot=<a|b>`
   (the default slot), read the TEST ONLY state key from the initramfs (dev/CI images only;
   not in `mkimage --release`), mount the ESP
   (`/dev/vda1`, vfat) at `/run/esp`, read the A/B boot state `/run/esp/allternit/bootstate`
   (see "A/B slots and updates") and pick the slot; print
   `secureboot: enabled|disabled|unknown` (first line, from the EFI variable) and
   `slot: booting slot=<x> confirmed=<0|1> tries-left=<n>`. Open that slot (`a` =
   `/dev/vda2`, `b` = `/dev/vda3`) as a read-only dm-verity device with its own root hash
   from that slot's signed manifest on the ESP (step 31: `manifest: ok slot=<x>` after the
   Ed25519 check; verity root, salt, data blocks), read it all once, and print
   `verity: ok slot=<x>`. Then mount it read-only, move `/proc /sys /dev /run` (with the ESP
   under it) into it, switch root, and mount a tmpfs on `/tmp`. A slot that fails prints
   `verity: FAIL slot=<x> (<reason>)` and `slot: fallback from=<x> to=<y> reason=verity`, and
   PID 1 tries the other slot; if that fails too it powers off. No `allternit.slot` (direct
   boot): stay on the initramfs.
3. Read `/etc/allternit/init.toml` (compiled-in default if absent), set the hostname.
4. Mount the state partition at `/state` if the device exists (default `/dev/vda4`, ext4).
   When it starts with a LUKS2 header (step 30b), PID 1 gets the volume key (TPM unseal, the
   TEST key in dev images, or the recovery passphrase: see "State key: TPM and recovery"),
   checks it against the LUKS2 digest, loads a dm-crypt table (`/dev/mapper/state`), checks for
   an ext4 superblock behind it, prints `state: luks open ok`, then mounts it.
5. Start services in `after` order: `authority`, `model`, `shell`.
6. Self-check: one `check` that must be allowed, one (class `money`) that must be
   denied. On success init prints `kernel-check ok`, then exactly
   `ALLTERNIT-OS READY kernel-interface=1` (the step 27 CI gate).
7. Supervise: reap zombies, restart per policy. A clean (code 0) `shell` exit means the
   shell answered its first tool call (`shell-tool-call ok`): PID 1 writes the running slot
   as confirmed and prints `slot: confirmed slot=<x>`. On SIGTERM/SIGINT or that clean
   `shell` exit: SIGTERM all, sync, unmount, `reboot(RB_POWER_OFF)`. The same clean path
   runs on a power key press (prints `init: power key`) and on a `poweroff` or `reboot`
   request from the control socket; see "Power and control socket".

## Disk layout (UKI disk)

| GPT | Device | Contents |
|---|---|---|
| `esp` | vda1 | vfat: `EFI/BOOT/BOOTX64.EFI` (the UKI; its command line carries `allternit.slot=a` and both slots' verity params) and `allternit/bootstate` (A/B boot state) |
| `system-a` | vda2 | read-only ext4 userland + dm-verity hash tree, own salt and root hash |
| `system-b` | vda3 | same size; built from the same tree as A but its own ext4 image, salt and root hash |
| `state` | vda4 | LUKS2 (aes-xts-plain64, data at 16 MiB) around ext4: `/state/model/model.gguf`, `/state/shell` |

## A/B slots and updates (step 30b)

The boot state is a text file on the ESP, `allternit/bootstate`:

```text
active=a
tries=3
confirmed=0
```

- Confirmed slot: boots as is.
- Unconfirmed with tries left: boots and loses one try (written before the boot).
- Unconfirmed with no tries left: not booted; PID 1 prints
  `slot: fallback from=<x> to=<y> reason=tries-exhausted` and boots the other slot.
- dm-verity failure: `slot: fallback from=<x> to=<y> reason=verity`, then the other slot.
- The slot PID 1 falls back to is the one that ran before the update, so it is written as
  confirmed. At most one switch per boot.
- Health check: the shell answering its first tool call confirms the running slot
  (`slot: confirmed slot=<x>`). A fresh image starts as `a`, unconfirmed, 3 tries.
- Logic and tests: `init/src/slot.rs`. Writes are temp file, fsync, rename.

Update flow, `update/` (binary `allternit-update`, in the slot at
`/usr/lib/allternit/allternit-update`):

```sh
allternit-update --image system-b.img --manifest manifest-b.json --sig manifest-b.sig [--tries 3] [--uki new.efi]
```

1. Reads the boot state; refuses unless the running slot is confirmed (the other slot is
   the fallback until then).
2. Step 31: verifies the signed manifest (Ed25519, public key `/etc/allternit/update-pub.key`
   in the slot image; `--pubkey` overrides for CI), that it is for the target slot, and that
   the image's sha256 and size (and the UKI's sha256 with `--uki`) match it. Unsigned,
   changed, wrongly signed or mismatched updates are refused with the reason before anything
   is written.
3. Writes the image to the inactive slot device (refuses an image larger than the slot).
4. With `--uki`, replaces the UKI on the ESP (kernel updates only: the slot's dm-verity root
   lives in its manifest, so a new slot image needs no new UKI).
5. Installs `manifest-<slot>.json` + `.sig` next to the boot state on the ESP.
6. Writes the boot state: new slot active, unconfirmed, N tries. The next boot tries it.

`--device PATH --offset BYTES --slot-bytes N --state FILE` let CI write a slot inside a raw
disk image with the same code (`qemu-boot.sh --bad-update`).

### Updates over the network (step 148)

```sh
allternit-update --fetch stable [--base https://host/path] [--tries 3]
```

Reads `<base>/<channel>/latest.json`. The default base is the GitHub releases download URL of
`Allternit/allternit-platform` and the channel is the tag `os-<channel>` (a moving pointer release
with only `latest.json`, made by `os-release.yml`, step 150; an explicit `--base` uses
`<base>/<channel>/` as given; D12). Then:

1. **Rollback check first.** The version is a monotonic integer (`7` or `"v7"`). It must be
   greater than the running version, which is the integer in the active slot's installed
   `manifest-<slot>.json` on the ESP (the no-TPM fallback in D12; the step 146 TPM NV counter is
   not read yet). Otherwise: `update: refused reason=rollback`, nothing downloaded or written.
   The same check runs again on the signed manifest's version, which must equal latest.json's.
2. Downloads the manifest and its signature, verifies them (same code as the file form).
3. Downloads the zstd parts (each under 2 GiB, joined in order as one stream), checks each
   part's size and SHA-256 as it streams, decompresses on the fly into the inactive slot, then
   checks the decompressed image's sha256 and size against the signed manifest. The slot is
   written before the last check, but the boot state is not touched until it passes, so the
   running slot stays the fallback. The dm-verity root in the signed manifest is checked by
   PID 1 at boot, as for the file form.
4. Installs the manifest and sets the boot state (new slot active, unconfirmed, tries 3), then
   prints `update: fetched version=<v>`.

`latest.json`: `version`, `manifest_url`, `sig_url`, `parts: [{url, sha256, size}]`; URLs may be
relative to `<base>/<channel>/`; `slots.<a|b>` may override the manifest and parts for one slot.
Transport is https only. Plain http is refused unless `allternit.ci=1` is on the kernel command
line (the CI channel at http://10.0.2.2, step 149). HTTP is `ureq` with rustls and bundled
roots; zstd is the `zstd` crate (C library built by the musl cc). `--fetch` does not take
`--uki`: kernel updates still use the file form.

### CI gate: network update (step 149)

The `boot-netupdate` job in `os-image.yml` builds the vm image with
`mkimage --version 1 --ci-net-update http://10.0.2.2:8099` (the UKI command line gets
`allternit.ci=1 allternit.ci.netupdate=<url>`; `--version N` sets the manifest version as the
monotonic integer `--fetch` compares, default `os-<commit>`). Init honours `allternit.ci.netupdate`
only together with `allternit.ci=1`: once, 5 s after READY, it runs
`allternit-update --fetch ci --base <url>` and reboots when that succeeds. `qemu-boot.sh --net-update`
then serves channel `ci` with `python3 -m http.server` on 127.0.0.1 (the guest sees it at
10.0.2.2, QEMU user networking). Version 2 is slot B as built (so the dm-verity root on the UKI
still matches) with the manifest version raised to 2 and re-signed with the TEST update key,
zstd-compressed and split into 64 MiB parts, plus `latest.json`. Three boots of one disk copy:

1. slot a active + confirmed: `update: fetched version=2`, then the guest reboots.
2. `slot: booting slot=b`, `verity: ok slot=b`, `slot: confirmed slot=b`.
3. the channel now serves version 1: `update: refused reason=rollback`, slot b stays active.

Serial logs: `serial-net-update-{1,2,3}.log` (artifact `os-serial-log-netupdate`). Needs `zstd`,
`jq`, `openssl`, `python3`, `curl` on the runner. Not checked: https, the TPM NV counter, real
network hardware.

## LUKS2 state: TEST KEY WARNING

**The state key is a TEST ONLY key and protects nothing.** mkimage.sh makes a random 64-byte
key (`os/target/image/TEST-ONLY-state.key`, kept across runs so `--skip-kernel` still
matches), uses it as the LUKS2 volume key and keyslot 0 passphrase, and bakes it into the
initramfs at `/etc/allternit/TEST-ONLY-state.key`. The initramfs is inside the UKI on the
unencrypted ESP, so anyone with the disk image can open the state partition. Never ship an
image built this way to a user. Step 31: PID 1 checks the key against the LUKS2 digest
(PBKDF2-HMAC-SHA256 from the header JSON, `luks.rs`) before dm-crypt is set up and prints
`state: luks digest ok`; the ext4 superblock check stays as a second guard. Step 146:
`mkimage --release` leaves the TEST key out (see "State key: TPM and recovery").

## State key: TPM and recovery (step 146)

An installed disk's state has a fresh random volume key (allternit-install). Two things open it:

1. **The TPM.** After writing the LUKS2 header, the installer seals the volume key to the TPM
   (`/dev/tpmrm0`, hand-encoded TPM2 commands in `init/src/tpm.rs`, no TSS library):
   - storage root key from CreatePrimary under the owner hierarchy, recreated at every boot
     from one fixed template (ECC NIST P-256, AES-128-CFB, restricted decrypt,
     `0x00030472` attributes, empty unique), so nothing is persisted in the TPM;
   - a trial policy session with PolicyPCR on **PCR 7** (sha256 bank: Secure Boot state);
   - a sealed keyedhash object (fixedTPM, fixedParent, noDA, no userWithAuth, so only the
     PCR 7 policy can unseal it) holding the volume key plus the NV counter base.
   The blob (TPM2B private + public, with a small header: magic `ATP2`, version, SRK template,
   PCR mask, NV index) goes on the ESP at **`allternit/state.tpm2`**. It is not secret: only
   this TPM, with this PCR 7, can unseal it. Why a file and not a LUKS2 token: the installer
   writes the header once and PID 1 only reads it; a file on the ESP can be replaced on its own
   (a reseal after a db/dbx update) without rewriting both header copies and their seqid and
   checksums, and the header JSON area stays small.
2. **The recovery passphrase**: keyslot 0 (argon2id) that the installer always writes. Without a
   TPM the installer says so on the console and the passphrase is the only way in.

At boot PID 1 tries, in order (`tpm::unlock_order`, unit-tested):

| Situation | Order |
|---|---|
| `allternit/state.tpm2` on the ESP and a TPM | TPM unseal, then recovery passphrase |
| blob on the ESP, no TPM | recovery passphrase (`state: tpm not found ...`) |
| no blob, dev/CI image (TEST key in the initramfs, no release marker) | TEST key, then recovery |
| no blob, release image | recovery passphrase |

A sealed disk never falls back to the TEST key. Console lines: `state: tpm unseal ok`; on a
different PCR 7 (other Secure Boot keys, a changed db/dbx, Secure Boot off) `state: tpm policy
mismatch`; any other TPM error `state: tpm unseal FAIL (tpm rc 0x...)`. Then `state: recovery
passphrase needed (tty0, 3 tries)`: PID 1 asks on tty0 (and the console, for serial-only
machines) with echo off, derives the argon2id slot key with the header's parameters, decrypts
the keyslot area through a temporary read-only dm-crypt mapping, AF-merges the volume key and
checks it against the LUKS2 digest. Each try waits 120 s for input (5 s with `allternit.ci=1`).
After 3 failed tries: `state: recovery FAIL; running without state`. `state: luks open ok` is
printed only after a key passed the digest and ext4 was found behind dm-crypt. The key and the
passphrase are never printed or logged.

**Rollback counter.** The installer defines an NV counter index (`0x013A7E01`, owner range,
counter type, NV_DefineSpace / NV_Increment / NV_Read) and seals its value at install time as
the base. After an unseal PID 1 prints `tpm: rollback floor=N` (counter minus sealed base).
Enforcing it (refuse an older version, increment on a newer one) is the updater's job (step 148).
If the owner hierarchy has a password or NV is full, the seal goes on without a counter.

**Release images.** `mkimage --release` does not put the TEST key in the initramfs and writes
`/etc/allternit/release`; PID 1 then never takes the TEST key path. The image's own state stays
closed (it is formatted with the build's TEST key and has no argon2id keyslot); a release install
writes a fresh state. `--release` refuses `--skip-kernel`. Dev and CI images keep the TEST key.

**Kernel.** The TPM needs the kernel's TPM drivers (`CONFIG_TCG_TPM`, `CONFIG_TCG_TIS`,
`CONFIG_TCG_CRB`) in `image/kernel/*.config`; they are not there yet (step 147 adds them with
swtpm in CI). Without them there is no `/dev/tpmrm0` and both sides fall back to the passphrase.

Not checked on a real TPM or swtpm yet: step 147 boots the installed disk with swtpm, expects
`state: tpm unseal ok`, and a negative boot with a different db key expects `state: tpm policy
mismatch` and the recovery prompt, never `state: luks open ok`.

## Provenance, Secure Boot, reproducibility (step 31)

Tooling: `os/provenance/provenance.sh` (`keygen`, `sbom`, `manifest`, `verify`, `retarget`,
`enroll`). Needs openssl 3, jq, sbsign, virt-fw-vars (CI installs them).

- **Keys are TEST keys, made fresh per build, and never committed.** `keygen` writes an
  Ed25519 update-signing key (`update-sign.pem`) and Secure Boot PK/KEK/db keys + RSA certs
  into `os/target/image/keys/` (ignored by git, never uploaded). Only `keys/public/` (certs,
  `update-pub.pem`, raw `update-pub.key`) is copied to `os/target/image/provenance/`. The old
  AllternitOS repo leaked Secure Boot `*.key` files and an `update-seckey.pem` into history;
  `os/provenance/.gitignore` and the CI Verify step (no private key in the upload folder)
  keep that from repeating. A real release key is a later decision (GitHub Actions secret or
  an offline signer): swap `update-sign.pem` and the public half at image build.
- **Signed manifest per slot**: `manifest-a.json` / `manifest-b.json` + `.sig`: schema,
  version, slot, image sha256 + size, dm-verity root + salt + data blocks, UKI sha256, SBOM
  sha256. Compact JSON with sorted keys, raw 64-byte Ed25519 signature over those exact
  bytes. They sit on the ESP in `allternit/`; PID 1 verifies the booting slot's manifest with
  the public key baked into the initramfs and takes the verity parameters from it
  (`manifest: ok slot=a version=...`); a bad manifest fails the slot and falls back like a
  verity failure. This replaces the verity params on the UKI command line: there is one UKI,
  it never changes for a slot update, and each slot is vouched for on its own.
  TODO: anti-rollback (monotonic version counter in a UEFI variable / TPM).
- **SBOM**: `provenance/sbom.spdx.json` (SPDX 2.3): kernel version, tarball sha256, kernel
  config hashes; llama.cpp tag b12823 + commit + built binary sha256; the GGUF sha256; each
  Rust binary's sha256 with the crates it links, resolved by `cargo tree` from `Cargo.lock`
  (now committed) with crates.io checksums.
- **Secure Boot**: the UKI is signed with `sbsign` (db key). `qemu-boot.sh` enrolls the TEST
  PK/KEK/db into a copy of the OVMF vars with `virt-fw-vars`, boots the Secure Boot OVMF
  (`OVMF_CODE_4M.secboot.fd`, SMM on, secure pflash), and PID 1 prints `secureboot: enabled`
  from the EFI `SecureBoot` variable (efivarfs; kernel `CONFIG_EFIVAR_FS=y`). Negative case:
  `qemu-boot.sh --unsigned-uki` puts the unsigned UKI on the ESP; firmware must print
  `Access Denied` and PID 1 must never start. Not covered: a real TPM, measured boot,
  shim/MOK, key rotation.
- **Update refusals**: `qemu-boot.sh --refused-update` runs the real updater with an image
  that does not match its manifest, a manifest changed after signing, a manifest signed by
  another key, and no manifest at all; each must be refused with the reason and leave the
  boot state alone. `--bad-update` now installs a VALIDLY signed update whose verity root is
  wrong, so the fallback path is still tested.
- **Reproducibility**: `SOURCE_DATE_EPOCH` = the git commit time; ext4 UUID, directory hash
  seed, verity salt, GPT GUIDs and the FAT volume id derive from the commit; mke2fs uses
  `E2FSPROGS_FAKE_TIME`; tree mtimes are set to `SOURCE_DATE_EPOCH`; Rust paths are remapped;
  the initramfs file list has a fixed order. mkimage builds slot A twice from the same tree
  and fails if the sha256 differs (`--skip-repro-check` to skip; result in
  `provenance/reproducibility.txt`). Scope: two builds of the same commit with the same key
  make identical slot images. Not reproducible, by design or not yet: the TEST keys differ per
  run (the public key is inside the slot, so slots differ across runs unless the key dir is
  kept), the LUKS2 state (random header salts), and the kernel (embeds the initramfs and the
  key; kernel build determinism is not asserted). `mke2fs -d` copies directory entries in
  readdir order; if CI shows that flaking, the fix is building the tree through a sorted tar.

## Targets: vm and pc (step 32)

`mkimage.sh --target vm|pc` (default `vm`). Both targets share the PID 1, services, A/B slots,
dm-verity, LUKS2 state, signed manifests and Secure Boot path; they differ in the kernel config,
the firmware and the console.

| | `vm` | `pc` |
|---|---|---|
| Kernel config | `image/kernel/x86_64-vm.config` | `image/kernel/x86_64-pc.config` (the VM config plus drivers; mkimage fails if a VM line is dropped, except `CONFIG_VT`) |
| Disk, NIC | virtio-blk, virtio-net | NVMe, AHCI/SATA, USB mass storage; e1000e, igb, igc, r8169; Wi-Fi iwlwifi (mvm) and mt7921e |
| Input, display | none (serial) | USB xHCI/EHCI/OHCI/UHCI + HID, PS/2; simpledrm/efifb, i915, amdgpu, bochs (QEMU VGA); VT + framebuffer console |
| Firmware | none | pinned linux-firmware blobs, see below |
| Console | `ttyS0` | `tty0` + `ttyS0` |

**No kernel modules.** PID 1 has no module loader, so every driver in the PC config is built in
(`=y`) and `CONFIG_MODULES` stays off. Adding a module later needs a loader in PID 1 first.

**Partitions by name.** The disk layout is the same, but a PC disk is `/dev/nvme0n1` or
`/dev/sda`, not `/dev/vda`. PID 1 reads each partition's GPT name (`esp`, `system-a`, `system-b`,
`state`) from sysfs and makes `/dev/vda1`..`/dev/vda4` symlinks to the real devices when `/dev/vda1`
does not exist (`link_partition_aliases` in `init/src/linux.rs`; the VM boot is unchanged). It logs
`init: partition state: /dev/vda4 -> /dev/sda4`. With two disks that carry these names, the first
found wins (TODO: match the disk the UKI booted from).

**Firmware** (`image/firmware/`). `LINUX_FIRMWARE` pins one linux-firmware tag (`20261019`) with
the tarball sha256 kernel.org publishes; `MANIFEST` lists the globs per group (iwlwifi, mt7921,
r8169, i915 DMC, amdgpu) and the licence file WHENCE names for each. `fetch.sh` checks the
tarball sha256 before it reads anything, stages each blob xz-compressed
(`CONFIG_FW_LOADER_COMPRESS_XZ`), and writes `firmware.list` (sha256 of each upstream blob),
`groups.tsv` and the licence texts. The tree is in `/lib/firmware` of the initramfs (built-in
drivers probe before the slot is mounted) and of the system slot (loads after the switch), and the
licences are in `/usr/share/licenses/linux-firmware`. The SBOM gets the tag + tarball sha256, one
package per group with a hash of its file list, and each licence as a `LicenseRef` with the text.
The tree is capped by `FW_MAX_MB` (UKI size follows it); the PC ESP is sized to the UKI.
Bluetooth (Intel `ibt-*`, Realtek `rtl_bt/*`) is in `MANIFEST` since step 137a. Not included: GuC/HuC, other AMD families, `regulatory.db` (Wi-Fi uses the built-in
world regulatory domain). Add a line to `MANIFEST` for more.

**Boot to the shell.** On the PC target the shell service is the same boot shell loop as the VM
(`shell/`), writing to `/dev/console`: the screen (tty0) when the PC has no serial port, the
serial line when it has one (and always in CI, where the log is the evidence). The Gizzi TUI is
the next step, not in this build: the Gizzi binary is a Bun-compiled glibc executable
(FINDINGS-stage2.md), and this image has no glibc, no ICU data, no terminfo and no CA bundle in
the slot, plus no keyboard-reading TTY service in init. First step later: a glibc runtime layer
in the slot (built from a pinned source, verity-covered like the rest), `tty1` with a login-less
`[[service]]` that runs `gizzi` on `/dev/tty1`, and a `tty` field in the service table.

**Wi-Fi is driver + firmware only.** Nothing in the image brings a Wi-Fi link up (no wpa_supplicant
or iwd). Wired NICs are probed (the kernel logs the link) but init only brings loopback up, as on the VM: no NIC gets an address yet.

**Userland additions (step 137a, `userland/PACKAGES`).** `bluez` (the init service for
`bluetoothd --nodetach`, root, after dbus, goes into the desktop init config in step 141; no
service file exists on this branch), `mesa-vulkan-drivers` + `libvulkan1` (adds libllvm19: image size grows
by roughly 100 MB or more, read `sizes.txt` from the os-userland run) and `alsa-utils` (`amixer`). Nothing runs dpkg postinst; the
kernel config has no `CONFIG_BT` yet, so Bluetooth stays inert until the kernel gets btusb/btintel/btrtl
(not part of this step).

**GPU userland** is separate: see `image/drivers/README.md` (Vulkan Mesa first, NVIDIA optional).

**Vulkan model server (step 152).** The desktop image carries `llama-server-vulkan` (dynamic glibc, built in a
debian:trixie container on the userland snapshot by `model/build-llama-vulkan.sh`) beside the static CPU build.
The `model` service runs `model/model-start.sh`, which asks `llama-server-vulkan --list-devices` and starts the
Vulkan build on a real GPU, else the CPU build, logging `model backend=<vulkan|cpu> device=<name>`. Software
Vulkan (lavapipe/llvmpipe) is used only when the kernel command line has `allternit.ci=1` (CI gate: `model
backend=vulkan device=llvmpipe`). NVIDIA is held (legal gate); real AMD/Intel GPUs: not checked.

**Real hardware: not checked.** CI boots the PC image on emulated PC devices: `qemu-boot.sh
--disk-bus ahci|nvme` (q35, e1000e, qemu-xhci + usb-kbd + usb-mouse, std VGA, OVMF Secure
Boot enforcing). Real NVMe/SATA/Wi-Fi/GPU behaviour is unverified until a PC runs it.

**Model service runs the pack (step 155).** `model/model-start.sh` reads `/state/models/registry.json`. With a
registry it starts ONE `llama-server` in router mode (llama.cpp b12823) on the same 127.0.0.1:8080:
`llama-server --models-preset /tmp/allternit-models.ini --models-max 4 --host 127.0.0.1 --port 8080 --jinja ...`
(the caller's `-m` is dropped; `run_server()` still picks Vulkan or CPU). The preset has one section per pack
role (`[router]`, `[router.fast]`, `[embedder]`, `[judge]`, `[coder]`, ...), so a request names the role:
`"model": "router"` in `/v1/chat/completions`, `"model": "embedder"` in `/v1/embeddings`. Resident roles
(`router.fast`, `router`, `embedder`; one per weights file, so `judge`, which shares the router file, is
on demand) get `load-on-startup = true`; the rest are listed and load on first use (LRU, 4 at once). The
embedder section sets `embedding = true`, so no second server is needed. No registry, an empty or unreadable
one, or 3 failed router-mode starts in one boot: the baked Qwen2.5-0.5B serves exactly as before. After its
boot tool call (`shell-tool-call ok`, the shell sends `"model": "router"` via `ALLTERNIT_MODEL_NAME`) the shell
probes every resident model and logs `pack: slot <role> ok`, then `pack: embed ok dim=<n>` for the embedder;
a failure logs `pack: slot <role> FAILED: ...` and never stops the shell. allternit-api reads
`LOCAL_ENGINE_URL` (OpenAI-compatible local engine proxy) and `ALLTERNIT_EMBED_URL` + `ALLTERNIT_EMBED_MODEL`
(memory index embeddings), set to the model service in `desktop/init.desktop.toml`.
CI: `model/pack/ci-fetch.sh` downloads and hash-checks the subset (router, router.fast, embedder, about
2.45 GB, cached by `base.toml`'s hash) and `mkimage --pack-models DIR` installs it into `/state/models/a`
with `allternit-pack install --no-admit` (CI images only). The full pack, and a real GPU, are not checked.

## Installer (step 142)

`install/` (crate and binary `allternit-install`) puts AllternitOS from the running medium
(a live USB, step 143) onto an internal disk. Linux only. Pure logic and its unit tests are in
`install/src/disk.rs`; `install/src/main.rs` does the I/O.

```sh
allternit-install list [--allow-removable]
allternit-install install --target /dev/nvme0n1 [--passphrase-fd N] [--person-proof-fd M] [--allow-removable]
allternit-install auto        # CI only, see below
```

**The live medium is never a target.** The installer finds the disks the system runs from:
the disk under `/` (through the dm-verity device's `slaves/` in sysfs), the disk holding the
partition mounted at `/run/esp`, the disks behind PID 1's `/dev/vda1..4` partition aliases, and
`root=` if the command line has one. `list` and `install` skip those, plus loop, ram, zram,
`dm-*` and optical devices, removable disks unless `--allow-removable` is given, and any disk
with a mounted or held partition. If the running medium cannot be found at all, nothing is
listed and every install is refused. The target is also opened with `O_EXCL`.

**Order of work.** Everything that can fail is checked before the first write: target filter,
source partitions (the ESP mounted at `/run/esp`, and `system-a`/`system-b` on the same disk by
GPT name), the running slot (dm name of `/`, else the boot state), sizes (the target ESP and
slots are exactly the source sizes; the state takes the rest and must hold the 16 MiB LUKS2
area plus at least 256 MiB; any mismatch or misaligned size is a refusal), `mkfs.ext4` in the
userland, the passphrase, and admission. Then:

1. A fresh GPT: protective MBR, primary and backup headers with CRC32, partitions `esp` (EF00),
   `system-a`, `system-b`, `state` (8300), the names and type GUIDs mkimage.sh writes, 1 MiB
   aligned, random unique GUIDs. After `BLKRRPART` every partition must come back with its GPT
   name and exact size, or the install stops.
2. Raw block copies of the ESP, `system-a` and `system-b` from the running medium, each checked
   by a read-back sha256. Each slot is copied from its own source slot, so its dm-verity root
   hash and its signed manifest on the ESP stay valid.
3. The new ESP's `allternit/bootstate`: the running slot, `tries=0`, `confirmed=1`. If the live
   ESP carries `allternit/install/BOOTX64.EFI` (the UKI for an installed disk), it replaces
   `EFI/BOOT/BOOTX64.EFI` on the target.
4. A new LUKS2 state written by the installer itself (no cryptsetup): a fresh random 64-byte
   volume key, aes-xts-plain64, data at 16 MiB (as mkimage.sh), a pbkdf2-sha256 digest (the one
   PID 1's `luks.rs` checks), and keyslot 0: argon2id (time 4, memory a quarter of available RAM
   between 64 MiB and 1 GiB, 1 lane) from the passphrase, LUKS1 AF split with 4000 stripes,
   encrypted through a temporary dm-crypt mapping over the keyslot area and read back. Then ext4
   through dm-crypt with the volume key (`mkfs.ext4 -L state`).
5. `install: done target=/dev/X`.

The volume key and the passphrase are never printed and are zeroed after use.

**Admission (D10).** Install is irreversible and human-only, and os/authority is its kernel.
Before writing, the installer reads the person proof from `--person-proof-fd` and sends a framed
`admit` for `os.install:<disk>` (the bare disk name, e.g. `os.install:nvme0n1`) to
`/run/allternit/authority.sock`; it proceeds only on `ALLOW` (it prints
`install: authority ALLOW action=os.install:<disk>`). A missing or malformed proof, `DENY`, an
error or no authority are refusals (`install: FAIL authority ...`). The proof is a device passcode
proof bound to this disk (see the authority section): Desktop main asks for the passcode,
allternit-api checks the proof and hands it to PID 1 over init.sock, and PID 1 runs the installer
as root with the passphrase fd and the proof on its own pipe (see "Power and control socket").

**CI-only bypass.** With both `allternit.install=auto` and `allternit.ci=1` on the kernel command
line, the authority check is skipped (logged), `auto` picks the only candidate disk, and keyslot 0
uses a fixed TEST ONLY passphrase in the source (`allternit-ci-TEST-ONLY-install`) so CI can check
the header with `cryptsetup`. `allternit.install=` without `allternit.ci=1` is refused. Never build
a user image with either flag.

**Step 146:** after the state is written, the installer seals the volume key to the TPM when
there is one and writes `allternit/state.tpm2` on the new ESP (or removes a copied one when there
is none); PID 1 unseals it, or asks for this keyslot's passphrase (see "State key: TPM and
recovery").
Step 143: every slot carries `/usr/lib/allternit/allternit-install` (linked at `/usr/bin/`), and
`mkimage --mkfs-ext4 F` adds a static mke2fs as `/usr/lib/allternit/mkfs.ext4` (linked at
`/usr/sbin/`). `mkimage --target pc --live` builds the live medium (`allternit.live=1
allternit.state=tmpfs` on the UKI: init mounts a 50%-of-RAM tmpfs at `/state`, logs `state: tmpfs ok size=N`, never touches LUKS or the TPM, nothing persists; `allternit.live=1` alone implies it, an explicit `allternit.state=none|tmpfs` wins; a second UKI for the installed disk at
`allternit/install/BOOTX64.EFI` on the ESP); `--ci-install` adds `allternit.ci=1
allternit.install=auto` and an installer service. CI job `boot-install` (gate G-install, steps
143 + 147) runs it with `qemu-boot.sh --install`: live USB + blank NVMe + swtpm, log
`install: done target=/dev/nvme0n1`, `cryptsetup luksDump`, then the NVMe disk alone
(`state: tpm unseal ok`, `slot: confirmed slot=a`) and a negative boot under another db key
(`state: tpm policy mismatch`, recovery prompt, never `state: luks open ok`). Real hardware:
not checked.

## Accounts

| Service | uid/gid | Notes |
|---|---|---|
| authority | 900 | owns `/run/allternit`; socket mode 0666 |
| model | 901 | private network namespace (`CLONE_NEWNET`), unix socket only at `/run/allternit/model/model.sock` (ADR-0006) |
| shell | 902 | home `/state/shell`; powers the machine off on a clean exit |
| loops | 904 (+ group 903) | heal loop (step 158); desktop image only, see "Event socket and heal loop" |

Service fields in `init.toml`: `name`, `path`, `args`, `uid`, `gid`, `env`
(`KEY=VALUE` strings), `restart` (`never`, `on-failure`, `always`), `netns`,
`after`, `poweroff_on_clean_exit`, `groups` (array of supplementary gid strings,
for example `["5", "44"]`, set with `setgroups` before `setgid`/`setuid`) and `tty` (an
absolute device path such as `/dev/tty1`: init opens it as the service's stdin, stdout and
stderr and makes it the controlling terminal with `setsid` + `TIOCSCTTY`) and `manual` (`true`:
not started at boot; PID 1 starts it only on request, today only `recovery-tui` through
`heal-desktop-fallback`).

Other init duties for desktop services: init creates `/run/user/<uid>` (mode 0700, owned by
the service) for every non-root service uid, mounts devpts at `/dev/pts` and tmpfs at
`/dev/shm`, writes `add` to every `/sys/devices/**/uevent` at boot (coldplug, so
libudev-zero and libinput see devices without udevd; best effort, the count is logged), and
copies its console status lines to `/run/allternit/boot.log`.

## Desktop image (steps 117–121)

`mkimage --desktop --userland DIR --desktop-dir DIR` builds the image that boots into D2. Without
`--desktop` the image is unchanged.

- **Layers in both system slots:** the pinned Debian 13 userland (`os/userland/resolve.sh` output; no
  dpkg, apt, perl or systemd; `packages.lock` pins every .deb by sha256), the released Allternit
  Desktop for Linux (`os/desktop/DESKTOP`, installed at `/opt/Allternit Desktop/`) and gizzi-code
  (`os/desktop/GIZZI`), both unpacked by `os/desktop/fetch.sh`. The SBOM gets one row per lock entry
  and per pin. Slot size = tree size + 1/8 + 64 MiB; inodes = files + 1/4 + 1024.
- **Services** (`os/desktop/init.desktop.toml`): `authority`, `model`, `shell` (no power-off on exit,
  so the window stays up), `dbus` (system bus), `seatd` (`SEATD_VTBOUND=0`)
  and `desktop` = `dbus-run-session -- cage -s -m extend -- "/opt/Allternit Desktop/allternit" --ozone-platform=wayland`
  (`--disable-gpu` and `WLR_RENDERER=pixman` on the vm target) as uid 903 with `ALLTERNIT_OS_HOST=1`.
- **Accounts:** mkimage writes `/etc/passwd` and `/etc/group` (the userland's install scripts never
  ran): video 44, audio 29, input 105, seat 106, messagebus 107, netdev 108, _chrony 109, desktop 903. mkimage stops if the
  toml's uid or groups disagree. The state partition gets `/desktop` (HOME, owned by 903).
- **Shell request socket:** init creates `/run/allternit/shell/` at boot (owner 903, group 902, mode
  0750). allternit-api (uid 903) binds `request.sock` there (mode 0660) and the shell (gid 902)
  connects through the group; `ALLTERNIT_SHELL_SOCK` overrides the path. allternit-api removes a
  stale file at that path only if it is a socket owned by its own uid, and the server still checks
  the peer uid (902 or root). It replaces the old 0666 socket in `/tmp`.
- **CI:** the `boot-desktop` job in `os-image.yml` builds this image, boots it in QEMU with virtio-vga,
  keyboard and tablet, waits for READY, then takes a QMP screendump every 5 s (up to 180 s) until the
  screen has more than 128 colours (the firmware logo alone has 66), and uploads `d2-screendump.png` with the serial log (gate G4a).
  The `boot` job also uploads the plain vm disk as `os-disk-vm` (qcow2) for the Incus check
  (`os/image/incus/aos-test.sh`).
- **Network and time (step 128b, decision D5):** configs from `os/net/` are installed at
  `/etc/dhcpcd.conf`, `/etc/iwd/main.conf`, `/etc/chrony/chrony.conf`, with the hooks
  `/usr/lib/allternit/net-console` and `time-console`; `/etc/resolv.conf` links to
  `/run/allternit/resolv.conf` and `/var/lib/dhcpcd` to `/run/dhcpcd` (read-only root). Services:
  `dhcpcd -B` (foreground, so `net: up iface=<i> addr=<a>` reaches the console), `iwd` (after
  `dbus`; `STATE_DIRECTORY=/state/iwd`; root), `chronyd -d` (root) and the one-shot `time-console`
  (after `chrony`, prints `time: synced`). `dbus`, `dhcpcd`, `iwd` and `chrony` start through
  `/usr/lib/allternit/net-prep`, which makes `/run/dbus`, `/run/allternit`, `/run/chrony`,
  `/run/dhcpcd`, `/state/iwd` (0700) and `/state/chrony`, then execs the real command.
- **D-Bus policy for Wi-Fi:** `os/net/dbus-allternit.conf` is installed at
  `/usr/share/dbus-1/system.d/allternit.conf`: root owns `net.connman.iwd`; the desktop user (uid 903,
  which runs allternit-api) may call iwd and receive iwd's calls on the Agent object the Wi-Fi routes
  register. The user is also in group `netdev` (gid 108), which iwd's own policy file is expected to
  allow; the explicit policy does not depend on that.
- **Machine id:** `/etc/machine-id` links to `/run/allternit/machine-id`; `net-prep` creates a random
  32-hex id in `/state/machine-id` on the first boot (kept across reboots, never in the image) and
  copies it there. If the state partition is not writable the id is created in `/run` and lasts until
  reboot. `/var/lib/dbus/machine-id` links to `/etc/machine-id`.
- **Boot gates:** after READY `qemu-boot.sh --desktop` requires `net: up iface=<i> addr=10.0.2.15`
  (QEMU user net, up to `NET_WAIT` = 60 s). `time: synced` (up to `TIME_WAIT` = 60 s) is reported in
  `d2-screendump.txt` (`net_time=`) and the job summary but gates only with `REQUIRE_TIME_SYNC=1`,
  because the runner's outbound NTP is not known.

- **Hardware gates (step 141, vm target):** the job builds with `mkimage --desktop --ci` (kernel
  command line `allternit.ci=1 allternit.ci.suspend=1`: init suspends once, 10 s after READY) and
  boots QEMU with `intel-hda` + `hda-duplex`, `virtio-vga,max_outputs=2` and an swtpm TPM 2.0
  (`tpm-tis`). Services `hwcheck` (oneshot, prints the `hw:` lines, after coldplug and before cage)
  and `bluetoothd` (`--nodetach`, root, after dbus) are in `init.desktop.toml`. Gates in order:
  1. QMP `system_wakeup` with ACPI S3 in the CI guest until `power: resumed` (after `power: suspending`);
  2. two QMP screendumps, `head` 0 and 1 (`d2-screendump.png`, `d2-screendump-head1.png`), both with
     more than 128 colours;
  3. serial lines `hw: audio cards=1`, `hw: drm outputs=2`, `hw: input keyboard=1 pointer=1`,
     `hw: tpm present=1`;
  4. last, QMP `system_powerdown` must print `init: power key`.
  Both PNGs and the serial log are uploaded as `os-desktop-boot`. Battery, backlight, real Bluetooth
  and speakers are written as "not checked (no PC)" in the job summary.
- The machine ID is generated on first boot and kept on the state partition.

## Power and control socket

- **Power key.** A thread opens every `/dev/input/event*` device that reports `KEY_POWER`
  (code 116; the ACPI button driver delivers it as an input event) and polls them without
  blocking. A press prints `init: power key`, then the clean shutdown path above.
- **Suspend.** On a `suspend` request init writes `freeze` (s2idle) to `/sys/power/state`,
  or `mem` if `freeze` is not offered, and prints `power: suspending` before and
  `power: resumed` after the write returns. Services keep their processes; they are not
  stopped. If neither state is offered, init logs it and does nothing.
- **Control socket** `/run/allternit/init.sock` (unix stream, mode 0660, owner root, group
  903 = the desktop group). Peer uid comes from `SO_PEERCRED`; uid 0, 903 and 904 (loops) are
  served, any other uid gets `denied`. One request line per connection: `poweroff`,
  `reboot` or `suspend` get `ok` and init then acts; anything else gets `unknown`. Per verb:
  the heal verbs (`heal-desktop-fallback`, `heal-clear-cache`, `pack-switch`) are for uid 904 and
  root only, every other verb for uid 903 and root only; the wrong uid gets `denied`.
- **Install verb (D10).** allternit-api runs as uid 903 and cannot write disks, so PID 1 runs
  `allternit-install` as root for it. Request: one `sendmsg` with the line
  `install <disk> <osp1 proof>` (bare disk name; the proof is bound to `os.install:<disk>`) and
  exactly one fd in `SCM_RIGHTS`: the read end of a pipe holding the recovery passphrase. The
  passphrase is never in argv, the environment or a log. First reply line: `ok`, `denied`,
  `unknown` (malformed line), `nofd` (no single fd attached), `busy` (one install at a time),
  `unsupported` (no `/usr/bin/allternit-install`) or `failed <reason>`. After `ok`: every installer
  stdout line as `log <line>` (also on the console), then `exit <code>` or `exit signal <n>`.
  PID 1 starts `allternit-install install --target /dev/<disk> --passphrase-fd N
  --person-proof-fd M` (the proof on its own close-on-exec pipe; PID 1 does not judge it, the
  installer's `admit` does). The install runs on its own thread, the waitpid loop hands it the
  exit status, and a client that disconnects does not stop it. Code: `init/src/control.rs`
  (protocol, unit tests) and `init/src/linux.rs` (`recv_request`, `start_install`).
- **Device files.** At coldplug init sets group `video` (gid 44), mode 0664, on
  `/sys/class/backlight/*/brightness` and `/sys/class/rfkill/*/{soft,state}`, so the desktop
  user (in group 44) can set brightness and toggle radios. Logged as
  `init: coldplug: gave group video <n> backlight/rfkill files`.

No existing serial line changes and the READY gate is unchanged. Real power key, suspend,
backlight and rfkill hardware is unverified until a PC runs it (QEMU gates: plan step 141).

## Software update through init.sock and authority (step 151a)

allternit-api (uid 903) cannot write slots, so an update is applied as root by PID 1, the same
way an install is (D10). Routes (`cmd/allternit-api/src/os_host/update.rs`):

- `GET /api/v1/os/update`: `{ current_version, slot, confirmed, tries, channel, last_check, apply }`
  (`apply` is `{ state: idle|running|done|failed, version, channel, started_at, finished_at, slot,
  log, error }`). Running version and slot are read from the ESP (`bootstate`, `manifest-<slot>.json`).
- `POST /api/v1/os/update/check` `{ channel? }`: read-only; allternit-api fetches
  `<base>/<channel>/latest.json` (https only, http on `allternit.ci=1`), no proof, no root.
  200 `{ channel, current_version, latest_version, update_available, checked_at }`.
- `POST /api/v1/os/update/apply` `{ version, channel? }`: human-only. Needs
  `X-Allternit-Presence-Proof: v1.<expires>.<hmac>~osp1...` bound to `os.update:<version>` (Desktop
  main mints it after the passcode prompt). 202 `{ accepted, version, channel, receipt_id }`, then
  poll `GET /api/v1/os/update`. 403 `person_required` / `presence_invalid`, 409 `busy` / `not_newer`,
  501 `unsupported`. Every refusal writes a signed receipt. Restart stays `POST /api/v1/os/power/restart`.

init.sock verb: `update <channel> <version> <osp1 proof>\n` (no fd). Reply `ok | denied | unknown |
busy | unsupported | failed <reason>`, then `log <line>` per updater stdout line and `exit <code>`.
PID 1 runs `/usr/lib/allternit/allternit-update --fetch <channel> --expect-version <v>
--person-proof-fd N`; install and update share one root job (`busy`). The updater asks
os/authority to `admit` `os.update:<v>` (root only, fresh at most 60 s, single use, receipt) before it
downloads or writes anything, refuses a release whose version is not exactly `<v>`, and prints
`update: FAIL <reason>` on stdout when it stops. `os.update:<v>` is digits only.

## Model pack (step 154)

D13: the MODEL-STACK §10 8 GB pack is downloaded at first setup, not baked into the image. The
baked Qwen2.5-0.5B (`/state/model/model.gguf`, `model/MODEL`) stays the offline fallback.

**Manifest.** `model/pack/base.toml` (format in `pack/src/manifest.rs`): `schema`, `name`, integer
`version`, and one `[[model]]` per file with `name`, `roles` (a list: one model can serve two roles,
for example `["router", "judge"]` or `["vision", "gui"]`; each role belongs to one file),
`file`, `licence`, `gated`, `source`, `sha256`, `size`, `resident`, `optional`, `verified`. It is
signed exactly like a system update manifest (step 31): a raw 64-byte Ed25519 signature over the
file's bytes in `base.toml.sig`, checked against `/etc/allternit/update-pub.key` (TEST key in CI
images, the production key in release images). No new key and no new scheme. The pack's identity
is the SHA-256 of the manifest bytes (the *digest*). Step 153 filled the real values (Eoj accepted the
defaults as listed, 2026-12-20): every model is `verified = true`, with a Hugging Face URL pinned to
a repo commit, the exact size and the LFS sha256, all re-read from the HF API and a HEAD request.
`allternit-pack` still refuses to install any model with `verified = false`. The manifest is not
signed in the repo: `mkimage --desktop` signs it at image build (step 155) with the update-signing key
(`OUT/keys/update-sign.pem`: the TEST key on CI images, the release key with `--release`), raw Ed25519 over the
file's bytes, and installs `base.toml`, `base.toml.sig` and `/usr/lib/allternit/allternit-pack` in both slots.

**Models in the base pack** (all Apache-2.0 except Parakeet, CC-BY-4.0; none gated):

| roles | model (file) | bytes | when |
|---|---|---|---|
| `router.fast` | Qwen3.5-0.8B Q4_K_M | 532517120 | resident (replaces FunctionGemma 270M) |
| `router`, `judge` | Qwen3.5-2B Q4_K_M (the judge shares this file) | 1280835840 | resident |
| `embedder` | Qwen3-Embedding-0.6B Q8_0 (official Qwen GGUF; replaces EmbeddingGemma) | 639150592 | resident |
| `ocr`, `ocr.mmproj` | PaddleOCR-VL-1.5 + mmproj (official GGUF) | 935768992 + 881770496 | on demand |
| `vision`, `gui`, `vision.mmproj` | Holo-3.1-4B Q4_K_M + mmproj-f16 (licence from the HF tag only) | 3066386464 + 672424256 | on demand |
| `coder` | Qwen3.5-4B Q4_K_M | 2740937888 | on demand |
| `asr` | Parakeet 110M q4_k | 78143296 | optional |
| `tts` | Kokoro-82M int8 ONNX | 92361116 | optional |

Resident 2452503552 bytes; default pack 10749791648; with ASR + TTS 10920296060. MODEL-STACK §10's
"9-10 GB" is about 1 GB low once both projectors are counted. Not yet evaluated: the 0.8B router's
function-calling accuracy and the embedder's retrieval quality (PACK-SOURCES-153 note 1).

**CLI** (`allternit-pack`, runs as root):

| verb | does |
|---|---|
| `verify [--json]` | signature, then schema; prints every model's source, licence, size, hash (`--json` for allternit-api, step 156a). Read-only. |
| `plan [--only R,..] [--optional]` | verify + the disk rule for the inactive slot. Read-only. |
| `fetch` | admission, verify, disk rule, then each model into the inactive slot, then `complete.json`. |
| `install` | `fetch`, then `switch` to that slot (first setup). |
| `switch [--slot a\|b]` | point `registry.json` at a complete slot (default: the other one). This is also the rollback. |
| `status` | registry and both slots as JSON. |

`--only router,embedder` picks models by role (a role also picks its sub-roles, `router` picks
`router.fast`); CI uses that subset. `--optional` adds ASR/TTS. A `gated` model needs
`--accept-gated` (the person accepted its terms on the Models screen).

**Disk rule.** Free space on `/state` must hold the bytes still to download plus a margin of
max(1 GiB, 10 % of those bytes), counting partial downloads already in the slot and files of an
older pack that will be removed. Otherwise `pack: FAIL not enough disk ...` before any download.

**Download.** https only (plain http only with `allternit.ci=1`), ureq + rustls like
`allternit-update --fetch`. Each file goes to `<file>.part`; a rerun hashes the partial from disk
and resumes with `Range: bytes=<len>-` (a server that ignores Range restarts the file from 0). The
SHA-256 is computed while the bytes stream; a file longer than its signed size or with another
hash is refused and its partial deleted. Only a matching file is renamed into place.

**On-disk layout** (state partition, LUKS):

```
/state/models/registry.json   active slot's role map, replaced atomically (tmp, fsync, rename)
/state/models/a/              slot a: pack.toml, pack.toml.sig, <file>s, <file>.part while
                              downloading, fetching.json {digest}, complete.json (written last)
/state/models/b/              slot b, same layout
```

`fetch` only writes the slot the registry does not name (slot a on first setup), so the running
models are never touched. It removes `complete.json` first, so a cut leaves a slot `switch`
refuses. `switch` re-verifies the slot's signed manifest, checks `complete.json` names that digest
and every listed file has its signed size. A pack version below the active one is refused (switch
back to the old slot instead). Directories are 0755 and files are readable by the model service
(uid 901): the weights are not secret, and LUKS protects `/state`.

**registry.json** (schema 1, read by the model service in step 155):

```json
{ "schema": 1, "active": "a", "previous": null, "switched_at": 1800000000,
  "pack": { "name": "base", "version": 1, "digest": "<sha256 of base.toml>" },
  "fallback": "/state/model/model.gguf",
  "roles": { "router": { "model": "qwen3.5-2b", "path": "/state/models/a/qwen3.5-2b-q4.gguf",
                         "resident": true, "sha256": "...", "size": 1400000000, "licence": "..." },
             "judge":  { "...": "same model and path as router" } } }
```

A role that is not in `roles` (not installed, or left out by `--only`) uses `fallback`. No
registry file means no pack: the model service runs the fallback alone.

**Admission (D10).** `fetch` and `install` ask os/authority to `admit`
`os.pack.install:<digest>` (64 lowercase hex) with a person proof bound to that action
(`--expect-digest <digest> --person-proof-fd N`, the way PID 1 runs allternit-update), before
anything is downloaded, and refuse a manifest whose digest is not the one approved. Root peers
only, proof at most 60 s old, single use, and every ALLOW and DENY is a signed chained receipt.
`--no-admit` is for CI and image builds and prints `pack: no authority admission`; with neither,
the command refuses.

*Why a person proof, although a pack install is not irreversible:* it downloads about 10.7 GB (10749791648 bytes; ASR + TTS add 170504412 more) over
the person's network (possibly metered) and fills their disk, and it changes which weights act as
the OS's router, judge and coder, which decides what tool calls get proposed. That is the same
weight as a software update, which needs a proof. The person is at the screen anyway (first setup
shows source, licence, size and hash of every model before "Download"), so the cost is one
passcode prompt, and the proof binds their approval to the exact manifest they were shown: a
different or later manifest needs a new approval. `switch` needs no proof: it only re-activates a
slot whose manifest was already admitted and whose signature it checks again; it is root only.

### Pack routes and the init.sock `pack` verb (step 156a)

allternit-api (uid 903) cannot write `/state/models`, so a pack install runs as root through PID 1,
the same way an update does. Routes (`cmd/allternit-api/src/os_host/pack.rs`, mounted with the other
`/api/v1/os/*` routes on the OS image only):

- `GET /api/v1/os/pack`: 200 `{ supported, manifest, manifest_error, active, target_slot, slots,
  progress, job }`. `manifest` is `allternit-pack verify --json` (`name, version, digest, action,
  models[]` with each model's `name, roles, file, licence, gated, source, sha256, size, resident,
  optional, verified`) plus `installed` and, per model, `downloaded_bytes` and `state`
  (`missing|partial|ready`); `null` with `manifest_error` when the manifest does not verify.
  `active` is the registry (`active, previous, switched_at, pack`) or `null`. `progress` is
  `{ total_bytes, downloaded_bytes }` for the target slot (optional models count only when the
  running job asked for them). `job` is `{ state: idle|running|paused|done|failed, digest, optional,
  started_at, finished_at, log, error: { code, message } | null }`. Read-only, no proof: the
  manifest comes from running `verify --json` as uid 903 (`/etc/allternit/pack` is world-readable),
  progress from `/state/models`, which init creates 0755 and `allternit-pack` fills with 0755
  directories and world-readable files.
- `POST /api/v1/os/pack/start` `{ digest, optional?, accept_gated? }`: human-only. Needs
  `X-Allternit-Presence-Proof: v1.<expires>.<hmac>~osp1...` bound to `os.pack.install:<digest>`
  (Desktop main mints it from the digest in the body). 202 `{ accepted, digest, optional,
  receipt_id }`, then poll `GET`. 400 `invalid_digest`, 403 `person_required` / `presence_invalid`,
  409 `busy`, 501 `unsupported`. Every refusal writes a signed receipt. A job ends `failed` with
  `error.code` `authority_refused`, `insufficient_disk`, `pack_refused` or `pack_failed`.
- `POST /api/v1/os/pack/pause`: 200 `{ paused: true }`; 409 `not_running`; 501 `unsupported`.
  No proof. **Resume = `start` again** (a fresh passcode proof): the fetch continues from the
  `.part` files with HTTP Range.

init.sock verbs (`control.rs`):

```text
pack <digest> <osp1 person proof> [optional] [gated]\n   (no fd)
  reply: ok | denied | unknown | busy | unsupported | failed <reason>
  after ok: "log <pack stdout line>" per line, then "exit <code>" | "exit signal <n>"
pack-pause\n
  reply: ok (SIGTERM sent to the running pack job) | idle | denied | unknown
```

`<digest>` is 64 lowercase hex; the proof is bound to `os.pack.install:<digest>`; `optional` adds the
ASR/TTS models; `gated` records that the person accepted the gated models' terms. PID 1 runs
`/usr/lib/allternit/allternit-pack install --expect-digest <digest> --person-proof-fd N [--optional]
[--accept-gated]` as root through the shared `run_job`, so install, update and pack are mutually
`busy`. `pack-pause` only signals a pack job (never an install or update); the paused job's
connection ends `exit signal 15`, and allternit-api reads that as `paused` (not `failed`) when it
asked for the pause. Rollback is the `pack-switch <a|b>` verb (step 158, heal loop only, no proof);
see "Event socket and heal loop". Desktop main mints the bound proof for `POST /api/v1/os/pack/start`
(`presence.ts`, `osPackPresenceProof`).

Not yet wired (later steps): putting `allternit-pack` at `/usr/lib/allternit/` and the signed
manifest at `/etc/allternit/pack/` in the image (with step 155), the Models onboarding step and
Control Center status (156b), and the model service reading `registry.json` (155).

## Event socket and heal loop (step 158)

**Event socket.** PID 1 binds `/run/allternit/events.sock` (unix stream, 0660, owner root, group
903, like init.sock) before it starts services. Subscribers: uid 0, 903 and 904 (`SO_PEERCRED`);
any other uid is closed without a line. Subscribers only read. PID 1 writes one JSON object per
line (`init/src/events.rs`, unit tests there):

```text
{"v":1,"seq":<n>,"mono_ms":<ms since PID 1 start>,"at":<unix secs>,"kind":"<kind>",...}
service_exit     name, code|null, signal|null, uptime_ms, restart     (every service exit)
service_restart  name, pid, ok                                        (every restart attempt)
slot             state booting|confirmed|rollback, slot, from|null, reason|null, tries|null
disk_low         mount, free_bytes, total_bytes, free_pct    (/state < 10 % or < 512 MiB free;
                                                              sampled every 30 s, repeated <= 10 min)
memory_pressure  source psi|meminfo, some_avg10|null, full_avg10|null, available_bytes|null,
                 total_bytes|null    (PSI some avg10 >= 20, else MemAvailable < 10 %; <= 5 min)
heal             action, ok, detail  (an act PID 1 did for the heal loop)
dropped          count               (seq 0: this subscriber fell behind and lost count lines)
```

Use `mono_ms` for time windows (`at` jumps when chrony syncs the clock). A new subscriber first
gets the last 64 events (so the boot's slot events reach a service that starts later; dedupe by
`seq`), then live ones. Each subscriber has its own queue of 256 lines; when it is full the oldest
line is dropped and counted (`dropped`), so a slow reader never blocks PID 1. Publishing is a
queue push under a mutex, with no I/O; each subscriber has its own writer thread with a 2 s send
timeout, and a reader that hangs up or stalls is dropped. At most 8 subscribers.

**allternit-loops** (`loops/`, `/usr/lib/allternit/allternit-loops`) runs as uid/gid 904 with
supplementary group 903 (only so it can connect to the two root:903 sockets; the uid checks are
the real gate). It cannot write anything outside `/state/loops` and `/state/inbox`; every act goes
through PID 1. Heal decisions are pure (`loops/src/heal.rs`, unit tests there):

1. **Desktop fallback.** `desktop` crashes (non-zero exit or signal) 3 times within 5 minutes ->
   `heal-desktop-fallback`. PID 1 marks `desktop` held (never restarted until reboot), sends
   SIGTERM to its whole process tree (dbus-run-session, cage, Electron; pids checked against their
   start time), SIGKILL after 5 s, then starts the `manual` service `recovery-tui` and prints
   `heal: desktop fallback <tty>` (`tty1` for `/dev/tty1`). Once per boot. The loop writes an
   inbox item `heal.desktop_fallback`.
2. **Low disk.** `disk_low` -> `heal-clear-cache` (at most every 30 min). PID 1 runs
   `allternit-loops clear-cache` as root in the shared root-job slot (never beside an install,
   update or pack download). Allowlist, nothing else is ever deleted: `.part` files older than 7
   days in a pack slot that is not active; `/state/desktop/.cache/*`;
   `/state/desktop/.config/<app>/{Cache,Code Cache,GPUCache,DawnCache,DawnGraphiteCache,DawnWebGPUCache,GrShaderCache,ShaderCache}`;
   `/state/tmp/*` older than 1 day. No path with a symlink in its directory chain. The model
   files run as root; it then drops to uid 903 for the desktop and tmp trees, so a link planted
   there is never followed as root. Prints `heal: cache freed bytes=<n> files=<n> models=<n>
   desktop=<n> tmp=<n>`.
3. **Pack rollback.** Every 5 min, and when `model` crashes 3 times in 5 min: if registry.json
   names a `previous` slot and the active slot has no `complete.json`, a role file is missing or
   not its signed size (sizes, not hashes), or the model service is failing ->
   `pack-switch <previous>`; PID 1 runs `allternit-pack switch --slot <previous>` as root, which
   re-checks that slot's signature and sizes. Logs `heal: pack rollback slot=<x> from=<y>
   reason=<r>`, then `heal: pack rollback ok slot=<x>`. Once per boot (two broken slots never
   flap). Inbox item `heal.pack_rollback`. After the switch the model service picks the new
   registry up on its next start (step 155 owns the reload).

**Admission.** Heal actions need no `admit`: a fallback stops one installed service and starts
another, a cache clear deletes allowlisted regenerable files, and a rollback re-activates a slot
whose manifest was admitted at install (the same reason `allternit-pack switch` needs no proof).
New code or weights (update, pack install, step 159's promotions) always go through os/authority
`admit`. Every heal action still gets a receipt: `/state/loops/receipts.jsonl` (0600, uid 904),
one JSON line `{v, seq, at, prev, source:"os.loops.heal", action, detail, result, ok, admission}`
where `prev` is the SHA-256 of the line before (a removed or edited line shows). Since step 162
the default ledger goes to os/authority's `receipt` call first (signed and chained in
`/state/authority/receipts`, log line `loops: receipt <action> signed osr_...`, source
`os.loops.heal` / `os.loops.improve` / `os.loops.learn`); this file is the fallback when the
authority socket is down or refuses (`loops: authority receipt failed (...)`). An explicit
`--receipts FILE` stays local only.

**Improve loop (step 159, `loops/src/improve.rs`).** One-shot verb, not part of `run`:
`allternit-loops improve --fake-engine [--candidate better|worse|flaky] [--shadow N] [--suite F]
[--receipts F]`. A candidate is a new pack slot (B) or a config change. The loop verifies the
slot, evaluates active and candidate on the fixed suite `model/pack/evals/base.jsonl` (30 items:
shell tool calls, role routing, JSON; each scores 1 or 0 by `exact`/`contains`/`json` rules,
documented in improve.rs), shadows N requests (default 50, prompts cycled from the suite) on both,
asks for os/authority admission, switches the pack through PID 1 (`pack-switch`), then re-checks
the live slot and switches back on regression. Gates: suite `>= base + 0.02` and `>= 0.5`, no
category more than 0.10 below base, shadow and post-promotion no more than 0.02 below. It never
changes the Evaluator: a candidate whose `judge` file differs (the judge reuses the router
weights, so a changed router is refused too) or a `judge*`/`evaluator*` config key is refused.
Log lines: `improve: eval ...`, `improve: shadow ...`, then one of `improve: rejected (...)`,
`improve: refused (...)`, `improve: held (...)`, `improve: promoted slot=b ...`,
`improve: rolled back slot=a (...)`. Receipts `improve-promote`, `improve-reject`,
`improve-rollback` go in the heal chain (the note reads "required"; the `source` field still says
`os.loops.heal`). Status: only `--fake-engine` runs (in-memory registry, no real switch). The real
engine (one llama-server per slot behind `127.0.0.1:8080`) and the authority `admit` call for the
loop are stubs that return "unsupported" / "held".

**Learn loop (step 160, `loops/src/learn.rs`).** `allternit-loops learn --dry-run [--traces DIR]
[--out DIR] [--receipts F]` reads traces, curates them (drop unparsable, low-scored, oversize,
PII or secret-looking lines, exact duplicates; keep the newest 2000), writes the curated JSONL and a
LoRA job spec under `/state/loops/learn/`, runs the plan with the fake trainer only and prints
`learn: dry-run plan ok`. Nothing trains and no weights are read or downloaded; without
`--dry-run` it refuses. With no traces it uses a built-in sample (CI). Trace contract (the writer
does not exist yet; allternit-api does not log requests today): `/state/traces/YYYY-MM-DD.jsonl`,
dir 0750 group 903, one `{"v":1,"at","role","prompt","response","ok"?,"score"?}` per line, only
for requests the person allowed to be kept.

**Inbox items.** There is no OS-side path into the Allternit inbox yet, so the loop writes one JSON
file per item to `/state/inbox/<unix secs>-<kind>.json` (dir 0750 uid 904 group 903, files 0640):
`{v:1, id, created_at, source:"os.loops.heal", kind, severity:"warning", title, body, read:false}`.
allternit-api (uid 903) can read them; surfacing them in the Desktop inbox is a later step.

**Service blocks** for `os/desktop/init.desktop.toml` (step 161 adds them with the binary and the
passwd/group rows `loops:x:904:904` and `desktop:x:903:...,loops`):

```toml
[[service]]
name = "loops"
path = "/usr/lib/allternit/allternit-loops"
args = ["run"]
uid = 904
gid = 904
groups = ["903"]
restart = "always"
after = ["authority"]

[[service]]
name = "recovery-tui"
path = "/usr/bin/dash"
args = ["-c", "/usr/bin/gizzi-code --version; exec /usr/bin/gizzi-code"]
uid = 903
gid = 903
tty = "/dev/tty1"
env = ["HOME=/state/desktop", "TERM=linux", "LANG=C.UTF-8"]
restart = "on-failure"
manual = true
```

**Step 161 (CI gate).** The blocks above are in `desktop/init.desktop.toml`; `mkimage --desktop`
installs `/usr/lib/allternit/allternit-loops` and `/usr/lib/allternit/evals/base.jsonl`, writes
`loops:x:904:904` and `desktop:x:903:loops` to passwd/group, and init creates `/state/loops` and
`/state/inbox`. The vm kernel now has `CONFIG_VT=y`, `VT_CONSOLE`, `FRAMEBUFFER_CONSOLE` (as the pc
kernel already did), so `/dev/tty1` exists and the fallback TUI is what a person sees.

- **Crash switch (CI only).** `mkimage --desktop --ci` (never `--release`) also builds a second
  signed UKI, `allternit-os-crash.efi`, whose command line adds `allternit.test.crash=desktop` and
  drops the one-shot suspend. Init honours the switch only with `allternit.ci=1` on the command line
  and no `/etc/allternit/release` marker; then `desktop` runs `dash -c "exit 1"`, so heal sees three
  crashes in a few seconds.
- **Gate.** `qemu-boot.sh --crash-desktop` puts that UKI on a copy of the disk's ESP, boots it and
  requires `heal: desktop fallback tty1`, then `ci: tty1: ...<n>.<n>.<n>` (with `allternit.ci=1`, PID 1
  mirrors the text of the VT to the serial log through `/dev/vcsaN` for 25 s, because the TUI draws on the
  screen, not the serial line). The loops CLI (`improve --fake-engine --candidate worse` ->
  `improve: rejected`, `better` -> `improve: promoted slot=b`, `learn --dry-run` ->
  `learn: dry-run plan ok`) runs on the runner against the musl build, not in the guest.
- Not checked: nothing here was compiled or booted locally (train; PR CI runs it). `allternit-pack`
  is not in the image yet, so `heal-clear-cache` and `pack-switch` have no binary to run.

## Enforcement in the image (step 163)

Enforcement turns on in the image and only there, by `os/desktop/init.desktop.toml` (PLAN D14; the
code default stays shadow on Desktop, cloud and every self-hosted runtime; steps 164/165 need Eoj's go):

- `authority` runs with `--enforce` (check receipts, fail closed; see os/authority above).
- The Desktop service sets `ALLTERNIT_KERNEL_CHECK=enforce` and `ALLTERNIT_AUTHORITY_SOCK`; the
  Desktop passes its environment to allternit-api, so tool calls of an `ask` or human-only class
  need a token there.

**The approval sequence (D10).** An `ask`-class action without a token answers 403
`approval_required` (the usual refusal: `approval_request_id`, `action_hash`, `action_class`,
`receipt_id`, `retry_with`) plus, on the OS host, `os_approval` = `{authority: "os", action,
action_class, subject, action_hash, uid: 903, bound: <action>, ttl_secs: 300, steps}`. Electron
main (uid 903) asks for the device passcode, calls `account.verify {account_id, passcode, bound:
<action>}` (60 s proof bound to the action), then `token.mint {action, action_class, subject, uid:
903, action_hash, person_proof}` (single use, 300 s). The client retries the same call with
`approval_token: "ost1...."`. allternit-api's `check` sees the `ost1.` token and calls
`token.redeem` (from uid 903) inside the same check, before its allow receipt; ALLOW runs the action,
any DENY (`token_replayed`, `token_expired`, `hash_mismatch`, ...) is a denial with a check receipt
naming the os/authority receipt (`cmd/allternit-api/src/authority/os_tokens.rs`). Why inside
`check`: it is already the one write-before-act point on every tool path (CONTRACT 2.1 redeems in
the same call), so there is no window between spending the token and the allow, and one place
spends tokens. A passcode token never answers a human-only class (money, deploy, client_message,
secret_new_host, irreversible: those keep the approval card with a presence proof, and `admit` for
install/update); off the OS host an `ost1.` token is refused. Receipts: os/authority writes one for
every check (enforce), mint and redeem, ALLOW or DENY; allternit-api writes its check receipt.

**CI gate: `qemu-boot.sh --enforce`** (os-image `boot-desktop`, third boot of the `--ci` disk). The
image installs the released Desktop (`os/desktop/DESKTOP`), whose allternit-api predates the OS
host routes and the `ost1` glue, and whose UI has no os_passcode card yet. So the gated path is an
in-guest probe, `authority ci-enforce-probe` (`os/authority/src/probe.rs`, service `enforce-probe`,
uid 903 like Electron main and allternit-api), which makes the same calls in the same order. It runs
only with `allternit.ci=1`, no `/etc/allternit/release`, and the CI seed `/run/esp/allternit/ci-enforce`
(`passcode=...`), which `qemu-boot.sh --enforce` writes onto a throwaway copy of the disk's ESP
(`ENFORCE_PASSCODE`, default `246813`); everywhere else it prints `enforce-probe: off`. The CI device
account `CI` is made by the ordinary `account.create` (first account on the fresh copy). Required
serial lines, in order: `authority: mode enforce`, `authority: tokens on (ttl 300 s, max 900 s),
receipts chain ok`, `enforce: money DENY receipt osr_...`, `enforce: approval_required
action=ci.enforce.write class=file_write receipt osr_...`, `enforce: approval card waiting`,
`enforce: ci account acct_...`, `enforce: passcode ok, proof bound ci.enforce.write`, `enforce: token
minted ost_...`, `enforce: action ran ci.enforce.write (redeemed ...)`, `enforce: replay DENY
token_replayed ...`, `enforce: verify ok lines N`, `enforce: done ok`. Report only:
`enforce: allternit-api ALLTERNIT_KERNEL_CHECK=<value>` (read from the running allternit-api's
environment), the D2 screendump while the request is open (`d2-approval-card.png`, taken with
`os/tools/mkimage/qmp-drive.py shot`), and with `ENFORCE_UI=1` the passcode typed into the card
over QMP input events (`qmp-drive.py type`, then `key ret`).

Follow-up for the card path (ai + Desktop, then a Desktop release pinned in `os/desktop/DESKTOP`):
the D2 approval card (allternit-ai, `approval_required` handling) shows a passcode field when the
refusal has `os_approval`; Electron main runs `account.verify` with `bound` + `token.mint` (extend
`surfaces/allternit-desktop/src/main/os-authority-client.ts`, which only knows `account.*` today, and
add an IPC for the mint) and retries the call with the token; the release must also carry this
allternit-api (os_host routes + `os_tokens.rs`). Then `qemu-boot.sh --enforce` with `ENFORCE_UI=1`
can gate on the card instead of the probe.

Not checked: nothing here was compiled or booted locally (train; PR CI runs it).

## Build the image

Step 27. CI does this in `.github/workflows/os-image.yml` (path-filtered to
`os/**`); the same commands work on any x86_64 Linux host with `musl-tools`, the
kernel build deps, `qemu-system-x86`, `ovmf`, and (for the UKI path) `systemd-ukify`,
`gdisk`, `dosfstools`, `mtools`, `e2fsprogs`, `cryptsetup-bin` (veritysetup, cryptsetup), and
root or passwordless sudo for `cryptsetup open`.

```sh
rustup target add x86_64-unknown-linux-musl
sh os/tools/mkimage/mkimage.sh            # -> os/target/image/
sh os/tools/mkimage/qemu-boot.sh          # boots it, judges the serial log
```

- Kernel: one pinned longterm release in `image/kernel/VERSION` (version, URL,
  sha256 from kernel.org's `sha256sums.asc`; the download is verified). Config:
  `make tinyconfig` plus `image/kernel/x86_64-vm.config` (virtio only, no modules).
- initramfs: `/sbin/init`, `/usr/lib/allternit/authority`, `/etc/allternit/init.toml`
  (derived from the default in `init/src/config.rs`), embedded in the kernel through a
  `gen_init_cpio` file list, so no root is needed.
- With `ukify` present: one UKI (`allternit-os.efi`) on the ESP of a GPT raw disk
  `allternit-os.img`, booted through OVMF. Partitions: see "Disk layout". A system slot is the userland (`/usr/lib/allternit/*`,
  `/etc/allternit/init.toml`) as a read-only ext4 image without a journal, followed directly
  by its dm-verity hash tree (`veritysetup format --no-superblock`, sha256, 4 KiB blocks, salt
  derived from the commit per slot). Each slot's root hash, salt and data block count were on the UKI command
  line in step 30; since step 31 they live in per-slot signed manifests on the ESP and the UKI
  (Secure Boot signed with the TEST db key) only carries `allternit.slot=a`. The UKI path also needs `sbsign`, `jq` and `openssl`. The UKI path stops if `veritysetup`, `cryptsetup` or `mke2fs` is missing, or
  if it has neither root nor passwordless sudo (`cryptsetup open` fills the LUKS2 state
  through dm-crypt), so it never writes an unverified slot or an unencrypted state. The initramfs still carries the userland for the direct-boot fallback. Without it mkimage says so and `qemu-boot.sh` boots the bzImage
  directly (`boot.env` records which mode).
- Flags: `--out DIR`, `--kernel-src DIR` (existing source tree), `--skip-kernel` (reuse
  `bzImage`; only valid if the initramfs is unchanged).
- Negative case (steps 30a, 30b): `qemu-boot.sh --corrupt-slot a` boots a copy of the disk
  with one byte flipped 1 MiB into `system-a` and the boot state set to `a`, confirmed. It
  passes on `verity: FAIL slot=a`, `slot: fallback from=a to=b reason=verity`,
  `verity: ok slot=b`, `state: luks open ok` and READY, and fails on any
  `verity: ok slot=a`.
- Bad update (step 30b): `qemu-boot.sh --bad-update` sets the boot state to `a` confirmed,
  takes slot B out of the disk, flips one byte, installs it with `allternit-update`
  (`b` active, unconfirmed, 3 tries) and boots. It passes on `slot: booting slot=b`,
  `verity: FAIL slot=b`, `slot: fallback from=b to=a reason=verity`, `verity: ok slot=a`,
  `state: luks open ok`, READY, `shell-tool-call ok`, `slot: confirmed slot=a` in that
  order, no `verity: ok slot=b`, and the boot state left on the disk saying `a`, confirmed.
- Boot gate G2a: `-nographic -serial mon:stdio -no-reboot`, `-accel kvm` when `/dev/kvm`
  is usable (300 s) else `-accel tcg` (1500 s). Pass = in this order `slot: booting slot=a`,
  `verity: ok slot=a`, `state: luks open ok` (those three on the UKI disk only),
  `kernel-check ok`, `ALLTERNIT-OS READY kernel-interface=1`, `shell-tool-call ok` and
  `slot: confirmed slot=a` (UKI disk only), no `Kernel panic`; QEMU is stopped by the
  checker once they all appear.

## Build and boot

Nothing here was compiled locally (the train guard blocks cargo in coding
sessions). Unit tests: `cargo test --manifest-path os/Cargo.toml`. The real
musl build, kernel, initramfs and QEMU boot are step 27 (see "Build the image"). Binaries
`model` and `shell` are supplied by later steps (29 and the gizzi rootfs
decision in `FINDINGS-stage2.md`); until then init logs the failed start.

## Local model (step 29)

Decision: **llama.cpp** for the small baked model, built static and CPU-only; colibri stays
for the big MoE models later. Why: a small dense GGUF is llama.cpp's sweet spot, and colibri
targets MoE models larger than RAM.

- `model` service: `/usr/lib/allternit/llama-server -m /state/model/model.gguf`, uid 901, on
  `127.0.0.1:8080`. First version runs in the root network namespace (init brings `lo` up).
  TODO(ADR-0006): private netns plus a socket proxy.
- The GGUF sits on the state partition (`mke2fs -d`), so the initramfs stays small.
- Gate G2c: CI boots with `-m 2G` and needs `shell-tool-call ok` in the serial log; tok/s is
  in the job summary. Build the pieces by hand with `model/build-llama.sh` then
  `mkimage.sh --llama os/target/llama/llama-server --model <gguf>`.
