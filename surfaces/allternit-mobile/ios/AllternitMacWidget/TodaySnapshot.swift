import Foundation

/// What the "Allternit Today" Mac widget shows (native-mac PLAN step 16).
/// The host writes it (`WidgetSnapshotWriter`) into the Mac App Group; the
/// sandboxed widget only reads it. Compiled into the host and the widget.
/// Holds data only for switches that are on and that macOS allows; turning
/// a switch off rewrites the file without that data.
struct TodaySnapshot: Codable, Sendable, Equatable {
    enum State: String, Codable, Sendable {
        /// The This Mac switch is off.
        case off
        /// The switch is on but macOS has not allowed access.
        case noAccess = "no_access"
        case ok
    }

    struct Event: Codable, Sendable, Equatable {
        var title: String
        var start: Date
        var end: Date
        var allDay: Bool
    }

    struct Reminder: Codable, Sendable, Equatable {
        var title: String
        var due: Date?
    }

    var updatedAt: Date
    var calendar: State
    var events: [Event]
    var reminders: State
    var reminderItems: [Reminder]

    static let kind = "AllternitToday"
    static let fileName = "widget-today.json"
    /// Same as `MacAppGroup.identifier` (the widget does not compile that file).
    static let groupID = "MQ85968PQP.com.allternit.desktop"

    static let empty = TodaySnapshot(updatedAt: .distantPast, calendar: .off, events: [],
                                     reminders: .off, reminderItems: [])

    static func fileURL(in container: URL? = nil) -> URL? {
        let base = container
            ?? FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: groupID)
        return base?.appendingPathComponent(fileName)
    }

    static func load() -> TodaySnapshot? {
        guard let url = fileURL(), let data = try? Data(contentsOf: url) else { return nil }
        return try? coder.decoder.decode(TodaySnapshot.self, from: data)
    }

    enum coder {
        static var encoder: JSONEncoder { let e = JSONEncoder(); e.dateEncodingStrategy = .iso8601; return e }
        static var decoder: JSONDecoder { let d = JSONDecoder(); d.dateDecodingStrategy = .iso8601; return d }
    }
}
