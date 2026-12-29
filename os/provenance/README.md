# os/provenance

`provenance.sh` makes the SBOM, the signed per-slot manifests, and the TEST keys for AllternitOS
(plan step 31). Full description: `os/README.md`, section "Provenance, Secure Boot,
reproducibility". Run by `os/tools/mkimage/mkimage.sh`; CI uploads `os/target/image/provenance/`
(public files only).

Never put a private key in this folder or anywhere in git. `.gitignore` here is a second net;
keys are generated into `os/target/image/keys/` per build.

## Release (step 150, decision D12)

`.github/workflows/os-release.yml` is the only release path. `workflow_dispatch` only (never push
or PR). Inputs: `channel` (stable|beta), `version` (integer, must be greater than the version in
the channel's current `latest.json`; checked by `provenance.sh newer`), `dry_run` (default true).

| | dry_run = true | dry_run = false |
|---|---|---|
| Keys | TEST keys (`provenance.sh keygen`) | environment secrets, files 0600 in `$RUNNER_TEMP/keys`, shredded at the end |
| Output | workflow artifact `os-release-<channel>-<version>-dry-run` | release `os-<channel>-<version>` + pointer release `os-<channel>` |
| Tag / release | none | yes, after the `publish` job is approved |

The artifact holds `latest.json`, `system-{a,b}.img.zst.NNN` (1 GiB parts, each under 2 GiB, both
slots), `manifest-{a,b}.json` + `.sig`, `sbom.spdx.json`, `public/` (certs, update public key),
`SHA256SUMS` and `provenance.json` (sha256 of every file, git commit, workflow run id and URL).
SBOM tool: `provenance.sh sbom` (SPDX 2.3 from the kernel/llama/model pins, `cargo tree` and
`Cargo.lock` per Rust binary, and the Debian userland lock). Not syft.

### Download URL

The updater's default base is `https://github.com/Allternit/allternit-platform/releases/download`
and the channel `stable` is the tag `os-stable`, so it reads
`https://github.com/Allternit/allternit-platform/releases/download/os-stable/latest.json`.
That pointer release holds only `latest.json`; its URLs are absolute and point at the versioned
release `os-<channel>-<version>`. (`os/update/src/fetch.rs` adds the `os-` prefix when no
`--base` is given; an explicit `--base`, such as the CI channel, is used as is.)

### What Eoj must create (this workflow creates none of it)

1. GitHub environment **`os-release`** in `Allternit/allternit-platform`, with **Required
   reviewers** = Eoj. Both jobs use it (build, then publish), so a run needs two approvals.
   If the environment does not exist GitHub creates it with no reviewer: create it first.
2. Environment secrets (PEM text):
   - `OS_UPDATE_SIGN_KEY` Ed25519 private key that signs the manifests (its public half is
     baked into the image)
   - `OS_SB_PK_KEY`, `OS_SB_PK_CRT`, `OS_SB_KEK_KEY`, `OS_SB_KEK_CRT`, `OS_SB_DB_KEY`,
     `OS_SB_DB_CRT` Secure Boot platform, key-exchange and db keys with their certificates
     (the UKI is signed with db)
3. Real runs must start from `main`.

Gates G-keys and G-release (Eoj) apply to the first real run.

### Known blocker

`mkimage.sh` has no `--release` yet (it always bakes the TEST-ONLY LUKS state key into the
initramfs). The workflow passes `--release` when mkimage supports it. Until then a dry run warns
and builds anyway, and a real run refuses. Add `--release` (no baked state key) to mkimage before
the first real release.

The packaging steps in `provenance.sh` (`channel`) duplicate the zstd/split/latest.json logic of
`qemu-boot.sh --net-update`; qemu-boot.sh was not touched in this step.
