import Foundation

// iOS provider interface (plan §3 "iOS provider interface"; contract §10).
// A capability (Messages first; Calendar, Reminders, Contacts, Shortcuts,
// Home and Photos later, plan S5) answers `device.<capability>.<method>` on
// the control socket through `NativeCapabilityRegistry`, before
// `DeviceAccessService`'s own switch.

/// How a capability did its work. Results carry `executed_via`.
/// Fallbacks (anything but `nativeBridge`) run only when the capability's
/// "Allow fallback" switch is on; never switched silently.
enum NativeExecutionMode: String, Sendable, CaseIterable {
    case nativeBridge, screenAutomation, hardwareHID

    /// Wire value for `executed_via` (contract §3.2).
    var executedVia: String {
        switch self {
        case .nativeBridge: return "native_bridge"
        case .screenAutomation: return "screen_automation"
        case .hardwareHID: return "hardware_hid"
        }
    }
}

/// What a capability is and what it answers.
struct NativeCapabilityDescriptor: Sendable {
    /// The `<capability>` in `device.<capability>.<method>`, and the key in
    /// the `state` frame's `deviceAccess`.
    let id: String
    let title: String
    let minOS: String
    /// Every full method name this capability answers.
    let methods: [String]
    /// Methods that work with the capability's Device Access switch off.
    let methodsWithoutSwitch: Set<String>
    /// iOS permissions it needs ("none" when the switch is the only gate).
    let requiredPermissions: [String]
    let executionModes: [NativeExecutionMode]

    var wire: [String: Any] {
        [
            "id": id,
            "title": title,
            "minOS": minOS,
            "methods": methods,
            "requiredPermissions": requiredPermissions,
            "executionModes": executionModes.map(\.rawValue),
        ]
    }
}

/// Whether a capability can work on this phone right now.
enum NativeCapabilityAvailability: Equatable, Sendable {
    case available
    case unsupportedOS
    /// Plain-words steps the person still has to do on the iPhone.
    case needsSetup([String])
    case permissionDenied

    var wire: String {
        switch self {
        case .available: return "available"
        case .unsupportedOS: return "unsupported_os"
        case .needsSetup: return "needs_setup"
        case .permissionDenied: return "permission_denied"
        }
    }

    var setupSteps: [String] {
        if case .needsSetup(let steps) = self { return steps }
        return []
    }
}

/// Who is asking: the `principal` every `device.<capability>.*` call carries
/// (contract §4, §6.1). The phone re-checks its own grants for it on every call.
struct NativeCaller: Sendable, Equatable {
    let principal: String

    /// `bot:` `mcp:` `runtime:` `workflow:` `local:` plus 1-200 of
    /// `[A-Za-z0-9-_.@:/]`. `platform:` and anything else are refused.
    static let kinds: Set<String> = ["bot", "mcp", "runtime", "workflow", "local"]

    init?(principal raw: Any?) {
        guard let value = raw as? String, let colon = value.firstIndex(of: ":") else { return nil }
        let kind = String(value[..<colon])
        let rest = value[value.index(after: colon)...]
        let allowed = CharacterSet(charactersIn: "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_.@:/")
        guard Self.kinds.contains(kind), (1...200).contains(rest.count),
              rest.unicodeScalars.allSatisfy(allowed.contains) else { return nil }
        principal = value
    }

    /// The owner's own agents (their bots, workflows, on-device models), as
    /// opposed to an outside client (`mcp:`, `runtime:`) that must be granted.
    var isOwnAgent: Bool {
        principal.hasPrefix("bot:") || principal.hasPrefix("workflow:") || principal.hasPrefix("local:")
    }
}

/// One capability. Main-actor so it can read the app's switches; heavy work
/// (decrypting, searching) runs off the main actor inside the provider.
@MainActor
protocol NativeCapabilityProvider: AnyObject {
    var descriptor: NativeCapabilityDescriptor { get }
    func availability() -> NativeCapabilityAvailability
    /// Answers one method. Errors are `AppPhoneRPCError` with contract codes.
    func invoke(method: String, params: [String: Any], caller: NativeCaller) async throws -> Any
    /// What `device.describe` shows for this capability.
    func describeSnapshot() -> [String: Any]
}
