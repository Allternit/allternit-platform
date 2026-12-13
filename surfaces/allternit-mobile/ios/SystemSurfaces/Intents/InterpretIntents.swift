import AppIntents
import Foundation

// Interpret intents. This file compiles into the app and the widget extension
// and names no `Core/` or `Features/` type. Live Activity intents always run
// in the app process, so they post `Notification`s that the app's
// `InterpretActivityManager` observes (no handler registry needed).

extension Notification.Name {
    /// Talk / Pause button on the Interpret Live Activity.
    static let interpretToggleTalk = Notification.Name("com.allternit.interpret.toggleTalk")
    /// Stop button on the Interpret Live Activity.
    static let interpretStop = Notification.Name("com.allternit.interpret.stop")
}

struct InterpretToggleTalkIntent: LiveActivityIntent {
    static let title: LocalizedStringResource = "Talk or pause"
    static let isDiscoverable = false

    init() {}

    @MainActor
    func perform() async throws -> some IntentResult {
        NotificationCenter.default.post(name: .interpretToggleTalk, object: nil)
        return .result()
    }
}

struct InterpretStopIntent: LiveActivityIntent {
    static let title: LocalizedStringResource = "Stop interpreting"
    static let isDiscoverable = false

    init() {}

    @MainActor
    func perform() async throws -> some IntentResult {
        NotificationCenter.default.post(name: .interpretStop, object: nil)
        return .result()
    }
}

/// The six Interpret languages.
enum InterpretLanguageOption: String, AppEnum {
    case en, so, am, om, ar, es

    static let typeDisplayRepresentation = TypeDisplayRepresentation(name: "Language")
    static let caseDisplayRepresentations: [InterpretLanguageOption: DisplayRepresentation] = [
        .en: "English", .so: "Somali", .am: "Amharic", .om: "Oromo", .ar: "Arabic", .es: "Spanish",
    ]
}

/// Opens Interpret, optionally with a language. Runs in the app
/// (`openAppWhenRun`) and routes `allternit://interpret?lang=xx` the same way
/// the widget buttons do (`WidgetFlags.pendingLink` + `WidgetLinkOpener`).
/// Not an App Shortcut (all 10 slots are used); it still shows in Shortcuts,
/// as an Action Button action and in Control Center via `InterpretControl`.
struct StartInterpretIntent: AppIntent {
    static let title: LocalizedStringResource = "Start Interpret"
    static let description = IntentDescription("Opens Allternit Interpret, optionally in a language.")
    static let openAppWhenRun = true

    @Parameter(title: "Language")
    var language: InterpretLanguageOption?

    init() {}
    init(language: InterpretLanguageOption?) { self.language = language }

    @MainActor
    func perform() async throws -> some IntentResult {
        var link = "allternit://interpret"
        if let language { link += "?lang=\(language.rawValue)" }
        WidgetFlags.pendingLink = link
        if let url = URL(string: link) { WidgetLinkOpener.handler?(url) }
        return .result()
    }
}
