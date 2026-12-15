# Allternit device host for Windows

Step 17 of the native Mac host program. The Windows side of
`docs/contracts/CONTRACT-device-mac-2026-12-11.md`: Calendar, Contacts and
Location for bots, through Allternit Desktop (`src/main/win-host-client.ts`,
`win-host-service.ts`, `device-tools.ts`).

| Item | Value |
|---|---|
| Language | C# / .NET 8, `net8.0-windows10.0.19041.0` (WinRT through the Windows SDK projection) |
| Publish | self-contained, single file, compressed (`AllternitDeviceHost.exe`). Windows has no .NET 8 runtime by default and the NSIS installer installs none |
| Pipe | `\\.\pipe\allternit-device-<user SID>`, current user only (PipeSecurity; network logons denied; FirstPipeInstance) |
| Framing | one JSON object per line: `{id, method, params}` → `{id, result}` or `{id, error:{code, message}}` |
| State | `%LOCALAPPDATA%\Allternit\device-host.json`: `installId`, `pipe`, `access` (switches), `appCalendarId`. The host owns it; Desktop reads `pipe` and changes switches only with `device.access.set` |
| Serial | `win:<install-uuid>` (lowercase UUID, made once per install) |
| Methods | `device.describe`, `device.access.set`, `device.calendar.list/create/delete`, `device.contacts.search`, `device.location.get`. `device.reminders.*` answer `unknown_method` (Windows has no Reminders store) |
| Calendar writes | go to an app-owned "Allternit" calendar (`AppCalendarsReadWrite`). Writing to the person's default calendar needs the restricted `appointmentsSystem` capability, which the approved package does not declare. `device.calendar.delete` removes only events Allternit added |

## Identity (sparse package)

`AppointmentStore` and `ContactStore` need package identity. `package/AppxManifest.xml`
is a sparse package (`uap10:AllowExternalContent`) that declares `appointments`,
`contacts`, `location` and `runFullTrust`. The exe's embedded `app.manifest` names it
(`<msix packageName="Allternit.DeviceHost" applicationId="DeviceHost">`).

Desktop registers it the first time a "This PC" switch goes on:
`AllternitDeviceHost.exe --register <resources>\device-win\AllternitDeviceHost.msix`
(PackageManager.AddPackageByUriAsync with `ExternalLocationUri` = the exe folder),
then restarts the host so it starts with identity.

The package MUST be signed by a certificate the PC trusts, and its `Publisher` MUST equal
the certificate subject. `scripts/prepare-device-win.cjs` writes the same publisher into
both manifests (`WIN_DEVICE_PUBLISHER`, default `CN=<build.win.signtoolOptions.publisherName>`)
and signs the .msix when `WIN_CSC_LINK` is set. An unsigned build ships the exe without
the .msix: the host runs, `device.describe` works, and every capability reports
`needs_setup` (`register_identity_package`).

## Modes

| Flag | Does |
|---|---|
| `--serve` (default) | pipe server; one per user (mutex) |
| `--request <calendar\|contacts\|location>` | asks Windows, prints `{capability, status}`, exits 0/1/2 |
| `--register <msix>` / `--unregister` | adds / removes the sparse package |
| `--describe` | prints `device.describe` once (CI smoke) |
| `--pipe-name` | prints this user's pipe path |

Build: `dotnet publish -c Release -o out` on Windows (CI: `windows-build-check.yml`).
