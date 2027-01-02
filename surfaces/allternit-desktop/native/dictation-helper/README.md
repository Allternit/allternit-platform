# Allternit Native Dictation Helper

Optional macOS speech-to-text helper for Allternit Desktop. It is the backup
recognizer: `VoiceManager` in the Electron main process starts it only while the
voice sidecar has no installed TinyASR pack for the person's language, and
streams its transcripts back to the renderer via IPC. It recognizes on the
device only; if Apple has no on-device model for the language it reports an
error and no audio leaves the machine.

## Build

```bash
cd surfaces/allternit-desktop/native/dictation-helper
swiftc -O DictationHelper.swift -o DictationHelper
```

Build the binary directly in the source directory so electron-builder can
stage it:

```bash
cd surfaces/allternit-desktop/native/dictation-helper
swiftc -O DictationHelper.swift -o DictationHelper
```

`surfaces/allternit-desktop/package.json` already includes an `extraResources`
entry that copies `native/dictation-helper/DictationHelper` into the app
bundle at `Contents/Resources/native/dictation-helper/DictationHelper`.

## Runtime

`voice:start-dictation` takes an optional `{ language }` (else the app locale).
When the sidecar reports a ready `tinyasr-<id>` pack for it (`GET
/v1/speech/catalog`, `GET /v1/models`), the call answers `{ success: false,
error: 'tinyasr-pack-installed' }` and the helper is not started: use
`voice:transcribe` or the sidecar's Voice Session. A sidecar without TinyASR,
or one that is not running, leaves the helper in use.

`VoiceManager` checks for the binary at:

- Packaged: `Contents/Resources/native/dictation-helper/DictationHelper`
- Dev: compiled on first use and cached in `~/Library/Application Support/Allternit/dictation-helper/DictationHelper`

If the binary is missing or fails to start, `voice:start-dictation` returns
`success: false`.

## Permissions

The parent app needs these entitlements and Info.plist strings:

- `com.apple.security.device.microphone`
- `com.apple.security.personal-information.speech-recognition`
- `NSMicrophoneUsageDescription`
- `NSSpeechRecognitionUsageDescription`

These are declared in:

- `surfaces/allternit-desktop/build/entitlements.mac.plist`
- `surfaces/allternit-desktop/package.json` (`build.mac.extendInfo`)
