import Foundation

// Stand-ins for iOS-only types that the shared files name (native-mac
// PLAN step 6). The four device providers in `Core/Native/Device/` and
// `NativeCapability{Provider,Registry}.swift` compile unchanged on the Mac.
// `DeviceAccessKind` and `DeviceAccessStore` live in `MacSwitchStore.swift`.

/// Same shape as `Features/Phones/AppPhoneService.swift` (UIKit file).
struct AppPhoneRPCError: Error, Sendable {
    let code: String
    let message: String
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
