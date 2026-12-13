# Follow-up review fixes for P1

The first source sentinel is a handoff, not accepted completion. Preserve it; write docs/PROJECTS_REVIEW_FIXES.sentinel only after the fixes below and notes update. No builds, typechecks, test suites, commits, pushes or deployments.

1. Root trash list must keep local data visible when cloud is unavailable/unpaired. Return coverage:{local:boolean,cloud_spaces:boolean} and warnings:string[]; the client already shows warnings and disables Empty on partial coverage. Empty must continue refusing incomplete cloud coverage. Do not claim an empty full list while sources are missing.
2. Do not let a deleted running session/bot/project continue invisible work for 30 days. Reuse existing engine abort/cancellation and confirm idle before hiding live sessions, or refuse the delete when stop is not confirmed. Preserve history for restore, and do not auto-resume work on restore. Cover project/bot child sessions and scheduler jobs. This is a release-blocking review fix, not merely a notes caveat.
3. The upstream cloud list currently caps 200 spaces with null cursor: either implement proper supported pagination with the P2 source now idle (coordinate ownership with coordinator first), or retain explicit partial coverage and no Empty, rather than blocking all local reads. No silent truncation.
4. Coordinator fetched origin: platform HEAD/origin/main both 1dc20f1223; current main max migrations V317/cloud172. Exact GitHub open-PR searches for V340, migration181 and V345 returned no matches. This does not inspect unpushed branches.

Keep other remaining feature-family coverage as incomplete in notes; do not claim the entire all-item program is done. Source-review this narrow follow-up, then update notes and write the new sentinel.
