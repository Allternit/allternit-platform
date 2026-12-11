import AppIntents
import EventKit
import Foundation

/// Spike: proves App Intents metadata is built for the Mac host and that the
/// intent reaches Shortcuts and Spotlight (PLAN step 3 checks).
struct ShowTodaysEventsIntent: AppIntent {
    static let title: LocalizedStringResource = "Show today's events"
    static let description = IntentDescription("Lists today's events from your calendars.")

    func perform() async throws -> some IntentResult & ProvidesDialog {
        guard EKEventStore.authorizationStatus(for: .event) == .fullAccess else {
            return .result(dialog: "Allternit needs Calendar access. Turn it on in Allternit Desktop settings.")
        }
        let store = EKEventStore()
        let start = Calendar.current.startOfDay(for: Date())
        let end = Calendar.current.date(byAdding: .day, value: 1, to: start) ?? start.addingTimeInterval(86_400)
        let events = store.events(matching: store.predicateForEvents(withStart: start, end: end, calendars: nil))
            .sorted { $0.startDate < $1.startDate }
        guard !events.isEmpty else { return .result(dialog: "No events today.") }
        let lines = events.prefix(10).map { e -> String in
            e.isAllDay ? "\(e.title ?? "Event") (all day)"
                : "\(e.startDate.formatted(date: .omitted, time: .shortened)) \(e.title ?? "Event")"
        }
        return .result(dialog: "\(lines.joined(separator: "\n"))")
    }
}

struct AllternitMacShortcuts: AppShortcutsProvider {
    static var appShortcuts: [AppShortcut] {
        AppShortcut(
            intent: ShowTodaysEventsIntent(),
            phrases: ["Show today's events in \(.applicationName)"],
            shortTitle: "Today's events",
            systemImageName: "calendar")
    }
}
