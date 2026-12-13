# Explicit session Drive context

Coordinator integration fix, 2026-12-08. Authoritative source is P2 combined tree.

Adds target kind `session` to the still-unapplied V345 migration and runtime validation. Target creation/replacement requires canonical stored session ownership. Agent scopes add only the actual authenticated session ID, never a metadata-supplied context ID. A standalone session can receive an explicit mount without granting it to every conversation, Library or computer. Project/bot scopes continue unchanged. Session tool access also checks the shared trash visibility guard, so deleted sessions/parents cannot retain reads. A regression assertion covers owner isolation and no access from another same-owner session; it is authored, not run. No migration/build/typecheck/test/deploy/commit ran. Native/web/CLI must use the additive type or report missing backend honestly. This does not implement selected-file OAuth.
