import Foundation

// Spike stubs (native-mac PLAN step 1). The shared iOS files
// `NativeCapabilityRegistry.swift` and `NativeCapabilityProvider.swift`
// compile unchanged; these stand in for the iOS-only types they name.
// Step D3 replaces them with the real shared types once Calendar,
// Reminders, Contacts and Location move into `Core/Native/Device/`.

/// Same shape as `Features/Phones/AppPhoneService.swift` (UIKit file).
struct AppPhoneRPCError: Error, Sendable {
    let code: String
    let message: String
}

/// The Mac's Device Access switches (D7: set only in Desktop Settings).
enum DeviceAccessKind: String, CaseIterable, Sendable {
    case calendar, reminders, contacts, location
}

/// Spike: switches live in the host's defaults. Desktop will own them.
@MainActor
final class DeviceAccessStore {
    static let shared = DeviceAccessStore()

    func isAllowed(_ kind: DeviceAccessKind) -> Bool {
        UserDefaults.standard.bool(forKey: "deviceAccess.\(kind.rawValue)")
    }
}

/// `NativeCapabilityRegistry.shared` names the iOS Messages provider. The
/// Mac never uses `.shared` (Messages is out of scope); this keeps the
/// shared file compiling unchanged.
@MainActor
final class MessagesProvider: NativeCapabilityProvider {
    static let shared = MessagesProvider()

    let descriptor = NativeCapabilityDescriptor(
        id: "messages", title: "Messages", minOS: "macOS 14", methods: [],
        methodsWithoutSwitch: [], requiredPermissions: [], executionModes: [])

    func availability() -> NativeCapabilityAvailability { .unsupportedOS }

    func invoke(method: String, params: [String: Any], caller: NativeCaller) async throws -> Any {
        throw AppPhoneRPCError(code: "unknown_method", message: "Messages is not on this Mac.")
    }

    func describeSnapshot() -> [String: Any] { descriptor.wire }
}
