# Native Guidance clients — DAG dag_835813 node n_9933
Read docs/ADAPTIVE_GUIDANCE_MAP.md. Own ONLY surfaces/allternit-mobile/ios and surfaces/allternit-mobile/android for this feature. You are not alone; do not revert other work. No builds (including simulator), tests, gradle, typechecks, commits, pushes, dependencies, servers or paid evals. Actual implementation required, not a plan.

Implement both native lanes using the same frozen GuidanceStateV1 in MAP. Reuse authenticated runtime-relay/API routing, selected computer, native session ID and directory. Add Guidance Full/Lean/Auto in existing chat AND Code session settings/composer control; no new rail tabs. Keep permission mode independent. Server is authoritative; show requested/effective/pending/reason/context retained or external unsupported. Reject unknown/older payload safely; show unavailable/error rather than local-only fake success. Fetch/patch state with cancellation/session-change guards and no race overwrites.

Support initial guidance on newly created native sessions before first message, using server create field or PATCH before first prompt. Keep native stores/backend source of truth coherent. Do not send UI thread IDs where Gizzi native session IDs are expected. External vendor sessions may be unsupported; display that clearly. Use existing native typography, PickRow/sheet patterns, accessibility labels and error/retry controls. iOS file must be included by project generation conventions. Android API and UI signatures must update all callers. Separate iOS and Android implementation changes in notes; code for BOTH is required.

## What this can break
Dependency impact for native Gizzi session contract reaches Desktop/web/PWA/iOS/Android/CLI. Native chat and Code use their existing computer relay. Permissions, new-session startup and external-brain sessions must retain current semantics. All rows of MAP matrix remain in scope; you own the two native rows only.

## Completion
Write docs/GUIDANCE_MOBILE_NOTES.md with all actual UI mounts, routing, error behavior, files, unrun train checks and any limitations. Then docs/GUIDANCE_MOBILE_DONE.sentinel. No commits. Implement useful independent work if runtime implementation is not yet present; coordinator reconciles exact types/routes.
