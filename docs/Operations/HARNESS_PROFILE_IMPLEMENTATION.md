# Harness profile implementation — 2026-12-09

Goal: preserve useful support for less capable models while allowing measured frontier profiles to shed unnecessary guidance. Permissions, approvals, sandbox policy, cancellation and spend gates remain independent and enforced.

## Surface Matrix

| Surface | Scope | Acceptance |
|---|---|---|
| Desktop | BUILD shared native runtime | Resource and verification policy independent of Guidance; existing UI contract preserved |
| ai web + phone | HAS shared session Guidance contract | No new UI fields; runtime behavior inherited |
| m PWA | HAS shared session Guidance contract | No new UI fields; remote unsupported placement remains explicit |
| iOS | HAS GuidanceClient.swift | Existing required state fields remain unchanged |
| Android | HAS chat/Guidance.kt | Existing required state fields remain unchanged |
| Gizzi CLI/TUI | BUILD native and Ink loops, prompts, evaluation | Common resource policy; sparse truthful meter; review policy; stronger Auto evidence |
| Backend | BUILD native engine contract | Additive configuration; exact evidence context revalidation |
| Docs | BUILD guidance guide and developer notes | Explain profiles, independent policies, limitations and train checks |
| VS Code / GitHub action | HAS native runtime path | No new extension-facing protocol; configured runtime policy inherited |
| Cloud console / public sites | N/A | No accounts, billing or public-site changes |

## Work

1. Replace conflicting shared instructions; preserve task authorization and build-train ownership.
2. Decouple loop resource limits from Lean and make goal verification explicit with safe unchanged-input deduplication.
3. Keep resource status truthful and sparse, preserve provider-bound history and unsupported codec responses.
4. Strengthen evaluation identity and Auto provenance. Leave Auto conservative until measured results exist.
5. Add regression coverage and train instructions. Run source/diff, docs-link and dependency-map checks only in this session. No builds, test suites or paid/live evaluations.

The source worktree is retained uncommitted for review. No deployment is authorized by this brief. Live benchmarks and provider-safe recovery verification remain unperformed until run through the authorized validation path.

## Build-train verification

Run the existing Gizzi typecheck and these regression suites in the train:

- `test/session/execution-policy.test.ts`: independent finite limits and sparse notices.
- `test/session/guidance.test.ts`: retained profiles and exact, current V2 evidence.
- `test/session/guardrails.test.ts` and `test/session/guardrails-loop.test.ts`: limit enforcement.
- `test/review/goal-cadence.test.ts`, `test/review/verification-inputs.test.ts` and `test/review/store-loop.test.ts`: deduplication, failure feedback and train ownership.
- `test/eval/usage.test.ts`, `test/eval/guidance-comparison.test.ts` and `test/eval/live.test.ts`: descendant accounting and paired configuration.
- `test/session/guidance-shell.test.ts` and `test/cli/ink-guidance-transport.test.ts`: denial, expiry, sandbox placement and cancellation.

Before release, exercise both native HTTP and Ink with real providers. Confirm Full/Lean resource parity, explicit context-limit recovery, startup/resume/fork behavior, revoked connectors, and the native/mobile state envelopes. Run repeated model/task pairs only after choosing actual models, authorized effects and a spend budget. No model cohort is promoted by source edits alone.

## Installed workflow cleanup

Codex and Claude user instructions now make artifacts task-based and delegation value-based. The workspace scope rule preserves report-only audits. Installed workflow-only git-discipline and steering Stop entries were removed; security/action guards, build-train guards and permission settings were retained. Repository checkpoint review is opt-in with `ALLTERNIT_CHECKPOINT_REVIEW=1`; git-discipline checking remains an explicit landing diagnostic. Backups are under `~/.codex/audits/allternit-harness-2026-12-09/before-implementation/`.
