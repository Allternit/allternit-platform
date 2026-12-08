# Checkpoint — finish Adaptive Guidance PRs

## Goal
Eoj: "get the work done". Finish committed/pushed platform and UI PRs and queue the shared build train. Builds/tests/merge/deploy remain with the train under the workspace rule.

## Just did
Native runtime, API, SDK, Factory, eval, mobile and actual Ink source are consolidated. Shared composer/startup controls are in the companion UI branch. Source review fixes cover command lifetimes, pending approvals, metadata exposure and dispatch-time cancellation/revocation. Docs and map checks passed. No executable correctness claimed.

## Next
Run allowed pre-push checks, fix findings, commit and push both branches, open cross-linked PRs with full train cards, mark ready. Preserve dirty work until safely in GitHub.

## Open questions
Model-owned editable context and remote/VM/Windows broker placement unsupported. Current Ink sandboxed IPC refuses an adapter without exact isolation. Native OS sandbox integration and all native targets need train verification. No paid eval is authorized.
