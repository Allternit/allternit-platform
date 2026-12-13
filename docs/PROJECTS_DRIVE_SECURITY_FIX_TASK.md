# Free Drive paths approved — fix the audited source

Eoj’s latest message approved the question inputs. Coordinator recorded this as keeping the free local-folder/selected-file scope; no paid Google assessment. This revokes the earlier hold while scope was pending. Do not provision external services, billing, OAuth accounts, install dependencies, compile, typecheck, run tests, commit, push, create PRs or deploy. Preserve other worktrees and coordinator-owned docs/native edits.

Own only cmd/allternit-api/src/drive_mounts, the existing migration if strictly needed, Files additive descriptors, and the Drive engine tools/registry/batch wiring. You are not alone; preserve the coordinator’s non-mutating registry array fix. Read the six audited defects at the end of PROJECTS_DRIVE_TAKEOVER_NOTES.md. Resolve them in source, not merely in a notes caveat:

1. Windows cached snippets must not survive same-size/timestamp-preserving edits or replacement: use bounded content fingerprints/revalidation, not only size/mtime. Old index rows need invalidation/migration as appropriate.
2. Discovery must not label an arbitrary volume Google Drive due to a directory called My Drive. Constrain discovered source roots to genuinely identified Drive content; if detection is uncertain, refuse it or provide explicit honest folder consent rather than silently exposing a whole volume. No new UI work in this lane.
3. Enforce extraction budgets. Do not put untrusted PDF parsing in an unkillable in-process worker or call spawn_blocking timeout a hard bound. If a secure parser isolation path is not available without dependency changes, disable automatic PDF/unsafe document parsing for this local source with an honest metadata/export-to-text notice, and keep supported text/CSV/bounded safe document types. Never claim unsupported content was read. Check zip-expanded-byte limits too. Existing Files code outside your lane is not automatically safe merely because reused.
4. Coordinate unmount and scan/extraction with per-mount lifetime/generation locking; prevent post-unmount plaintext resurrection and sweep orphaned index mounts. Avoid acquiring locks across unrelated mounts in opposite order.
5. Put private snapshots in a controlled scratch area, enforce quota and safe age/ownership recovery cleanup. No broad glob deletion of other sessions’ temp directories. A process crash must not leave indefinitely retained plaintext.
6. Fail closed when private index storage and non-link identity cannot be established; enforce private directory/index/SQLite-sidecar boundaries for existing files too. Handle Unix and Windows explicitly without unsupported security claims.

Do not expand the MCP/protocol surface beyond what is already present. Space mounts may remain fail-closed pending live cloud membership integration; document that source limitation. Selected-file OAuth/picker is separately incomplete; no fake configured status.

Preserve required read-only behavior, session-scoped authorization, paired-owner checks and selected runtime. Add meaningful regression coverage for tricky fixes, but do not run tests. Cheap syntax/whitespace/source inspection is allowed.

Write docs/PROJECTS_DRIVE_SECURITY_FIX_NOTES.md with actual changes, supported/unsupported formats and remaining integration limits; then docs/PROJECTS_DRIVE_SECURITY_FIX.sentinel only after the six fixes are handled in source. This is source completion, not tested release acceptance.
