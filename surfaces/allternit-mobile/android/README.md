# Allternit Phone Link for Android

Allternit Phone Link (app ID `com.allternit.app` since 0.4.0, `com.allternit.phonelink` before) lets Allternit bots use the AI apps (ChatGPT, Claude, Gemini, Grok, Telegram and others) that are already signed in on the user's own Android phone. It is the `android-app` route in `SPEC-signed-in-apps-routing-2026-10-16.md`.

The phone runs a small HTTP server on port 8200. It speaks the iCTRL protocol (protocol_version 1), the same one as the iPhone runner, so Allternit Desktop's `ictrl-client.ts` and iCTRL's `ictrl_rpc.py` work against it unchanged. An AccessibilityService reads the screen and taps and types. Setup is done once over the USB cable. After that the phone needs no Developer options, and it keeps working after restarts.

## Layout

```
app/src/main/java/com/allternit/phonelink/
  core/                         pure Kotlin, unit-tested on the JVM
    SecureEnvelope.kt           v1 envelope: HMAC-SHA256 PRF-CTR + encrypt-then-MAC
    X25519.kt                   RFC 7748 X25519 on BigInteger (minSdk 26 has no XDH)
    AuthManager.kt              pairing, sessions, replay + skew rejection (port of AuthManager.swift)
    PhoneServer.kt              /whoami /schema /skill /pair /rpc (port of JSONRPCServer.swift routes)
    HttpServer.kt               tiny HTTP/1.1 server, no dependency
    RpcDispatcher.kt            JSON-RPC methods, safety guards, element refs
    UiTree.kt                   page_source text/structured forms, filters, find_element matching
    DeviceOps.kt                interface the accessibility service implements
    Provisioning.kt             settings, PROVISION extras, one-shot pairing grant, auto-start rule
    MeshKeyBox.kt               sealed-at-rest storage for the mesh pre-auth key
    MeshController.kt           the join engine (runs inside the :mesh process)
    MeshSupervisor.kt           main-process mesh state + crash backoff (pure JVM)
    MeshMessages.kt             string codec for the main↔mesh-process payloads (pure JVM)
    EncryptedFileSessionStore.kt sessions sealed with a BlobSealer
    Schema.kt                   GET /schema and GET /skill
    PetNotice.kt                pet offers: contract matcher, block list, cooldown and mute (pure JVM)
    PetOfferContract.gen.kt     generated from contracts/pet-offers (never edit by hand)
  PhoneLinkAccessibilityService.kt  DeviceOps on the real device (gestures, tree, screenshot)
  PhoneLinkService.kt           foreground service + "Allternit can use your phone's apps · Stop"
  ServerController.kt           process-wide owner of the server
  MeshManager.kt                main-process owner of the mesh: binds :mesh, hosts the viaMesh listener
  MeshService.kt                runs the gomobile node in the private :mesh process
  Receivers.kt                  BootReceiver, ProvisionReceiver (DUMP-protected), StopReceiver
  PairingNotifier.kt            Allow/Deny notification (60 s), PairingActionReceiver
  PetOfferReceiver.kt           Mute action of the "Error help" notification (not exported)
  KeystoreSealer.kt             Android Keystore AES-256-GCM
  GomobileMeshNode.kt           MeshNodeApi backed by the gomobile tsnet AAR
  MainActivity.kt               status screen (sessions, Stop/Start, Revoke); the launcher is the TWA
scripts/provision.sh            the adb setup sequence below
scripts/conformance.sh          live run of ictrl_rpc.py against a phone
```

## Files drive (both flavors)

`app/src/main/java/com/allternit/app/files/` puts every Allternit computer in Android's file picker and Files app (a `DocumentsProvider`, one root per computer), adds **Save to computer** to the share sheet, and holds the wake prompt, the biometric unlock for protected roots and the sign-in hand-off. It speaks Files drive protocol v2 (`contracts/files-drive/SPEC.md`) over the cloud relay. The contract types compile straight from `contracts/files-drive/gen/FilesDriveContract.gen.kt` (a Gradle source dir in `app/build.gradle.kts`), so regenerate them with `node contracts/files-drive/generate.mjs`, never by hand. JVM tests: `ChunkerVectorsTest` (the pinned FastCDC + BLAKE3 against `contracts/files-drive/vectors/chunker-v1.json`) and `WireJsonFixturesTest` (every valid contract fixture round-trips). User and developer notes: `surfaces/docs/guides/android-app.mdx`.

## Shared UI flows

The Maestro audit flows live in `surfaces/allternit-mobile/maestro/audit/` and run on both
platforms (`appId: ${APP_ID}`; Android is `com.allternit.app`). Selectors come from one list,
`../maestro/ids.md`: set `Modifier.testTag(id)` with `testTagsAsResourceId = true` on the root,
using the exact same strings iOS sets as `accessibilityIdentifier`.

```bash
surfaces/allternit-mobile/maestro/audit/run-audit.sh --platform android 02_home_chat.yaml
surfaces/allternit-mobile/scripts/parity-shots.sh 02_home_chat   # iOS sim + Android emulator, side by side
```

## Build and test

You need JDK 17 and Android SDK 36 (platform `android-36`, build-tools 36.x). The Gradle wrapper (8.11.1, jar included) is committed, so `./gradlew` works as is.

**Prerequisite — the mesh AAR.** The app embeds the gomobile-bound tsnet node from `infrastructure/mesh/tsnet-ios`. Build it first and copy the result to `app/libs/` (gitignored):

```sh
cd infrastructure/mesh/tsnet-ios
./build-android.sh          # needs ANDROID_HOME with ndk;27.2.12479018
cp Mesh.aar ../../../surfaces/allternit-mobile/android/app/libs/
```

Then:

```sh
cd surfaces/allternit-mobile/android
export JAVA_HOME=/path/to/jdk-17
export ANDROID_HOME=$HOME/Library/Android/sdk     # or write sdk.dir in local.properties
./gradlew :app:testPhonelinkDebugUnitTest :app:assemblePhonelinkDebug
# APK: app/build/outputs/apk/phonelink/debug/app-phonelink-debug.apk
# Google Play bundle (no Phone Link): ./gradlew :app:bundlePlayRelease
# -> app/build/outputs/bundle/playRelease/app-play-release.aab
```

Toolchain: AGP 8.9.1, Kotlin 2.3.21 (since step 7b: Clerk Android needs it), Gradle 8.11.1, minSdk 26, target/compileSdk 36. App version: versionCode 18, versionName 0.7.2 (one versionCode for both TWA flavors). Versions for new modules live in `gradle/libs.versions.toml`.

## Native app modules

The native Kotlin + Jetpack Compose app that will replace the TWA launcher is built up in library modules (plan: `handoffs/android-native-2026-11-18/PLAN.md` in the workspace). Only `:app`'s `nativeapp` flavor depends on them (since step 7b), so the Play and sideload builds are unchanged until the cutover step.

| Module | Namespace | What it holds today |
|---|---|---|
| `:core:design` | `com.allternit.core.design` | `AllternitTheme(themeMode = ThemeMode.Light)` (Light default; `System` follows the phone only when the user's setting says so), generated `AllternitColors.Light/Dark` (all 17 iOS colorsets), `AllternitRadii`, `AllternitGlass`, `ModeAccents`, `FriendlyState`, `ThinkingOrb`, `Motion.standardSpring()` (damping 0.86, stiffness 322 = iOS `spring(0.35, 0.86)`), `Haptics` (tap, success, warning → `HapticFeedbackConstants`, with pre-API-30 fallbacks), `ph_*` icons |
| `:core:api` | `com.allternit.core.api` | `ApiConfig` (`https://api.allternit.com/api/v1`; `/api/aci` and `/api/factory` derived the same way as iOS `AppConfig.swift`; `/api/agent-chat` on the connected instance), `cloudBaseUrl` (`https://api.allternit.com`, device tokens), `ApiClients.okHttp(bearer)` with a `BearerProvider` interceptor, and the generated client `gen/AllternitApi` + `gen/Models.gen.kt` (from `contracts/mobile-api`; every call returns `ApiResult`: `Ok` / `HttpError(status, code, message)` / `Network` / `Decode`) |
| `:core:auth` | `com.allternit.core.auth` | `AllternitAuth` on Clerk Android 1.4.1: `start(context)`, `state: StateFlow<AuthState>`, email code (sign-in or sign-up), Google/GitHub OAuth, debug ticket sign-in, org auto-create (iOS `finishOrganizationTaskIfNeeded`), `signOut()`; `tokenProvider` (`ClerkTokenProvider`, a `TokenProvider` for `ApiClients.okHttp`) |
| `:feature:onboarding` | `com.allternit.feature.onboarding` | `SignInScreen`, the twin of iOS `LoginGateView` (test ids `loginHeadline`, `loginContinueEmail`, `loginSkipAuth`) |
| `:feature:shell` | `com.allternit.feature.shell` | `MainActivity` (the `nativeapp` launcher): sign-in gate, then a placeholder home with **Use web version** and **Sign out**; debug-only `--es ticket <sign_in_token>`. Drawer, mode dial, search and overview: step 7c |
| `:core:stream` | `com.allternit.core.stream` | `SseEvent` + `SseParser`, a byte-level port of iOS `SSEParser.swift`, with its test vectors in `SseParserTest`; `AgentChatStream` (okhttp-sse → `Flow<ChatStreamEvent>`, the iOS `AgentChatEvent` frame types) |
| `:core:data` | `com.allternit.core.data` | `Prefs`, a typed wrapper over Preferences DataStore (the stand-in for UserDefaults) |

**API client.** Never hand-write a REST client: add the route to the OpenAPI spec, list its `operationId` in `contracts/mobile-api/operations.json`, then run `node contracts/mobile-api/generate.mjs` (`--check` runs in `scripts/android-check.sh`). See `contracts/mobile-api/README.md`. Only SSE and WebSocket streams are hand-written (`:core:stream`). kotlinx-serialization 1.12.0, kotlinx-coroutines 1.11.0, OkHttp + okhttp-sse 5.4.0.

Compose comes from the Compose BOM 2026.06.01 (the BOM Clerk Android resolves) with the Kotlin 2.3.21 Compose compiler plugin (`org.jetbrains.kotlin.plugin.compose`). DataStore is 1.1.7.

**Release signing.** `app/build.gradle.kts` signs release builds only when all four of `ALLTERNIT_ANDROID_KEYSTORE` (keystore path), `ALLTERNIT_ANDROID_KEYSTORE_PASSWORD`, `ALLTERNIT_ANDROID_KEY_ALIAS` and `ALLTERNIT_ANDROID_KEY_PASSWORD` are set. Otherwise the release build is unsigned, as before. Never put a keystore path or password in the repo.

## Checks

`scripts/android-check.sh` is what the build train runs for Android (there is no GitHub Actions workflow). It assembles the Play debug build, runs its unit tests and lint, runs the `:core:*` unit tests, builds and tests `phonelink` only when `app/libs/Mesh.aar` exists (otherwise it prints a skip), and fails if Play Billing ever shows up on the `phonelink` runtime classpath. `scripts/android-check.sh --dry-run` prints the commands without running them. Coding sessions do not run it.

The app has no runtime dependencies beyond the Kotlin stdlib, the mesh AAR and `androidbrowserhelper` (the TWA launcher, Apache-2.0) (tsnet/userspace WireGuard, built in-tree). Tests use JUnit 4.13.2 (EPL-1.0, test only) and `org.json:json:20240303` (public domain, test only, because android.jar ships only stubs of org.json). Everything else is in-tree. NanoHTTPD was not needed, and the X25519 code is written from RFC 7748 rather than vendored.

**APK size.** The universal debug APK is ~91 MB with the mesh included; `libgojni.so` (the Go runtime + tsnet) is 94 MB uncompressed across the four ABIs (23.5 MB arm64). A single-ABI release build pays roughly one ABI's worth (~20 MB compressed). `stripDebugDebugSymbols` cannot strip gomobile's `libgojni.so`.

The unit tests cover:
- the envelope against golden values produced by `ictrl_rpc.py`;
- X25519 against the RFC 7748 vectors and the host JDK's XDH;
- the pairing wrap;
- replay, ±120 s skew, forged tags and idle expiry;
- pairing approve, deny, timeout, busy, cooldown and the armed grant;
- the armed grant and plaintext pairing being refused to mesh-forwarded (viaMesh) connections;
- every RPC method against a fake device, including the lock-screen and protected-screen guards;
- provisioning extras (including the mesh extras validation) and the auto-start rule;
- the mesh key box (sealed at rest, dropped only after a successful join) and MeshController (join, drop, failure keeps the key, viaMesh marking);
- the encrypted session store;
- a full socket run of whoami, pair, sealed RPC, replay and skew.

## Provisioning (one time, over the cable)

Allternit Desktop runs the steps below over adb. `scripts/provision.sh` does the same thing. USB debugging has to be on for this one session, and it can be switched off afterwards.

```sh
PKG=com.allternit.app
CLS=com.allternit.phonelink   # the classes keep the old Kotlin package
# 1. install (adb install => PACKAGE_SOURCE_UNSPECIFIED: not a "restricted settings" app)
adb install -r -g app-phonelink-debug.apk
# 2. only needed if the APK was ever opened from a file manager/browser (see below); harmless otherwise
adb shell appops set $PKG ACCESS_RESTRICTED_SETTINGS allow
# 3. enable the accessibility service (append to any already enabled, colon-separated)
adb shell settings put secure enabled_accessibility_services $PKG/$CLS.PhoneLinkAccessibilityService
adb shell settings put secure accessibility_enabled 1
# 4. Doze/app-standby exemption so the server answers while the phone idles
adb shell cmd deviceidle whitelist +$PKG
# 5. notifications (Android 13+ runtime permission)
adb shell pm grant $PKG android.permission.POST_NOTIFICATIONS
# 6. start the foreground service
adb shell am start-foreground-service -n $PKG/$CLS.PhoneLinkService
# 7. provision: arm ONE auto-approved pairing (loopback only, 10 min), LAN on, name
adb shell am broadcast -a com.allternit.phonelink.PROVISION -n $PKG/$CLS.ProvisionReceiver \
    --ez arm_pairing true --ez allow_remote_access true --es device_name "'Joe moto'" --ei listen_port 8200
#    -> "Broadcast completed: result=-1, data="provisioned device_id=… remote=true port=8200 armed=true""
# 8. reach the phone's server from the computer and pair through the forward
adb forward tcp:52100 tcp:8200
python3 ictrl_rpc.py --host 127.0.0.1:52100 pair --name "$(hostname)"   # or Desktop's IctrlClient.pair()
# 9. from now on use the phone's Wi-Fi address with the same key: <phone-ip>:8200
```

You can check the result with `adb shell dumpsys accessibility | grep -A3 "Bound services"`. It should list `com.allternit.app/com.allternit.phonelink.PhoneLinkAccessibilityService`.

## Away from home: the mesh

On the same Wi-Fi the phone is reachable at its LAN address. Away from that Wi-Fi, the phone can instead join the customer's private Allternit mesh (a Headscale tailnet): provisioning passes two optional extras, and the app embeds a userspace WireGuard node (`tsnet` via gomobile — no OS VPN slot, so it cannot collide with an always-on VPN) that serves the same iCTRL server on the tailnet at `<meshIP>:8200`.

```sh
adb shell am broadcast -a com.allternit.phonelink.PROVISION -n $PKG/$CLS.ProvisionReceiver \
    --ez arm_pairing true --ez allow_remote_access true \
    --es mesh_control_url "'https://mail.news.allternit.com:8444'" \
    --es mesh_auth_key "'<preauth-key from Desktop>'"
# or: scripts/provision.sh --mesh-url https://... --mesh-key <key>
```

- `mesh_control_url` (https only) and `mesh_auth_key` are optional. The key is a single-use Headscale pre-auth key from `POST /api/v1/mesh/enroll`; Desktop passing it at cable setup is the next step (until then, provision by hand).
- The key is sealed with the Keystore sealer on arrival and never logged. It is passed to the mesh process only while one is stored, and dropped once the mesh reports `running`; from then on tsnet re-authenticates with the node key in the app's private `files/mesh` dir. A failed join keeps the sealed key.
- The node runs in the app's **private `:mesh` process**, hosted by `MeshService` (`exported=false`, never started directly). While the phone server runs, the main process binds it with `BIND_AUTO_CREATE|BIND_IMPORTANT` — it shares the foreground service's priority — and unbinds on stop. Inputs travel in the bind Intent, reports (`{state, meshIp}`) come back on a Messenger (no AIDL). The main process keeps the last report for `device_info` and the unauthenticated `/whoami` (`mesh_state` `stopped`/`starting`/`running`/`needs_login`/`error:…`, `mesh_host` `<100.x>:8200` or null) and shows the mesh host in the notification once joined.
- **Crash isolation is the point.** The node is Go (gomobile); a Go panic aborts its whole process, and that already happened once — it took the phone server down with it and Android only restarted the service 30 minutes later. Now a panic can cost only the mesh: the main process reports `mesh_state = "error:mesh process stopped"`, re-binds with backoff (5 s, 15 s, 30 s, 60 s, then every 5 min), and the phone server and accessibility service keep running throughout.
- Network changes (Wi-Fi ↔ cellular, new Wi-Fi) are handled by tsnet/magicsock; the `:mesh` process re-reads the interface list itself (Android denies Go the netlink dump) — there is no app-level reconnect loop beyond the join/backoff retries.
- The mesh path lands on a dedicated internal loopback listener **in the main process** (127.0.0.1, server port + 10000) whose requests are marked `viaMesh`. That marking is load-bearing: the bridge forwards tailnet connections from 127.0.0.1, and without it a mesh peer could consume the one-shot armed pairing grant or use plaintext pairing. Mesh-forwarded requests are treated as remote — sealed envelopes required, approval or an existing session needed, armed grant refused. The existing server settings (`allow_remote_access`, `listen_port`) are untouched: the mesh reaches the same server through loopback.

### Which commands the shell user may run on Android 14

These were checked on 2026-10-16 against AOSP `android14-release` sources, fetched from android.googlesource.com.

| Step | Needs | Shell has it? (source) |
|---|---|---|
| `settings put secure …` | `WRITE_SECURE_SETTINGS` | Yes: `packages/Shell/AndroidManifest.xml` |
| `cmd deviceidle whitelist +pkg` | `DEVICE_POWER`: `DeviceIdleController.onShellCommand` calls `enforceCallingOrSelfPermission(DEVICE_POWER)` for "whitelist" (apex/jobscheduler/…/DeviceIdleController.java, around line 4898) | Yes: Shell manifest |
| `pm grant … POST_NOTIFICATIONS` | `GRANT_RUNTIME_PERMISSIONS` | Yes: Shell manifest |
| `appops set … ACCESS_RESTRICTED_SETTINGS allow` | `MANAGE_APP_OPS_MODES` | Yes: Shell manifest |
| `am start-foreground-service` | The service is `exported` and guarded by `android.permission.DUMP`. Starting a foreground service from the background is allowed because the caller holds `START_FOREGROUND_SERVICES_FROM_BACKGROUND`. | Yes: Shell manifest has both `DUMP` and `START_FOREGROUND_SERVICES_FROM_BACKGROUND` |
| `am broadcast … PROVISION` | Receiver guarded by `android.permission.DUMP` | Yes: Shell manifest. No ordinary app can hold DUMP (signature/privileged/development). |
| `adb forward` | Runs on the host; adbd connects to the phone's 127.0.0.1:8200 | n/a |

**Restricted settings (Android 13+).** On Android 14, `AccessibilityManagerService.updateServicesLocked()` checks `isAccessibilityTargetAllowed()` before it binds an enabled service. When `config_enhancedConfirmationModeEnabled` is true (the AOSP default), that check also requires the app op `ACCESS_RESTRICTED_SETTINGS` to be `MODE_ALLOWED`. If it isn't, the service is disabled again, even when `enabled_accessibility_services` names it. So writing the setting over adb does not bypass the restriction by itself. What keeps it from applying is the install source. `InstallPackageHelper` sets the op to `MODE_ERRORED` only for `PACKAGE_SOURCE_LOCAL_FILE` and `PACKAGE_SOURCE_DOWNLOADED_FILE`, which are the sources a file manager or browser install through the system installer uses. `adb install` leaves the source unspecified, so the op stays allowed. Step 2 sets it to `allow` explicitly in case the APK was ever installed by tapping a file.

**After a reboot**, three things bring the server back with no user action:
- The system rebinds the enabled accessibility service after the first unlock. `onServiceConnected` starts the server and the foreground service.
- `BootReceiver` (`BOOT_COMPLETED`, `MY_PACKAGE_REPLACED`, `QUICKBOOT_POWERON`) starts the foreground service. Android 15 allows the `specialUse` type to start from `BOOT_COMPLETED`.
- `deviceidle whitelist` persists across reboots and keeps the app reachable in Doze.

`LOCKED_BOOT_COMPLETED` is deliberately not used. Nothing useful can run before the first unlock: the accessibility service isn't direct-boot aware, the session file is in credential-encrypted storage, and every UI method refuses while the phone is locked.

## Protocol compatibility with iCTRL (protocol_version 1)

These parts are byte-identical to iCTRL:
- Labels: `ictrl-v1|mac`, `ictrl-v1|enc-req`, `ictrl-v1|enc-resp`, `ictrl-pair`, `ictrl-wrap`.
- `tok` = SHA-256(K)[0..4] in hex.
- The PRF-CTR keystream.
- The tag over `"v1"‖tok‖be64(ts)‖nonce‖ct`.
- The reply tag over `"resp"‖nonce‖ct`.
- The X25519 pairing wrap `K ⊕ HMAC(HMAC(shared, "ictrl-pair"‖c_pub‖d_pub), "ictrl-wrap")`.
- `plain:true` pairing, allowed from loopback only.
- Error shapes `{error:{code,message,server_ts,retry_after?}}` with the same codes: `auth_required`, `bad_envelope`, `auth_failed` (same text), `ts_skew`, `bad_tag`, `nonce_replayed`, `nonce_flood`, `pair_denied`, `pair_busy`, `pair_cooldown`, `plain_forbidden`.
- Sealed replies are always HTTP 200.
- The `X-ICTRL-Device` header is on every response.
- `/whoami` without CORS.
- The 30-day sliding idle expiry, 100 sessions, a 60 s approval window, a 15 s cooldown, and separate loopback and remote pairing slots.

What had to adapt:
1. **Coordinates are pixels, not points.** `device_info` reports `coordinate_space: "pixels"`, `scale: 1` and `point_width == pixel_width`. A client that converts screenshot pixels to tap coordinates with `pixel / screenshot.scale`, as `ictrl_rpc.py shot` prints, still gets it right. A `screenshot{scale}` above 1 is clamped to 1.
2. **Apps are package names.** `bundle_id` is accepted and holds `com.openai.chatgpt` and so on. `list_apps` adds `package` and `system`. "System" means a preinstalled app with no Play update; pass `element_type:"all"` to include those.
3. **page_source** keeps iCTRL's line shape (`Class, label: '…', value: '…', id: '…', {{x, y}, {w, h}}`) with Android meanings:
   - label = content-desc, or the text if there is no content-desc;
   - value = an editable field's text, or the text when content-desc is the label;
   - id = resource-id;
   - flags such as `clickable editable focused scrollable checked offscreen` come after the frame;
   - each window starts with `Window(application|input_method|system)`.

   `structured:true` adds a `nodes` array with raw fields and a `ref` per node. `filter`, `visible_only`, `max_depth` and `max_elements` work as in iCTRL.
4. **screen_text** reads text nodes from the accessibility tree (`source:"tree"`, no OCR dependency). `include_image:true` attaches a screenshot.
5. **screenshot** uses `AccessibilityService.takeScreenshot`, so it needs Android 11 (API 30) or later. Windows that set FLAG_SECURE return `secure_window`.
6. **New method `back`.** `home` and `back` are global actions. `terminate_app` is best effort: it presses Home if the app is in front, then calls `killBackgroundProcesses`, because Android lets no ordinary app force-stop another.
7. **Pairing approval** happens in a notification with Allow and Deny. On Android 12+ Allow needs the phone unlocked. The same request also shows in the app, so it can be answered even without notification permission.
8. **The armed one-shot grant** (the Android version of `ICTRL_ALLOW_AUTH_ONCE`) is persisted for 10 minutes rather than lasting for the process, because the broadcast and the pairing can land in different processes. It only applies to loopback requests, which here means the adb forward, so a LAN neighbour can't race Desktop for it.
9. **Not implemented:** `/stream`, `stream_ticket` (returns -32601), `/remote`, `/logs`, nearby discovery (`config{nearby_discovery:true}` → `unsupported`), `resolve_app`, `page`, `collect`, `scroll_to_element`, `lock`/`unlock`, `reset`, `logs`. `scroll` uses `ACTION_SCROLL_*` on the main list and falls back to a swipe.
10. **Typed errors.** JSON-RPC errors carry `data.type`. The values are `screen_locked`, `screen_off`, `protected_screen`, `protected_app`, `protected_url`, `accessibility_off`, `no_focus`, `element_not_found`, `stale_ref`, `app_not_installed`, `no_handler`, `gesture_failed`, `secure_window`, `invalid_params` and `unsupported`. The code is -32000, or -32602 for bad params.
11. `listen_port` must be 1024–65535, since Android apps cannot bind lower ports.

## Security model

- **Who can pair.** Pairing needs one of two things:
  - a tap on Allow on the phone; or
  - the one-shot grant, which only `adb shell` or the system can arm. The PROVISION receiver and the service require `android.permission.DUMP`, and the grant is consumed by the first loopback pair within 10 minutes.

  A refused or expired request starts a 15 s cooldown, and only one request can wait per slot.
- **What travels.** Every `/rpc` body is a sealed v1 envelope. There is no plaintext path. The key K never crosses the network after pairing: X25519 mode wraps it, and plain mode is loopback only. Replays inside the ±120 s window are refused per session. The MAC is checked before the replay cache is touched.
- **Where keys live.** Session keys are kept in `files/sessions.bin`, sealed with AES-256-GCM under a non-exportable Android Keystore key. EncryptedSharedPreferences is not used, since it is deprecated. Backups and device transfer exclude all app data. If the blob can't be read, it loads as empty and clients re-pair.
- **What the bot can't do.**
  - It never acts while the keyguard is showing or the screen is off. All screen methods refuse with `screen_locked` or `screen_off`.
  - Touch and type methods refuse while Settings, the permission controller, the package installer or Phone Link itself is in front (`protected_screen`).
  - `launch_app` and `open_url` refuse those packages, and `open_url` refuses `intent:`, `file:`, `content:` and `package:` URLs.
  - Reading the screen and `home`/`back` stay allowed, so a bot can leave a protected screen.
- **Stop.** The notification's Stop closes the listening socket at once, drops in-flight connections and stops the foreground service. Stop is remembered across reboots until the user taps Start in the app or Desktop provisions again. `config{stop_server:true}` does the same about 1 s after it replies.
- **Revoking.** The app lists every paired computer with Revoke and Revoke all. `config{revoke_session_id|clear_sessions}` does the same over RPC.
- **X25519 timing.** The BigInteger ladder is not constant-time. It only runs at pairing, on a fresh device key each time, so nothing long-lived can leak through timing.

## Known limits

- The phone must be unlocked and its screen on for UI methods. There is no remote unlock, by design. For long runs, set the screen timeout high in Settings › Display; this does not need Developer options.
- Wi-Fi reachability is up to the router and the phone's Wi-Fi sleep policy. If the LAN route drops, Desktop should fall back to the adb forward or report `NO_ROUTE`.
- `type` uses `ACTION_SET_TEXT`. The paste fallback overwrites the clipboard. `submit` needs Android 11+ (`ACTION_IME_ENTER`); below that, tap the app's Send button.
- Text drawn inside images or canvases isn't in the tree and there is no OCR. Use `screenshot` and vision when that matters.
- The phone's own UI tree is reported in pixels of the current rotation. Re-read `device_info` after rotating.
- Some OEMs (Samsung, Xiaomi) add their own background killers on top of Doze. The `deviceidle` exemption covers stock Android and Motorola. Others may need their battery setting changed by hand.
- QUICKBOOT_POWERON isn't a protected broadcast, so any app can send it. The worst it does is start the server on a phone that is already provisioned.

## Build flavors (0.5.2+)

- `phonelink` (the default) is the sideloaded APK Allternit Desktop installs. It is `src/main` plus `src/phonelink`: all Phone Link code, `Mesh.aar`, the accessibility service, services, receivers, permissions and the **Phone Link** shortcut. Tests live in `src/testPhonelink`.
- `play` is the Google Play bundle. It is `src/main` plus `src/play`: the Trusted Web Activity, the screen-share lane (`src/phoneshare`), the on-device engine (`:ondevice`), the rating prompt and Google Play Billing (see below). Nothing from the adb side of Phone Link is packaged.
- `nativeapp` (step 7b) is the native Kotlin + Compose app tested by sideload (`adb install`) until the cutover, then shipped to Play production with a staged rollout. It is never uploaded to Play before it reaches parity: `versionCode` 1000+ (TWA builds keep 17-999), version name suffix `-native`, launcher `com.allternit.feature.shell.MainActivity`. It is `src/main` plus `src/nativeapp` plus `:feature:shell`; the TWA `LauncherActivity` stays without the launcher category (manifest placeholder `twaLauncherCategory`) as the **Use web version** target. On-device model support is included through `:feature:models`, which depends on `:ondevice`. The nativeapp build compiles and packages that engine too. Phone Link remains separate.
- The module namespace is `com.allternit.app`, so the generated `R` class carries no Phone Link name. Phone Link classes keep the `com.allternit.phonelink` package, and `src/phonelink/AndroidManifest.xml` names them in full.

## The Allternit app (Trusted Web Activity, 0.5.0+)

The launcher icon, labelled **Allternit**, opens m.allternit.com full-screen as a Trusted Web Activity. One install gives the Allternit phone UI and Phone Link.
- The launcher is `com.google.androidbrowserhelper.trusted.LauncherActivity`, from `androidbrowserhelper` 2.5.0 (Apache-2.0). The play flavor uses the subclass `com.allternit.app.ReviewLauncherActivity` (see the rating prompt section below). Without a TWA-capable browser it opens a Custom Tab, which shows the URL bar.
- `https://m.allternit.com/.well-known/assetlinks.json` (allternit-ai `public/.well-known/`) names `com.allternit.app`, the release cert `3F:8A:39:51:…:E0:67`, and the Google Play app-signing cert `8D:4C:4F:BE:…:F9:4B`. The app's `asset_statements` string points back at the site. The VIEW filter for `https://m.allternit.com` has `autoVerify`, so links to the site open in the app.
- This status screen (`MainActivity`) is no longer a launcher entry. It opens from the Phone Link notification and from the icon's long-press **Phone Link** shortcut (`res/xml/shortcuts.xml`).
- Only the release key and the Play app-signing key pass the asset-links check. A debug-signed build shows the URL bar.

## Rating prompt (play flavor only)

When the app opens, the launcher may show Google Play's in-app review card before the app opens. Rules:

- At least 5 launches and at least 3 days since the first launch.
- Not within 120 days of the last ask.
- The app always opens afterwards, with a 3-second timeout on the review flow.
- Play shows the card only for apps installed from Play.

Code: `app/src/play/java/com/allternit/app/ReviewLauncherActivity.kt` and `ReviewPolicy.kt`. The play flavor makes it the launcher through the manifest placeholder `launcherActivity`; the `phonelink` build keeps `LauncherActivity` and has no prompt. Counters are in `SharedPreferences` on the device; nothing is sent to Allternit.

To reset while testing, clear the app's data (`adb shell pm clear com.allternit.app`).

## Google Play Billing (play flavor only, 0.7.0+)

Inside the Play app, m.allternit.com sells plans and credit packs through Google Play Billing only (store purchases plan D15). Stripe checkout, the portal link and auto top-up are hidden there.

- **Library.** `com.google.androidbrowserhelper:billing:1.2.0` (`playImplementation`). It brings Play Billing Library 8.3.0. Play needs PBL 8 or newer for new apps and updates (PBL 7's deadline was 2026-08-31, its extension 2026-11-01; PBL 8 is accepted until 2027-08-31; see developer.android.com/google/play/billing/deprecation-faq). It also lifts androidx.browser to 1.10.0 in this build.
- **Digital Goods API.** `PlayDelegationService` (`src/play/java/com/allternit/app/`) is androidbrowserhelper's `DelegationService` plus `DigitalGoodsRequestHandler`. The play manifest removes the stock `DelegationService` from `src/main`, so Chrome finds one TWA service. Notification delegation works as before.
- **Purchases.** The page calls `PaymentRequest` with the method `https://play.google.com/billing`. Chrome opens the library's `PaymentActivity`, and `PaymentService` answers `canMakePayment`. Both check at runtime that the caller is the browser the TWA was last launched in. The page then posts the purchase token to `POST /api/v1/billing/store/google/purchases`, and the server verifies it with Google.
- **Permission.** `com.android.vending.BILLING` is in the play manifest only. The phonelink build never ships billing. Check its merged manifest (`app/build/intermediates/merged_manifest/phonelinkRelease/.../AndroidManifest.xml`) for no `BILLING`.

### The `src=play` rule

The web app turns on Play Billing when the URL has the exact query `src=play`. It reads it once and keeps it in sessionStorage. **Every URL the play build opens in the TWA must carry it.** `ReviewLauncherActivity` does this with `PlayLaunchUrl` (tests in `src/testPlay`):

- The default URL, deep links (`https://m.allternit.com/...` VIEW intents) and the long-press shortcuts get `src=play` added in `getLaunchingUrl()`. Other parameters and the fragment stay.
- A text share becomes a VIEW of `/share-target?title=..&text=..&src=play` before the launcher sees it. Chrome's own share path replaces the share target's query, so a marker put in the share target JSON would be lost.
- Web Push notifications are opened by Chrome itself. When Chrome hands the notification URL to the app as a VIEW intent, it goes through `getLaunchingUrl()` like any deep link. When Chrome focuses or opens the page itself, the marker from the first launch is still in that tab's sessionStorage.

A new launch path (a new activity, shortcut or intent filter that opens the TWA) must go through `ReviewLauncherActivity` or add the marker the same way.

### Testing with a license tester

1. In Play Console, add the test Google account under **Settings › License testing** and to the internal testing track's testers list.
2. Upload the `bundlePlayRelease` build to the internal track and install it from the opt-in link with that account. Sideloaded or debug builds cannot buy: Play Billing needs the Play-installed, Play-signed app, and the TWA needs the asset-links check to pass.
3. Open the app. In Chrome DevTools (`chrome://inspect`) check that the page URL has `src=play` and that `'getDigitalGoodsService' in window` is true.
4. Buy a pack and a plan. License testers get test cards ("Test card, always approves", "...always declines", "...slow"); nothing is charged. Test subscriptions renew every few minutes, so renewals, grace and expiry can be checked in an hour.
5. Check that the server granted it (`GET /api/v1/billing/subscription` shows `billing_provider: "google"`) and that a second launch does not claim the same purchase twice.

## Live conformance

```sh
# provision over USB, forward 52100 -> 8200, then run the reference client against the phone
scripts/conformance.sh 127.0.0.1:52100 --provision --serial <adb-serial>
scripts/conformance.sh 127.0.0.1:52100 --act        # also home/swipe/tap/back/open_url checks
scripts/conformance.sh 192.168.1.20:8200            # over Wi-Fi (pairing needs a tap on Allow)
```

The script checks `/whoami` and the device header, that an unsealed `/rpc` gets a 401, X25519 pairing, `device_info`, `is_locked`, `list_apps`, `config`, an unknown method, `page_source` (text and structured), `screen_text`, `find_element` and `screenshot`. It also confirms that a replayed nonce, a skewed timestamp and a forged tag are rejected, using `ictrl_rpc.py`'s own crypto. At the end it revokes its own key. It uses a throwaway `HOME`, so `~/.ictrl/token.json` is never touched.

## Parity ledger

`surfaces/allternit-mobile/PARITY.md` lists every iOS screen (`ios/Features/**`) and every web phone screen (allternit-ai `src/fabric-session/phone`) with its Android path, status (`todo` / `built` / `proved` / `N/A: <reason>`) and proof. It is generated by `scripts/parity-ledger.mjs`; hand-edit only the Android path, Status and Proof columns. The native cutover waits for 0 `todo` and 0 `built` rows.

```sh
# regenerate (merges, keeps your edits, adds new screens as todo)
node surfaces/allternit-mobile/scripts/parity-ledger.mjs --web <allternit-ai path>   # or ALLTERNIT_AI_DIR
# fail (exit 1) if any iOS or web screen has no row
node surfaces/allternit-mobile/scripts/parity-ledger.mjs --web <allternit-ai path> --check
```

## Design tokens

Colors, radii, glass opacities and mode accents come from the iOS design system, not from hand-copied hex.

```sh
node contracts/design-tokens/generate.mjs           # regenerate AllternitTokens.gen.kt
node contracts/design-tokens/generate.mjs --check   # exit 1 if it is stale (runs in scripts/android-check.sh)
node surfaces/allternit-mobile/android/scripts/convert-icons.mjs   # iOS PhIcons SVG -> res/drawable/ph_*.xml
node surfaces/allternit-mobile/android/scripts/convert-logos.mjs --dry-run   # AppLogos -> WebP (not run in CI)
```

Never hand-edit `AllternitTokens.gen.kt` or the `ph_*` drawables: change the iOS colorset, `Color+Theme.swift` or `ModeTheme.swift`, then regenerate. The generator reads literals only and fails naming any value it cannot parse. `DeckIcons` are PDF-only on iOS, so no `deck_*` drawables exist yet. App logos (1,248 PNG, 5.6 MB) are converted to `assets/logos/*.webp` by `convert-logos.mjs` in the PR that wires Coil.

### Native Android distribution

Use `:app:bundleNativeplayRelease` for the Google Play native bundle. It shares the native UI, account services, Control and in-app voice with `nativeapp`. The Play manifest overlay excludes business SIM messaging, background crew tracking and persistent interpretation services. The UI checks which services Android registered before offering those features. The `nativeapp` build retains the full services. The older `play` flavor is the browser-based version.

Build `:app:processNativeappReleaseMainManifest` and run `python3 scripts/check-nativeplay.py STORE_XML FULL_XML` with the signed Play bundle's base manifest from bundletool and the merged nativeapp release manifest. On a phone, verify Talk and playback, lock the screen and confirm both stop. Reopen and resume manually. Check that Delivery opens orders without business SIM setup and Control connects to a paired computer.
