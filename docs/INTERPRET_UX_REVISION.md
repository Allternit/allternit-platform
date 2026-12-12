# Interpret UX correction — 2026-12-09

Eoj rejected the prominent Home card and the limited test experience. Eoj selected the voice-mode controls as the entry. The earlier implementation did not fulfill the whole researched proposal; see the user guide for explicit scope gaps.

## Surface Matrix

| Surface | Change | Evidence |
|---|---|---|
| iOS | BUILD remove Home card; native voice menu with normal voice and Interpret | Source updated; Simulator Debug build6 and visual review pending |
| Android | BUILD remove Home button; native voice chooser | Source updated; no Gradle or device verification |
| Desktop | BUILD shared ChatComposer voice chooser; no Home promotion | Source updated; no build/runtime proof |
| Web desktop and phone | BUILD same shared chooser; explicit external embed retains normal voice | Source updated; no browser proof |
| PWA | BUILD shared phone chooser | Source updated; installed-PWA proof pending |
| Gizzi CLI/TUI | HAS session/media command entry; no graphical Home card | No UI navigation change required |
| Backend | HAS dedicated session contract | UI relocation does not change wire/API |
| Console | HAS account status only | No Home voice entry on console; agency policy remains unbuilt |
| Docs | BUILD correct entry and full-proposal coverage | Guide, contract and scope ledger updated |

## Beats

Waveform tap opens platform voice options without microphone/provider startup. Talk to Allternit uses existing permission/voice behavior. Interpret opens the dedicated stage from the chooser, with a quiet fade rather than a mark traveling from a Home card. Close preserves the underlying app/chat and cancels capture/output. Reduced motion uses a short opacity transition. The existing media/result flows still require a full fidelity and runtime review; this placement correction is not a complete polish pass.

## Source ownership

Core integration tree is authoritative for this revision. Historical iOS/Android/support lane snapshots and prior proof records predate it. No commits, pushes or deployments. Simulator build only; other builds/test suites remain under train rules.

Build4 was interrupted while refreshing the scratch snapshot to include a Home file restored to baseline. Build5 uses snapshot-5.json, the union of previous and current inputs, so unchanged-to-HEAD files cannot retain the rejected Home card in scratch. No success claim attaches to build4.

Build5 passed. Build6 includes the stage mark inside the stage fade instead of a separate Home-anchor overlay. No wider visual polish or live-language claim follows from this entry correction.

Current verification: build6 passed and all21 input hashes match core. Real Simulator Home has no promotion; waveform choices and Interpret entrance observed/recorded. Close/reversal could not be rechecked after CUA noWindowsAvailable/host unavailable. Dark/reduced and other-surface runtime checks remain open. This correction is not full UX acceptance. Current DAG node n_9942 / wih_4923 remains open for those checks.
