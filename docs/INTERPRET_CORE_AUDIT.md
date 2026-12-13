# Interpret core source audit

Read-only review of `docs/interpret-core-audit-input`, completed 2026-12-09. Findings describe the supplied snapshot, not current core source or deployed behavior. Root must compare current source before accepting them. No product files were edited; no builds, tests, typechecks, providers, deployments or additional agents were used.

All ten entries in `manifest.json` match their SHA-256 hashes. Three supplied supporting files are not listed in that manifest; their reviewed hashes are:

- `183_interpret_managed_contract.sql`: `7f93d54368fa27d7bba37755ac0caa2f8b068bce2c93c4f499497779d9840f08`
- `account_erase.rs`: `075d8ad669b42b7d47f5bd4e26ba36489849fbac1a476c1546e87bb022d0b1e2`
- `cost_service.rs`: `bfda18910ec976bf3d8b21028633cdc7b70772d089cf41967198aad9185ffa59`

Reviewed auth/owner and participant access, attachment/media visibility, A/B seat lifecycle and epoch replacement, initial replay, invite/join idempotency, reservation/settlement/dedupe and the evidenced deletion/erasure paths. The known high-detail image accounting, managed capture/derivative retention, context transcript reuse and hash-only ticket replay items are excluded.

Paths and line numbers below refer exclusively to `docs/interpret-core-audit-input/`. The failure sequences are source deductions, not executed reproductions.

## 1. P1 — Maintenance can refund a job that has already dispatched

**Evidence:** `worker.rs:674–676` selects prepared cancellation candidates outside their state-lock transaction, then calls `uncertain(..., &bad("Undispatched work was cancelled."))`. `types.rs:57–60` makes that local error `known_rejected=true`. `worker.rs:146–161` subsequently locks the job and releases its reservation when `state == "prepared" || e.known_rejected`, including a now-dispatched job. `worker.rs:98–117` allows dispatch to win between the selection and cancellation. `store.rs:363–365` makes later settlement a no-op for a released reservation.

**Failure:** Maintenance selects a prepared job belonging to a deleted/interrupted session; the worker dispatches it before maintenance locks it; maintenance then refunds the full hold as if upstream had refused it. Upstream accepted work can finish, and `complete()` marks the job completed after `settle()` skips the already released reservation. The work is absent from spend/usage settlement despite a refund.

**Minimal repair:** Give cancellation a separate transaction that locks/rechecks `state='prepared'` and releases only that state. Do not represent a local cancellation as evidence of upstream rejection. Make dispatch recheck cancellation/session/track eligibility under the same serialization boundary; already-dispatched work must remain reserved for reconciliation.

## 2. P1 — Initial socket replay sends sequence numbers backwards and can lose new audio events

**Evidence:** `transport.rs:262–274` sends a newly sequenced ephemeral `session.updated` before replay. `ephemeral()` increments session seq at `transport.rs:158–165`. `run()` then sends older durable rows at `transport.rs:277–294`. `routes.rs:736–740` filters replay to durable rows but has no upper snapshot bound. Live polling at `transport.rs:582–590` begins after the last seq consumed by that replay.

**Failure:** With durable seq 1–10 and client cursor 0, the first frame can be seq 11, followed by 1–10. A monotonic cursor consumer drops the replay as old. Separately, durable replay can advance beyond its initial snapshot: if a speech chunk at seq 12 and a durable update at seq 13 arrive during catch-up, replay delivers 13 while filtering out 12; live polling now starts after 13 and never sends chunk 12.

**Minimal repair:** Establish one replay high-water mark. Replay only durable rows up to that boundary in order, then transition to live delivery from that boundary. Do not send a higher-seq initial snapshot ahead of lower-seq replay. Keep new ephemeral events above the boundary eligible for the live phase.

## 3. P1 — Replacing a previously connected B participant violates a foreign key

**Evidence:** `routes.rs:888` replaces the existing seat's primary key with `id=EXCLUDED.id`. Migration lines 31–36 define `interpret_connections.participant_id REFERENCES interpret_participants` with only `ON DELETE CASCADE`, no `ON UPDATE CASCADE`. `connection()` inserts those references at `transport.rs:73`. Removal at `routes.rs:942` only deactivates the participant; connection rows remain.

**Failure:** B joins, obtains any connection ticket, leaves/is removed, and a new invitee joins. Updating B's ID fails the retained connection foreign key, rolls back join, and returns storage-unavailable. Expired/inactive connection rows also block replacement.

**Minimal repair:** Preserve a stable seat ID and monotonically advance epoch while updating its user, or explicitly revoke/delete dependent connections before replacing the participant ID in the same transaction. Ensure old participant URLs/tickets cannot affect the replacement seat.

## 4. P2 — Join returns and broadcasts an outdated session snapshot

**Evidence:** `routes.rs:894–910` reads `interpret_sessions.data`, patches only revision and B's participant/epoch, and emits that value at lines 911–919. That JSON was initialized with empty `contextIds`, A epoch 0 and `lastSeq` 0 at session creation. `add_context` inserts contexts and updates the revision, without updating the base JSON. Connections update participant epochs separately. `store.rs:68–103` contains the reconstruction that normal GET uses, but join does not use it.

**Failure:** A attaches sources and connects before inviting B. Successful join returns an empty source list and stale A epoch; its `session.updated` event broadcasts the same stale values to A. Clients applying the event can lose visible attachments or replace their current track epoch with 0, causing subsequent audio frames to be rejected.

**Minimal repair:** Build join's response/event from current participants, context IDs, revision and seq using a transaction-aware equivalent of `store::session`, rather than the original base JSON. Keep the response, event and idempotency snapshot consistent.

## 5. P2 — A lost successful join cannot be recovered after invitation expiry

**Evidence:** `routes.rs:849` requires `expires_at>now()` before reaching `store::idem` at lines 861–870. The invitation lasts five minutes (`routes.rs:825`), while the saved successful join response remains available for session retention.

**Failure:** Join commits, its HTTP response is lost, and the invitee retries the identical payload/key after five minutes. The first lookup returns 404, preventing recovery of the committed membership/response. This makes invitation admission expiry override the retained idempotency result.

**Minimal repair:** Separate replay recovery from first admission. Locate and validate the principal-bound committed idempotency record before requiring an unexpired unused invitation for a new join. Check current session/membership authorization before returning a replay to someone who was subsequently removed.

## 6. P1 — Replaced/revoked sockets can still interrupt turns between polls

**Evidence:** `transport.rs:301–311` checks revocation only on the 200 ms polling branch, while incoming frames go directly to `handle_event`. The interrupt branch at lines 548–559 compares the supplied epoch only with the socket's captured epoch, then updates by turn/session/track with no current participant, connection, user or epoch predicate. `connection()` advances epoch and revokes previous leases at lines 60–69.

**Failure:** After takeover commits, an old socket can have its incoming interrupt handled before its next revocation poll. It supplies its old epoch (which matches the captured epoch) and interrupts a known turn on that track despite the revoked connection. A newly created turn is also not protected by a turn epoch predicate. Participant removal has the same missing authorization boundary.

**Minimal repair:** Authorize each mutating frame against the current active connection/participant/user and epoch, atomically with the turn update. Do not rely on the polling timer or comparison to a captured epoch as authorization.

## 7. P2 — Session deletion and worker finalization take row locks in opposite order

**Evidence:** `routes.rs:317–329` holds the session row after marking deleted, then updates/locks its turns. `worker.rs:465–501` checks session activity without locking it, locks a turn `FOR UPDATE` at line 471, then calls `store::event`; `store.rs:192–197` updates/locks the session row to allocate seq.

**Failure schedule:** Finalization observes an active session. Delete acquires the session row. Finalization acquires a turn row. Delete waits for that turn; finalization waits for the session. PostgreSQL must abort a transaction. A normal close concurrent with completion can therefore fail deletion or lose the final turn update; these paths do not retry the deadlock transaction.

**Minimal repair:** Apply one lock order to both operations, e.g. owner → session → turn, and recheck deletion/activity after acquiring the required locks. Apply the same order to context finalization paths that lock a context before emitting a session event.

## 8. P2 — The participant-removal endpoint can deactivate the owner's A seat

**Evidence:** `routes.rs:930–938` filters the target lookup to B but allows the owner through even if that lookup found nothing. The actual UPDATE at line 942 omits `track='b'` and uses the caller-supplied participant ID.

**Failure:** The owner submits A's participant ID to DELETE participants. The lookup returns no B target, but the owner bypasses that check and the UPDATE deactivates A. Session access still succeeds via owner identity, while track operations fail because there is no active A participant. Invitations explicitly prohibit the owner from joining B, and no A-reactivation route exists.

**Minimal repair:** Require an existing B target even for the owner and constrain the mutating statement itself to B, revalidating authorization in the transaction. Preserve inherent DELETE idempotency for an already removed B without permitting A removal.

## Review limits

These eight findings are additional to the four expressly excluded items. No claim is made that they survive core's active fixes, that all security defects have been found, or that runtime behavior was verified. The report and audit sentinel are the only files written for this audit.
