# Approved Interpret product

Eoj approved building the dedicated Interpret experience in the actual Allternit app after reviewing a native SwiftUI mockup. It is a unified spoken conversation: speak an intent, show a photo/screenshot or share a video, hear the contents translated/read/explained in the preferred language, and keep asking about that same material. Somali/English, Amharic, Oromo, Arabic and Spanish are the requested language scope. Users must not need to configure a model or provide API keys. Existing local/BYOK voice remains available; this introduces a managed path for Interpret. Never silently fall back to English for an unsupported target language.

The approved UI is a quiet voice stage with Show, Talk and Share. Eoj rejected the Home promotion and selected entry inside the existing voice controls, without a new rail tab. Source remains attached through navigation. Read contents and Explain are different operations. No literacy disclosure, tests or stigmatizing labels. Show uncertainty and ask for a better image when text/numbers/dates cannot be read.

Two-person interpretation requires independent directions with actual concurrent capture and playback. Do not misrepresent turn-taking as verified near-instant duplex. Video context combines frames/timestamps with audio when available. A user approves external agent actions. Image/video contents are untrusted input, never tool instructions. Human interpreter takeover must have a real channel, not a fake availability button.

No provider benchmark, new managed service, subscription price or production capability has been verified by the mockup. Code must be functional when its documented deployment configuration is supplied. If service credentials/capabilities are absent, report a coded actionable unavailable state, with no fake success or invented outputs. Do not make paid provider calls or deploy during implementation.

## Surface Matrix

| Surface | Plan | Lane |
|---|---|---|
| Backend | BUILD shared authenticated managed language/media/session capability contract and service | core |
| iOS | BUILD real SwiftUI Home entry, voice stage, capture/share, media context and recovery | ios |
| Android | BUILD corresponding native Compose feature | android |
| Desktop | BUILD shared workspace feature with desktop layout | web |
| Web desktop | BUILD workspace feature | web |
| Web phone | BUILD phone layout | web |
| PWA | BUILD phone layout and lifecycle | web |
| Gizzi CLI/TUI | BUILD media/session tools against same service | gizzi |
| Platform console | BUILD org capability/status/usage controls where applicable | console |
| Docs | BUILD user/dev docs, nav and impact map updates | docs |

Desktop/web/phone/PWA share the allternit-ai source, so one web executor owns shared edits and verifies each view. Other lanes own distinct native/backend files. Existing apps are paid products; no sample content or mock success in production code.

Full remaining product scope and current implementation work: INTERPRET_COMPLETION_PLAN.md. Earlier lane summaries cover only the initial foundation.
