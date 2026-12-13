# Allternit repository guidance

## Scope and authorization

- Complete the requested task and trace affected callers and surfaces. Audits and reviews produce findings and proposed edits unless implementation is requested. Record unrelated findings without silently expanding scope.
- Preserve money, client communication, deployment, credential, permission and sandbox boundaries. Task approval covers its authorized reversible steps; it does not authorize unrelated external actions.
- Do not commit or push unless Eoj requests it. Do not run builds, test suites or dev servers in a coding session. The build train owns builds, tests, merging and shipping. Report local source changes as uncommitted and unverified when that is their actual state.

## Sources and surfaces

- Workspace UI and Desktop UI source: sibling `allternit-ai/`. Cloud console: `surfaces/platform.allternit.com/`.
- Engine and CLI/TUI: `cmd/gizzi-code/`; local API: `cmd/allternit-api/`; hosted service: `cmd/allternit-cloud-api/`.
- Native clients: `surfaces/allternit-mobile/ios/` and `surfaces/allternit-mobile/android/`. PWA and phone web use `allternit-ai/`.
- Follow the workspace Surface Matrix procedure for product changes. Cover each affected surface in the same change; shared engine behavior does not require duplicate UI implementations when the existing contract suffices.
- Run the dependency-map impact query before product edits. Maintain affected feature evidence and docs. Do not commit generated dependency-map output.

## Workflow

- Inspect current source identity and existing edits. Implement in a source worktree you own; do not reset or clean another session's work. Read-only questions do not require a new worktree.
- Choose planning and delegation according to task value. Use independent workers only when they save context or time. Do not delegate by file count or require a fixed role graph.
- Check affected callers and review the diff. Repeat verification only after relevant inputs change or acceptance requires it. Keep critical acceptance evidence. The train runs the prescribed suites once against the integrated source.
- When commits and pushes are authorized, open a PR with What, Verify and Risk, then use `train ready`. Do not merge, attest directly on main or ship from a coding session.
- Keep uncommitted work in its owned worktree with a clear handoff. Remove only your own merged/abandoned trees and generated output after checking for unsaved work.
- A session may finish without repairing unrelated shared-checkout state. Run git-discipline diagnostics when landing or releasing, not as a mandatory Stop gate.

## Resources and model profiles

- Full and Lean select instruction/tool exposure. They do not grant permission or select a smaller resource budget. Configure finite limits separately.
- Retain support for demonstrated model failures. Use leaner guidance only where the concrete model/task evaluation supports it. Do not classify capability by vendor name.
- Auto requires current evaluation provenance. Preserve provider-bound history and explicit unsupported capability responses.

## Operational references

- Build routing: `../AGENTS.md` and `~/.codex/build-offload.md`. Never build cold or use shared writable Rust artifacts across worktrees. Never refresh a warm base with a build from a coding session.
- Releases: `docs/Operations/DESKTOP_RELEASE.md`; deployment: the approved build-train/runbook path. Preserve signed release tags, required sidecars, existing port ownership and user-data isolation.
- Detailed historical curriculum and release notes: `docs/Operations/LEGACY_AGENTS.md`. Historical source orientation: `docs/Operations/LEGACY_GIZZI.md`. Consult only the relevant section; current workspace and task policy takes precedence.
