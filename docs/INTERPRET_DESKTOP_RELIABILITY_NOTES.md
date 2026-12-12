# Desktop voice startup reliability

Owned source: surfaces/allternit-desktop/src/main/voice-manager.ts. Public start/stop and IPC signatures remain unchanged.

The old start path returned a voice URL whenever a ChildProcess object existed, before health readiness. Concurrent first callers could each pass the health check and spawn. spawnSidecar intentionally preserves native error events for unavailable executables; VoiceManager lacked an error listener. Stop did not cancel a scheduled packaged restart, and an old process's exit handler could clear a newer child reference.

The source patch shares a pending startup promise, checks health before returning, consumes process errors, pins wait/exit handling to the actual child, guards startup generation across async boundaries, and clears scheduled restart on stop. A stopped in-flight check cannot subsequently spawn. Restart remains bounded to the existing one attempt.

Added voice-manager.startup.test.ts has three focused regressions: concurrent callers remain pending until health succeeds; spawn error reaches the caller; stop during initial health prevents spawn. These test sources have NOT run in this coding session under the build-train rule. Required train checks: existing voice-manager session endpoint/transcribe tests plus the new startup regression file in the Desktop Vitest configuration. No production app rebuild, restart, provider call or deployment has occurred.

These source findings are not a proven diagnosis of the Dec7 native or Desktop crash reports. Physical audio routing and configured model startup still require the appropriate runtime/device verification.
