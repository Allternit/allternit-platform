import Combine
import Foundation

/// A Mac (or Windows PC) from `GET /api/v1/devices/capabilities`
/// (device contract section 6). This iPhone can only turn a switch OFF here.
struct MacDevice: Decodable, Identifiable, Equatable, Sendable {
    struct Capability: Decodable, Equatable, Sendable {
        let enabled: Bool?
        let available: Bool?
        let availability: String?
    }

    let serial: String
    let platform: String?
    let name: String?
    let online: Bool?
    let capabilities: [String: Capability]?

    var id: String { serial }
    var isMac: Bool { platform == "macos" }
    var isPC: Bool { platform == "windows" }
    /// "Mac" or "PC", for the words under each switch.
    var noun: String { isPC ? "PC" : "Mac" }
    var displayName: String { (name?.isEmpty == false ? name : nil) ?? "Your Mac" }
    /// Capability name and state, in a steady order.
    var capabilityRows: [(name: String, enabled: Bool)] {
        (capabilities ?? [:]).map { ($0.key, $0.value.enabled == true) }.sorted { $0.name < $1.name }
    }
}

enum MacDeviceWords {
    static func capabilityTitle(_ raw: String) -> String {
        switch raw {
        case "calendar": return "Calendar"
        case "reminders": return "Reminders"
        case "contacts": return "Contacts"
        case "location": return "Location"
        default: return raw.prefix(1).uppercased() + raw.dropFirst()
        }
    }
}

/// The Macs in Settings > Device Access > "Your Mac". There is no way to turn
/// a capability on from here: only Allternit Desktop on the Mac can (the
/// cloud answers 403 `widen_on_mac` to anything else).
@MainActor
final class MacDeviceStore: ObservableObject {
    static let shared = MacDeviceStore()

    @Published private(set) var devices: [MacDevice] = []
    @Published private(set) var loaded = false
    @Published private(set) var busy: Set<String> = []
    @Published var message: String?

    private let client: APIClient

    init(client: APIClient = .shared) { self.client = client }

    func refresh() async {
        do {
            let request = try await client.authorizedRequest(path: "devices/capabilities")
            let (data, response) = try await client.send(request)
            guard let http = response as? HTTPURLResponse, (200...299).contains(http.statusCode) else {
                throw APIError.invalidResponse
            }
            struct Body: Decodable { let devices: [MacDevice]? }
            let body = try JSONDecoder().decode(Body.self, from: data)
            devices = (body.devices ?? []).filter { $0.isMac || $0.isPC }
            message = nil
        } catch {
            message = "Could not load your Mac. Try again later."
        }
        loaded = true
    }

    /// Turns one capability off. The body is always `{"enabled": false}`.
    func turnOff(_ device: MacDevice, capability: String) async {
        let key = device.serial + "/" + capability
        guard !busy.contains(key) else { return }
        busy.insert(key)
        defer { busy.remove(key) }
        do {
            let escapedSerial = device.serial.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed.subtracting(["/"])) ?? device.serial
            let escapedCap = capability.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed.subtracting(["/"])) ?? capability
            var request = try await client.authorizedRequest(path: "devices/\(escapedSerial)/capabilities/\(escapedCap)/set", method: "POST")
            request.httpBody = try JSONSerialization.data(withJSONObject: ["enabled": false])
            let (_, response) = try await client.send(request)
            guard let http = response as? HTTPURLResponse, (200...299).contains(http.statusCode) else {
                throw APIError.invalidResponse
            }
            message = nil
        } catch {
            message = "That did not go through. Try again."
        }
        await refresh()
    }
}
