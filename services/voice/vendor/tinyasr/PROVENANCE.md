# Provenance

Vendored copy of [dkaraush/tinyasr](https://github.com/dkaraush/tinyasr), Apache-2.0.

- **Upstream:** https://github.com/dkaraush/tinyasr
- **Commit:** `c2e03f26442ab2e4b9e14c3919a85eede2f86d84`
- **Imported:** 2027-01-02 (single commit, fetched without `models/`)
- **License:** Apache-2.0 (see `LICENSE`)

## Why it is here

TinyASR is the on-device speech recognizer for the voice service and the mobile
and browser builds. Upstream is a single-maintainer repository that also holds
the model packs, so a pinned source copy is used instead of a git dependency.

## What was copied

`src/`, `include/` (C headers), `LICENSE`, `Cargo.toml`.

Left out: `models/` (weights), `web/` (demo page, prebuilt wasm, build script),
`README.md`, `benchmark.html`, `benchmark.svg`, `.gitignore`.

## Changes relative to upstream

No source changes. `Cargo.toml` only (the original is `Cargo.toml.orig`):

- removed `readme` and the `README.md` entry in `include`, as the file is not copied;
- removed `[profile.release]`, which Cargo ignores in a workspace member. The
  root `Cargo.toml` sets `codegen-units = 1` for this package.

## Review at import

No `build.rs`, proc macro, network or process access. No files are written.

- File reads: model, VAD, paragraph-model and language-ID paths given by the
  caller; on Linux and Android, CPU affinity and cpufreq data under `/proc` and
  `/sys` (`src/par.rs`).
- Environment variables read as tuning switches: `TINYASR_*`, `INT8_DOT`,
  `MAX_SYMBOLS`.
- Foreign calls: libm, `malloc`/`free`/`abort` (no_std builds), `getauxval`,
  `sysctlbyname`, thread APIs; inline assembly in the kernels.
- Tests only: reads `TINYLID_MODEL` and two absolute paths on the author's
  machine, and skip when the file is absent.
