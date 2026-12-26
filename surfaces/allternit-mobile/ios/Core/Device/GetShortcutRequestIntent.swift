import AppIntents
import Foundation

/// The first step of an Allternit shortcut: gets what this run should do from
/// the app. Any web page or app can open a `shortcuts://` link with text of its
/// choice, so the shortcut takes only `request_id` from its input and acts on
/// nothing but this answer.
///
/// Empty for an unknown, finished or timed-out run, for a run of another
/// shortcut, and the second time it is asked. The shortcut then stops. It never
/// opens the app and never starts anything. Main app target only, so it runs in
/// the process that holds the pending run.
struct GetShortcutRequestIntent: AppIntent {
    static let title: LocalizedStringResource = "Get Request from Allternit"
    static let description = IntentDescription(
        "Gets what Allternit asked this shortcut to do. Works once per run, and only for a run Allternit started.")
    static let openAppWhenRun: Bool = false

    @Parameter(title: "Request", description: "The request_id from the shortcut's input.")
    var requestId: String?

    @Parameter(title: "Shortcut", description: "This shortcut's own name.")
    var shortcut: String?

    init() {}

    @MainActor
    func perform() async throws -> some IntentResult & ReturnsValue<String> {
        .result(value: ShortcutBridge.shared.takeInput(requestId: requestId, shortcut: shortcut))
    }
}
