# Speech verification

## 2026-12-12 integration review

**Rebuild required.** The 315 passing tests and binaries below belong to the December 11 preview. All 236 manifest files matched before integration. The updated source is based on platform `2dd3d774a9` and UI `816645b6f`. Nine overlapping files were reconciled. Retain Delivery alongside translation in the Cloud API, account erasure, mobile entry points and docs. Platform PR #3850 and UI PR #1754 overlap this work. Reconcile those PRs before publishing. Migration 183 matches #3850 byte for byte. Apply it once. Delivery occupies 184–186. Guest profiles now use 187. Check the target ledger before any rollout.

The saved Desktop signature and exact synthetic audio round trip passed again. Offline Chrome rendered /interpret at 1340 and 390 pixels. The PWA welcome screen rendered with companion public assets, but Clerk could not load offline and service worker errors were logged. Android reached sign-in. The isolated iOS simulator stayed on the boot screen and launch was inconclusive. Signed-in speech, hardware and provider acceptance remain open.

Current checks passed for catalog mirrors, Xcode project syntax, dependency graph, whitespace and 890 docs pages. Rebuild and repeat the focused suites on these revisions, including guest migration fixtures and the updated visible Speech labels. The December 11 artifacts predate those changes.

## December 11 preview evidence

Eoj authorized local builds on 2026-12-11. Both integration trees remain
uncommitted and unpublished. These are local preview artifacts, not a production
release. Original interpretation worktrees were left untouched.

## Surface Matrix

| Surface | Build result | Runtime evidence / remaining acceptance |
| --- | --- | --- |
| Backend | Main API, Cloud API, voice service and TTS helper compiled | Main API fresh-DB liveness passed in a sandbox; local voice HTTP and audio round-trip passed; managed provider deployment/account checks pending |
| Desktop | macOS arm64 preview app packaged; deep/strict code-sign verification passed | Packaged voice/TTS/STT round-trip passed; UI hash and core Mach-O UUIDs match new builds; full signed-in GUI/microphone checks pending |
| Web wide and phone | Production bundle and typecheck passed | Five focused UI suites passed; full browser/audio checks pending (browser preview attempt could not connect) |
| PWA | Dedicated fabric-session bundle built | Phone installation, lifecycle and microphone checks pending |
| iOS | arm64/x86_64 simulator app built | Simulator/device interaction and audio permissions/headsets pending; no store archive/upload |
| Android | Native application debug APK built | Native UI/device/audio checks pending; no store release. The unrelated legacy Phone Link flavor was not built (missing Mesh.aar); Speech is in nativeapp |
| CLI/TUI | Native CLI binary and full typecheck passed | Compiled `speech catalog`, `read-aloud`, `dictate`, overwrite refusal and eight translation-client tests passed; interactive TUI microphone checks pending |
| Platform console | Production bundle built | Signed-in browser/agency checks pending |
| Docs | User/dev guides and navigation updated | 898 nav entries, 886 pages, zero link problems; dependency map and five generated catalog mirrors validated |

Desktop uses an ad-hoc local signature, is not notarized and omits the Finder
File Provider extension (it requires a team signature). Ancillary unchanged
resources were staged from an existing local build; the API, voice, TTS and
Gizzi binaries and workspace UI were rebuilt for Speech. No installed application
was replaced. No commits, pushes, deployment, production migration, paid provider
request or account cancellation was performed.

## Checks completed

Host: local Mac. Node 24 and pnpm 10.28.0; Bun 1.3.14. The initial Node 26
installation failed in better-sqlite3; the frozen Node 24 installation passed.
One queued heavy job ran at a time under the supported `train claim` build role.
Rust used a private target directory cloned from the warm base.

- Workspace UI: `pnpm typecheck`, `pnpm build`; 41 tests across the five focused
  files listed below passed.
- PWA: `pnpm exec vite build -c vite.fabric-session.config.ts` passed. This is
  the dedicated bundle; production Pages preparation/deployment remains gated.
- Voice: `cargo build --locked -p voice-service`; `cargo test --locked -p voice-service`:
  227 regular tests plus two doc tests passed, one live-fetch test ignored.
- TTS: `cargo build --locked -p allternit-tts` passed.
- Cloud: `cargo build --locked -p allternit-cloud-api --bin allternit-cloud-api`;
  `cargo test --locked -p allternit-cloud-api --lib interpret::`: 37 passed.
- Main API: `cargo build --locked -p allternit-api --bin allternit-api` passed.
  A fresh SQLite database boot reached `/health/live` HTTP 200 under a test
  sandbox denying outbound network and access to real user state.
- CLI: workspace dependencies/SDK built, `bun run typecheck`, production native
  bundle and `bun test test/runtime/interpret-client.test.ts`: eight passed.
- Console and Desktop shell: their normal production/TypeScript builds passed.
- iOS: Debug generic iOS Simulator build, code signing disabled, succeeded.
- Android: `:app:assembleNativeappDebug` succeeded. Plain `assembleDebug` also
  selects unrelated legacy flavors and failed because their Mesh.aar is absent.
- Desktop: required native helpers/catalog prepared, resources verifier passed,
  arm64 unpacked local app packaged, `codesign --verify --deep --strict` passed.

**315 targeted tests passed in total**, one live-fetch test ignored. This does
not represent the entire platform suite or device acceptance.

Focused UI files:
`src/lib/speech/adapters.test.ts`,
`src/lib/voice/local/__tests__/worker-backend.test.ts`,
`src/lib/voice/local/__tests__/native-stt.test.ts`,
`src/components/threads/__tests__/thread-chrome.test.tsx`,
`src/fabric-session/phone/screens/SettingsScreen.test.tsx`.

## Functional evidence

The newly built local engine generated a 3.99-second WAV and transcribed it back
as “Speech can run locally. This is a test of the unified speech system.” The
same check passed using the actual signed binaries inside the Desktop bundle.
The packaged sample took about 3.34 seconds to generate and 0.31 seconds to
recognize on this run. These are functional smoke results, not a model comparison
or a latency/accuracy guarantee.

The compiled CLI generated a WAV, transcribed it, and rejected an attempt to
replace the existing output while leaving its contents intact.

Build failures corrected: translation policy Result alias collision; CLI literal,
mutable-limit, request-body, tool-metadata and fetch-mock types; ActivityKit
non-Sendable activity capture (now carries an ID); Kotlin `run` name collision
and missing selection import. Translation fixtures now apply the guest migration
and respect the existing Clerk-only agency boundary. No authorization rule was
relaxed: the guest test asserts API-key refusal, then exercises public join,
replay rejection and leave using a seeded agency invite. Real Clerk controller
invite/revoke UI paths remain an acceptance item.

## Remaining production acceptance

- Desktop/web/phone/PWA: actual signed-in Chat/thread Speech modes, microphone
  permissions, undo/cancel/captions, offline model loading and fatal worker recovery.
- iOS/Android: real device recognition availability, unsupported locales, denied
  permission, headset and background/foreground transitions.
- Translation: deployed accounts, licensed provider configuration, track/epoch
  rejection, source evidence, uncertain outcomes, human takeover and settlement.
- Notebook: application-level narration and failure/oversize behavior. The shared
  local synthesis endpoint was exercised; the notebook application was not run.
- Release: verify integrated source against release main, release configurations/cross-platform CI,
  signing/notarization, store builds, deployment and live verification.

The existing managed providers remain explicit options. No new transcribe.cpp
or Moonshine Streaming runtime was installed, no provider subscription was
cancelled, and no full model evaluation was requested or performed.

Local evidence: `Research/hex-voice-audit-2026-12-11/build/` in the Allternit
operations tree, including logs, source manifests, smoke JSON/WAV files and
`artifacts/` (Desktop app, simulator app, APK, CLI, backend binaries and bundles).
