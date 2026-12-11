# Native Mac host (spike)

`build.sh` builds `Allternit Native.app`, the macOS host that answers
`device.*` calls for this Mac (native-mac PLAN step 1, decisions D2 and D8).

- Source: `surfaces/allternit-mobile/ios/AllternitMac/` plus the shared
  `Core/Native/NativeCapability{Provider,Registry}.swift` and
  `SystemSurfaces/AppGroup.swift`, target `AllternitMac` in `Allternit.xcodeproj`.
- Output: `build/Allternit Native.app` (gitignored). Derived data goes to
  `<repo>/.dd-mac` (gitignored; delete it after a build).
- Signing: Developer ID Application if the keychain has one, hardened runtime,
  `--timestamp`, entitlements from `AllternitMac.entitlements`. Not notarized here.
- Socket: `~/Library/Application Support/Allternit/native-host.sock` until the
  host gets an App Group entitlement. Newline-delimited JSON
  `{id, method, params}` -> `{id, result}` | `{id, error:{code,message}}`.
  Peers must be signed by the same team; Debug builds accept any peer when
  `ALLTERNIT_NATIVE_HOST_ALLOW_ANY_PEER=1`.

The pbxproj is edited by hand. Do not run xcodegen on it.
