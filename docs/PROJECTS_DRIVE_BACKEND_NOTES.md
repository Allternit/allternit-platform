# Drive local source recovery — n_8384 / wih_2555 / dag_631506

> Audit update (2026-12-08): Eoj's keep-free-paths versus omit-Drive preference is pending. Source is preserved, with no further feature expansion. The historical source-completion sentinel is not a security acceptance signal. The unresolved findings below qualify the earlier security descriptions; in particular, the Windows stale-snippet and resource-bound guarantees are incomplete.

Source recovery completed 2026-12-08 in the assigned worktree. This is a source handoff, not tested release acceptance. No builds, tests, typechecks, installs, dev servers, commits, pushes, PRs, deployments, Google provisioning, or page generation were performed. The workspace-root node was not queried from this worktree.

## Surface Matrix / lane boundary

| Surface | Source status |
| --- | --- |
| Backend / selected paired runtime | Local discovery, mount CRUD, bounded periodic indexing, file list/search/read, ownership checks and startup registration recovered. Unbuilt. |
| Gizzi Code engine / Desktop and web agent sessions | `drive_search` / `drive_read` registered per stored session scope through the existing authenticated gateway client. Batch dispatch now carries the session ID. Unbuilt. |
| MCP | Added authenticated session-bound POST endpoint `/api/v1/drive/mcp/:session_id`; dynamically scoped tools/list and tools/call. No MCP client provisioning or connection was performed. |
| Files drive | Additive virtual, read-only Drive descriptors in roots response, plus dedicated safe list/search/text APIs. No physical mount, OS symlink or writable engine root. |
| Desktop / web / phone / PWA / iOS / Android UI, CLI commands and user docs | Coordinator-owned lanes; not edited or verified here. No end-to-end surface acceptance claimed. |
| platform.allternit.com | No console change in this lane. |

## Preserved work and edited source

Continued the interrupted `cmd/allternit-api/src/drive_mounts/{mod,discover,index}.rs` implementation and retained migration `V345__drive_mounts.sql`. Added `drive_mounts/mcp.rs`; exported and registered the module in API `lib.rs` / `main.rs`, including periodic scan startup. Added `cmd/gizzi-code/src/runtime/tools/builtins/drive.ts`, its registry wiring and the session argument in existing batch dispatch. Extended `cmd/allternit-api/src/files_v2/routes.rs` only for the additive virtual mounts envelope.

The existing AGENTS.md, dependency-map features.json, shared Drive contract, takeover task, and all coordinator-owned `surfaces/docs` edits were left intact. No branch switches, resets, worktree cleanup, or coordinator document rewrites were performed. Existing interrupted regression fixtures were retained and adjusted for the stricter source/owner boundary; they were not run.

## Authorization and data boundaries

- Local folders belong only to `process_secret().paired_owner()`, or the authenticated `local-dev-user` on an unpaired local runtime. Another signed-in account cannot discover, mount, list or read this computer's Drive. Internal-service identity can act only through a stored, owned session and the runtime's owner.
- Session ownership uses the existing `project_session_routes::owned_session` authority. Client/model metadata alone cannot invent a session owner. Stored project membership, including explicit NULL after detach, overrides old metadata. Project aliases are canonicalized with the existing project resolver.
- Project and bot targets require ownership. Computer target must name this runtime. Library ID is `library` (or the owner's ID). Mounts and sources must both belong to the same explicit owner; no NULL-owner wildcard reads remain.
- **Space targets intentionally fail closed with HTTP 501 `space_unavailable`.** No authoritative Spaces runtime membership contract exists in this checkout; accepting a supplied space ID would invent authorization. No team-space sharing or space-scoped tool availability is claimed. Coordinator must reconcile this explicit limitation with the broader shared contract before accepting the redesign.
- Source paths must match rediscovery on this computer. The model accepts only mount/file IDs, never filesystem paths. UI mount paths are relative slash-separated components; absolute paths, backslashes, colon paths, `.`/`..`, and link traversal are rejected. Source roots and ancestors are also checked.
- Unix content reads open each component with directory-relative `openat` and `O_NOFOLLOW`; Windows opens reparse points explicitly and holds ancestor handles against replacement while resolving the file. Parsing operates on a bounded private snapshot of the opened file, not a source pathname reopened by the parser.
- Search revalidates live signatures before emitting cached snippets. Deleted/changed/replaced files are suppressed before the next periodic scan; missing/unreadable sources clear the old index and counters. Text reads use current file data and timestamps.
- No Drive file is modified or deleted. Creating/updating mounts rejects `ask_write` with HTTP 501 `read_only`; no write approval behavior is advertised. Unmount removes metadata/index only. Target replacement and the 20-mount quota use SQLite immediate transactions.

## Actual APIs and envelopes

All paths below are under `/api/v1` on the **selected computer's existing authenticated allternit-api / Files relay**, not an account-wide server-home lookup. Gizzi reuses `botRoutingPost` (existing gateway URL selection, platform/device credential and internal-token handling); it introduces no URL, token, computer or path model parameter. Cloud relay/UI selection must continue selecting the intended paired runtime; this task does not add an account-wide cloud aggregator.

- `GET /drive/google/config` returns `{configured:false, client_id:null, api_key:null, app_id:null, status:"not_configured", message}`. Picker/connect/picked import is not implemented or provisioned; no restricted Google scopes or test-user workaround.
- `GET /drive/sources` returns the contract's **bare Source array**.
- `POST /drive/mounts` returns HTTP 201 with a Mount. `PATCH /drive/mounts/:id` returns a Mount. Mount has additive `source_kind` and optional `error`.
- `GET /drive/mounts?target_kind=&target_id=` returns **`{mounts:[Mount]}`** (the interrupted implementation's exact envelope). Kind alone lists all caller-owned mounts of that kind. ID without kind is HTTP 400. Project filters accept canonical IDs or owned aliases.
- `DELETE /drive/mounts/:id` returns `{id, deleted:true}`; source files remain untouched.
- `GET /drive/mounts/:id/files?limit=&offset=` returns `{files:[{file_id,name,path,mime,size,modified_at}], total}`. `total` is the last scan count; live-filtered page length may be smaller. Limits 1–1000, offset bounded to signed SQLite range.
- `POST /drive/mounts/:id/search {query,limit?}` returns the contract's **bare Hit array**, with `file_id,name,path,snippet,score,modified_at`. Limit 1–50; query capped at 500 characters.
- `GET /drive/mounts/:id/files/:file_id/text` returns `{name,mime,text,modified_at,truncated}`. Native Google pointer extensions return an explicit metadata notice directing export to Markdown/plain text/CSV/PDF/DOCX and import into Files or save to the mounted folder. This is not document content. Text/Markdown/CSV, supported PDF/DOCX and bounded XLSX extraction reuse the existing Files extraction path; unsupported binary files return metadata notices.
- `/files/v2/drive/mounts`, `/:id/files`, `/:id/search`, and `/:id/files/:file_id/text` are read-only aliases of the same owned handlers.
- Existing `GET /files/v2/roots` retains its fields and adds **`drive_mounts:[]`**. Each entry is `{id,name,kind:"gdrive_local",read_only:true,path_hint,status,files_url,search_url,text_url_template}` for mounts targeted at this computer. `path_hint` is the logical Files location `~/Google Drive/<sanitized label>`, not a physical directory. Guest roots listings get no Drive descriptors. Mount IDs are not Files engine root/item IDs and cannot be used with normal Files mutation routes. Files roots listing still observes the existing Files feature flag.
- Agent POST routes `/bot-routing/drive/mounts {sessionId}` → `{mounts}`, `/search {sessionId,query,mountId?,limit?}` → `{hits,mounts}`, `/read {sessionId,mountId,fileId}` → text plus file/mount citation IDs, label and relative path. Errors use the existing bot-routing `{error,code}` form; user Drive routes use `{error:{code,message}}`.
- MCP POST `/drive/mcp/:session_id` supports initialize, initialized notification, ping, tools/list and tools/call. There is no cross-session override in arguments. No tools when an owned session has no project/bot mounts; server reauthorizes every call. Use `drive_search({query,mount_id?,limit?})` / `drive_read({mount_id,file_id})`. This is a separate scoped endpoint, not an unscoped addition to the account-wide MCP catalog.

## Scan and resource policy

Scan starts after runtime startup (10 seconds), repeats every 60 seconds, and uses 5-second spacing while extraction is pending; creating a mount wakes the loop. It never starts/wakes a computer or touches activity/idle bookkeeping. Discovery is macOS/Windows only; Linux returns no local Google client source.

Limits: 20 mounts, 20 targets per mount, 5,000 files per mount, depth 24, 20,000 directory entries / 5-second walking budget per pass, 8 extractions per mount/pass, 20 MiB per extracted snapshot, 200,000 characters per text read, bounded XLSX XML/sheet counts, and 64 MiB indexed body text per mount (at most 16,384 characters per file). Background extraction uses the existing Files CPU duty-cycle budget. Drive JSON bodies are limited to 16 KiB; only two blocking API operations run concurrently, with HTTP 429 `busy` when saturated. Scan caps appear in the mount's `error` note; results may be incomplete. `indexed` counts processed metadata entries, including pointers/binaries, not a promise that every file had text. Google streaming hydration and filesystem I/O can still depend on provider availability; no measured latency or full-corpus coverage is claimed.

## Source review performed / release checks still required

Performed only source inspection, caller/registration searches, the correctly repo-prefixed dependency-map impact query, formatting of the Drive Rust module, and `git diff --check` (no whitespace errors). Impact reaches Desktop, web/PWA, native apps, Gizzi and the shared backend through the API/engine; the coordinator owns consumer adaptation and map/document updates. No compilation, LSP/typecheck, migration application, runtime API call, security test or browser acceptance was performed. V345 was retained from the interrupted work; its comment's earlier main/open-PR version claims were not reverified here and must be checked by the coordinator/train before landing.

Concrete checks for the authorized release verifier (NOT RUN):

1. On a paired owner runtime with a real Drive for desktop folder, call `GET /drive/sources` as owner A and then user B. A gets a bare array of only its sources; B gets 403 `wrong_runtime_owner` and no OS path/account disclosure. Repeat on an unpaired host with a random signed-in user (must reject); Linux returns no local Google source.
2. Create a read-only mount with a source ID returned by discovery, path `My Drive/<folder>` and owned project, bot, computer and/or Library targets. Expect 201 Mount, `{mounts}` listing, and eventual scan counts. Cross-owner source/target, another computer ID, fake source DB path and unowned session must fail. Traversal/absolute/backslash paths, symlinked roots, nested symlink/junction escapes, and replacing a parent during a read must not return external content. `ask_write` must return 501 `read_only`; `space` must return 501 `space_unavailable`.
3. Use the returned mount/file IDs to search/read a known text fixture. Delete it, edit it to remove a unique phrase, replace it, or sign out of Drive; immediately search/read again before a scheduled pass. Old snippets must disappear, missing files must not return cached text, changed files must read current content, and the next scan must remove old index rows. Unmount must leave Drive files on disk.
4. Read `.gdoc`, `.gsheet` and `.gslides`: expect explicit export/import guidance, never JSON pointer payload presented as document contents. Read an exported text/CSV/PDF/DOCX file instead. Binary and oversized files must return an honest metadata/size notice. Exercise large directories, many empty folders, oversized/hostile documents and concurrent requests; confirm caps, error notes, bounded response sizes and 429 behavior.
5. In a stored owned project/bot session with a matching mount, inspect the Gizzi tool list and call `drive_search` then `drive_read` directly and through `batch`. Verify file/mount citation IDs are present. With no matching targets or no session ID, neither tool is registered. A mount ID belonging to another project/session must be rejected even if manually supplied. Detach/move the session and repeat: old metadata must not restore old project access.
6. Connect the session-bound MCP endpoint using the existing runtime credential. Exercise initialize, tools/list and both tools/call paths. Compare results to the engine tools. Unknown/foreign sessions must fail; a known session without mounts lists no tools. Verify authenticated relay selection against two actual paired computers; never read one computer by addressing the other's runtime.
7. With Files enabled, list `/files/v2/roots`: confirm unchanged regular roots plus the additive computer-targeted `drive_mounts` descriptors. Follow their URLs, verify owner isolation/guest exclusion, and try a normal Files mutation with a virtual mount ID (must not resolve). Confirm there is no created OS symlink or writable alias.
8. In the build train only, compile API and Gizzi production configurations on supported targets, apply V345 to representative databases, and run the existing adjusted Drive regressions plus HTTP/tool/security checks above. UI, native, docs and cloud relay acceptance remain coordinator-owned. The sentinel is not evidence these passed.


## Follow-up security audit while product preference is pending

Scope: static audit of the already-written local module and its existing Files PDF extractor. No source, migration, tool implementation, OAuth/Picker/CLI feature, configuration, external service or sentinel was changed in this audit pass. No builds, tests, typechecks, installs, servers or runtime probes ran. Findings below are code-supported failure paths, not claims that an exploit was executed. P1 means resolve before release; P2 means a material hardening/retention defect with the stated prerequisites. Suggested fixes are recommendations, not additional implementation authorization while Eoj's preference is pending.

### P1 — Windows freshness signature can accept old text for replaced files

Evidence: `cmd/allternit-api/src/drive_mounts/index.rs:528` (`signature`), `:313` (`is_current`), and `mod.rs:902` (`fresh_search`). Non-Unix signatures contain only size and modification time. Both the next scan's unchanged-file decision and the search guard use this signature.

Concrete failure: index a Windows file containing a private phrase; replace it with different bytes of identical length and preserve its last-write time (possible with normal filesystem APIs or timestamp-preserving sync). The replacement is accepted as unchanged, so the old cached snippet remains searchable even after subsequent scans. Deleting and recreating the pathname with matching metadata has the same failure. This violates the earlier unconditional statement that changed/replaced files cannot expose old text. The stronger Unix inode/ctime signature does not have this specific two-field weakness.

Recommended boundary: bind cached extraction to a content/version fingerprint that changes for replacement and same-size timestamp-preserving edits. A Windows file identity alone detects replacement but does not detect all same-file edits. Verification should cover both cases and inspect the returned snippet, not merely metadata.

### P1 — Windows discovery can promote an ordinary volume to a Google Drive source

Evidence: `discover.rs:107` accepts any folder whose basename is `My Drive`; `discover.rs:123` tests `looks_like_drive(root/"My Drive")` and then exposes the entire drive-letter root as a source.

Concrete failure: an ordinary non-Google `D:\My Drive` directory satisfies discovery without any Google marker. The returned source is `D:\`, labelled Google Drive. An owner creating a mount with an empty relative path can therefore make unrelated files on that volume available to the index and the assigned agent targets under misleading Drive consent. This requires an owner mount action; it is not an unauthenticated path escape. The paired-owner check does not fix the source-scope mistake.

Recommended boundary: do not identify an entire volume from the folder's name. Require authoritative Drive identity and constrain the source to the verified Drive location, or use explicit local-folder selection with truthful folder/volume disclosure if Eoj keeps that product path. No detection or selection feature was added here.

### P1 — Extraction limits do not impose a hard execution or memory budget

Evidence: local `index.rs:217` / `:734` dispatch into `files_v2/intel/mod.rs:599`. The PDF function calls `lopdf::Document::load_mem` at line 605 before starting the timer at 609; `extract_text` at 615 is a synchronous call checked only between pages. `catch_unwind` catches an unwind, not an indefinitely running parser or process OOM. The 20 MiB input cap does not itself bound decompressed parser allocations. The two request permits remain held until their blocking closures finish; client disconnect/HTTP timeout does not terminate those closures.

Concrete failure path: two mounted PDFs that take very long to parse can occupy both API operation slots, causing other Drive requests to receive busy errors for that duration. A slow PDF in the single background loop stalls subsequent mount scans as well. A filesystem/provider read can also block inside `std::io::copy` (`index.rs:665`) or `read_dir` before another wall-clock check; the five-second walking budget is cooperative, not a hard timeout. A particular hostile PDF or provider stall was not constructed or executed in this audit, so actual amplification and latency remain unmeasured. The confirmed defect is the absence of an enforceable budget around those calls.

Recommended boundary: isolate untrusted parsing in a terminable worker with memory/time limits, bound queued work, and handle provider I/O separately. Adding an async timeout around `spawn_blocking` alone would not terminate the work. Reassess whether automatic background parsing belongs in any retained free local path.

### P2 — Unmount races can resurrect indexed plaintext after metadata deletion

Evidence: `mod.rs:1165` snapshots the mount list before scanning; `:1196` calls `Index::pass` without a per-mount deletion lease. `delete_route` removes mount rows and calls `forget` at `mod.rs:784–791`. `Index::pass` inserts its scanned rows at `index.rs:137`, and `extract_some` writes FTS bodies after snapshot reads. Metadata and text index live in separate SQLite databases.

Concrete interleaving: scanner captures mount M → delete removes M and forgets its index → scanner proceeds with its captured M and inserts files/text again → scanner's final metadata UPDATE affects zero rows. Subsequent scans enumerate only existing metadata mounts, so this orphaned text is never swept. Normal HTTP reads still reject the deleted mount; this finding is retained plaintext and quota/cleanup failure, not a demonstrated API ownership bypass. Repeated churn can accumulate orphan indexes beyond the 20-live-mount policy.

Recommended boundary: coordinate delete and scan/extraction under a per-mount lifetime/generation mechanism, recheck existence before committing index results, and sweep orphan mount IDs. Define atomic behavior for failures between the two database operations. Merely adding a metadata existence check before a long extraction still leaves a check/write race.

### P2 — Interrupted snapshot reads leave private document copies without recovery cleanup

Evidence: `index.rs:647` creates `allternit-drive-<uuid>/document` in the OS temp directory. Removal is only the `Snapshot::drop` path at `:631`. No startup orphan sweep or total scratch quota exists in this module.

Concrete failure: process termination, crash or machine shutdown between creation and Drop leaves up to 20 MiB of plaintext document data per in-flight copy outside the mount index. Unmount removes the index only and does not discover those copies. Repeated interrupted runs can grow this store independently of mount quotas. Unix directories are created mode 0700, so this is not evidence of a default cross-account plaintext read; it is a retention/recovery and disk-budget defect.

Recommended boundary: use an explicitly owned private scratch area with safe age/ownership-aware recovery cleanup and a total-byte budget, or securely bounded handle-based extraction without persistent copies. Do not implement a broad glob deletion against other sessions' temp files.

### P2 (conditional) — Existing index permissions and link integrity are not enforced

Evidence: `index.rs:105–123` ignores directory creation/chmod errors, uses `mode(0o600)` only when creating a file, and opens the final index pathname without refusing existing symlinks. Existing file permissions are not corrected. The SQLite open proceeds even after the privacy chmod fails.

Concrete prerequisite/failure: if an existing data directory/index is shared, mispermissioned or writable by another local account, the initialization does not establish a verified private non-link storage boundary before writing extracted document text. A pre-existing broad-readable index remains broad-readable when chmod cannot secure its directory; a controlled index symlink is followed. This requires local data-directory access/misconfiguration and is not an independent remote attack under a correctly private runtime data directory.

Recommended boundary: fail initialization if private storage cannot be established; verify owner, directory/file permissions and non-link identity, including the SQLite sidecars, before indexing. Do not infer that `.mode(0o600)` changes an existing inode.

### Acceptance status after audit

No fixes were applied in this pass because the instruction is to preserve existing source while the product decision is pending. No new OAuth, Picker, CLI feature, MCP expansion or external setup was undertaken. The already-present sentinel remains a historical source-recovery marker only. Security acceptance is **open**, and the unconditional freshness/resource descriptions earlier in this document must not be used as evidence of release readiness. Source preservation is recorded by a before/after SHA-256 comparison of the Drive module, migration and its API/engine wiring; the comparison is documented below after completion.

Preservation evidence: before/after SHA-256 output matched exactly for all four Drive Rust files, V345, Files routes, API lib/main, Drive tool, registry and batch wiring. This follow-up wrote only this notes document. The existing sentinel and coordinator-owned documents were not changed by this audit.


## Coordinator review corrections (2026-12-08)

Preserved the coordinator's `registry.ts` correction: obtain `baseTools` from `all(turn)` and derive a separate array with spread when the current session has mounts. The earlier `tools.push(...)` could mutate a shared/cached base catalog, duplicate Drive tools on repeated calls and leak their availability into other sessions. Backend authorization still applies per call; this catalog defect does not by itself demonstrate a content authorization bypass. The correction is source-reviewed, not runtime-tested.

Clarified the local-source header in `drive_mounts/mod.rs`: files/index reside on the runtime, but authenticated search/read returns names, snippets and document text to clients/agents, and content can leave the computer into the session's model-provider context. No local-only confidentiality guarantee is made. The absence of Google scopes/assessment is not a claim that agent/model usage is free.

This correction changes the header and these notes only. No protocol, OAuth, Picker, CLI or external setup expansion was performed while Eoj's optional Drive decision remains pending. No builds, tests or typechecks ran. The prior audit findings and security-acceptance hold remain open.
