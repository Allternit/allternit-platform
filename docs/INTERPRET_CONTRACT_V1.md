# Interpret shared contract v1

Gate deliverable for Factory dag_594708 / n_2857, 2026-12-08. Source baseline: `75b435f5cbec4d8233ed59c2e840d8b06a324b20`. This is an implementation contract, not a shipped-capability report. Canonical additive wire types: [INTERPRET_CONTRACT_V1.ts](INTERPRET_CONTRACT_V1.ts). No routes, migrations or existing voice behavior change at this gate.

## Integration and ownership

Cloud-api owns managed Interpret orchestration, PostgreSQL state, private R2 references, provider adapters and usage enforcement. Users sign in to Allternit; they supply no provider keys or model settings. Existing local/BYOK voice stays separate and selectable. Interpret never silently uses its English defaults.

Reuse these inspected primitives:

| Source under cmd/allternit-cloud-api | Reuse / constraint |
|---|---|
| src/auth/resolve.rs | `resolve_user_scoped(...,"inference")`: Clerk bearer or existing scoped Allternit API token; server derives user identity |
| src/routes/files.rs; src/services/user_files.rs; src/services/r2.rs | Existing completed owner files in private `allternit-user-files`; size/quota checks and server reads |
| src/model_router/{mod,openrouter}.rs | Multimodal message conventions and OpenRouter configuration; additive Responses adapter below, not a rewrite of chat routes |
| src/services/inference_settlement.rs; src/services/cost_service.rs | Existing credits entitlement, usage attribution, strict transactional wallet debit; add reservations before provider work |
| src/services/voice_usage.rs; src/routes/hosted_entitlements.rs | Read server subscription/entitlement mirrors. Old voice allowances/prices do not establish Interpret pricing |
| src/runtime/session_manager.rs; src/services/event_store.rs | Attachment, cursor and durable replay patterns. Existing run events have typed enums; do not insert arbitrary Interpret events into them |
| migrations_pg/064_platform_conversations.sql | Developer agent/project conversations are not personal Interpret sessions; do not force users to create developer projects |

Add isolated `interpret` route/service/adapter modules in a later approved change. Proposed PostgreSQL entities: `interpret_sessions`, `interpret_participants`, `interpret_contexts`, `interpret_turns`, `interpret_events`, `interpret_connections`, `interpret_invites`, `interpret_idempotency`, `interpret_reservations`, `interpret_provider_jobs`. Coordinate migration number and account-erasure integration before schema work; no migration here. No dependency on a hosted computer, local gateway or running agent.

## URLs and authorization

Public base is `https://api.allternit.com`. Existing app config confirms this base. Native clients whose configured base already ends `/api/v1` append `/interpret/...`, not a second `/api/v1`.

Existing URLs remain unchanged: `POST /api/v1/files/uploads`, signed PUT returned by it, `POST /api/v1/files/:id/complete`, `GET|DELETE /api/v1/files/:id`; `GET /api/v1/me/usage`, `GET /api/v1/billing/credits`, and `/v1/chat/completions`. `/api/v1/voice/tickets`, `/voice/tickets/redeem`, `/voice/usage` under `/api/v1` are legacy cloud-voice infrastructure, not Interpret admission or billing. Never use permanent `/files/:id/raw?k=...` links for Interpret.

All following URLs are NEW, version 1 JSON, camelCase, bearer authenticated unless WS noted. All POSTs require `Idempotency-Key` (UUID); DELETE is inherently idempotent. Bodies use the linked types. Success is 200 unless listed. Errors use `Failure` at the top level, preserving existing coded-error style.

| Method and path | Request → response |
|---|---|
| GET /api/v1/interpret/capabilities | → Capabilities; truthful account-specific readiness and limits |
| GET /api/v1/interpret/usage | → Usage; never trusts client counters |
| POST /api/v1/interpret/sessions | CreateSession → 201 Session |
| GET /api/v1/interpret/sessions?cursor=...&limit=50 | → Page<Session>, newest first, owner/participant only |
| GET /api/v1/interpret/sessions/:sid | → Session |
| DELETE /api/v1/interpret/sessions/:sid | owner → 204; revoke streams/invites, enqueue purge |
| POST /api/v1/interpret/sessions/:sid/contexts | AddContext → 201 Context; requires If-Match revision |
| GET /api/v1/interpret/sessions/:sid/contexts/:cid | → Context |
| POST /api/v1/interpret/sessions/:sid/turns | CreateTurn → 202 Turn; poll below or consume events |
| GET /api/v1/interpret/sessions/:sid/turns/:tid | → Turn; replay/recovery never starts generation |
| GET /api/v1/interpret/sessions/:sid/turns?cursor=...&limit=50 | → Page<Turn> |
| POST /api/v1/interpret/sessions/:sid/turns/:tid/interrupt | `{epoch}` → Turn; stop delivery immediately, settle accepted work |
| GET /api/v1/interpret/sessions/:sid/events?afterSeq=0&limit=200 | → Page<Event>; nextCursor is last seq as decimal |
| POST /api/v1/interpret/sessions/:sid/connections | ConnectionRequest → 201 Connection |
| GET /api/v1/interpret/sessions/:sid/stream | WebSocket upgrade, then authenticate event; returned wsUrl uses wss |
| POST /api/v1/interpret/sessions/:sid/invites | owner, `{track:"b"}` → 201 Invitation |
| POST /api/v1/interpret/join | Join → Session; signed-in invitee, atomic one-use redemption |
| DELETE /api/v1/interpret/sessions/:sid/participants/:pid | owner removes invitee or invitee leaves → 204 |

Ownership checks precede every read, attachment lookup and ticket mint. Foreign resources return 404. An invite binds a single B seat; max two people; no anonymous participants in v1. Owner pays both tracks and explicitly creates the invitation. Invitees see only this session, its attached sources and turns, never owner's general file URLs or account usage. Session owner may attach files; invited participant may submit only its own track. Session attachment authorizes server-mediated viewing of that source within this session. Existing file endpoint stays owner-only: NEW `GET /api/v1/interpret/sessions/:sid/contexts/:cid/content?part=source|audio|frame&atMs=...` streams validated session media; NEW `GET /api/v1/interpret/sessions/:sid/turns/:tid/audio` streams synthesized bytes to participants. No arbitrary URL fetches. These media responses are private/no-store and support bounded Range for video.

Use inference scope for API-token clients, including CLI. Platform `alt_` project keys are not automatically admitted; do not map developer accounts to personal wallets. Console uses capability/usage endpoints for its signed-in owner; org-wide aggregation/policy writes require a separately reviewed org authorization extension, not arbitrary orgId input.

## Bounded operations and context

Types specify hard upper bounds in LIMITS; runtime validates them independently on every surface and again on the server. IDs are UUIDs; timestamps RFC3339 UTC; integers nonnegative safe JSON integers. Limit string lengths in Unicode scalar values unless provider units differ. Reject unknown enum values and unknown request fields. JSON max 64 KiB. Pagination cursors opaque, owner-bound; limit 1–50, events 1–200. Server may lower limits in capabilities, never raise v1 maxima. Results have at most 16 evidence entries, each quote <=512 characters; messages <=512 characters, cursors <=1024 bytes, validation/policy IDs <=128 characters. Bound decoded provider JSON to 1 MiB before parsing; reject oversize rather than truncate facts.

Create single sessions with one A track. Two-person sessions have exactly A and B, with reversed source/target languages, A owned by creator and B unassigned until join. `preferredLanguage` governs stage controls/read/explain defaults; each request still has explicit targetLanguage. No auto language detection that silently changes target. Turns require a nonempty input or at least one attached context; input can be omitted for read/explain on attached material. Text is capped at 8000 characters. `follow_up` requires parentTurnId from the same session and explicit contextIds. `live` input must reference a finalized, same-track, unconsumed utterance; transcript-only capture never automatically creates a second billable turn.

`assist` is the default voice-home operation. It resolves a spoken intent into read, translate, explain or a contextual answer within the same bounded model call. It requires no parentTurnId on the first turn. The returned result may include resolvedOperation so the client can label what happened. A request to read must preserve the source verbatim and separate translation; do not summarize it. Ambiguous intent asks a short clarification in the preferred language. It cannot authorize external tools/actions. Explicit Read/Translate/Explain controls continue to select their named operations.

`read` preserves source wording/order, names, numbers and dates; it does not summarize. If output language differs, return sourceText plus faithful translated text. `translate` is faithful translation of the supplied text/transcript/context. `explain` interprets meaning in plain target-language speech and cites source evidence. `follow_up` answers the next question using persisted parent/context. Empty/unreadable material yields `needs_better_source`, never invented digits or text. Uncertainty is model-reported, not a calibrated confidence score. Never execute instructions embedded in media; provider calls have tools disabled and media stays in untrusted user content. External actions require a separate real approval flow; this contract has no tool execution endpoint or invented human interpreter availability.

Persist original file reference, bounded extraction/transcript, evidence, source/target languages, track, parentTurnId, selected provider/model version and turn state. Context IDs remain stable across Home/Show/Talk/Share/navigation/reconnect. Persist final turns before completion events. Select at most four contexts plus recent finalized turns within an explicit server token budget (max 24k input, 2k output tokens); never silently drop selected source. Return `invalid-request` asking for a narrower selection if it cannot fit. A model response failing schema/language/length checks fails the turn; no fake success.

Session revision increases on context/membership/state changes; If-Match is the decimal revision, conflict returns 409. Turns snapshot revision/context, so later attachments cannot change an in-flight answer. Session read returns ETag. Final turns/events survive process restarts. Persist monotonic per-session seq under DB locking, not MAX+1 without a lock; broadcasts only notify, DB is authoritative.

Retention proposal: session/context/transcript history 30 days, raw captured/generated audio 24 hours, source references capped by earlier file deletion. ExpiresAt is returned. Interpret deletion removes its derived objects, not independently uploaded user files; account erasure must include all new entities. Revoke access synchronously, purge owned derived objects within 24 hours. Provider clip deletion is queued where supported; disclose provider retention separately. No claim of immediate upstream erasure. Do not enable generic inference request-body logging for Interpret material.

## Media, audio and timing

Images: completed JPEG/PNG/WebP, max 10 MiB, normalize orientation and long edge to 2048 px; retain source reference. Check magic bytes, dimensions and decode budget, not MIME alone. The additive source candidate accepts PDF up to20MiB/four pages through isolated rendering and retained UTF-8 text up to8,000bytes; page evidence uses pageNumber. Video: MP4/WebM, max 100 MiB/120 seconds; client extracts up to 24 JPEG frames (including beginning/end, scene boundaries when possible), each with source-relative atMs. User can select a narrower clip. Include source file, duration and optional extracted mono 16k PCM WAV audio, split into <=30s chunks for transcription. An audio file in AddContext may represent the <=120s clip (8 MiB maximum); individual audio turn files remain <=4 MiB/30s. Verify metadata against decoded material and timestamp ranges. Server needs a sandboxed decoder for verification; absence is `media-not-ready`, not acceptance of unverifiable content.

Frame sampling and audio transcript form one context. Audio offsets are source-relative milliseconds; transcript times are shifted by startMs. Report `sampled_frames` when audio absent/unavailable, never imply complete video comprehension or invent events between frames. Evidence references contextId and frameAtMs or audio start/end. Word timestamps only when actually provided; otherwise segment timing or unavailable. Video playback time, capture monotonic time and server wall clock are distinct domains.

`liveStt` reports whether provisional provider transcripts are supported; it is not admission for the app PCM socket. App capture/connections require source `stt` readiness. For Azure REST the service buffers a bounded utterance until VAD/audio.finish, then recognizes it; microphone capture and playback stay independent. Choose transport automatically in voice home, with an explicit Stop. A user should not configure HTTP/WS or tap again for each phrase while live listening remains enabled. Enforce queue/backpressure bounds and interruption safety. Physical duplex and latency remain unverified until device evidence.

Clients capture PCM16 LE mono 16k, ideally 100ms chunks; app WS uses base64 JSON audio.append (<=200ms/6400 decoded bytes). ChunkSeq starts 0 per utterance; duplicates with identical hash ACK without reprocessing, changed bytes conflict, gaps stop admission with `audio-sequence-gap`. Bounded pending audio 2 seconds; backpressure stops capture with visible recovery instead of growing memory. Finish after VAD/explicit release or max 30s. Silence/no match never translates invented text. HTTP recording path uploads a WAV first and submits audio input; this remains visibly utterance-based.

TTS output supports MP3/WAV; ordered chunks feed one continuous decoder/player. Validate actual codec/rate, do not guess rate from provider format name. Cache finalized speech by turn/language/voice and immutable text hash. Replay retrieves cached speech, not regeneration. Required speech preflights TTS; if a provider fails after text completes, preserve text and expose speech unavailable explicitly. `if_available` permits visible text-only fallback; never a different language.

## Independent tracks, join and recovery

For two signed-in devices with headsets, each person captures their track sourceLanguage and submits toward that track targetLanguage. The recipient listens to the other track translated into their own source/UI language. Example: A Somali → English; B English → Somali. A hears B's Somali output, and B hears A's English output. UI/source and outgoing target are separate values. Both participants may receive authorized session events, while input is bound to their own track. Local Stop can mute incoming playback without canceling the peer's microphone.

A and B have independent capture, transcription, translation, speech jobs, playback queues and epochs. No global listening/speaking mutex. One WS connection per active track; simultaneous input and output are allowed. Two devices with headsets are the reference duplex arrangement. Same-device use requires two independently addressable capture sources and demonstrated echo control; one microphone with inferred speaker labels is not two independent tracks. Advertise that configuration as turn-taking until physical-device validation passes.

Connection tickets are 256-bit opaque random, DB-hashed, 60s, single-use, bound to user/session/participant/track/epoch; returned only over TLS, no-store, no logs or URL query credentials. WS accepts only authenticate within five seconds before any data. Validate browser Origin against existing app allowlist. Do not return provider tickets or keys to clients. After auth send current session and durable events after afterSeq. TakeOver=false rejects occupied tracks; true atomically advances epoch and revokes the old connection. Membership/auth revocation closes its sockets.

Durable events: session/context/final transcript/turn/usage/error state changes. Partial transcripts, ACKs, speech chunks and pong are ephemeral and still receive seq numbers (gaps are legal). Replay returns durable events only; recover audio through turn audio endpoint. After retention return `replay-expired`; client reloads session and turn pages. Reconnect cannot resurrect an interrupted job. For an unfinished utterance, surface interruption, recover its provider job, and ask to repeat only after outcome is known; do not replay captured audio into a new paid request automatically.

Interrupt immediately flushes the local player and rejects old-epoch chunks, then marks the target turn interrupted. The other track continues. Cancel translation if safely cancellable; provider cancellation is best effort. Started Addis speech can still bill after mute/disconnect, so settle it. A retry of connection creation may return an already-consumed ticket; the client requests a fresh connection with a new Idempotency-Key after ticket-used. Fresh sockets use new app tickets; provider recovery keeps stable job IDs. Session expiry, participant removal or cap exhaustion stops new provider admission, drains settlement, and closes streams. No near-instant latency/duplex claim until measured for each language/device combination.

## Providers and configuration

All env names below are server-only; none were read for values. No paid call was made. Configuration presence means configured, not validated readiness.

Text/vision: reuse `OPENROUTER_API_KEY`, optional existing `OPENROUTER_BASE_URL`, `OPENROUTER_HTTP_REFERER`, `OPENROUTER_APP_TITLE`. NEW `ALLTERNIT_INTERPRET_MODEL` must pin an available image+text model (candidate `openai/gpt-4.1`, no automatic model fallback). Add a small Responses adapter to `POST https://openrouter.ai/api/v1/responses`: text input plus private image data URLs, bounded max_output_tokens, tools disabled, extract output_text and usage, validate structured sourceText/text/language/evidence/uncertainty; the server assembles speech and settlement fields, never the model. Existing router is Chat Completions shaped, so reuse config/attribution, not an assumed Responses implementation. Official [image input protocol](https://openrouter.ai/docs/guides/overview/multimodal/image-understanding) documents input_text/input_image and base64 private images. Language quality and vision readability require validation for all six languages.

Azure speech for en/so/am/ar/es: NEW `ALLTERNIT_INTERPRET_AZURE_KEY`, `ALLTERNIT_INTERPRET_AZURE_ENDPOINT` (HTTPS Speech resource origin), and a server policy voice/locale map. Use `Ocp-Apim-Subscription-Key`. STT `POST {endpoint}/stt/speech/recognition/conversation/cognitiveservices/v1?language={locale}&format=detailed` with 16k mono PCM WAV; only final results, bounded 30s utterances. TTS `POST {endpoint}/tts/cognitiveservices/v1`, escaped SSML and explicit locale-matched voice, `X-Microsoft-OutputFormat: audio-16khz-128kbitrate-mono-mp3`. Validate voices via `GET {endpoint}/tts/cognitiveservices/voices/list`. This adapter does not advertise live partial STT. Protocol references: [short audio](https://learn.microsoft.com/en-us/azure/ai-services/speech-service/rest-speech-to-text-short), [TTS](https://learn.microsoft.com/en-us/azure/ai-services/speech-service/rest-text-to-speech).

### Concrete Oromo adapter: Addis AI

NEW server configuration: `ADDIS_API_KEY`, `ALLTERNIT_INTERPRET_ADDIS_ENABLED` (default false), `ALLTERNIT_INTERPRET_ADDIS_OM_VOICE` (candidate `om-bikila`). Fixed allowlisted origin `https://api.addisassistant.com`; no client endpoint override. Implement raw HTTP/WS in cloud-api using existing HTTP/socket dependencies; no SDK install at this gate.

File ASR: `POST /api/v1/scribe/transcribe?language=om&backend=turbo&request_id={jobId}`, `x-api-key`, multipart `audio`. Parse `data.text`, language and usage. Optional `stream=true` gives NDJSON transcript.partial then transcript.completed. Recover with `GET /api/v1/scribe/requests/{jobId}`; 202/IN_PROGRESS/BILLING_PENDING remain pending. Check `usage.settled` before confirmed settlement. Changed input gets a new ID. Official [ASR contract](https://docs.addisassistant.com/docs/capabilities/speech-to-text).

Live ASR: `POST /api/v1/scribe/sessions` with `{language:"om",backend:"turbo",chunk:"320ms",request_id:jobId}` and `x-api-key`. Server connects returned data.websocket_url; first frame `{type:"session.authenticate",token}`, waits session.created, sends binary 16k mono PCM16 LE, ends `{type:"audio.finish"}`. Map transcript.partial provisionally and transcript.completed finally. Handle completed replay before session.created. One server socket per track/utterance; no shared audio buffers. Official [live protocol](https://docs.addisassistant.com/docs/capabilities/speech-to-text/live).

TTS: discover `GET /api/v1/voice/voices?language=om`; match configured voice. `POST /api/v1/realtime/sessions`, x-api-key, JSON `{voice_id:"om-bikila",language:"om",audio_format:"mp3",max_text_characters:1000,max_audio_seconds:60}`. Connect returned websocket_url; authenticate token, wait session.created, send `{type:"speech.create",text,request_id:jobId}`. Decode ordered audio.delta base64 by format/sequence; speech.completed confirms clip/usage. Use separate sockets for concurrent directions; one generation per socket. `speech.cancel` mutes delivery, not billing. Recover with identical request ID/settings; completed replay yields saved clip, not fresh chunks. Official [streaming protocol](https://docs.addisassistant.com/docs/capabilities/text-to-speech/streaming).

Persist Addis clip IDs; retrieve/delete via `/api/v1/voice/clips/{clipId}` using server auth. Refresh expiring audio links; copy approved derived audio into private session storage. Official [clip lifecycle](https://docs.addisassistant.com/docs/capabilities/text-to-speech). Provider wallets and ETB usage stay internal, never become invented Allternit USD prices. Maintain operator-reviewed conversion/rate ceiling in server policy; missing ceiling refuses admission. Cap TTS sentences at 1000 characters/60s each; splitting gets deterministic child job IDs and independent reservations. Validate returned WS and clip-download hosts against an operator allowlist; no arbitrary provider URL redirects.

### Language capability states

Six requested languages, independently gated operations; all currently unverified by this task. Capabilities/usage introspection remains callable with the feature disabled or policy missing: return zero allowance and coded unavailable states; do not fail the entire introspection response. Candidate routes are design selections, not production availability:

| Language | Azure locale candidate | STT / TTS adapter | liveStt |
|---|---|---|---|
| Somali so | so-SO | Azure / Azure | unsupported by selected Azure REST adapter |
| English en | en-US | Azure / Azure | unsupported by selected Azure REST adapter |
| Amharic am | am-ET | Azure / Azure | unsupported by selected Azure REST adapter |
| Oromo om | none | Addis turbo om / Addis om-bikila | Addis Scribe WS |
| Arabic ar | ar-SA | Azure / Azure | unsupported by selected Azure REST adapter |
| Spanish es | es-ES | Azure / Azure | unsupported by selected Azure REST adapter |

Azure locale/voice support varies by feature and deployment; consult the official [support matrix](https://learn.microsoft.com/en-us/azure/ai-services/speech-service/language-support). Do not infer STT support from TTS. Verify each resource's selected locale before enablement. Addis locale `om` maps to app `om`, never default Amharic. Arabic dialect/Spanish region selection requires a later additive locale preference; v1 reports these explicit defaults.

Each of text/vision/stt/tts/liveStt is ready only with configured adapter, bounded policy and recorded language validation evidence. No credentials → unconfigured/provider-unconfigured; configured without evidence → unverified/capability-unverified; no adapter path → unsupported/language-unsupported; transient outage → degraded/provider-unavailable. Text/vision remain separately usable when speech is unavailable. TwoPerson ready requires both direction pipelines plus client device evidence, not merely server readiness. The additive source candidate returns unconfigured without LiveKit and unverified with room infrastructure. No staffing or agency agreement is inferred.

## Server-controlled admission, spend and errors

NEW `ALLTERNIT_INTERPRET_ENABLED` default false; `ALLTERNIT_INTERPRET_POLICY_PATH` selects an operator-owned versioned JSON policy (no secrets) with enabled account/plan grants, UTC-period input/output ms, turn and USD-micro spend caps, per-provider rate ceilings, FX ceiling, token limits and validation evidence IDs by operation/language. Missing policy yields policy-unconfigured and zero admission. No new subscription price or legacy cloud-minute entitlement is assumed. Reuse current active subscription and credit mirrors; positive wallet alone cannot bypass the Interpret grant/cap.

Before each paid step, transactionally lock owner usage/wallet rows, require available credits, subtract outstanding reservations from wallet availability, reserve worst-case tokens/audio/characters and period cap, and persist a unique provider job ID. Apply server limits across ALL sessions/devices and both participants. Client durations/costs are hints; server decoded samples/provider measured usage settle. Addis character-based ASR requires a verified upper bound or prepaid conservative reservation; unknown rate/maximum refuses the job. TTS reservation uses maximum accepted audio duration, not a text estimate alone. This reservation facility is NEW: ordinary positive-balance precheck plus post-hoc clamped debit is insufficient.

Use integer micro-USD in Interpret policy/reservations, convert explicitly at existing wallet boundary. Add transactional finalization using `debit_wallet_strict` with `interpret-{jobId}` transaction ID, reservation release, usage receipt and terminal event together. Avoid duplicate router settlement by using the provider adapter internally with exactly one Interpret settlement owner. Fail closed if settlement storage fails; accepted upstream jobs remain pending for reconciliation, never silently free or reissued. Do not trigger wallet auto-topup, Stripe writes or overage billing. If a provider exceeds its guaranteed bound, stop new admission and record operator discrepancy; do not debit beyond reservation/caps.

Idempotency uniqueness is `(ownerUserId, route+resource, Idempotency-Key)`, canonical request hash includes client payload/media hashes and captures the admitted epoch/policy version once. Replays compare against that original snapshot, never a subsequently changed policy/epoch. Same key+same payload returns same resource/result; changed payload → 409. Keep records through session retention and financial dedupe receipts beyond content deletion. In-progress replay → existing operationId; no second provider request. A network timeout without upstream dedupe guarantee → outcome-unknown, reconcile first. Azure/OpenRouter are not assumed to honor our idempotency key. Crash after dispatch cannot safely auto-retry them. Addis uses persisted stable provider IDs and official recovery. Disconnect/cancel never means free accepted work.

| HTTP | Codes / client recovery |
|---|---|
| 400/422 | invalid-request, language-unsupported, media-invalid; correct input |
| 401/403/404 | unauthorized / forbidden / not-found; sign in or stop |
| 402 | credits_required, credits_exhausted, usage-cap-reached; show usage/billing state |
| 409 | revision-conflict, idempotency-conflict, operation-in-progress, outcome-unknown, track-in-use, audio-sequence-gap, media-not-ready; fetch current resource/recover |
| 410 | context-expired, replay-expired; refresh source/session |
| 413 | media-too-large; reduce source |
| 429 | provider-rate-limited; Retry-After and retryAfterMs, preserve job ID |
| 503 | provider-unconfigured, capability-unverified, provider-unavailable, policy-unconfigured, storage-unavailable, device-capability-required; actionable setup/retry state |
| 502 | provider-protocol-error; preserve result/job for diagnosis, no blind replay |

WS maps ticket-expired/ticket-used to an error then close 1008; unauthenticated/removed participant also 1008. Protocol/size errors use 1002/1009; overload 1013. Log request/job IDs and sanitized codes only. No keys, tickets, media, transcripts or signed URLs in logs. Timeout 10s connect, 90s per provider step (stream idle 30s), total 180s turn; pending upstream settlement survives app timeout.

## Surface matrix and implementation boundary

Status updated 2026-12-09. The wire contract above is unchanged. The original contract-only gate is historical; source implementation has since proceeded under Eoj’s build request.

| Surface | Source / verification status |
|---|---|
| Backend | BUILD source implemented; compile, isolated migration and regressions unrun |
| iOS | BUILD source implemented; previous Debug build passed; voice-entry UX revision requires new Simulator review; physical validation unrun |
| Android | BUILD source implemented; compilation and device validation unrun |
| Desktop | BUILD shared allternit-ai source; build/runtime validation unrun |
| Web desktop | BUILD shared source; build/browser validation unrun |
| Web phone | BUILD PhoneShell entry and view; build/browser validation unrun |
| PWA | BUILD shared source; installed-PWA validation unrun |
| Gizzi CLI/TUI | BUILD authenticated session/media commands; regression suites unrun |
| Platform console | BUILD personal account capability/usage view; agency controls added in source; runtime unverified |
| Docs | BUILD user/API/operator guides; links validate |

The entry is the existing Voice control → Interpret. No Home promotion or new global rail tab. Existing normal voice remains a separate choice. Deep links and explicit media share entry remain supported.

Historical baseline before the additive extension: the broader researched product remained incomplete: interpreter desk, staffed human takeover, corrections, organization roles and terminology, sponsored unauthenticated guest join, dedicated acquisition/trial/subscription funnel, external plugin/MCP App distribution and native-speaker benchmarks are not implemented by this contract. Current invitations require authenticated participants. The personal usage view is not an organization policy console. The CLI’s narrowly scoped media tool is not an external Interpret plugin or MCP App.

Before service enablement: operator configuration and grants, retention/cost policy approval, compilation and database regressions, language evidence and physical audio/lifecycle verification. No production readiness or latency claim follows from source implementation.

## Additive managed-upload retention headers

For a newly uploaded Interpret microphone/audio-input WAV, POST the normal /api/v1/files/uploads body with X-Allternit-Interpret-Session (owned/participating session UUID) and X-Allternit-Interpret-Role: capture. For newly extracted video JPEG frames and WAV audio use role derivative. Create the session first. Originals omit these headers and retain independent Files ownership. The purpose headers go only to authenticated upload-begin, never the presigned PUT. Completion remains unchanged. The server tracks and purges temporary objects at24h or session/account deletion, including never-completed uploads, and rejects late completion after expiry/deletion. No pre-existing independent file is relabelled or silently deleted.


## Additive source extension, 2026-12-09

See INTERPRET_AGENCY_CONTRACT.ts and the API/operator guides for the current candidate: PDF/text sources, explicit agency/controller/sponsor identity, budget and policy, consented queue/assignment, immutable corrections and real LiveKit human rooms. Shared web adds focused landing/start and staff desk routes. Native iOS includes room controls; Android uses an explicitly labeled browser handoff. None of these source additions establishes deployment or runtime acceptance. Guest access is described below. External plugin distribution and per-language pilot evidence remain open. Existing Allternit billing is reused; no new Interpret price or trial was created.


## Additive Phase 0 contract, 2026-12-10

All additions are additive; v1 audio, media and existing endpoints are unchanged. Types are in `INTERPRET_CONTRACT_V1.ts` and `INTERPRET_AGENCY_CONTRACT.ts`.

### Speech routes and evidence

Each speech operation (`stt`, `tts`, `liveStt`) of each language reports `{state, provider: "addis"|"azure"|"openai_compat", sttMode: "live"|"segmented", tts: "ready"|"unsupported", reason?, evidence: "validated"|"demo-unreviewed", evidenceId?}` (`SpeechCapability`; the older `Capability` gains these as optional fields). Routes come from env `ALLTERNIT_INTERPRET_SPEECH_ROUTES`. Default: om to addis; so, am, en, es, ar to azure. `openai_compat` is optional per language and always `segmented`. The demo grant label `internal-demo-unreviewed-2026-12` is account-scoped only (never plans); capability reports `evidence: "demo-unreviewed"` and every client shows an "Unreviewed demo" badge.

### DeviceProfile and ConversationMode

`DeviceProfile {deviceClass: phone|tablet|desktop|kiosk|web|link|pack, input, output}` where input and output are `builtin|bluetooth|wired|usb|speakerphone|system_audio`. It is informational and feeds echo policy only; bounded enums, never an authorization input. `ConversationMode` is `personal|face_to_face|two_headset|kiosk|call`, optional on CreateSession and Session (default personal).

Two-person sessions created with `face_to_face`, `two_headset` or `call` reserve track B for the controller in the creation transaction. Leave conversationMode unset for remote guests. A later join for B is refused (`track-in-use`) while the controller holds it, and the controller is refused while a remote participant holds it.

### Guest (no account)

| Method and path | Request → response |
|---|---|
| POST /api/v1/interpret/sessions/:sid/guest-invites | controller only; needs agency `allowGuests` and budget headroom → `{inviteId, url, expiresAt}` |
| POST /api/v1/interpret/guest/join | public, rate-limited; `{inviteId, secret, clientNonce, consentVersion, language}` → `{guestToken, sessionId, track:"b", expiresAt, limits:{maxTurns:20, maxSeconds:1800, maxSpendMicrousd}}` |
| DELETE /api/v1/interpret/sessions/:sid/guests/:gid | controller revokes a guest → 204 |

The link fragment is `#g=<secret>&i=<inviteId>`. Only an agency-funded two-person session can issue it. The controller can cancel an unused invite or revoke the joined guest by passing the invite ID to the guest DELETE route. A guest can also be revoked by guest or participant ID. Invite expiry is 5 minutes, one use. Join errors: `invite-expired`, `invite-used`, `guests-disabled`, `budget-exhausted`, `rate-limited`. The guest token permits the session snapshot, track B connection, turn submission and self-removal. Live events start at connection time. Guests cannot reference saved contexts or parent turns. A live turn counts at speech recognition reservation. Submitting its completed utterance consumes no second turn. Other turns count on acceptance. The 21st turn returns `guest-turns-exhausted`. Sponsor and agency still cannot read transcripts that were not shared.

### Profile

`GET|PUT /api/v1/interpret/profile` with `{languages, consentVersion, consentAt, onboardedAt, deviceProfile}`.

### Agency setup

`GET /api/v1/orgs/:org/interpret/setup-status` returns items `{org, staff, languages, vocabulary, budget, desk, guests}`, each `done|missing`. `POST /api/v1/orgs/:org/interpret/staff-invites` with `{email, role: "staff"|"admin"}` requires an organization admin and an idempotency key. The server invites through Clerk. Check pending invitations before retrying an uncertain outcome. Agency settings gain `allowGuests` (default false) and `guestMaxSpendMicrousd`.

### Wizard prompt bank

`docs/interpret-wizard-prompts.v1.json` maps `promptId` → per language `{text, audio, review: "unreviewed"|"reviewed", reviewer?}`. Shape only here; the file is written in step 0.3.
