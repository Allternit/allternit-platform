# Interpret iOS implementation handoff

Factory dag_594708 / n_5154. Source baseline: `75b435f5cbec4d8233ed59c2e840d8b06a324b20`. Implementation finished 2026-12-09; not a build, deployment, provider-quality, physical-duplex or latency certification.

## Surface matrix

| Surface | Lane status |
|---|---|
| iOS | Native implementation complete in this checkout; source checks passed; root owns Simulator Debug/motion review and train/physical verification |
| Backend | Separate active core lane; no edits here |
| Android | Separate active native lane; no edits here |
| Desktop / web / phone / PWA | Separate active web lane; no edits here |
| Gizzi CLI/TUI | Separate active lane; no edits here |
| Platform console | Separate active lane; no edits here |
| User/developer documentation | Separate active docs lane; this file is the iOS implementation handoff |

## Production integration and ownership

- Added `Features/Interpret/`: contract mirrors, bounded direct hosted client, account/session store, native stage, media processing, recorded fallback, live PCM transport, continuous speech decoder, static UI language copy, strict wire checks and replay cursor.
- Home's launch surface gains one additive card. Existing rail modes and general shell architecture are unchanged. `AllternitApp` intercepts Interpret custom/universal links and owns the stage overlay.
- Ported the approved preview's actual one-overlay mark/anchor pattern into one hierarchy. Home and stage emit transparent anchors; the presentation host draws one MatrixLogo, moving with the approved 0.38/0.90 spring. Reduced Motion uses a stage fade and disables mark travel. Close/reopen retains context. Motion correctness still needs root's recording; source code alone does not prove it.
- All 11 feature Swift files plus shared inbox are explicit Allternit target sources. Inbox and extension handoff are explicit AllternitShare sources. The regression file is an explicit AllternitTests source. Existing project.yml includes Features, Tests, AllternitShare and SystemSurfaces by directory, so regeneration also includes them. No xcodegen run or dependency changes.
- Only iOS files, this note and the ready sentinel are owned edits. AGENTS.md and supplied contract/review/task files were already changed/untracked; left intact. No commits, pushes, PRs, agents, builds, tests, typechecks, installs, dev servers, deployments or paid calls ran.

## Hosted API, sources and operations

- Uses the configured hosted `https://api.allternit.com` origin directly. Root and `/api/v1` bases work without duplicating the prefix. Query items are separated from path components. Auth comes from the signed-in Clerk account, checked before and after awaited requests. Runtime relay, local gateway, project keys, legacy cloud voice tickets, provider keys and local speech models are not involved.
- Private file flow is uploads admission -> signed HTTPS PUT -> complete -> fileId only. Never calls CloudFilesClient's permanent-link path, metadata-link creation, or raw?k. Source restoration uses authenticated `.../contexts/:cid/content?part=source`; speech uses authenticated turn audio. Redirects are refused. Signed upload credentials are not combined with account bearer headers.
- JSON is bounded during receipt to 64 KiB using URLSession.AsyncBytes and cancellation. Download delegates cancel source/audio receipt above their bounds. WebSocket frames are capped at 64 KiB before JSON decoding. Identifiers, enums, context/turn sizes and evidence are validated before interpolation or playback. All local media/journals use complete file protection; downloads do not enter URLCache.
- Natural typed, recorded and finalized live intents use `assist`. The first intent has no required parent. Explicit Read/Explain retain their named operations; sourceText is disclosed separately from answer text. Optional resolvedOperation labels reading/explaining. No external tools/actions or fake human takeover were added.
- Follow-ups retain all attached context IDs and the latest completed parent. Processing/failed sources cannot silently disappear. The stage limits attachments to four usable sources rather than quietly dropping earlier sources. Context state/revision is refreshed; If-Match is sent for attachment. Definite rejection can be corrected; unknown outcomes retain the exact request/key for explicit recovery.
- Pending POST body/key/revision are protected on disk. An accepted live submission removes its queued finalized ID before clearing the pending journal, so restart recovery uses the same request instead of posting a consumed utterance under a new key. Financial/settlement authority stays on the server.

## Live voice and recipient routing

- Talk automatically selects the app PCM socket for ready source STT in all six languages. liveStt gates provisional captions only. Azure's final-only adapter can buffer until audio.finish without disabling the native live microphone. Recorded WAV is an explicitly labeled fallback inside Details.
- Each signed-in device owns one track's microphone and independently receives session events. Two-person creation has reversed A/B language directions; the owner explicitly agrees to pay both directions before invitation. The B invitation is one-use server redemption through an account-authenticated join. ShareLink shares `allternit://interpret/join?inviteId=...&secret=...`; the secret is not logged or added to a stream URL. Saved role/source language restores after join/reopen.
- Input source and outgoing target come from the participant's own track. Headphone output comes from the peer track in this device's source/UI language. A Somali->English hears B English->Somali, and B hears A's English. Own outgoing translations remain visible. Single-person sessions play their own requested-language answer.
- Fresh app tickets for every connection; wss host/path checks; authenticate first; confirmation deadline; heartbeat/idle failure; explicit take-over for track-in-use. Reconnect never replays captured PCM. Known unfinished/finalized utterance IDs and the actual consumed replay cursor are protected checkpoints.
- First authenticated session.updated is confirmation only and cannot advance the replay cursor. Subsequent ascending durable replay and live events advance normally; duplicate delivery is ignored and ephemeral sequence gaps are legal. Explicit replay-expired recovery reloads session/history before a new baseline; unresolved input remains unresolved instead of being automatically recorded/submitted again.
- Capture is native AVAudioEngine with required voice processing and AVAudioConverter -> mono 16 kHz PCM16 LE. Sends exactly 100 ms chunks, sequence numbers and monotonic capture time. A bounded 300 ms preroll, RMS onset, 700 ms trailing silence and server-bounded <=30 s phrases provide end handling. Listening continues between phrases without another tap. This energy gate needs real noise/voice evaluation; it is not a claimed language model/VAD benchmark.
- At most 20 unsent chunks, 20 unacknowledged chunks and two outstanding finalized phrases. Overflow stops capture visibly rather than growing memory. ACKs are keyed by utterance AND chunk sequence. Capture, provider work and output are independent; playback does not hold a listening mutex.
- MP3/WAV chunks go into one continuous AudioFileStream/AVAudioConverter decoder per active recipient output, using actual codec/rate. A recipient FIFO separates simultaneous turn output; at most two queued turns/2 MiB compressed bytes and ten seconds of decoded PCM per active stream. Terminal ready speech drains the decoder; cached audio GET recovers gaps/replay. Ready answers auto-play, with localized Stop and saved Listen/slower playback. Muted/old-epoch output cannot silently restart.
- Single-person interruption sends the authorized own-turn epoch and mutes locally immediately. Two-person headphone Stop mutes the recipient locally; it does not send an unauthorized peer-track interrupt or cancel the opposite direction. Same-device one-mic duplex is not claimed. The reference two-person configuration uses two signed-in devices/headsets.

## Media and lifecycle

- Native PhotosPicker file transfer, camera capture, Files importer and the iOS share extension retain actual private sources. The extension stages one account-bound photo/screenshot/video, performs no upload, and asks the person to open Allternit. The app shows the retained share and requires Attach before upload. Source preview supports zoom/scroll and native video playback.
- Images are orientation-normalized and bounded for upload; the native full retained original remains available for viewing/re-reading. Video duration <=120 s and source <=100 MiB. MOV assets from Photos can export to MP4. Unsupported WebM/decoder behavior surfaces failure rather than fabricated comprehension.
- Reads capabilities.limits.framesPerVideo BEFORE sampling; a cap of six produces up to six samples, preserving beginning/end intent. Actual decoded timestamps are deduplicated and must satisfy 0 <= atMs < durationMs. Frames are <=2048 px or the lower server bound. Audio is actual mono 16 kHz PCM WAV with source-relative start and decoded duration, bounded to clip coverage. Missing audio is absent; failed extraction is unavailable. UI/Details distinguish sampled-frame coverage from frames-and-audio.
- Permission denial, input/output decoding, route changes, interruptions and media-services resets surface recovery. Bluetooth/AirPods use playAndRecord/voiceChat with Bluetooth HFP permission. No forced system English speech fallback exists.
- Exit/background cancels picker/input/upload/poll tasks, closes live sockets and stops output. It does not auto-resume a microphone on foreground. Account switches/sign-out also invalidate hosted transport, reset the view identity, delete protected pending/context caches and clear account-bound shared staging. Asynchronous camera/picker/recorder/output callbacks validate account scope/generation/identity. Media derivatives stay in their operation's generation directory, so a stale task cannot write into the next account's directory.
- Session expiry purges local retained media and pauses the stage. Delete/leave are explicit destructive actions under Details; source files independently uploaded to the owner's Files are not falsely promised deleted with the Interpret session.

## Startup evidence

Read EnvironmentStore.swift, APIClient routing, VoiceRouter.swift, LocalVoiceBackends.swift, VoiceAudioIO.swift and the existing native session startup. EnvironmentStore.init in this baseline reads UserDefaults only; no inspected evidence proves a Dec 7 model cause or a crash fix. Interpret startup does not enter that shared initializer, ModelStore, voice pack selection, sherpa/Moonshine, or the local/BYOK fallback chain. It activates native audio only on an explicit voice action, and propagates startup failure. Shared runtime/model startup was not rewritten, and no crash repair is claimed.

## Static evidence actually collected

- `xcrun swift-format lint --recursive` on all new feature/shared/extension files and InterpretReplayCursorTests.swift: clean, exit 0. This is a formatter/parser check, NOT Swift typechecking or compilation.
- `plutil -lint` on project.pbxproj, app Info.plist and share Info.plist: OK.
- `git diff --check`: clean.
- Read-only PBX inventory: Allternit has 12 Interpret sources; AllternitShare has two; AllternitTests has one. All six static language arrays contain 41 core labels. Arabic stage/results use explicit RTL; font styles scale and primary controls have a stacked narrow-width layout.
- Focused train regressions written, not run: high-sequence initial confirmation followed by older durable replay; gap/duplicate/reconnect delivery; two-device recipient routing. Assertions use cursor deliveries and routing outcomes, not source-grep or mock-call counts.

## Exact verification remaining for root/train

1. Build Debug Allternit and AllternitShare with the normal iOS project/toolchain; resolve any Swift 6/SDK diagnostics from real compilation. No compile result exists from this lane.
2. Run AllternitTests/InterpretReplayCursorTests (all three tests), plus existing DeepLinkTests, AccountSwitchTests and VoiceSessionProtocolTests if relevant to integration.
3. Simulator review/recording: Home -> stage -> source -> back -> reopen, one moving MatrixLogo, interrupt mid-transition, Reduced Motion fade, dark mode, large Dynamic Type and narrow phone; RTL and each language's core controls/status. Static Somali/Amharic/Oromo/Arabic/Spanish copy needs community review before release; do not put that implementation caveat into the everyday flow.
4. Controlled server transport exercise: auth and wrong-account access, disabled/unverified capability states, Azure stt-ready/liveStt-not-ready Talk, assist first turn/read/explain, private upload/complete, source retrieval, 6-frame long/VFR/very-short video dedupe, actual audio offsets, unsupported media, slow/oversize/chunked response cancellation and no-cache behavior.
5. Socket ordering fixture: initial snapshot seq 900, requested cursor 40, replay 41/42, then ephemeral/live 901; confirm no missed finalized input, no duplicate speech, fresh-ticket reconnect, epoch/take-over, transcript-final recovery and interrupted-job handling. Account/restart tests must cover the pending POST vs live-checkpoint write boundary.
6. Decoder fixtures: fragmented MP3 and WAV headers/packets, actual rates/channels, terminal converter drain, two interleaved turn outputs for ONE recipient, queued cached fallback, duplicate/gapped chunks, byte/PCM backpressure, stop then late delivery. No packet is a standalone audio file.
7. Two physical iPhones/headsets: A Somali->English and B English->Somali; verify each captures its source and hears peer output in its UI language, independent continuous capture/playback, echo/noise/VAD behavior, interruptions, AirPods/Bluetooth route loss/recovery, permissions, lock/background/foreground and sign-out/account-switch during capture/upload/decode.
8. Measure end-to-end latency/duplex for each advertised language/device pair and validate speech/vision quality, allowance policy and server readiness. No near-instant, duplex-quality, provider-readiness or production-ready claim is established by this source handoff.

Implementation sentinel: docs/INTERPRET_IOS_READY.sentinel. No service enablement, build, test, deploy or publish authorization is implied.

## Root's concurrent Simulator review

Root reported a first scratch Simulator compile with three new-code diagnostics and patched this owned source: the nonexistent URL encoding error case was replaced with a local InterpretFailure, and both AudioFileStream callbacks now use their nonoptional context directly. Root also added empty-chunk rejection before dereferencing byte storage. These fixes were preserved. Root is refreshing the current source into scratch for its own Debug Simulator build/recording; this lane did not run it and does not claim its outcome.

The retained original image preview now uses a native pinch-to-zoom UIScrollView. Finalized cached speech is capped at eight clips; uploaded derivative frames/audio/export files are removed after their operation. Captured WAV is deleted after accepted submission, while a failed upload retains the latest recording for explicit retry. Durable live checkpoints persist the actual consumed replay cursor plus known unfinished/finalized IDs independently of the initial snapshot. Those checkpoints and pending POST bodies stay account-bound and protected.

Local handoff artifact: `/tmp/interpret-ios-handoff.html` (not published; relay disabled for its render). Sentinel denotes source implementation completion and handoff, not Simulator/device/provider certification.

## Approved temporary-upload tracking addendum (2026-12-09)

Implemented the additive core media.rs upload contract at all four iOS upload call sites. InterpretClient.UploadPurpose distinguishes original, capture(sessionID:) and derivative(sessionID:). A validated session UUID and capture/derivative role are set only on authenticated POST /api/v1/files/uploads. The signed PUT remains a fresh request with content type/body/length only; completion uses the unchanged authenticated route without purpose headers.

Original photo/video admission explicitly uses .original and omits both Interpret headers, preserving independent Files lifecycle. Extracted video JPEGs and WAV use .derivative(sessionID:). Recorded microphone WAV uses .capture(sessionID:), and ensureSession completes BEFORE upload admission. The retained-recording retry state carries the original session ID and language; a retry cannot silently rebind the recording after the conversation or language changes. If first-session creation needs recovery, that exact pending session request is recovered before a retry can bind the previously unbound recording. Context/turn journal recovery continues to reference the existing file IDs; it does not re-upload or relabel independent files. Any fresh temporary upload retry remains server-tracked for expiry/purge, including incomplete uploads.

Rechecked every InterpretClient.upload caller and the existing recording retry path. swift-format lint for changed Client/Store files and git diff --check pass. No build, typecheck, test, provider call, credential change or deployment ran. Root's earlier live-audio/compiler fixes were not edited. Add to root/train verification: inspect admission headers for original/capture/derivative uploads; verify PUT/completion omit purpose headers; first-turn recording creates its session before upload; retry retains session/language; server expiry/session deletion rejects late completion and purges temporary captures/derivatives while originals remain independently owned.
