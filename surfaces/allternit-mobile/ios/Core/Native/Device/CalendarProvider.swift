import EventKit
import Foundation

/// `device.calendar.list|create|delete` (contract CONTRACT-device-mac §3.1).
/// Shared by the iPhone app and the Mac host (PLAN D3): no UIKit, and the
/// iOS-only parts sit behind `#if os(iOS)`. Delete and create are writes;
/// the Desktop asks the person before it sends them.
@MainActor
final class CalendarProvider: NativeCapabilityProvider {
    let descriptor = NativeCapabilityDescriptor(
        id: "calendar",
        title: "Calendar",
        minOS: NativeDevice.minOS,
        methods: ["device.calendar.list", "device.calendar.create", "device.calendar.delete"],
        methodsWithoutSwitch: [],
        requiredPermissions: ["calendar.fullAccess"],
        executionModes: [.nativeBridge])

    /// Kept for the Mac's first-call permission prompt only (calls use a fresh store).
    private lazy var accessStore = EKEventStore()

    func availability() -> NativeCapabilityAvailability {
        NativeDevice.availability(EKEventStore.authorizationStatus(for: .event), noun: "calendars", pane: "Calendars")
    }

    func invoke(method: String, params: [String: Any], caller: NativeCaller) async throws -> Any {
        try NativeDevice.requireAccess(availability(), title: descriptor.title) {
            if EKEventStore.authorizationStatus(for: .event) == .notDetermined {
                accessStore.requestFullAccessToEvents { _, _ in }
            }
        }
        switch method {
        case "device.calendar.list": return try Self.listEvents(params)
        case "device.calendar.create": return try Self.createEvent(params)
        case "device.calendar.delete": return try Self.deleteEvent(params)
        default: throw AppPhoneRPCError(code: "unknown_method", message: "Unknown method \(method)")
        }
    }

    func describeSnapshot() -> [String: Any] {
        NativeDevice.describeSnapshot(descriptor, availability())
    }

    private static func listEvents(_ p: [String: Any]) throws -> Any {
        guard let from = NativeDevice.date(p["from"]), let to = NativeDevice.date(p["to"]),
              to > from, to.timeIntervalSince(from) <= 62 * 86_400 else {
            throw NativeDevice.bad("from and to must be ISO 8601 times within 62 days.")
        }
        let limit = min(max(p["limit"] as? Int ?? 100, 1), 200)
        let store = EKEventStore()
        let predicate = store.predicateForEvents(withStart: from, end: to, calendars: nil)
        let events = store.events(matching: predicate).sorted { $0.startDate < $1.startDate }.prefix(limit)
        return ["events": events.map { e -> [String: Any] in
            var row: [String: Any] = [
                "id": e.eventIdentifier ?? "",
                "title": e.title ?? "",
                "start": NativeDevice.iso(e.startDate),
                "end": NativeDevice.iso(e.endDate),
                "allDay": e.isAllDay,
                "calendar": e.calendar?.title ?? "",
            ]
            if let location = e.location, !location.isEmpty { row["location"] = location }
            return row
        }]
    }

    private static func createEvent(_ p: [String: Any]) throws -> Any {
        guard let title = (p["title"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines), !title.isEmpty,
              let start = NativeDevice.date(p["start"]) else { throw NativeDevice.bad("title and start are required.") }
        let end = NativeDevice.date(p["end"]) ?? start.addingTimeInterval(3600)
        guard end > start else { throw NativeDevice.bad("end must be after start.") }
        let store = EKEventStore()
        guard let calendar = store.defaultCalendarForNewEvents else {
            throw AppPhoneRPCError(code: "device_failed", message: "No calendar on this \(NativeDevice.name) accepts new events.")
        }
        let event = EKEvent(eventStore: store)
        event.calendar = calendar
        event.title = String(title.prefix(200))
        event.startDate = start
        event.endDate = end
        event.isAllDay = p["allDay"] as? Bool ?? false
        if let location = p["location"] as? String { event.location = String(location.prefix(200)) }
        if let notes = p["notes"] as? String { event.notes = String(notes.prefix(2000)) }
        do { try store.save(event, span: .thisEvent) } catch {
            throw AppPhoneRPCError(code: "device_failed", message: error.localizedDescription)
        }
        return ["created": true, "id": event.eventIdentifier ?? "", "calendar": calendar.title]
    }

    private static func deleteEvent(_ p: [String: Any]) throws -> Any {
        guard let id = NativeDevice.itemId(p) else { throw NativeDevice.bad("id is required.") }
        let store = EKEventStore()
        guard let event = store.event(withIdentifier: id) else {
            throw AppPhoneRPCError(code: "not_found", message: "No event with that id on this \(NativeDevice.name).")
        }
        let title = event.title ?? ""
        do { try store.remove(event, span: .thisEvent, commit: true) } catch {
            throw AppPhoneRPCError(code: "device_failed", message: error.localizedDescription)
        }
        return ["deleted": true, "id": id, "title": title]
    }
}

// MARK: - Shared by the four device providers

/// Helpers for `CalendarProvider`, `RemindersProvider`, `ContactsProvider`
/// and `LocationProvider`. Everything here is nonisolated so EventKit
/// callbacks can use it off the main actor.
enum NativeDevice {
    #if os(iOS)
    nonisolated static let name = "iPhone"
    nonisolated static let osName = "iOS"
    nonisolated static let settingsApp = "Settings"
    nonisolated static let minOS = "17.0"
    #else
    nonisolated static let name = "Mac"
    nonisolated static let osName = "macOS"
    nonisolated static let settingsApp = "System Settings"
    nonisolated static let minOS = "14.0"
    #endif

    /// EventKit status to availability. Only full access reads; write-only
    /// is not enough for list.
    nonisolated static func availability(_ status: EKAuthorizationStatus, noun: String, pane: String) -> NativeCapabilityAvailability {
        switch status {
        case .fullAccess, .authorized: return .available
        case .notDetermined: return .needsSetup(["Allow Allternit to use your \(noun) when \(osName) asks."])
        case .writeOnly: return .needsSetup(["Give Allternit full access in \(settingsApp) > Privacy & Security > \(pane)."])
        default: return .permissionDenied
        }
    }

    /// The OS-access gate every provider runs first. On the iPhone anything
    /// short of granted is `permission_denied`, as before the move. On the
    /// Mac the background host never asks macOS (tccd refuses a prompt from a
    /// login item, contract section 5): it answers `needs_setup`, and the
    /// foreground Desktop asks through the host's `--request` mode.
    @MainActor
    static func requireAccess(_ availability: NativeCapabilityAvailability, title: String,
                              askOS: () -> Void) throws {
        if availability == .available { return }
        #if os(iOS)
        throw AppPhoneRPCError(code: "permission_denied", message: "iOS access to \(title) is not allowed for Allternit.")
        #else
        if case .needsSetup(let steps) = availability {
            throw AppPhoneRPCError(code: "needs_setup", message: steps.joined(separator: " "))
        }
        throw AppPhoneRPCError(code: "permission_denied", message: "Allternit does not have access to \(title) on this Mac.")
        #endif
    }

    @MainActor
    static func describeSnapshot(_ descriptor: NativeCapabilityDescriptor,
                                 _ availability: NativeCapabilityAvailability) -> [String: Any] {
        var out = descriptor.wire
        out["available"] = availability == .available
        out["availability"] = availability.wire
        out["needsSetup"] = availability.setupSteps
        out["allowFallback"] = NativeCapabilityRegistry.fallbackAllowed(descriptor.id)
        return out
    }

    nonisolated static func itemId(_ p: [String: Any]) -> String? {
        guard let id = (p["id"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines),
              !id.isEmpty, id.count <= 200 else { return nil }
        return id
    }

    /// A field that was sent, with JSON null treated as not sent.
    nonisolated static func field(_ p: [String: Any], _ key: String) -> Any? {
        guard let value = p[key], !(value is NSNull) else { return nil }
        return value
    }

    nonisolated static func bad(_ message: String) -> AppPhoneRPCError {
        AppPhoneRPCError(code: "bad_params", message: message)
    }

    nonisolated static func date(_ value: Any?) -> Date? {
        guard let text = value as? String, text.count <= 40 else { return nil }
        let withFraction = ISO8601DateFormatter()
        withFraction.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        if let d = withFraction.date(from: text) { return d }
        let plain = ISO8601DateFormatter()
        plain.formatOptions = [.withInternetDateTime]
        return plain.date(from: text)
    }

    nonisolated static func iso(_ date: Date) -> String {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime]
        return f.string(from: date)
    }
}
