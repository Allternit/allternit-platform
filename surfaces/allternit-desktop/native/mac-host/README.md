# Native Mac host

`build.sh` builds `Allternit Native.app`, the macOS host that answers
`device.*` calls for this Mac (native-mac PLAN step 1, decisions D2 and D8).

- Source: `surfaces/allternit-mobile/ios/AllternitMac/` plus the shared
  `Core/Native/NativeCapability{Provider,Registry}.swift`, `Core/Native/Device/*.swift` and
  `SystemSurfaces/AppGroup.swift`, target `AllternitMac` in `Allternit.xcodeproj`.
- Xcode: needs Xcode 26 (Swift tools 6.2; the `markdownview` 3.0.0 package
  requires it). When `DEVELOPER_DIR` is unset and `/Applications/Xcode_26*.app`
  exists, `build.sh` uses the newest one for this build only. That is how the
  Desktop release job on the macos-15 runner (default Xcode 16.4, kept for Zig)
  builds it. A Mac whose `Xcode.app` is 26 needs nothing.
- Output: `build/Allternit Native.app` (gitignored). Derived data goes to
  `<repo>/.dd-mac` (gitignored; delete it after a build).
- Signing: Developer ID Application if the keychain has one, hardened runtime,
  `--timestamp`, entitlements from `AllternitMac.entitlements`. Not notarized here.
- Providers (step 6): the shared `Core/Native/Device/{Calendar,Reminders,Contacts,Location}Provider.swift`
  answer `device.calendar.*`, `device.reminders.*`, `device.contacts.search` and
  `device.location.get` (contract `docs/contracts/CONTRACT-device-mac-2026-12-11.md` §3).
- App Group: `MQ85968PQP.com.allternit.desktop` (team-prefixed, so a Developer ID
  build needs only the `com.apple.security.application-groups` entitlement, no
  profile). Its defaults hold the switches (`deviceAccess.<capability>`), the
  install id (`installID`, serial `mac:<install-uuid>`) and the last permission
  answer (`permission.<capability>.status`).
- Socket: `~/Library/Group Containers/MQ85968PQP.com.allternit.desktop/native-host.sock`,
  mode `0600`. Newline-delimited JSON `{id, method, params}` -> `{id, result}` |
  `{id, error:{code,message}}`. Peers must be signed by the same team; Debug
  builds accept any peer when `ALLTERNIT_NATIVE_HOST_ALLOW_ANY_PEER=1`.
  A Debug build that is not team-signed with the App Group falls back to
  `~/Library/Application Support/Allternit/native-host.sock`; release builds
  never use that path (any process can write there).
- Path limit: `sun_path` is 104 bytes with the NUL. The path is the home folder
  plus 75 bytes, so the home folder may be at most 28 bytes (`/Users/` plus a
  21-byte short name; `/Users/joe` gives 85). A longer home makes the host exit
  with `ENAMETOOLONG` at start.

## Socket methods

- `device.describe`: no params, works with every switch off. Result
  `{ok, route, verified, version, detail: {device: "mac", serial: "mac:<id>", os,
  foreground: false, access: {calendar, reminders, contacts, location}, capabilities}}`.
  `version` is the host protocol version (1; absent = spike build).
- `device.access.set {capability, enabled}`: the only way to change a switch.
  The host owns the switch state; Desktop never writes the defaults. A
  `principal` other than `runtime:desktop` is refused `permission_denied`.
  Result `{capability, enabled, access}`.
- Every other method needs `principal` and its switch on (re-read on each call):
  switch off -> `device_access_off`; OS access missing -> `needs_setup` or
  `permission_denied` from the provider.

## Permission request mode

A host started by launchd cannot raise a privacy prompt. Desktop asks through
LaunchServices instead:

```
open -n -W --stdout <file> "<Desktop>/Contents/Library/LoginItems/Allternit.app" --args --request <capability>
```

`<capability>` is `calendar`, `reminders`, `contacts` or `location`. In this mode
the host starts no socket server. It asks macOS (EventKit full access, Contacts,
CoreLocation when-in-use) only when macOS has not been asked yet, waits for the
answer (up to 5 minutes), prints exactly one line
`{"capability":"…","status":"granted|denied|restricted|not_determined"}`,
stores the status in the App Group defaults, and exits 0 when granted, 1
otherwise, 2 for an unknown capability. Desktop then calls `device.describe`
to confirm.

The pbxproj is edited by hand. Do not run xcodegen on it.
