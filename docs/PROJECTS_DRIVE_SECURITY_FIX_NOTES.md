# Drive security source fixes — n_2255 / wih_1702 / dag_631506

2026-12-08. Eoj approved only free local-folder / selected-file paths and no paid Google assessment. This handoff supersedes the six open source findings in `PROJECTS_DRIVE_TAKEOVER_NOTES.md`; it does not rewrite that historical audit or its sentinel. This is source completion, not tested release acceptance.

## Lane and surface boundary

| Surface | Actual status in this lane |
| --- | --- |
| Backend / selected paired runtime | Security changes in `drive_mounts/{index,discover,mod}.rs`; source only. |
| Gizzi / existing MCP / Files descriptors | Existing callers use the hardened read/search/index paths. No tool, protocol or descriptor expansion; no registry/batch changes. |
| Desktop / web / phone / PWA / iOS / Android | No UI edits or surface acceptance in this lane. Coordinator docs/native work preserved. |
| Docs | This security handoff and its new sentinel only. Coordinator-owned user docs and contract preserved. |
| Cloud console | No change: this is selected-runtime local-source code. |

## Six source fixes

1. **Content freshness.** Readable text uses a versioned SHA-256 over the complete bounded snapshot, together with the opened file's metadata signature. Scan reuse and pre-response snippet checks compare that fingerprint. Equal-length edits with preserved modification times cannot preserve the content digest. Extraction must match the exact scanned fingerprint before its text is inserted. Files without supported content get metadata-only signatures and empty bodies. Index initialization invalidates pre-v2 files/FTS rows and rebuilds FTS under SQLite secure deletion; no application migration was changed. Search now holds the mount lease across both its FTS query and freshness validation, closing the additional old-snippet/new-signature scan interleaving.

2. **Honest discovery boundary.** Removed Windows drive-letter and profile-name heuristics entirely: `My Drive`, `desktop.ini`, shortcut files and pointer extensions no longer promote an arbitrary volume or profile folder to a Google source. Windows returns no discovered source. macOS discovery remains confined to the existing `~/Library/CloudStorage/GoogleDrive-*` convention with a non-link `My Drive` directory, and emits only the specific `My Drive` / `Shared drives` content subtrees, never the provider account root or a volume root. Folder names are a local discovery convention, not cryptographic verification of Google account identity. Source IDs now bind to those subtrees; old account-root IDs fail rediscovery and become signed out. Such mounts need remounting with paths relative to the returned content subtree (empty path selects that subtree). No general folder picker or new UI was added.

3. **Extraction budgets.** Removed all local calls to the shared Files document parser and removed the Drive XLSX/ZIP parser. PDF, DOCX, XLSX, PPTX, archives and unknown formats are metadata-only. Neither background indexing nor reads decompress archives; the expanded-byte budget is zero. Supported content is an explicit allowlist of UTF-8 text, with NUL rejection, a 20 MiB source/snapshot limit and bounded output. No untrusted document parser runs in a blocking closure. Existing `spawn_blocking` remains an execution mechanism for filesystem/SQLite work; it is not described as a hard timeout. Provider hydration, filesystem reads and directory enumeration can still block in OS calls. The five-second walk budget is cooperative and is not a hard I/O deadline.

4. **Unmount lifetime.** Scan/extraction, deletion and content reads use per-mount lifetime leases. Scanning rechecks metadata existence after acquiring the lease, so a previously captured scan list cannot recreate a deleted mount's text. Unmount holds the lease through metadata deletion, index forgetting and metadata commit. Each scan first sweeps index mount IDs absent from metadata, recovering crashes between the two databases. Forgetting rebuilds FTS under secure deletion to remove old FTS segments. Code holds at most one mount lease at a time and acquires it before metadata write transactions/index locks. Weak lease entries are pruned rather than retaining every historical mount forever. Already-completed/in-flight response data is not remotely revoked by unmount.

5. **Snapshot retention.** Replaced OS-temp snapshot directories and Drop-only file cleanup with bounded memory-only snapshots from securely opened handles. This is the audit's handle-based alternative: no new plaintext scratch file, scratch ownership/age marker, scratch disk quota or recovery deletion is needed because the new extraction path writes no snapshots to disk. At most two API operations and the single scanner can hold source snapshots concurrently; each logical snapshot is at most 20 MiB plus its one-byte oversize probe. This is a source-byte bound, not a measured whole-process RSS guarantee. A crashed process leaves no snapshot file for a future cleanup pass. There is no glob cleanup or deletion of another session's files. Unattributed OS-temp directories left by older binaries are not silently deleted by this patch; this source change cannot establish their session ownership. Memory swap/crash dumps are outside this snapshot-file guarantee.

6. **Private storage, including existing files.** Unix initialization fails on creation/permission/identity failures. It rejects symlink ancestors, untrusted writable ancestors (sticky shared ancestors may contain the owned private final directory), wrong ownership, non-regular files, multiple hard links and unsafe SQLite sidecars. It verifies opened inode/device identities and applies 0700 to the owned final directory and 0600 to existing/new index and existing WAL/SHM/journal files. A directory handle stays with the connection. SQLite uses DELETE journaling and secure deletion; existing sidecars are checked before SQLite opens and again after initialization. No permission error is ignored. This protects against other local identities under the verified directory boundary; it does not isolate mutually hostile processes running as the same OS user. Windows/non-Unix initialization explicitly fails closed because this lane has no verified private DACL implementation. No inherited-ACL privacy claim is made.

## Supported and unsupported content

Supported, subject to valid UTF-8/no NUL and the size/output limits: `txt`, `md`, `markdown`, `csv`, `tsv`, `log`, `json`, `jsonl`, `xml`, `html`, `htm`, `css`, `js`, `ts`, `tsx`, `jsx`, `rs`, `py`, `swift`, `kt`, `java`, `c`, `h`, `cpp`, `toml`, `yaml`, `yml`, `sh`, `sql`. Structured files in this list are returned as literal text, never executed or expanded.

PDF and Office formats, archives, images, audio/video, unknown extensions, invalid UTF-8 and NUL-containing content produce metadata/export notices rather than extracted document content. Google `.gdoc` / `.gsheet` / `.gslides` pointers produce the existing explicit online-only notice, updated to recommend supported text/Markdown/CSV/TSV exports. Unsupported documents can still be listed/searched by filename. Per-read output remains 200,000 characters with truncation indicated; per-file indexed body remains at most 16,384 characters within the 64 MiB per-mount logical body quota. Existing mount/file/entry/depth/concurrency limits remain.

## Integration limits and preserved boundaries

- Read-only behavior, paired-owner checks, stored session ownership/targets and selected-runtime routing remain in force. Source files are never written or deleted.
- Windows local discovery/indexing is unavailable under the deliberate fail-closed policy. macOS subtree discovery and migration/remount behavior require later authorized runtime verification.
- Space mounts still fail closed with `space_unavailable` pending authoritative live membership integration.
- Selected-file OAuth/Picker remains separately incomplete and reports `configured:false` / `not_configured`. No Google setup, billing, assessment or credentials were introduced.
- No MCP expansion, no new CLI/UI feature, no Files parser changes, no dependency changes and no migration edit. Coordinator docs/native edits and the registry's non-mutating `baseTools`/spread correction were left intact.

## Verification performed and not performed

Performed source inspection/caller searches, Rust formatting/syntax parsing with `rustfmt --edition 2021`, and `git diff --check` (clean). Added regression source for preserved-size/mtime fingerprint changes, cached snippet rejection after edits/replacements, old-index invalidation, unsafe-format refusal with CSV support, unsafe index/sidecar symlinks/hardlinks and permission correction, uncertain folder discovery refusal, orphan index cleanup, and non-Unix private-storage refusal. Tests were not run.

No builds, typechecks, tests, installs, dev servers, commits, pushes, PRs, Google setup, external provisioning or deployments were performed. No Factory state completion or release acceptance is inferred from this sentinel. Authorized release verification must compile supported configurations, run the regressions, and exercise real paired-owner/session/unmount concurrency and macOS provider behavior before acceptance.
