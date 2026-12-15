import Foundation

/// The Mac's App Group (contract CONTRACT-device-mac §1, §2; decided in
/// native-mac step 6). Team-prefixed, so a Developer ID build uses it with
/// the `com.apple.security.application-groups` entitlement alone, no
/// provisioning profile. Desktop and the host share it. Not the iOS
/// `group.com.allternit.mobile` (`AppGroup`), which a Mac app cannot use.
enum MacAppGroup {
    static let teamID = "MQ85968PQP"
    static let identifier = "\(teamID).com.allternit.desktop"

    /// The group's defaults: switches, install id, permission results.
    /// `UserDefaults(suiteName:)` is nil only for the app's own id or the
    /// global domain, never for this one. `UserDefaults` is thread-safe.
    nonisolated(unsafe) static let defaults: UserDefaults = UserDefaults(suiteName: identifier) ?? .standard

    /// `~/Library/Group Containers/<identifier>/`, made `0700` when missing.
    static func containerURL() -> URL {
        let url = FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: identifier)
            ?? FileManager.default.homeDirectoryForCurrentUser
                .appendingPathComponent("Library/Group Containers/\(identifier)", isDirectory: true)
        try? FileManager.default.createDirectory(at: url, withIntermediateDirectories: true,
                                                 attributes: [.posixPermissions: 0o700])
        return url
    }
}

/// The Mac's Device Access switches (D7: widened only from Desktop Settings).
enum DeviceAccessKind: String, CaseIterable, Sendable {
    case calendar, reminders, contacts, location
}

/// Switch state per capability, owned by the host (contract Frozen block).
/// It lives in the App Group defaults; Desktop changes it only through
/// `device.access.set`, never by writing the defaults. Every call re-reads
/// the switch, so "off" takes effect on the next call. The check is the
/// switch alone, as on the iPhone (step 5): OS access is each provider's job.
@MainActor
final class MacSwitchStore {
    static let shared = MacSwitchStore()

    private let defaults: UserDefaults

    init(defaults: UserDefaults = MacAppGroup.defaults) {
        self.defaults = defaults
    }

    static func key(_ kind: DeviceAccessKind) -> String { "deviceAccess.\(kind.rawValue)" }

    /// Off unless Desktop turned it on. Unknown capability ids are off.
    func isOn(_ capabilityId: String) -> Bool {
        guard let kind = DeviceAccessKind(rawValue: capabilityId) else { return false }
        return defaults.bool(forKey: Self.key(kind))
    }

    func set(_ kind: DeviceAccessKind, enabled: Bool) {
        defaults.set(enabled, forKey: Self.key(kind))
    }

    /// `detail.access` in `device.describe`.
    var snapshot: [String: Bool] {
        Dictionary(uniqueKeysWithValues: DeviceAccessKind.allCases.map { ($0.rawValue, isOn($0.rawValue)) })
    }

    /// `device.access.set {capability, enabled}`. Only Desktop's own calls may
    /// change a switch: a `principal` that names anyone but `runtime:desktop`
    /// (a bot, an MCP client) is refused. The socket peer check already limits
    /// callers to processes signed by our team.
    func handleSet(_ params: [String: Any]) throws -> [String: Any] {
        if let principal = params["principal"], !(principal is NSNull),
           (principal as? String) != "runtime:desktop" {
            throw AppPhoneRPCError(code: "permission_denied",
                                   message: "Only Allternit Desktop can change this Mac's Device Access switches.")
        }
        guard let name = params["capability"] as? String, let kind = DeviceAccessKind(rawValue: name) else {
            throw AppPhoneRPCError(code: "bad_params",
                                   message: "capability must be one of calendar, reminders, contacts, location.")
        }
        guard let enabled = params["enabled"] as? Bool else {
            throw AppPhoneRPCError(code: "bad_params", message: "enabled must be true or false.")
        }
        set(kind, enabled: enabled)
        return ["capability": kind.rawValue, "enabled": isOn(kind.rawValue), "access": snapshot]
    }
}

/// `NativeCapabilityRegistry.shared` (macOS branch) names this type. The host
/// builds its own registry on `MacSwitchStore`; this keeps the shared file
/// compiling unchanged and reading the same switches.
@MainActor
final class DeviceAccessStore {
    static let shared = DeviceAccessStore()

    func isAllowed(_ kind: DeviceAccessKind) -> Bool {
        MacSwitchStore.shared.isOn(kind.rawValue)
    }
}
