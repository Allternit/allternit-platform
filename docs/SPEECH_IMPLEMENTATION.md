# Speech implementation

Speech is the single system. Dictation, conversation, translation and read-aloud are modes. Existing voice/interpret endpoint and package names remain compatibility identifiers.

The matrix records the December 11 preview. The December 12 integration needs a fresh build. See [verification](SPEECH_VERIFY.md) for revisions, migrations and runtime evidence.

## Surface Matrix

| Surface | Scope | Implementation/verification |
| --- | --- | --- |
| Backend | BUILD shared registry; local and managed routing consumers | Local binaries built; core/audio and targeted tests passed; live managed acceptance pending |
| Desktop | BUILD shared UI and native sidecar binding | macOS arm64 local app packaged; packaged audio passed; full GUI acceptance pending |
| Web, wide and phone | BUILD common mode labels and adapter selection | Production bundle built; browser/account acceptance pending |
| PWA | BUILD shared web changes and lifecycle compatibility | Native/dedicated bundle built; device acceptance pending |
| iOS | BUILD native catalog/routing and mode labels | Native/dedicated bundle built; device acceptance pending |
| Android | BUILD native catalog/routing and mode labels | Native/dedicated bundle built; device acceptance pending |
| Gizzi CLI/TUI | BUILD Speech command entry with compatible existing commands | Native binary/typecheck, catalog and audio commands passed |
| Platform console | BUILD shared capability labels, preserve policy | Production bundle built; browser/account acceptance pending |
| User/dev docs | BUILD Speech guide and dependency-map updates | Written; links and map validated |

## Ownership and inherited source

This session owns the new `allternit-speech` and `allternit-ai-speech` integration trees. They start at fetched origin/main (platform ada09bbe63, UI 63f61ac94) with the newer interpret-v1 branch and its current tracked/untracked product edits copied as an uncommitted baseline. Originals are untouched. Baseline hashes and inherited patches are in the local research implementation folder. Do not mistake inherited changes for new Speech edits.

## Changes

1. Canonical role/provider catalog and compatible adapters; supported models only, no fabricated readiness.
2. Native STT and managed translation select through the same registry, preserving their session protocols, permissions and ledger.
3. Generate browser/CLI/Swift/Kotlin mirrors from that catalog, then wire actual consumers.
4. Present Speech with Conversation, Translation, Dictation and Read aloud modes. Preserve deep links and saved settings.
5. Keep local defaults and explicit managed/provider policy. No silent network fallback or language substitution.
6. Update docs, map and focused functional regression sources. No model comparisons, paid calls, commits, pushes or deployments. Local builds were subsequently authorized and completed.

Local compilation and targeted tests ran under the supported build-train claim after explicit authorization. Final status distinguishes compiled artifacts from full UI/device and live-service acceptance.

## End-of-session source status

Shared registry and native composition are connected to current engine consumers;
managed translation still owns its authorization, track/epoch state and ledger.
The UI/native entrances use Speech with modes. Browser dictation loads recognition
without TTS; system dictation requires on-device recognition. Notebook narration
uses the local Speech endpoint by default. CLI has local dictation and WAV output
under `gizzi speech`, plus translation and catalog subcommands.

No new transcribe.cpp/Moonshine Streaming runtime was installed. Their interfaces
can be added through the new adapter boundary. Existing provider model retirement,
translation's inherited live-service acceptance, and hardware behavior still need
normal implementation/release verification; no model comparison is requested.

See `docs/SPEECH_VERIFY.md` for exact checks and all unverified surfaces. The local
source delta and full integration patches are saved in the research implementation
folder. Local builds and 315 targeted tests passed; commits, pushes and deployments were not performed.
