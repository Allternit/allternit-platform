# Interpret Android implementation handoff

Factory `dag_594708` / `n_7450`. Implemented only `surfaces/allternit-mobile/android` and these Android notes/sentinel. Approved contract: `docs/INTERPRET_CONTRACT_V1.md` and `.ts`, including `assist` and the explicit user clarification that app PCM connections depend on `stt`, while `liveStt` gates provisional captions only. No shared contract or other surface files were changed.

## Surface matrix

| Surface | This lane's state |
| --- | --- |
| Android native | Implementation complete; static inspection only; train and physical verification required |
| Backend | Separate active lane; consumes approved contract without registering alternative routes |
| iOS | Separate active lane, untouched |
| Desktop / web desktop / web phone / PWA | Separate active lane, untouched |
| Gizzi CLI/TUI | Separate active lane, untouched |
| Console | Separate active lane, untouched |
| Shared user/dev docs | Separate active lane; Android implementation and verification details recorded here |

## Native entry and intent

- Added an additive Interpret entry to actual `WorkspaceShell` Home through its sole `ShellHome` caller. No global mode or rail tab was added. Returning entry, preferred language, selected sources, session ID and recovery metadata are account-scoped. The stage hides the shell composer orb while active.
- Native Compose stage uses the current theme and pixel wordmark, scalable text, wrapping controls, primary labels for en/so/am/om/ar/es and Arabic layout direction. Incoming fade is 200 ms with stiffness 380 / damping ratio .9; reduced motion uses a 100 ms fade, with no scale spring. Exit fade is 100 ms.
- Talk and typed Send use `assist`; the first turn needs no parent. Explicit Read, Translate and Explain keep their respective operations. Follow up supplies the prior completed turn and explicitly selected contexts. `sourceText`, response/resolved operation, evidence and uncertainty are shown separately.
- `allternit://interpret` and the distinct native `Interpret with Allternit` SEND target enter Home/Interpret. Existing Share to a bot and office-document handling remain intact. Camera uses a cache-scoped, nonexported FileProvider; photo/video/document picking uses Android's OpenDocument contract. PDF is explicitly rejected with guidance to use a photo/screenshot because v1 has no PDF context.

## Account auth, private media and readiness

- Dedicated transport calls `https://api.allternit.com/api/v1/` directly using the signed-in Clerk token provider. It never uses paired computer routing, local gateways, provider credentials, permanent raw links, or legacy voice admission.
- File flow is metadata POST → signed HTTPS PUT with no account bearer → complete → private fileId. Preview uses the authenticated session/context/content route; video preview requests a timestamped frame. Speech uses the authenticated session/turn/audio route, so replay never regenerates speech.
- Coded service failures remain visible. Unknown response enums fail closed. Six-language operation readiness is server-reported; no language/model/provider fallback is invented. Response speech must match the selected direction before playback. Account allowance is checked before turn submission.
- Session/turn reads recover server state after foreground/navigation. Unknown POST outcomes preserve the exact turn payload and Idempotency-Key for explicit Recover request. Session creation, two-person creation, joins and invites preserve dedupe keys across network uncertainty. No automatic retry of microphone bytes or uncertain provider work occurs.

## Live capture, independent output, joins and recovery

- `InterpretLive` creates a track connection, validates its secure API origin, authenticates with the one-use ticket in the first WS message, consumes versioned events, records a monotonic cursor, rejects stale epochs, and uses fresh connection requests on reconnect. Explicit Move voice here requests takeover. Socket failure/closing stops input and requires recovery.
- **Cross-lane semantic clarification from Eoj:** all six languages use the app PCM socket whenever their `stt` capability is ready. Azure's lack of provider partial recognition does not disable Talk or the socket. Only provisional captions depend on `liveStt`. This lane records that clarification here; it did not edit the shared contract or other lanes.
- Talk obtains microphone permission and connects/starts automatically. AudioRecord captures 16 kHz mono PCM16; 100 ms reads carry sequence numbers and monotonic capture timestamps. ACK backlog is bounded to 20 nominal chunks / two seconds, each chunk stays below 200 ms, and the socket queue is bounded. Slow admission stops capture visibly rather than buffering indefinitely.
- Local energy/silence detection ends an utterance after approximately 900 ms silence; no-speech capture ends after 8 seconds; every utterance is capped at 30 seconds. Explicit Finish pauses listening. While listening remains enabled, finalization can rearm capture without another tap, bounded by two pending turns. No inferred speaker labels or shared A/B microphone are used.
- Capture, hosted turn work and playback have separate jobs. Ready speech automatically enters an ordered playback queue while the microphone can continue. Pause speech and Stop output are explicit; stopping output immediately releases the player and sends the turn interruption/epoch to the service. Ordered live MP3 frames now feed one MediaCodec decoder and AudioTrack; PCM16 RIFF/WAV streams feed one AudioTrack after validating the actual header. Stream sequences, MIME, duplicate hashes, pending chunks, total bytes and queued recipients are bounded. Supported codecs can play before the final saved file exists. Unsupported/invalid/interrupted streams retain the authenticated saved MP3/WAV replay path. Physical playback latency is not measured.
- Invitation creation explicitly discloses that the owner pays both tracks. Two-person sessions use reversed A/B language directions; join binds the device to B, with separate track/epoch/connection. Invited participants can read attached contexts but cannot attach owner files. Automatic two-person playback selects the incoming language for that device. Separate devices/headsets remain the reference arrangement.
- Recorded WAV fallback is available only under Details for unsupported live device capture. It is explicitly labelled and never substitutes English speech. No transport configuration is required in the normal flow.
- Background, navigation, permission denial, device-route changes, focus loss and cancellation release the appropriate microphone/player jobs. Headset inputs are preferred when available; route changes stop input/output and require reconnect. Platform echo cancellation is enabled when available. These are implementations, not physical audio-routing or echo-validation evidence.

## Bounded video and source retention

- Images are capped at 10 MiB before decoding, sampled/oriented and normalized to a JPEG with maximum 2048 px long edge. API 26/27 use bounded BitmapFactory sampling and EXIF transforms; API 28+ use sampled ImageDecoder.
- MP4/WebM input is limited to 100 MiB and 120 seconds before upload. Sampling applies the actual advertised framesPerVideo limit before extraction (including a server limit of six), within the wire maximum of 24 JPEG frames with source-relative timestamps including beginning/end. MediaExtractor/MediaCodec decode supported audio with a 30-second local processing deadline and a 120-second PCM output bound. PCM16 source channels are downmixed/resampled to 16 kHz mono WAV. Unsupported/error/timeout decoding yields explicit audio unavailable; truly silent video yields absent. A successful extraction uploads private audio and source-relative duration alongside the frame context.
- Frame-only coverage is labelled; it never claims to represent audio or events between frames. Audio offsets/duration and evidence timestamps are retained. The hosted service remains responsible for independently validating decoded media, retention and billing.
- Attached contexts survive navigation in the state holder and are recovered from the durable session after restart. Explicit source selections are saved; attaching a fifth selected source never silently drops an earlier selection. Up to 20 contexts/session and four selected contexts/turn are enforced. Source previews and faithful source text remain distinct from explanations. Media contents never authorize external actions or tools.

## Checks actually performed

- `git diff --check` passed.
- Python XML parsing passed for nativeapp AndroidManifest.xml and interpret_file_paths.xml.
- Read-only inspection covered the sole changed ShellHome caller; all new capture, playback, lifecycle and connection signatures/callers; hosted URL/auth construction; signed PUT isolation; provider/local URL/permanent-link source scan; the assist operation; and stt/liveStt gating.
- No tests, typechecks, compilation, Gradle, builds, app launches, dev servers, dependencies, paid calls, commits, pushes, PRs, merges, deployments or agents were run. Existing unrelated AGENTS.md and supplied contract/task documents were left untouched.

## Exact train/device verification still required

From `surfaces/allternit-mobile/android`, the build train should run:

```sh
./gradlew :app:assembleNativeappDebug :app:assembleNativeappRelease :app:lintNativeappDebug
```

The repository's full authorized Android train routine is `scripts/android-check.sh`; run it only in the build-train lane. No generated contract/dependency changes were needed here.

On real devices with the backend lane configured and language validation approved, verify:

1. Cold/warm signed-out/sign-in, Home/direct-return/share entry, account switching, process death, expired sessions/sources, selected-context retention and permission denial/cancel/retry.
2. Each of en/so/am/om/ar/es: natural first-turn assist, literal Read preservation, explicit Explain/Translate, contextual follow-up, ambiguity/uncertainty, language-correct automatic audio and absence of silent fallback. Human review of translated control labels remains required before release.
3. With `stt=ready` and `liveStt=unsupported`, Talk must still establish its socket and finalize speech after VAD. With liveStt ready, captions may be provisional. Validate 16 kHz PCM decoding, seq/ACK bounds, silence, 30-second finish, continuous phrase rearming, two pending turns, slow/offline backpressure, ticket expiry/used tickets, track-in-use and takeover.
4. Record while incoming speech plays on two separate signed-in devices/headsets, including reversed A/B languages and invite expiry/reuse. Measure echo, latency, interruptions, Bluetooth/wired route changes, focus loss, phone calls, lock/background/foreground and app death. **No physical duplex or latency validation is claimed.**
5. Camera rotation/EXIF, large images, malformed files, unsupported PDF, unsupported codecs, MP4/WebM at/over bounds, beginning/end frames, PCM16 mono/stereo resampling, silent/audio-unavailable/frames-and-audio coverage, source-relative timing, and source preview authorization.
6. Coded unavailable/credits/caps states, revision conflict, unknown/slow POST outcomes, exact-key recovery, interruption/late events and no repeated provider admission. Confirm private media responses, actual decoder codec behavior, accessibility/TalkBack/large fonts/Arabic direction and reduced motion.

Sentinel means implementation handoff only. Service enablement, release, translation approval and physical verification remain separate gates.

## Acceptance review closures (2026-12-09)

- Read `docs/INTERPRET_ANDROID_REVIEW.md` and incorporated the subsequent explicit routing, six-frame capability and reconnect-ordering instructions from Eoj. Eoj confirmed that message306 is the already supplied A Somali→English / B English→Somali recipient-routing paragraph, and that the review file plus this explicit text is authoritative. Its requirements are incorporated; no separate document or approval remains pending.
- Added actual bearer-authenticated DELETE calls for owner session deletion, owner removal of B, and B leaving itself. Native confirmation precedes each action. The exact pending removal path remains account-scoped until success/confirmed absence, and retry cannot clear a newer unrelated local session. Local conversation clearing follows server revocation, not an optimistic UI success.
- Captured input is pinned to an immutable connection generation, socket, utterance and epoch; old AudioRecord data/end callbacks cannot adopt new fields. AudioRecord, MediaPlayer prepared/error/completion and audio-focus callbacks carry generation checks. Permission requests use active-screen generations; camera/document results use account/screen navigation generations. Account close clears previews, draft/partial text, inbox ownership, temporary media and retained URI grants.
- Own capture language and outgoing target are derived from the assigned track after join/resume/snapshot. The single recipient queue accepts only current-epoch peer output in this device's source/UI language in two-person sessions. Example: A so→en hears B's Somali; B en→so hears A's English. Own outgoing text remains separate; stale/wrong-language speech is rejected. Local recipient mute does not attempt to interrupt a peer's input producer.
- Streaming playback uses only existing Android primitives. MP3 frame headers determine sample rate/channels and feed one continuous decoder; PCM16 WAV validates its format chunks before PCM playback. Pause, resume, stop, focus/route cancellation, decoder failure and bounded saved replay share the recipient playback lane. No codec, Bluetooth, duplex or latency claim has been physically verified.
- Added protected, bounded streaming download of the original authenticated video source to private temporary storage (100 MiB maximum) and native VideoView playback. Frame previews remain separately bounded. Neither uses permanent/raw URLs or external unauthenticated media links.
- The first authenticated session.updated confirms and installs the snapshot/epoch without advancing the replay cursor. Older unseen durable events after requested afterSeq remain eligible; duplicate events are ignored. Session revisions cannot roll state backwards during replay. Unresolved earlier utterances prevent automatic new microphone admission on reconnect.
- Added focused train regressions `InterpretDirectionTest` for A/B recipient language and epoch filtering, and `InterpretReplayCursorTest` for the high-sequence handshake/older replay ordering and duplicate suppression. These files were written but not run. Train command from the Android directory:

```sh
./gradlew :feature:shell:testDebugUnitTest --tests 'com.allternit.feature.shell.interpret.InterpretDirectionTest' --tests 'com.allternit.feature.shell.interpret.InterpretReplayCursorTest'
```

- Primary controls include accessible native icons. Core action labels, permission prompts, paused/retry notices and source/response labels use the chosen language; raw codes, state values, evidence IDs and codec/readiness diagnostics stay under Details. All translated wording still needs human review before release.
- Combined-context provider-budget failures remain explicit and retain the selected sources. The client never silently drops selected sources or extra prepared frames to make a request fit; the user must narrow the selection.
- Static rechecks: `git diff --check`, new-source whitespace inspection, edited XML parsing, and changed-signature/caller inspection. No builds, typechecks, test execution, app launches, commits, pushes, deploys, paid calls or agents.

## Final review closure

Eoj's message306 clarification closes the routing lookup item. Android receives peer speech in the local source/UI language; single-person speech follows its explicit target. In two-person mode Stop output mutes only this recipient's queue and streams; it does not interrupt an unrelated outgoing turn or the peer producer. Single-person output interruption uses its own authorized track/epoch. Final source inspection checked these paths, the initial-snapshot cursor regression, native component/URI declarations, and the changed service/media/callback callers. XML parsing, new-source whitespace scanning and `git diff --check` pass. Implementation review is complete. Train execution, native codec/device behavior, human translation review and physical duplex/latency evidence remain unverified as documented above.

## Additive temporary-upload tracking contract (2026-12-09)

Implemented Eoj's approved core media.rs contract without changing shared routes or introducing client setup:

| Uploaded bytes | Upload-creation POST tracking |
| --- | --- |
| Microphone / recorded audio-input WAV | Session UUID plus role `capture` |
| Extracted video JPEG frames | Session UUID plus role `derivative` |
| Extracted video audio WAV | Session UUID plus role `derivative` |
| Original user photo / screenshot source | No Interpret purpose headers; independent Files lifecycle |
| Original user video source | No Interpret purpose headers; independent Files lifecycle |

`InterpretUploadTracking` validates its session UUID and uses a closed capture/derivative enum. Only authenticated `POST /api/v1/files/uploads` accepts `X-Allternit-Interpret-Session` and `X-Allternit-Interpret-Role`; the transport rejects applying this tracking to other routes. Each presigned PUT is a fresh standalone request with only the media body/content type: it receives neither account Authorization nor Interpret session/role headers. The existing authenticated file-completion route is unchanged and receives no purpose headers.

Recorded fallback stops capture, ensures/retrieves the durable Interpret session before uploading the WAV, snapshots that UUID in the capture tracking, and refuses to submit the resulting file into a different conversation. Context preparation already ensures a session and now passes that immutable UUID into extraction; every derived frame/audio upload uses that same session and derivative role. The advertised frame sampling cap still applies before extraction. Live PCM remains the normal socket path and does not introduce a separate client WAV upload.

Recovery remains account/session scoped: pending turn recovery reuses the existing private fileId and exact saved turn payload/Idempotency-Key rather than creating another capture upload. Retried context preparation obtains the active session before extraction and applies the derivative tracking again. Original sources remain untagged on every path. No provider keys, credentials, transport choices or user settings were added.

Static validation for this amendment: inspected all five upload call sites, the sole media-preparation caller, upload request/completion builders, and the standalone signed-PUT client. `git diff --check` and new-source whitespace checks pass. The train should verify the above header matrix, first-conversation recorded capture, context retry and unknown-turn recovery against the configured core service. No builds, typechecks, tests, paid calls, commits, pushes, deployments or agents ran.
