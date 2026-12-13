# Recover Drive local mount implementation
Eoj asked Codex to take over the approved Projects redesign. Latest feedback rejects a paid Google assessment. Preserve the existing interrupted files. You are not alone: touch only Drive backend/runtime tool code; do not revert others. No builds, typechecks, dev servers, tests, dependency installs, commits, pushes, PRs or deployments. Do not create a page. Coordinator owns user docs and all other lanes.

Read docs/dependency-map/README.md and all applicable AGENTS.md. The existing module in cmd/allternit-api/src/drive_mounts and migration V345 are unfinished. Inspect before continuing. Copy of the intended contract is in docs/PROJECTS_DRIVE_CONTRACT.md.

Complete the local gdrive_local source end to end in source: module export/router registration, periodic scan startup, list/mount/search/read endpoints, drive_search and drive_read engine tools registering only for appropriate session targets. Reuse existing Files drive and authenticated runtime selection; never treat the server machine's folders as a random signed-in user's folder. Require the paired/local owner and ownership of mount targets. Prevent traversal, symlink escapes, cross-owner mounts, stale deleted-file text, and resource exhaustion. Do not let the model pick arbitrary filesystem paths. Google-native .gdoc/.gsheet pointers are not readable document contents; state a supported import/export path, do not pretend text was read. Keep read-only and reject unsupported ask_write rather than claiming write support.

No restricted Google scopes. Do not implement paid whole-Drive access or bypass verification with test-user limits. If the picker is not configured, return honest configured:false and actionable status. This task does not provision Google services or OAuth credentials. Selected-file support remains distinct from automatic folder syncing; do not claim it exists.

Keep GET sources and mounts response shapes consistent with the shared contract or document exact additive envelope. Include concrete API/tool checks in notes. Write docs/PROJECTS_DRIVE_TAKEOVER_NOTES.md, then docs/PROJECTS_DRIVE_TAKEOVER.sentinel on completion. A sentinel is source completion, not tested release acceptance.

## What this can break
