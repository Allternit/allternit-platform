# Implement native Guidance runtime — DAG dag_835813 node n_9933 WIH wih_3562
Read docs/ADAPTIVE_GUIDANCE_MAP.md first. You own cmd/gizzi-code runtime contract, store/persistence, session routes and actual profile execution. You are not alone in the codebase. Do not revert other agents' edits. No commits, pushes, merges, builds, typechecks, suites, dev servers, paid evals or deployment. Write meaningful focused regression tests but leave them unrun for train.

Implement, do not stop at a plan. Work within this isolated worktree. Contract first: create actual schema/types/store/routes and write docs/GUIDANCE_CONTRACT_READY.md promptly so other lanes can start. Then continue actual native Lean behavior through prompt, llm, tools, pending-state/busy boundaries, external-brain unsupported state, profile-specific bash descriptor, model-visible resource meter and safe deadline behavior. Reuse canonical authorization. Keep user instructions and safety policies. Preserve Full behavior.

Most important: preserve provider thinking and existing permissions. No arbitrary prefix edits on bound-thinking routes. New-session Lean must actually minimize system/tool exposure. Existing sessions cannot silently claim minimal context. Use explicit pending/new-session-required response where you cannot safely provide a codec-supported transition. Expose reason/context and consistent UI-compatible state rather than silently drop thinking. Source code all available locally; shared API contract is in MAP.

Add configured conservative Auto resolution with no model-name assumptions. Address restart/fork/removal behavior and stale-revision conflicts. Session endpoints GET/PATCH guidance; persistence should use existing storage conventions and avoid unnecessary SQL migration. Extend trace kinds explicitly. Keep return state validated.

You do not own native clients, allternit-ai, Rust API proxies, docs nav or CLI/TUI commands; those are other lanes. Avoid modifying them. If supporting functions required for CLI state access, export them clearly in contract-ready note.

## What this can break
Dependency impact query allternit/cmd/gizzi-code/src/runtime/session reaches Desktop, web/phone/PWA, iOS, Android, CLI, platform console; 913 components. Prompt stack, context projection, memory, tools/Code Mode, budgets, raw history, bot threads and approvals must retain behavior in Full. No native surface is excluded.

## Completion
Write docs/GUIDANCE_RUNTIME_NOTES.md: modified files, actual behavior, known unsupported paths, exact unrun train tests, and API sample state. Then write docs/GUIDANCE_RUNTIME_DONE.sentinel. Do not declare unimplemented critical behavior complete. If blocked, record concrete cause in notes and keep doing independent authorized work. No source commits.
