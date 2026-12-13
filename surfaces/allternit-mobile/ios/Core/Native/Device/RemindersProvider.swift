import EventKit
import Foundation

/// `device.reminders.list|create|update` (contract CONTRACT-device-mac §3.1).
/// Shared by the iPhone app and the Mac host (PLAN D3). Create and update
/// are writes; the Desktop asks the person before it sends them.
@MainActor
final class RemindersProvider: NativeCapabilityProvider {
    let descriptor = NativeCapabilityDescriptor(
        id: "reminders",
        title: "Reminders",
        minOS: NativeDevice.minOS,
        methods: ["device.reminders.list", "device.reminders.create", "device.reminders.update"],
        methodsWithoutSwitch: [],
        requiredPermissions: ["reminders.fullAccess"],
        executionModes: [.nativeBridge])

    /// Kept for the Mac's first-call permission prompt only (calls use a fresh store).
    private lazy var accessStore = EKEventStore()

    func availability() -> NativeCapabilityAvailability {
        NativeDevice.availability(EKEventStore.authorizationStatus(for: .reminder), noun: "reminders", pane: "Reminders")
    }

    func invoke(method: String, params: [String: Any], caller: NativeCaller) async throws -> Any {
        try NativeDevice.requireAccess(availability(), title: descriptor.title) {
            if EKEventStore.authorizationStatus(for: .reminder) == .notDetermined {
                accessStore.requestFullAccessToReminders { _, _ in }
            }
        }
        switch method {
        case "device.reminders.list": return try await Self.listReminders(params)
        case "device.reminders.create": return try Self.createReminder(params)
        case "device.reminders.update": return try Self.updateReminder(params)
        default: throw AppPhoneRPCError(code: "unknown_method", message: "Unknown method \(method)")
        }
    }

    func describeSnapshot() -> [String: Any] {
        NativeDevice.describeSnapshot(descriptor, availability())
    }

    private static func listReminders(_ p: [String: Any]) async throws -> Any {
        let completed = p["completed"] as? Bool ?? false
        let limit = min(max(p["limit"] as? Int ?? 100, 1), 200)
        let store = EKEventStore()
        let predicate = completed
            ? store.predicateForCompletedReminders(withCompletionDateStarting: nil, ending: nil, calendars: nil)
            : store.predicateForIncompleteReminders(withDueDateStarting: nil, ending: nil, calendars: nil)
        // EKReminder is not Sendable: turn the rows into JSON data inside the callback.
        let data: Data = await withCheckedContinuation { continuation in
            store.fetchReminders(matching: predicate) { reminders in
                let rows: [[String: Any]] = (reminders ?? []).prefix(limit).map { r in
                    var row: [String: Any] = [
                        "id": r.calendarItemIdentifier,
                        "title": r.title ?? "",
                        "completed": r.isCompleted,
                        "list": r.calendar?.title ?? "",
                    ]
                    if let due = r.dueDateComponents?.date { row["due"] = NativeDevice.iso(due) }
                    return row
                }
                let json = (try? JSONSerialization.data(withJSONObject: ["reminders": rows])) ?? Data("{\"reminders\":[]}".utf8)
                continuation.resume(returning: json)
            }
        }
        return (try? JSONSerialization.jsonObject(with: data)) ?? ["reminders": [Any]()]
    }

    private static func createReminder(_ p: [String: Any]) throws -> Any {
        guard let title = (p["title"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines), !title.isEmpty else {
            throw NativeDevice.bad("title is required.")
        }
        let store = EKEventStore()
        guard let calendar = store.defaultCalendarForNewReminders() else {
            throw AppPhoneRPCError(code: "device_failed", message: "No reminders list on this \(NativeDevice.name) accepts new reminders.")
        }
        let reminder = EKReminder(eventStore: store)
        reminder.calendar = calendar
        reminder.title = String(title.prefix(200))
        if let notes = p["notes"] as? String { reminder.notes = String(notes.prefix(2000)) }
        if p["due"] != nil {
            guard let due = NativeDevice.date(p["due"]) else { throw NativeDevice.bad("due must be an ISO 8601 time.") }
            reminder.dueDateComponents = Calendar.current.dateComponents(
                [.year, .month, .day, .hour, .minute], from: due)
        }
        do { try store.save(reminder, commit: true) } catch {
            throw AppPhoneRPCError(code: "device_failed", message: error.localizedDescription)
        }
        return ["created": true, "id": reminder.calendarItemIdentifier, "list": calendar.title]
    }

    /// Only the fields sent change. A null field counts as not sent.
    private static func updateReminder(_ p: [String: Any]) throws -> Any {
        guard let id = NativeDevice.itemId(p) else { throw NativeDevice.bad("id is required.") }
        let title = NativeDevice.field(p, "title"), due = NativeDevice.field(p, "due")
        let completed = NativeDevice.field(p, "completed"), notes = NativeDevice.field(p, "notes")
        guard title != nil || due != nil || completed != nil || notes != nil else {
            throw NativeDevice.bad("Send title, due, completed or notes.")
        }
        let store = EKEventStore()
        guard let reminder = store.calendarItem(withIdentifier: id) as? EKReminder else {
            throw AppPhoneRPCError(code: "not_found", message: "No reminder with that id on this \(NativeDevice.name).")
        }
        if let title {
            guard let text = (title as? String)?.trimmingCharacters(in: .whitespacesAndNewlines), !text.isEmpty else {
                throw NativeDevice.bad("title must be non-empty text.")
            }
            reminder.title = String(text.prefix(200))
        }
        if let notes {
            guard let text = notes as? String else { throw NativeDevice.bad("notes must be text.") }
            reminder.notes = String(text.prefix(2000))
        }
        if let due {
            guard let date = NativeDevice.date(due) else { throw NativeDevice.bad("due must be an ISO 8601 time.") }
            reminder.dueDateComponents = Calendar.current.dateComponents(
                [.year, .month, .day, .hour, .minute], from: date)
        }
        if let completed {
            guard let done = completed as? Bool else { throw NativeDevice.bad("completed must be true or false.") }
            reminder.isCompleted = done
        }
        do { try store.save(reminder, commit: true) } catch {
            throw AppPhoneRPCError(code: "device_failed", message: error.localizedDescription)
        }
        var row: [String: Any] = [
            "updated": true,
            "id": reminder.calendarItemIdentifier,
            "title": reminder.title ?? "",
            "completed": reminder.isCompleted,
            "list": reminder.calendar?.title ?? "",
        ]
        if let d = reminder.dueDateComponents?.date { row["due"] = NativeDevice.iso(d) }
        return row
    }
}
