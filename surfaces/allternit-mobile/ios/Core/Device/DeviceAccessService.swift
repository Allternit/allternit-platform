import Foundation
import UIKit

/// Answers the bot's `device.*` requests on the control socket (see
/// cmd/allternit-api phone_app.rs). Runs only while the app is in the
/// foreground, because that is the only time the socket is open.
///
/// Every call is checked here, whatever the node already checked: the type's
/// switch must be on (`device_access_off`) and iOS must have granted access
/// (`permission_denied`). Errors go back as `AppPhoneRPCError` codes the
/// Desktop turns into messages the bot can explain.
///
/// Calendar delete and reminder update are writes: like create, the Desktop
/// asks the person before it sends them (phone-app-store.ts DEVICE_WRITES).
/// `device.location.get` is approximate unless `precision` is `precise` and
/// the person allows full accuracy when iOS asks.
///
/// Phone Use (docs/contracts/CONTRACT-phone-use-2026-11-16.md §9.1) adds
/// `device.shortcuts.run`, `device.home.list|set|scene` (behind the same two
/// gates), and two reads with no switch: `device.describe` and
/// `device.screen.read`. Those answer with the contract envelope
/// (`PhoneUseEnvelope`) as the result. Approval is never decided on the
/// phone: sends, purchases and Home security changes are approved on the
/// person's computer before the request is sent (phone-tools.ts
/// `phoneUseApproval`, the same gate as calendar and reminder writes).
///
/// Native capabilities (Native Bridge contract §10): `device.<capability>.*`
/// methods with a registered provider (`device.messages.*`, and since the
/// native-mac PLAN D3 `device.calendar.*`, `device.reminders.*`,
/// `device.contacts.search` and `device.location.get` in `Core/Native/Device`) go to
/// `NativeCapabilityRegistry` before this type's own switch. The registry
/// checks the principal, the capability's switch and the provider's grants.
@MainActor
enum DeviceAccessService {
    static func handle(method: String, params: [String: Any],
                       registry: NativeCapabilityRegistry = .shared) async throws -> Any {
        var params = params
        // D4 shim (contract CONTRACT-device-mac §9): an older Desktop sends the
        // eight moved calls with no principal. Only an absent one is filled in;
        // a present but invalid principal is still refused by the registry.
        if principalShimMethods.contains(method), params["principal"] == nil {
            params["principal"] = "runtime:desktop"
        }
        if registry.handles(method) {
            return try await registry.handle(method: method, params: params)
        }
        // Reads with no switch: what this phone can do, and the screen.
        switch method {
        case "device.describe": return describe()
        case "device.screen.read": return screenReadFromApp()
        default: break
        }
        guard let kind = kind(of: method) else {
            throw AppPhoneRPCError(code: "unknown_method", message: "Unknown method \(method)")
        }
        let store = DeviceAccessStore.shared
        guard store.enabled[kind] == true else {
            throw AppPhoneRPCError(code: "device_access_off", message: "\(kind.title) is switched off in Settings > Device Access.")
        }
        guard DeviceAccessStore.systemAccess(kind) == .granted else {
            throw AppPhoneRPCError(code: "permission_denied", message: "iOS access to \(kind.title) is not allowed for Allternit.")
        }
        switch method {
        case "device.shortcuts.run": return try await runShortcut(params)
        case "device.home.list":
            let filter = params["kind"] as? String
            if params["kind"] != nil, filter == nil { throw bad("kind must be a string.") }
            return try await HomeAccessService.shared.list(kind: filter)
        case "device.home.set":
            guard let id = homeId(params, "device_id"), let state = params["state"] as? [String: Any] else {
                throw bad("device_id and state (an object) are required.")
            }
            return try await HomeAccessService.shared.set(deviceId: id, state: state)
        case "device.home.scene":
            guard let id = homeId(params, "scene_id") else { throw bad("scene_id is required.") }
            return try await HomeAccessService.shared.runScene(id: id)
        default: throw AppPhoneRPCError(code: "unknown_method", message: "Unknown method \(method)")
        }
    }

    /// The eight methods that moved to `Core/Native/Device` providers (D3)
    /// and get `principal = "runtime:desktop"` when it is absent (D4).
    static let principalShimMethods: Set<String> = [
        "device.calendar.list", "device.calendar.create", "device.calendar.delete",
        "device.reminders.list", "device.reminders.create", "device.reminders.update",
        "device.location.get", "device.contacts.search",
    ]

    static func kind(of method: String) -> DeviceAccessKind? {
        let parts = method.split(separator: ".")
        guard parts.count == 3, parts[0] == "device" else { return nil }
        return DeviceAccessKind(rawValue: String(parts[1]))
    }

    // MARK: - Phone Use

    private static func runShortcut(_ p: [String: Any]) async throws -> Any {
        guard let name = p["name"] as? String else { throw bad("name is required.") }
        let timeout: Int
        switch p["timeout_s"] {
        case nil: timeout = ShortcutBridge.defaultTimeout
        case let n as Int where (1...120).contains(n): timeout = n
        default: throw bad("timeout_s must be a whole number of seconds, 1-120.")
        }
        return await ShortcutBridge.shared.run(name: name, input: p["input"], timeoutSeconds: timeout)
    }

    /// The contract names the socket field (`device_id`, `scene_id`); `id`
    /// is accepted too, as the tool itself calls it.
    private static func homeId(_ p: [String: Any], _ field: String) -> String? {
        let raw = (p[field] as? String) ?? (p["id"] as? String)
        guard let id = raw?.trimmingCharacters(in: .whitespacesAndNewlines), !id.isEmpty, id.count <= 64 else { return nil }
        return id
    }

    /// `device.describe`: what this phone can do now. The app answers only
    /// while it is open, so it is in front and the phone is unlocked.
    private static func describe() -> Any {
        let store = DeviceAccessStore.shared
        let catalog = PhoneActionsCatalog.shared
        let known = Set(ShortcutBridge.shared.knownShortcuts)
        let foreground = UIApplication.shared.applicationState == .active
        let apps: [[String: Any]] = catalog.apps.map { app in
            [
                "id": app.id,
                "name": app.name,
                "category": app.category,
                // Counts stay for Desktops from before `action_list`.
                "actions": app.intents.count,
                "web_actions": app.web.count,
                // Every action this app's shortcut can run (contract §7.2), so phone.actions.list
                // is full and phone.actions.run can check the id. Widget-only intents are not in the catalog.
                "action_list": app.intents.map { i in
                    ["id": i.id, "title": i.title, "kind": i.kind, "params": i.params, "opens_app": i.opensApp, "source": "app_intent"] as [String: Any]
                } + app.web.map { w in
                    ["id": w.action, "title": w.action, "kind": w.kind, "params": w.params, "confidence": w.confidence, "source": "web_research"] as [String: Any]
                },
                "shortcut": app.shortcut,
                "shortcut_known": known.contains(app.shortcut),
                "shortcut_link": app.link ?? NSNull(),
            ]
        }
        return PhoneUseEnvelope.ok([
            "foreground": foreground,
            "foreground_app": foreground ? "Allternit" : NSNull(),
            "locked": foreground ? false : NSNull(),
            "shortcuts": Array(known).sorted(),
            "home": ["available": store.isAllowed(.home)],
            "broadcast": AppPhoneSharedState.isLive,
            "access": store.allowedSnapshot,
            // Native capabilities: availability, methods, execution modes (contract §10).
            "capabilities": NativeCapabilityRegistry.shared.describeSnapshot,
            "catalog": [
                "built": catalog.built,
                "actions_shortcut": [
                    "name": catalog.actions.name,
                    "known": known.contains(catalog.actions.name),
                    "link": catalog.actions.link ?? NSNull(),
                    "actions": catalog.actions.actions.map(\.id),
                    "action_list": catalog.actions.actions.map { a in
                        ["id": a.id, "title": a.title, "kind": a.kind, "params": a.params] as [String: Any]
                    },
                ] as [String: Any],
                "apps": apps,
            ] as [String: Any],
        ])
    }

    /// `device.screen.read` reaching the app: the frames live in the
    /// broadcast extension (AllternitScreen/ScreenReader.swift), which
    /// answers the same request on its own socket. Here, only say why not.
    private static func screenReadFromApp() -> Any {
        guard AppPhoneSharedState.isLive else { return PhoneUseEnvelope.needsYou(.broadcastStopped, error: "broadcast_stopped") }
        return PhoneUseEnvelope.failure("unavailable", "The screen is read from the live broadcast, not the app. Read the latest frame instead.",
                                        extra: ["fallback": "runtime_reads_frames"])
    }

    // MARK: - Helpers

    private nonisolated static func bad(_ message: String) -> AppPhoneRPCError {
        AppPhoneRPCError(code: "bad_params", message: message)
    }
}
