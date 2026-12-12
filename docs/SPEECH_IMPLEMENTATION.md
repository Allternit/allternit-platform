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

## Integration order

Build on platform PR #3850 and allternit-ai PR #1754. Keep their session permissions, consent, guest limits, call modes and account checks intact. The Speech change adds no migrations. The prerequisite uses 183 and 188.

## Changes

1. Canonical role/provider catalog and compatible adapters; supported models only, no fabricated readiness.
2. Native STT and managed translation select through the same registry, preserving their session protocols, permissions and ledger.
3. Generate browser/CLI/Swift/Kotlin mirrors from that catalog, then wire actual consumers.
4. Present Speech with Conversation, Translation, Dictation and Read aloud modes. Preserve deep links and saved settings.
5. Keep local defaults and explicit managed/provider policy. No silent network fallback or language substitution.
6. Run `python3 scripts/sync-speech.py --ai ../allternit-ai --check` against the paired UI checkout to verify all five bindings.

## Runtime boundaries

Browser dictation loads recognition without downloading reply voices. Local system dictation requires on-device recognition. Notebook narration defaults to the local Speech endpoint. The CLI exposes catalog, translation, WAV transcription and read-aloud through `gizzi speech`. The registry lists supported roles. Each runtime must independently verify model availability, language, permission and configuration before use.

See [verification](SPEECH_VERIFY.md) for prior preview results and outstanding release checks.
