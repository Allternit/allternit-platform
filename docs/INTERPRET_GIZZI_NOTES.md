# Interpret Gizzi implementation

DAG `dag_594708`, node `n_9324`. Implementation complete within the Gizzi lane on 2026-12-08. This is an implementation handoff, not runtime or production certification.

## Scope and contract

Changes are confined to `cmd/gizzi-code/` plus these lane notes and `docs/INTERPRET_GIZZI_READY.sentinel`. Other active lanes' changes were left untouched. No commits, pushes, PRs, builds, typechecks, test suites, dev servers, deployments, dependency installations, paid provider calls or further agents were used.

`src/runtime/interpret/wire.ts` is a byte-identical copy of the approved `docs/INTERPRET_CONTRACT_V1.ts`, including the later `assist` clarification and optional `TurnResult.resolvedOperation`. Production compilation does not depend on files outside the Gizzi package.

## Implemented commands

`gizzi interpret --help` exposes the action list, typed language/track/speech options, examples, bounds, privacy and retry guidance. The command is registered in the existing command registry, which also supplies completions.

- `capabilities`, `languages`, `usage`: signed-in account-specific server state. Text, vision, STT, TTS and live STT remain independent. No language is marked ready locally.
- `create --source so --target en [--two-person]`: explicit language selection, persistent session, optionally reversed A/B tracks. Two tracks do not imply terminal duplex support.
- `list [--cursor ...]`, `resume SESSION`, `delete SESSION`: owner/participant server authorization, persistent contexts and paginated turns. Deletion preserves independent user-uploaded originals and clears this client's matching recovery metadata.
- `attach SESSION --file SOURCE [--kind image|video] [--language so] [--frames 12] [--key UUID]`: bounded local image/screenshot/video decoding and private file upload, followed by context attachment with the session revision in `If-Match`.
- `context SESSION --context-id UUID`: processing/ready/failed state, coverage and expiry.
- `assist SESSION --context UUID --text 'Explain the appointment'`: default natural intent without mode selection or a first-turn parent requirement. The same bounded server operation resolves reading, translation, explanation or contextual answering. Ambiguity/clarification is a server result; no external action is authorized.
- `read`, `translate`, `explain`: explicit operations remain explicit. Read source text and translated output are preserved separately in the returned result.
- `follow-up SESSION --parent TURN --context CONTEXT --text QUESTION`: same-session parent validation and explicit persistent source selection.
- `record --output NEW.wav --seconds 10`: existing voice service recording, bounded to 30 seconds, no automatic upload. Output is private and never overwrites an existing file.
- `audio-input SESSION --file UTTERANCE.wav [--language om]`: validates 16 kHz mono PCM16 WAV and duration, uploads once per recovery key, submits `assist`. Target defaults to the saved preferred language; source defaults to the selected saved track, never a guessed English fallback.
- `audio-output SESSION --turn TURN --output NEW.mp3 [--play]`: retrieves finalized cached speech through the authenticated session endpoint. Uses `afplay` on macOS or `ffplay` on Linux/Windows when requested. Missing playback tools return a coded failure while preserving the saved audio.
- `voice-status`: separates actual local utterance capture availability from server language speech readiness. Terminal live capture is explicitly unsupported; there is no verified duplex or latency claim.
- `turn`, `turns`, `events --after SEQ`, `interrupt --turn TURN`: durable recovery, pagination and epoch-aware interruption. `--wait` polls the existing turn within a bounded interval; it does not regenerate it.

Successful output is JSON by default. `--no-json` renders turn source text, target text, uncertainty, speech state, resolved intent and evidence. Terminal control characters are removed from plain source/result text. Coded failures go to stderr with a nonzero exit status and the request idempotency key. Failed/recovery-unknown turns also set a nonzero exit status.

## Transport, media and safety

`src/runtime/interpret/client.ts` uses the existing account-session and cloud-inference credential conventions. It requires the production HTTPS origin `api.allternit.com`, normalizes the `/api/v1` prefix once and never requires localhost or a running agent. `alt_` project credentials are not treated as personal Interpret admission. The server remains authoritative for authentication, inference scope, ownership, admission, credits and settlement. No provider keys or new auth environment variables are introduced.

All POSTs carry UUID `Idempotency-Key`; attachment POSTs carry decimal `If-Match`. JSON requests, downloads and cursors are bounded. Coded server errors and recovery metadata are preserved. Network/response uncertainty on a submitted POST is reported as `outcome-unknown`; there is no automatic paid retry. Polling uses only GET. No permanent raw-file URLs, provider tickets, media URLs or credentials are printed or logged by the new code.

Media validation checks regular files, bounded reads, magic bytes, dimensions and decoded metadata. Decoding uses private bounded snapshots so a mutable original cannot grow under the decoder. `ffmpeg` and `ffprobe` are existing optional external tools; nothing is installed. Missing tools return `media-not-ready`. Each decoder call has a 25-second deadline and 1 MiB output buffer; network decoder protocols are disabled. Originals are not modified. Temporary snapshots and derivatives are removed in `finally`.

Images normalize orientation through the decoder and scale the long edge to at most 2048 px before private upload. Videos are MP4/WebM, at most 100 MiB/120 seconds, with 2–24 timestamped samples and extracted 16 kHz mono PCM16 audio when a track exists. Existing audio that fails decoding stops attachment rather than silently disappearing. Audio-free video is marked `absent`; sampled frames never imply complete video understanding. The backend still owns sandboxed decode verification, audio segmentation and source-relative evidence.

Server-advertised lower limits are respected. Private uploads use the existing `{name, contentType, bytes}` body, `putUrl`, `fileId`, signed PUT and completion protocol. Signed upload URLs must be HTTPS on the production API or R2 upload host, and redirects are refused. Private cached speech is downloaded with the account bearer through the contracted session route.

Attachment and audio-input recovery journals contain only source hashes, session/file IDs, settings and revision, stored with mode 0600 under the existing Gizzi config directory's `interpret-recovery/`. They contain no media bytes, transcripts, questions, credentials or signed URLs. Repeating the same `--key` and exact arguments reuses uploaded IDs and the admitted attachment revision; changed media/settings with the same key returns `idempotency-conflict`. Retain keys for unknown outcomes; inspect `turn`, `turns` and `events` before a deliberate new submission. Changing a rejected attachment revision requires a deliberate fresh key. Independent uploaded files remain subject to the existing file lifecycle.

## Native TUI tool

`interpret_media` is narrowly registered in the existing tool registry. It accepts user-supplied session/context IDs, explicit target language, optional natural-intent text and parent, and defaults to `assist`. It uses the existing permission request mechanism before managed submission. It can read/explain already attached bounded media; it cannot discover or upload arbitrary local files. The description directs the user to the attachment command for new local material.

Tool output is explicitly fenced in prose as untrusted source/result data. Embedded media instructions authorize no external tool calls or actions. There is no external-action endpoint or fabricated interpreter availability. The tool returns its idempotency key and turn state for recovery and respects the runtime abort signal.

## Local voice/model reliability fixes

`src/runtime/local-model-server.ts` now closes the parent's log descriptor in `finally`, including synchronous spawn failure. The spawned child has an error listener that resolves startup failure instead of emitting an unhandled process error. Spawned child handles are retained until exit; persistence failure and startup timeout clean up through those handles. Saved PID validation rejects invalid/self PIDs. Cleanup uses the existing bounded process-tree termination helper.

Startup readiness and saved-state reuse require `servedModelMatches` for the requested model. Basename/suffix collisions no longer prove identity: full model identifiers must match after trailing-slash normalization. Existing configurations relying on basename aliases must use the identifier the server actually serves. Persisted adoption requires unchanged recorded OS process-start/command identity, matching listener and exact model. Orphan model switching and cleanup recheck that identity at the kill boundary; unowned matching servers are refused, never adopted or killed. The provider lock map now compares the exact chained promise stored in the map, allowing cleanup while preserving serialized ensures.

Both existing runtime and Ink voice-service copies now catch the rejected unbundled native-audio load and reach their existing recorder fallbacks. This is necessary for the new bounded record command and keeps the corresponding TUI path coherent. It does not claim that an installed microphone or OS permission was verified.

Focused regressions were added/updated in `test/runtime/local-model-server.test.ts` for missing binary error exit, full identity matching, wrong startup model, wrong saved-state model, foreign listener refusal, unverifiable saved PID preservation, and queue recovery after startup failure. Existing concurrency coverage remains. Tests were not run. These source findings do not establish the cause of the reported December 7 crash.

## Verification and train handoff

Permitted source checks completed:

- `git diff --check -- cmd/gizzi-code`: clean.
- New Interpret static import target scan: PASS.
- Approved wire versus package copy: MATCH, including `assist` and `resolvedOperation`.
- Reviewed both existing `LocalModelServer.ensure` caller paths; its signatures and result contract remain compatible.
- Reviewed root command registration, TUI tool registration, file-upload body/response names, native-loader fallback copies and session/turn endpoint shapes.

Train verification required before any release claim:

1. Gizzi typecheck, the focused local-model regression file and relevant existing command/tool/voice regressions; production bundle resolution and command help/completions.
2. Authenticated contract smoke with disposable sessions: every action, errors, revision conflict, same-key replay, timeout recovery, list/event cursors, deletion and cross-account ownership rejection. No blind retry of a dispatched provider call.
3. Bounded JPEG/PNG/WebP, rotated images, MP4/WebM samples with and without audio, invalid codecs, too-large inputs and missing decoder binaries. Verify actual frame timestamps/audio evidence and retention through backend processing.
4. Local recording/permissions, early recorder failure, file non-overwrite, interruption and playback on supported OSes. Confirm saved audio survives missing playback tools.
5. Natural audio/text intents such as “read this” and “explain the appointment”, explicit read fidelity, ambiguous clarification, first-turn assist without parent, contextual follow-up and optional resolved-operation rendering.
6. Operator-approved per-language service validation for Somali, English, Amharic, Oromo, Arabic and Spanish. Server enablement, policy/rate ceilings and provider evidence are separate core/operator gates. No readiness, quality, spend or duplex benchmark was invented in this lane.

No live socket capture or terminal duplex UI is implemented or advertised. The lane intentionally exposes the contract's bounded utterance HTTP path and truthful live capability status, as allowed by the task. Backend and other surface integration remain owned by their active lanes.

## Additional model-manager ownership review

The previous listener-PID check alone did not prove that a stale PID still belonged to the original managed process. That review finding is addressed in `local-model-server.ts` without changing its callers' `ensure` interface.

New state records include a SHA-256 digest of OS start identity plus command: Linux uses boot ID, `/proc` process start ticks and command line; macOS uses bounded `ps` start time and full command output. Raw command content is not persisted. The macOS probe has a two-second timeout and 64 KiB output limit. Unsupported platforms or unavailable identity probes fail closed for orphan adoption/cleanup; live same-session child handles still support their own cleanup. Older state without an identity is cleared/refused rather than trusted.

Each manager retains its spawned child handles until exit. Same-session model switching and timeout/persistence cleanup use those handles. Adopted processes are kept separately and are never registered as bare PIDs with the generic process registry. The manager's registered graceful-shutdown and exit cleanup revalidates adopted start/command identity immediately before signaling; a changed identity is skipped. `cleanup()` is the same public lifecycle operation exercised by the new shutdown regressions. A state-file PID, `isAlive`, matching port, or model name alone never authorizes orphan killing.

Focused regressions now include a reused orphan PID serving the wrong model on the same listener, a reused PID serving the same model during a requested model switch, identity change after adoption before shutdown, legacy state without identity, and same-session cleanup through a retained child handle. Exact model matching also explicitly rejects arbitrary prefixes/suffix matches and same basenames in other paths. Existing wrong-model and serialized-startup regressions remain.

Only source/caller review and `git diff --check` were performed for this follow-up. No suites, builds, typechecks, provider calls, commits, pushes, deployments or agents ran. The train must execute these regressions and validate OS identity probing and shutdown behavior before release. This source review still makes no claim about the December 7 crash cause.

## Final client deadline and frame-cap review

`raw()` now always creates its own request deadline (30 seconds for GET/DELETE, 190 seconds for POST) and composes it with a supplied caller signal using `AbortSignal.any`. A caller signal can shorten the request but cannot remove its deadline. Cancellation is checked before credential work and again before dispatch. Session/capability/parent preflight calls now receive the tool's caller signal too.

Fetch errors, non-success error-body decoding, successful JSON decoding and bounded audio/body reads preserve the original cancellation reason. Standard `AbortError` and `TimeoutError` are not relabeled as `provider-unavailable`, `provider-protocol-error` or `outcome-unknown`. Custom caller reasons are also rethrown unchanged when that signal is aborted. The TUI tool rethrows cancellation/timeouts rather than converting them to service failures, and exposes its idempotency key in metadata before submitting. CLI cancellation output retains the error name, distinct cancellation/timeout flags and recovery guidance. Cancellation does not imply accepted provider work was cancelled or free; recovery still uses existing turns/events and the same key/payload.

Source inspection confirms that attachment calls obtain account-specific limits through `limits()`, which clamps every advertised limit against the v1 maximum, then pass them into `prepareContext`. Video sampling computes `count = Math.min(requestedFrames, limits.framesPerVideo)` before timestamp selection, decoder calls or frame uploads. If the server advertises 6 frames, the default request for 12 produces at most 6. No production value of 6 was assumed or verified. A server cap below two is refused because this sampling path requires beginning/end coverage. Existing recovery journals replay their original immutable payload; they are never silently resampled under a reused idempotency key. An old payload above a subsequently lowered server cap must be rejected by the server and deliberately resubmitted under a fresh key, rather than changed behind that key.

CLI help now describes the frame count as a preference constrained by the lower server cap. High-detail source reading still uses normalized bounded images and timestamped frame evidence; no claim is made that a larger requested frame count bypasses account limits or guarantees readable detail.

Added focused regressions in `test/runtime/interpret-client.test.ts` for a caller signal that must not disable the GET deadline, exact cancellation reason during POST, custom cancellation before dispatch, and timeout during response-body decoding. They replace only the network, deadline-clock and test credential-environment edges. They have not been run. Train verification must execute these regressions and verify default-12/server-6 frame sampling against actual decoded media. Source consistency/import-target review and `git diff --check` passed; no builds, typechecks, suites, provider calls or deployments ran.

## Additive temporary-upload lifecycle contract (2026-12-09)

Applied the core-approved upload tracking contract without client keys or new user setup. `raw()` accepts a narrow typed `interpretUpload` option with a session UUID and role `capture` or `derivative`. It permits that option only for `POST /api/v1/files/uploads` and adds `X-Allternit-Interpret-Session` and `X-Allternit-Interpret-Role` there. Arbitrary account/purpose headers are not exposed as client options.

`audioInput(sessionId, ...)` verifies that the authenticated session exists and is open before reading/decoding/uploading the WAV, then creates the upload with role `capture`. This covers existing WAV input and a microphone WAV previously saved with `record`. The local `record` command itself still does not upload. `prepareContext(sessionId, ...)` also checks the existing open session before upload. Every extracted video frame and extracted video audio upload carries role `derivative` and that session UUID.

Photo/screenshot source images (including the bounded normalized source representation) and original video source uploads omit both tracking headers and retain their independent Files lifecycle. The signed PUT remains a separate fetch with Content-Type only: no account bearer, session/role/purpose headers or idempotency header is forwarded. Completion remains the existing authenticated `/api/v1/files/:id/complete` route and body, without Interpret tracking headers.

All production helper callers now pass the session UUID. Recovery journals record `uploadTrackingVersion: 1` alongside the existing session ID and immutable payload. New tracked journals reuse the same uploaded IDs and original key; they are not silently reuploaded on recovery. Legacy audio/video journals without tracking metadata return `media-not-ready` with instructions to inspect existing results before a deliberate fresh-key submission. Their stored IDs, payload and idempotency key are not rewritten. Legacy standalone photo-source recovery remains valid because its Files lifecycle did not change.

Added unrun protocol regressions covering capture/derivative/original upload creation, exact presigned PUT header isolation, unchanged completion, and missing-session refusal before capture/context file decoding or upload. All production `prepareContext`/`audioInput` callers and upload role call sites were inspected. Static import targets and `git diff --check` passed. No builds, typechecks, suites, paid calls, commits, pushes, deployments or agents ran. Train verification must execute these tests against core's temporary-upload tracking and confirm session deletion/expiry cleans tracked captures/derivatives while independent original source files remain.
