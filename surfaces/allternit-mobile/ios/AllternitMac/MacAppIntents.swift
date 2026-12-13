import AppIntents
import AppKit
import Foundation

// Shortcuts and Spotlight actions of the Mac host (native-mac PLAN step 15).
// The host never signs in, so these are the actions it can finish on its
// own: read this Mac's calendar and reminders (the same providers and
// switches the bots use) and open Allternit Desktop. Approve and Decide
// actions never run here (§7: approvals only on a full review screen).

/// Words shared by the Mac actions.
enum MacIntentWording {
    static func switchOff(_ noun: String) -> String {
        "\(noun) is off for this Mac. Turn it on in Allternit Desktop: Settings, Devices, This Mac."
    }

    static func eventLine(_ row: [String: Any]) -> String {
        let title = (row["title"] as? String).flatMap { $0.isEmpty ? nil : $0 } ?? "Event"
        if row["allDay"] as? Bool == true { return "\(title) (all day)" }
        guard let start = (row["start"] as? String).flatMap(Self.parse) else { return title }
        return "\(start.formatted(date: .omitted, time: .shortened)) \(title)"
    }

    static func reminderLine(_ row: [String: Any]) -> String {
        let title = (row["title"] as? String).flatMap { $0.isEmpty ? nil : $0 } ?? "Reminder"
        guard let due = (row["due"] as? String).flatMap(Self.parse) else { return title }
        let when = Calendar.current.isDateInToday(due)
            ? due.formatted(date: .omitted, time: .shortened)
            : due.formatted(date: .abbreviated, time: .omitted)
        return "\(title), due \(when)"
    }

    static func parse(_ s: String) -> Date? {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        if let d = f.date(from: s) { return d }
        f.formatOptions = [.withInternetDateTime]
        return f.date(from: s)
    }
}

/// Runs one `device.*` read for an action, as the person at this Mac
/// (`local:shortcuts`). The registry applies the same checks a bot gets:
/// the This Mac switch, then macOS access. The host never asks macOS.
@MainActor
enum MacIntentReads {
    static func run(_ method: String, _ params: [String: Any]) async throws -> [String: Any] {
        guard let host = HostMain.host, let caller = NativeCaller(principal: "local:shortcuts") else {
            throw MacIntentError("Allternit is starting. Try again in a moment.")
        }
        var p = params
        p["principal"] = caller.principal
        do {
            return try await host.registry.handle(method: method, params: p) as? [String: Any] ?? [:]
        } catch let e as AppPhoneRPCError {
            switch e.code {
            case "device_access_off":
                throw MacIntentError(MacIntentWording.switchOff(method.contains("reminders") ? "Reminders" : "Calendar"))
            case "permission_denied", "needs_setup":
                throw MacIntentError("\(e.message) Turn it on in Allternit Desktop: Settings, Devices, This Mac.")
            default:
                throw MacIntentError(e.message)
            }
        }
    }
}

struct MacIntentError: Error, CustomLocalizedStringResourceConvertible {
    let text: String
    init(_ text: String) { self.text = text }
    var localizedStringResource: LocalizedStringResource { LocalizedStringResource(stringLiteral: text) }
}

/// The outer Allternit Desktop app around this login item
/// (`Allternit Desktop.app/Contents/Library/LoginItems/Allternit.app`).
enum MacDesktopApp {
    /// Nil when the host is not nested (a loose dev build).
    static var bundleURL: URL? {
        let loginItems = Bundle.main.bundleURL.deletingLastPathComponent()
        guard loginItems.lastPathComponent == "LoginItems" else { return nil }
        let outer = loginItems.deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
        return outer.pathExtension == "app" ? outer : nil
    }

    /// Opens Allternit Desktop at its last screen.
    @discardableResult
    static func open() async -> Bool {
        guard let url = bundleURL else { return false }
        let config = NSWorkspace.OpenConfiguration()
        config.activates = true
        return (try? await NSWorkspace.shared.openApplication(at: url, configuration: config)) != nil
    }
}

struct ShowTodaysEventsIntent: AppIntent {
    static let title: LocalizedStringResource = "Today's Events"
    static let description = IntentDescription("Lists the rest of today's events from this Mac's calendars.",
                                               resultValueName: "Events")

    init() {}

    @MainActor
    func perform() async throws -> some IntentResult & ReturnsValue<[String]> & ProvidesDialog {
        let now = Date()
        let start = Calendar.current.startOfDay(for: now)
        let end = Calendar.current.date(byAdding: .day, value: 1, to: start) ?? start.addingTimeInterval(86_400)
        let iso = ISO8601DateFormatter()
        let result = try await MacIntentReads.run("device.calendar.list",
                                                  ["from": iso.string(from: start), "to": iso.string(from: end), "limit": 50])
        let rows = (result["events"] as? [[String: Any]] ?? []).filter { row in
            // Keep all-day events and anything not over yet.
            if row["allDay"] as? Bool == true { return true }
            guard let endAt = (row["end"] as? String).flatMap(MacIntentWording.parse) else { return true }
            return endAt > now
        }
        let lines = rows.prefix(10).map(MacIntentWording.eventLine)
        let dialog = lines.isEmpty ? "No more events today." : lines.joined(separator: "\n")
        return .result(value: Array(lines), dialog: IntentDialog(LocalizedStringResource(stringLiteral: dialog)))
    }
}

struct ShowRemindersIntent: AppIntent {
    static let title: LocalizedStringResource = "My Reminders"
    static let description = IntentDescription("Lists open reminders from this Mac, soonest due first.",
                                               resultValueName: "Reminders")

    init() {}

    @MainActor
    func perform() async throws -> some IntentResult & ReturnsValue<[String]> & ProvidesDialog {
        let result = try await MacIntentReads.run("device.reminders.list", ["completed": false, "limit": 200])
        let rows = (result["reminders"] as? [[String: Any]] ?? []).sorted { a, b in
            let da = (a["due"] as? String).flatMap(MacIntentWording.parse) ?? .distantFuture
            let db = (b["due"] as? String).flatMap(MacIntentWording.parse) ?? .distantFuture
            return da < db
        }
        let lines = rows.prefix(10).map(MacIntentWording.reminderLine)
        let dialog = lines.isEmpty ? "No open reminders." : lines.joined(separator: "\n")
        return .result(value: Array(lines), dialog: IntentDialog(LocalizedStringResource(stringLiteral: dialog)))
    }
}

struct OpenAllternitDesktopIntent: AppIntent {
    static let title: LocalizedStringResource = "Open Allternit"
    static let description = IntentDescription("Opens Allternit Desktop.")
    // The host has no window: it opens the outer Desktop app itself.
    static let openAppWhenRun: Bool = false

    init() {}

    func perform() async throws -> some IntentResult {
        guard await MacDesktopApp.open() else { throw MacIntentError("Allternit Desktop could not be opened.") }
        return .result()
    }
}

struct AllternitMacShortcuts: AppShortcutsProvider {
    static var appShortcuts: [AppShortcut] {
        AppShortcut(
            intent: ShowTodaysEventsIntent(),
            phrases: ["Show today's events in \(.applicationName)", "What's on today in \(.applicationName)"],
            shortTitle: "Today's Events",
            systemImageName: "calendar")
        AppShortcut(
            intent: ShowRemindersIntent(),
            phrases: ["Show my reminders in \(.applicationName)"],
            shortTitle: "My Reminders",
            systemImageName: "checklist")
        AppShortcut(
            intent: OpenAllternitDesktopIntent(),
            phrases: ["Open \(.applicationName)"],
            shortTitle: "Open Allternit",
            systemImageName: "macwindow")
    }
}
