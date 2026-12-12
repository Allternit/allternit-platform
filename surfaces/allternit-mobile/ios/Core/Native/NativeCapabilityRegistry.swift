import Foundation

/// Routes `device.<capability>.<method>` to its provider, before
/// `DeviceAccessService`'s own switch (contract §10).
///
/// Every call: a valid `principal` (else `permission_denied`), the method is
/// one the provider lists (else `unknown_method`), the capability's Device
/// Access switch is on unless the method works without it (else
/// `device_access_off`), then the provider re-checks its own grants.
@MainActor
final class NativeCapabilityRegistry {
    #if os(iOS)
    /// Messages plus the four device providers that moved out of
    /// `DeviceAccessService` (native-mac PLAN D3). The switch check reads the
    /// switch alone: OS access is the provider's own check, so a denied OS
    /// permission still answers `permission_denied`, as before the move.
    static let shared = NativeCapabilityRegistry(
        providers: [MessagesProvider.shared, CalendarProvider(), RemindersProvider(),
                    ContactsProvider(), LocationProvider()],
        isSwitchOn: { id in
            guard let kind = DeviceAccessKind(rawValue: id) else { return false }
            return DeviceAccessStore.shared.enabled[kind] == true
        })
    #else
    static let shared = NativeCapabilityRegistry(
        providers: [MessagesProvider.shared],
        isSwitchOn: { id in
            guard let kind = DeviceAccessKind(rawValue: id) else { return false }
            return DeviceAccessStore.shared.isAllowed(kind)
        })
    #endif

    private let providers: [String: NativeCapabilityProvider]
    private let isSwitchOn: @MainActor (String) -> Bool

    init(providers: [NativeCapabilityProvider], isSwitchOn: @escaping @MainActor (String) -> Bool) {
        self.providers = Dictionary(providers.map { ($0.descriptor.id, $0) }, uniquingKeysWith: { first, _ in first })
        self.isSwitchOn = isSwitchOn
    }

    /// The provider for `device.<id>.…`, if one is registered.
    func provider(for method: String) -> NativeCapabilityProvider? {
        let parts = method.split(separator: ".", maxSplits: 2)
        guard parts.count >= 3, parts[0] == "device" else { return nil }
        return providers[String(parts[1])]
    }

    func handles(_ method: String) -> Bool { provider(for: method) != nil }

    func handle(method: String, params: [String: Any]) async throws -> Any {
        guard let provider = provider(for: method) else {
            throw AppPhoneRPCError(code: "unknown_method", message: "Unknown method \(method)")
        }
        let descriptor = provider.descriptor
        guard descriptor.methods.contains(method) else {
            throw AppPhoneRPCError(code: "unknown_method", message: "Unknown method \(method)")
        }
        guard let caller = NativeCaller(principal: params["principal"]) else {
            throw AppPhoneRPCError(code: "permission_denied", message: "This request did not say which agent is asking.")
        }
        if !descriptor.methodsWithoutSwitch.contains(method), !isSwitchOn(descriptor.id) {
            #if os(iOS)
            let whereToTurnOn = "in Settings > Device Access on the iPhone"
            #else
            let whereToTurnOn = "for this Mac in Allternit Desktop > Settings > Device Access"
            #endif
            throw AppPhoneRPCError(code: "device_access_off",
                                   message: "\(descriptor.title) is switched off \(whereToTurnOn).")
        }
        return try await provider.invoke(method: method, params: params, caller: caller)
    }

    /// For `device.describe`: every capability, its availability and methods.
    var describeSnapshot: [String: Any] {
        var out: [String: Any] = [:]
        for (id, provider) in providers {
            var entry = provider.describeSnapshot()
            entry["enabled"] = isSwitchOn(id)
            out[id] = entry
        }
        return out
    }

    // MARK: - Allow fallback (per capability; off by default, set on the iPhone)

    static func fallbackAllowed(_ capabilityId: String, defaults: UserDefaults = .standard) -> Bool {
        defaults.bool(forKey: "nativeCapability.\(capabilityId).allowFallback")
    }

    static func setFallbackAllowed(_ capabilityId: String, _ on: Bool, defaults: UserDefaults = .standard) {
        defaults.set(on, forKey: "nativeCapability.\(capabilityId).allowFallback")
    }
}
