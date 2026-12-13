import Contacts
import Foundation

/// `device.contacts.search` (contract CONTRACT-device-mac §3.1): search by
/// name, read only. Shared by the iPhone app and the Mac host (PLAN D3).
@MainActor
final class ContactsProvider: NativeCapabilityProvider {
    let descriptor = NativeCapabilityDescriptor(
        id: "contacts",
        title: "Contacts",
        minOS: NativeDevice.minOS,
        methods: ["device.contacts.search"],
        methodsWithoutSwitch: [],
        requiredPermissions: ["contacts"],
        executionModes: [.nativeBridge])

    /// Kept for the Mac's first-call permission prompt only (calls use a fresh store).
    private lazy var accessStore = CNContactStore()

    func availability() -> NativeCapabilityAvailability {
        let status = CNContactStore.authorizationStatus(for: .contacts)
        switch status {
        case .authorized: return .available
        case .notDetermined: return .needsSetup(["Allow Allternit to use your contacts when \(NativeDevice.osName) asks."])
        case .restricted, .denied: return .permissionDenied
        @unknown default:
            // iOS 18 "limited" access (raw value 4) still lets a search run.
            return status.rawValue == 4 ? .available : .permissionDenied
        }
    }

    func invoke(method: String, params: [String: Any], caller: NativeCaller) async throws -> Any {
        try NativeDevice.requireAccess(availability(), title: descriptor.title) {
            if CNContactStore.authorizationStatus(for: .contacts) == .notDetermined {
                accessStore.requestAccess(for: .contacts) { _, _ in }
            }
        }
        guard method == "device.contacts.search" else {
            throw AppPhoneRPCError(code: "unknown_method", message: "Unknown method \(method)")
        }
        return try Self.searchContacts(params)
    }

    func describeSnapshot() -> [String: Any] {
        NativeDevice.describeSnapshot(descriptor, availability())
    }

    private static func searchContacts(_ p: [String: Any]) throws -> Any {
        guard let query = (p["query"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines),
              !query.isEmpty, query.count <= 100 else { throw NativeDevice.bad("query is required.") }
        let limit = min(max(p["limit"] as? Int ?? 20, 1), 50)
        let keys: [CNKeyDescriptor] = [
            CNContactFormatter.descriptorForRequiredKeys(for: .fullName),
            CNContactPhoneNumbersKey as CNKeyDescriptor,
            CNContactEmailAddressesKey as CNKeyDescriptor,
        ]
        let store = CNContactStore()
        let found: [CNContact]
        do {
            found = try store.unifiedContacts(matching: CNContact.predicateForContacts(matchingName: query), keysToFetch: keys)
        } catch {
            throw AppPhoneRPCError(code: "device_failed", message: error.localizedDescription)
        }
        return ["contacts": found.prefix(limit).map { c -> [String: Any] in
            [
                "id": c.identifier,
                "name": CNContactFormatter.string(from: c, style: .fullName) ?? "",
                "phones": c.phoneNumbers.map { $0.value.stringValue },
                "emails": c.emailAddresses.map { String($0.value) },
            ]
        }]
    }
}
