# Interpret console implementation

Factory DAG `dag_594708`, node `n_8058`. Console implementation and requested customer-view refinements are complete against the approved Interpret v1 contract. This handoff does not claim runtime validation or a live service.

## Owned surface

| Surface | Status |
| --- | --- |
| Platform console | Implemented at `/analytics/interpret`, under Analytics; refinements complete |
| Backend, native, shared workspace, CLI and public docs | Other active lanes; untouched by this lane |

## Files and behavior

- `src/App.tsx`: Interpret route behind existing `ConsoleRoute` / `RequireAuth`.
- `src/components/console-ui/navConfig.ts`: one Analytics entry shared by sidebar, phone navigation, command palette and breadcrumbs.
- `src/lib/interpret-contract.ts`: exact copy of `docs/INTERPRET_CONTRACT_V1.ts` with a provenance header. Both runtime bounds and types are local to the console source package. No import from repository docs remains.
- `src/lib/api-client.ts`: additive `getHosted(path, signal?)` uses fixed `https://api.allternit.com`, existing bearer refresh and no-store. The private request method composes caller cancellation with its timeout controller; pre-aborted signals stop before transport. Timer and listener cleanup occurs in finally, after JSON/error body consumption. Existing configured-base request callers retain their URLs and signatures; their supplied AbortSignals are now honored as well.
- `src/lib/interpret.ts`: only capability/usage GETs; forwards AbortSignal, validates response shapes, enums, nonnegative safe integers and server bounds against local v1 maxima, and sanitizes error messages.
- `src/pages/console/analytics/InterpretPage.tsx`: plain customer view, collapsed diagnostics and active cancellation with snapshot isolation.

## Customer view

- Shows language availability, both selected spoken translation directions, own-account allowance, connection readiness and relevant media/retention limits.
- Maps wire capability states: ready → Ready; unconfigured → Setup needed; unverified → Checking; unsupported/degraded → Unavailable. Direction status combines source listening, target text and spoken output; unavailable takes precedence, then setup, then checking, then ready.
- Language selectors inspect availability only; they do not save preferences or start sessions. Unsupported languages never silently switch to English. Text/images remain separately visible from speech availability.
- Shows remaining listening time, spoken output, turns and spend allowance. USD retains six decimals from the server micro-USD value and is labeled allowance, not a price or wallet balance. Current period end is shown in UTC. No invented historical use, savings, latency, prices or subscriptions.
- Customer limits use plain labels and units for photo/video/audio sizes, photo resolution, video length, spoken/text input per turn, attachments, active sessions and retention.
- Connection status distinguishes a loaded service status response from an actual audio connection. Device audio is explicitly not checked. No server status or validation ID becomes a claim of verified continuous conversation, simultaneous listening/playback or duplex.
- Human interpreter status is shown without offering a nonexistent handoff channel.
- Settings are centrally managed. No settings-write endpoint exists in v1. No admin controls, org aggregation, billing changes or provider credentials are exposed.
- Organization selection never changes whose account allowance is shown; no orgId/projectId is sent.

## Technical details and cancellation

- A native `<details>` section, collapsed by default, contains provider names, validation IDs, raw reason codes/states, policy versions, capability revision, locale defaults and all wire limits, including PCM, chunk, JSON and pagination values. The customer summary contains no raw reason codes or provider names.
- Unknown/backend/provider message bodies are never echoed. No tokens, transcripts, media or URLs are logged.
- Each refresh creates an AbortController shared by the capability and usage GETs. Effect cleanup aborts both on refresh or unmount. The refresh control remains usable while checking so it can restart a pending check.
- Account/session/organization key changes remount the panel, abort old requests and discard prior snapshots. The active-result guard remains in addition to transport cancellation. A canceled previous request cannot update a new snapshot.
- Each GET also retains its own timeout; cancellation remains wired through response JSON consumption. Timers and abort listeners are cleaned up on success, failure or cancellation.
- Partial endpoint failures remain visible. Capabilities can supply an explicitly labeled allowance snapshot when the standalone usage request fails. No fabricated capability rows or successful results are created.
- Existing console primitives and light/dark tokens are reused. Controls have labels and visible keyboard focus, loading is announced, errors use alerts, the table has semantic headings and keyboard scrolling, and Technical details uses a native keyboard-accessible disclosure. No new dependencies or motion effects.
- Libraries.dev was reviewed; the existing static console components fit this status view without an effect package.

## Cheap source checks completed

- Scoped `git diff --check`: clean.
- Local contract copy matches the canonical file exactly after its provenance header; Interpret imports resolve locally.
- Source scan confirms exactly two Interpret endpoint paths, both hosted GETs, with AbortSignal passed from the owning effect through each helper to the API client.
- All contract error codes have matching sanitized presentation entries, with no invented codes.
- Exactly one route and one nav entry; page export matches its import. All hosted-GET callers inspected after the optional signal addition.
- Inspected cleanup paths for success, failure, pre-abort, timeout and effect cleanup, including response-body consumption and identity remounting.
- Other active lanes' changes were left untouched.

No builds, typechecks, test suites, dev servers, paid provider calls, commits, pushes, PRs, merges, deployments or further agents were run. Runtime/browser/visual/LSP checks remain unperformed. No artifact was published under this lane's scope and no-deployment constraint.

## Train verification required

1. Run console TypeScript/build checks from its self-contained source package. Run existing api-client and console-nav suites. Check caller signal support does not change existing routing or bearer refresh behavior.
2. Verify signed-out redirect/return path and signed-in hosted URLs even with a local gateway configured. Ensure no account/org/project switch changes the owner-scoped endpoint shape.
3. Exercise disabled/zero grant, missing policy/provider, all five wire capability states, exhausted credits/caps, top-level Failure, unauthorized, timeout, invalid responses and partial endpoint failures. Confirm only Ready / Setup needed / Checking / Unavailable appear as customer capability labels.
4. Compare allowance, current period and media/retention values with actual responses. Expand Technical details to inspect every raw bound, policy version, provider, validation ID and reason code; confirm these are absent from the collapsed customer view.
5. During a delayed request and a delayed response body, refresh, navigate away and switch accounts/sessions/organizations. Verify both requests are canceled in network tools, old results never appear, no abort errors leak into the new view and later checks complete normally. Also exercise pre-aborted signals, 401 token refresh cancellation and timeout cleanup.
6. Check both language directions, separate text/image availability and unavailable speech. Confirm a ready two-person service with validation evidence still makes no claim of device-verified duplex.
7. At phone/desktop widths in both themes, check wrapping, table scrolling, focus, selectors, repeat refresh, native Technical details disclosure and screen-reader loading/error announcements.

The sentinel means implementation and requested refinements are complete for this console lane. Integrated runtime and train verification remain required.

Root review: unverified capability is labelled Not ready, not Checking, because no active validation job is implied by the wire state. Loading status still says Checking during an actual request.
