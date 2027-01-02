# Third-Party Notices

This file contains notices for open-source software incorporated into this product.

---

## TinyASR
**License:** Apache-2.0

**Source:** https://github.com/dkaraush/tinyasr (commit `c2e03f26442ab2e4b9e14c3919a85eede2f86d84`)

**Used in:** `services/voice/vendor/tinyasr/` (Rust speech recognition library; no model weights)

**On-device speech recognizer. The vendored copy keeps TinyASR's `LICENSE`; local changes are listed in its `PROVENANCE.md`.**

---

## jni and its dependencies (TinyASR Android library)
**License:** Apache-2.0 (jni, jni-sys, cesu8, cfg-if, log, thiserror); MIT (combine, bytes, memchr)

**Source:** https://github.com/jni-rs/jni-rs

**Used in:** `tinyasr-ffi-<version>.aar`, built from `services/voice/tinyasr-ffi` with the `jni` feature

**Versions, copyright lines and the MIT text are in `services/voice/THIRD_PARTY_NOTICES.md`.**

---

## GenOffice
**License:** Apache-2.0

**Copyright:** Copyright 2026 Mainfunc, Inc.

**Source:** https://github.com/genspark-ai/genoffice

**Used in:**
- `platform/packages/office-docx-engine/`
- `platform/packages/office-pptx-engine/`
- `platform/packages/office-pptx-render/`
- `platform/packages/office-file-parse/`
- `platform/packages/office-xlsx-engine/` (Rust crate from `apps/sheets/native/xlsx-engine` + Node sidecar client)

**GenOffice document office engines forked and adapted for the Allternit workspace. Each package retains a copy of the GenOffice `LICENSE` and `NOTICE` files.

---

## anydoc
**License:** MIT

**Copyright:** Copyright (c) 2026 Firecrawl

**Source:** https://github.com/firecrawl/anydoc

**Used in:** `services/office-engine/` (`@firecrawl/anydoc` npm package, pinned at `0.1.6`)

**Rust document → GFM Markdown converter with napi prebuilt Node bindings; powers the office engine's `POST /markdown` endpoint.**

---

## Freehand
**License:** MIT

**Copyright:** Copyright (c) Microsoft Corporation

**Source:** https://github.com/microsoft/FreeHand (commit `faaeec523b`)

**Used in:** `cmd/gizzi-code/src/runtime/session/` (`guidance.ts`, `context-edit.ts`, `guidance-context.ts`)

**The Lean Guidance runtime prompt, Bash description and status line are adapted from Freehand's. The editable context follows its design in a separate implementation.**

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

---

## Readability
**License:** Apache-2.0

**Copyright:** Copyright (c) 2023 Mozilla

**Source:** https://github.com/mozilla/readability

**Used in:** `services/office-engine/` (`@mozilla/readability` npm package, `0.6.0`)

**Main-content extraction for the office engine's `POST /markdown-url` endpoint (URL → Markdown).**

---

## herdr (the Allternit Factory pane engine)
**License:** Apache-2.0

**Copyright:** Copyright (c) herdr contributors

**Source:** https://github.com/herdrdev/herdr (tag v0.9.0, commit b99002ac99b09e00b4ca692436cb15a6b0d676f1)

**Used in:** `factory/pane/` (crate `allternit-factory-pane`)

**Terminal workspace engine for AI coding agents, vendored as the Allternit Factory pane engine (`allternit-factory pane`; upstream module paths and its `HERDR_*` env contract retained for upstream mergeability). Upstream is Apache-2.0 since 0.8.0; the herdr.dev self-updater, product announcements, and remote manifest fetches were removed per the P0 gut list (no runtime upstream URLs remain). LICENSE preserved in-crate.**

---

## Shizuku (adb client flow)
**License:** Apache-2.0

**Copyright:** Copyright (c) RikkaApps

**Source:** https://github.com/RikkaApps/Shizuku (master, commit b844bc491f1790c72328e1a8e5b2349f8978f0ea)

**Used in:** `surfaces/allternit-mobile/android/app/src/phonelink/java/com/allternit/phonelink/core/AdbMessage.kt`, `core/AdbClient.kt`

**The adb wire-protocol constants, message framing and the CNXN → STLS → TLS connection flow are adapted from Shizuku's `manager/.../adb/AdbMessage.kt`, `AdbProtocol.kt` and `AdbClient.kt`. Rewritten without BouncyCastle (the TLS certificate is built in-tree, `core/AdbCert.kt`) and TLS-only. No Shizuku app, binder service or native code is included.**

---

## Turndown
**License:** MIT

**Copyright:** Copyright (c) 2017 Dom Christie

**Source:** https://github.com/mixmark-io/turndown

**Used in:** `services/office-engine/` (`turndown` npm package, `7.2.0`)

**HTML → GFM Markdown conversion for the office engine's `POST /markdown-url` endpoint.**

---

## linkedom
**License:** ISC

**Copyright:** Copyright (c) 2020-present Andrea Giammarchi

**Source:** https://github.com/WebReflection/linkedom

**Used in:** `services/office-engine/` (`linkedom` npm package, `0.18.12`)

**Server-side DOM for Readability in the office engine's `POST /markdown-url` endpoint.**

---

## Kimi Code
**License:** MIT

**Copyright:** Copyright (c) 2026 Moonshot AI

**Source:** https://github.com/MoonshotAI/kimi-code

**Used in:** `cmd/gizzi-code/src/runtime/agents/adaptive-run-batch.ts`

**Adaptive agent batch scheduling adapted to Allternit's launcher contract.**

---

## open-cowork
**License:** MIT  
**Used in:** `platform/packages/cowork-engine/src/scheduler/`, `platform/packages/cowork-engine/src/memory/`, `platform/packages/cowork-engine/src/sandbox/`  
**Portions ported to TypeScript with Prisma/async adaptations.**

---

## mem0
**License:** Apache-2.0  
**Source:** https://github.com/mem0ai/mem0  
**Used in:** `tools/cowork-integration/stack/services/memory/`  
**Docker sidecar; REST and MCP interfaces on port 8765; Qdrant vector backend.**

---

## mcp-memory-service
**License:** Apache-2.0  
**Used in:** `tools/cowork-integration/stack/services/memory-mcp/`  
**Docker sidecar on port 8761; sqlite_vec backend with WAL mode.**

---

## eigent
**License:** Apache-2.0  
**Used in:**  
- `surfaces/allternit-platform/src/views/cowork/components/WorkflowPipeline.tsx` (adapted from `src/components/WorkFlow/`)  
- `surfaces/allternit-platform/src/views/cowork/components/BrowserAgentWorkspace.tsx` (adapted from `src/components/BrowserAgentWorkspace/`)  
**ReactFlow multi-agent pipeline and screenshot workspace UI; Electron dependencies removed.**

---

## cline
**License:** Apache-2.0  
**Source:** https://github.com/cline/cline  
**Used in:** `platform/packages/cowork-engine/src/approval/`  
**ApprovalGate class; auto-rules engine with timeout.**

---

## hermes-agent
**License:** MIT  
**Used in:** `cmd/allternit-api/src/cowork/scheduler.rs`  
**Cowork task scheduler; wired into allternit-api main.rs.**

---

## CoWork-OS
**License:** MIT  
**Used in:**  
- `cmd/allternit-api/src/cowork/executor.rs` (SubAgentOrchestrator)  
- `cmd/allternit-api/src/cowork/background_service.rs` (subconscious background loop)  
- `domains/cowork/connectors/linear/`, `connectors/jira/`, `connectors/google-workspace/`, `connectors/hubspot/`, `connectors/figma/`, `connectors/asana/`, `connectors/salesforce/`, `connectors/zendesk/`, `connectors/okta/`, `connectors/monday/`, `connectors/discord/`  
**MCP stdio connector servers; CRUD operations for each platform.**

---

## OpenSandbox
**License:** Apache-2.0  
**Used in:** `tools/cowork-integration/stack/services/sandbox/`  
**Docker sidecar on port 8762; opensandbox/server image with Docker socket mount.**

---

## browser-use
**License:** MIT  
**Source:** https://github.com/browser-use/browser-use  
**Used in:** `tools/cowork-integration/stack/services/browser-agent/`  
**Docker sidecar on port 8763; MCP stdio interface for browser automation.**

---

## agent-s (GUI Agents S2)
**License:** Apache-2.0  
**Used in:** `domains/computer-use/core/adapters/hybrid/orchestrator/`  
**Hybrid orchestrator for computer-use; integrated into ACU build.**

---

## DeerFlow
**License:** MIT  
**Source:** https://github.com/bytedance/deer-flow  
**Used in:** `tools/cowork-integration/stack/services/research/`  
**LangGraph-based research super-agent; gateway on port 8764.**

---

## AionUi
**License:** Apache-2.0  
**Used in:** `platform/packages/cowork-engine/src/sub-agent/`  
**TeamSession and AgentFactory; concurrency cap and HTTP sub-agent runner.**

---

## agent-zero
**License:** MIT  
**Used in:** `platform/packages/cowork-engine/src/personas/`  
**CoworkPersonaStore with built-in persona definitions.**

---

## HarnessRouter Community Edition
**License:** Apache-2.0

**Copyright:** HarnessRouter contributors (no explicit copyright line in LICENSE; standard Apache-2.0 text with upstream `NOTICE` file)

**Source:** https://github.com/HarnessRouter/harnessrouter (default-branch HEAD, commit `60c9a4556a4dd9e04dff28ad8404b006747c2204`, vendored 2026-09-10)

**Used in:** `vendor/harnessrouter-ce/`

**Reference + test-oracle material ONLY for the UHP (Unified Harness Protocol) Rust server work: protocol spec markdown, JSON Schema + OpenAPI documents, the `uhp-conformance` check suite, and pytest layouts. No code from this tree is shipped, compiled, or executed by this repo; it is not part of the cargo workspace. Full `LICENSE` preserved at `vendor/harnessrouter-ce/LICENSE`. Inventory: `docs/programs/ao/UHP_VENDOR_INVENTORY.md`.**

---

## Jev Showcase (cobusgreyling/Jev)
**License:** MIT

**Copyright:** Copyright (c) 2026 Jev Showcase contributors

**Source:** https://github.com/cobusgreyling/Jev

**Used in:** `tools/system-one-local/skills/` (`jev`, `jev-fanout`, `jev-guardrail`, `jev-route`)

**Agent-skill markdown adapted (rewritten to point at the local System One server first, with Allternit FORBIDDEN blocks added). No code copied. MIT license text reproduced in `tools/system-one-local/skills/NOTICE.md`. The System One request/response contract itself follows TypeSafe's public API docs (docs.typesafe.ai); no TypeSafe code is included.**

---

## Scratch / Original (Allternit)
The following were written from scratch for this product:
- `domains/cowork/connectors/slack/`
- `domains/cowork/connectors/github/`
- `domains/cowork/connectors/notion/`
- All platform API routes under `surfaces/allternit-platform/src/app/api/v1/cowork/`
- `platform/packages/cowork-engine/src/memory/service.ts`

---

## Allternit voice (services/voice, services/voice-tts)

**allternit-voice-service** (speech-to-text and the voice HTTP API) links
[sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx) (Apache-2.0) and
onnxruntime (MIT) statically. It contains no GPL code; this is checked at
build time by `scripts/check-voice-no-gpl.sh`.

**allternit-tts** (text-to-speech, a separate program that
allternit-voice-service starts as a child process) is licensed
**GPL-3.0-or-later**, because it links
[espeak-ng](https://github.com/espeak-ng/espeak-ng) (GPL-3.0-or-later)
through sherpa-onnx's Kokoro frontend. The full licence text ships as
`licenses/allternit-tts-GPL-3.0.txt`. Its complete corresponding source is
public at https://github.com/Allternit/allternit-tts (mirrored from
`services/voice-tts/` in the Allternit platform repository), built against
sherpa-onnx 1.13.8 (https://github.com/k2-fsa/sherpa-onnx/releases/tag/v1.13.8,
which carries the espeak-ng and piper-phonemize sources it builds).

Voice models download on first use and are not part of the installer:
Silero VAD (MIT), Moonshine (MIT), Smart Turn v3.2 (BSD-2-Clause),
Kokoro-82M (Apache-2.0) and, optionally, Parakeet TDT 0.6B v3 by NVIDIA
(CC-BY-4.0) and, for Somali, Omnilingual ASR CTC 300M v2 by Meta (Apache-2.0,
sherpa-onnx export by k2-fsa). Full list: `services/voice/THIRD_PARTY_NOTICES.md`.

**Reason Network** (reason-machines/reason-network, MIT OR Apache-2.0,
used here under Apache-2.0, Copyright 2026 Reason Machines, Inc.): the
live-session delivery order, the Claude Code messaging-socket write, the
per-harness hook output table and the unread-mail notice in
`factory/engine/src/agents/live_delivery.rs`, `factory/engine/src/agents/delivery.rs`,
`cmd/gizzi-code/src/cli/commands/hook.ts` and `cmd/gizzi-code/src/runtime/live/`
are adapted from it. Each adapted file carries that attribution in its header.

**OpenDuet** (CopilotKit/openduet, MIT, Copyright (c) 2026 CopilotKit): the
mail triage rules and prompt in
`cmd/allternit-cloud-api/src/routes/mail_triage.rs`, and the labelled set,
`build-set.py` and results format in `evals/triage/`, are adapted from its
`openbot/server/src/openduet/triage.ts` and `evals/triage/`. The licence text
is `evals/triage/LICENSE-openduet`.

**colibri** (JustVugg/colibri, Apache-2.0; we ship tag v2.2.0 from our fork
Allternit/colibri, unmodified): the local-engine colibri engine pack
(`scripts/engine-packs/build-colibri.sh`) bundles colibri's release engine
binaries and its `c/*.py` gateway files (`openai_server.py` and its modules).
Each pack carries colibri's `LICENSE`, `NOTICE` and `THIRD_PARTY_NOTICES.md`
unchanged at the pack root.

**python-build-standalone and CPython** (astral-sh/python-build-standalone,
MPL-2.0 for the build scripts; CPython 3.12 under the Python Software
Foundation License, Copyright (c) 2001 Python Software Foundation): the colibri
engine pack bundles the `install_only_stripped` build as `python/` to run
colibri's gateway. The CPython licence text is in the pack as `LICENSE-python`.

---

## unkernel JavaScript SDK

**License:** MIT

**Copyright:** Copyright (c) 2026 Pooya Parsa <pooya@pi0.io>

**Source:** https://github.com/Allternit/unkernel (fork), commit `3b71fa5`
(npm build `unkernel@0.2.0-261127-3b71fa5`)

The SDK is bundled with the app. It starts and talks to the unkernel
kernel (below) in the browser. The full licence text is in
`public/licenses/unkernel-sdk-MIT.txt` in the Allternit AI app repository.

---

## unkernel kernel and distro images

**License:** GPL-2.0-only

**Bundled:** No. The app does not contain the kernel or any distro image.
They are fetched at run time from the Allternit artifact host the first time
a user starts a box. The SDK above is a separate program that loads them as
data.

**What they are:** the unkernel kernel (a Linux kernel built to WebAssembly)
and the Alpine Linux image built for it. Alpine packages in the image carry
their own licences (mostly GPL-2.0, MIT and BSD).

**Written offer of source:** Allternit LLC will give anyone who has received
the kernel or an image the complete corresponding source code, as
GPL-2.0 section 3 requires. The source of the kernel is public at
https://github.com/Allternit/unkernel/tree/3b71fa5 (exact commit `3b71fa5`).
The build command (`guest/build.sh distro alpine`), the pinned package
versions and the same offer sit beside every published artifact in
`SOURCE.md`. The full licence text sits beside them as
`LICENSE-GPL-2.0.txt`. For the source of any Alpine package in an image,
or for a copy on physical media at cost, contact Allternit LLC through
https://allternit.com. The offer is valid for at least three
years from the date the artifact is published.

Upstream's own notices are in its `THIRD-PARTY.md` at the same commit:
https://github.com/Allternit/unkernel/blob/3b71fa5/THIRD-PARTY.md
