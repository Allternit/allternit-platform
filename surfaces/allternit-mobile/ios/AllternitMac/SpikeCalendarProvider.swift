import EventKit
import Foundation

/// `device.calendar.list` on the Mac (spike). Same params and row shape as
/// the iOS `DeviceAccessService.listEvents`: `from`/`to` ISO 8601, at most
/// 62 days apart (`start`/`end` accepted as aliases), `limit` 1-200.
@MainActor
final class SpikeCalendarProvider: NativeCapabilityProvider {
    private let store = EKEventStore()

    let descriptor = NativeCapabilityDescriptor(
        id: "calendar",
        title: "Calendar",
        minOS: "macOS 14",
        methods: ["device.calendar.list"],
        methodsWithoutSwitch: [],
        requiredPermissions: ["calendar.fullAccess"],
        executionModes: [.nativeBridge])

    func availability() -> NativeCapabilityAvailability {
        switch EKEventStore.authorizationStatus(for: .event) {
        case .fullAccess: return .available
        case .notDetermined: return .needsSetup(["Allow Allternit to use your calendars when macOS asks."])
        case .writeOnly: return .needsSetup(["Give Allternit full calendar access in System Settings > Privacy & Security > Calendars."])
        default: return .permissionDenied
        }
    }

    func invoke(method: String, params: [String: Any], caller: NativeCaller) async throws -> Any {
        switch availability() {
        case .available: break
        case .needsSetup(let steps):
            // Ask macOS once, without holding the socket open on the prompt.
            if EKEventStore.authorizationStatus(for: .event) == .notDetermined {
                store.requestFullAccessToEvents { _, _ in }
            }
            throw AppPhoneRPCError(code: "needs_setup", message: steps.joined(separator: " "))
        default:
            throw AppPhoneRPCError(code: "permission_denied", message: "Allternit does not have access to Calendar on this Mac.")
        }
        guard let from = Self.date(params["from"] ?? params["start"]),
              let to = Self.date(params["to"] ?? params["end"]),
              to > from, to.timeIntervalSince(from) <= 62 * 86_400 else {
            throw AppPhoneRPCError(code: "bad_params", message: "from and to must be ISO 8601 times within 62 days.")
        }
        let limit = min(max(params["limit"] as? Int ?? 100, 1), 200)
        return ["events": Self.events(store, from: from, to: to, limit: limit)]
    }

    func describeSnapshot() -> [String: Any] {
        let availability = availability()
        var out = descriptor.wire
        out["available"] = availability == .available
        out["availability"] = availability.wire
        out["needsSetup"] = availability.setupSteps
        out["allowFallback"] = NativeCapabilityRegistry.fallbackAllowed(descriptor.id)
        return out
    }

    static func events(_ store: EKEventStore, from: Date, to: Date, limit: Int) -> [[String: Any]] {
        let predicate = store.predicateForEvents(withStart: from, end: to, calendars: nil)
        return store.events(matching: predicate).sorted { $0.startDate < $1.startDate }.prefix(limit).map { e in
            var row: [String: Any] = [
                "id": e.eventIdentifier ?? "",
                "title": e.title ?? "",
                "start": iso(e.startDate),
                "end": iso(e.endDate),
                "allDay": e.isAllDay,
                "calendar": e.calendar?.title ?? "",
            ]
            if let location = e.location, !location.isEmpty { row["location"] = location }
            return row
        }
    }

    static func iso(_ date: Date) -> String {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime]
        return f.string(from: date)
    }

    static func date(_ value: Any?) -> Date? {
        guard let text = value as? String, text.count <= 40 else { return nil }
        let withFraction = ISO8601DateFormatter()
        withFraction.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        if let d = withFraction.date(from: text) { return d }
        let plain = ISO8601DateFormatter()
        plain.formatOptions = [.withInternetDateTime]
        return plain.date(from: text)
    }
}
