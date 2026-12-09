import AppIntents
import Foundation

/// Production App Intents for Messages on your iPhone (Native Bridge I3).
/// They are run by Shortcuts: the import Shortcut ("Allternit Messages Import")
/// and the send Shortcut ("Allternit Send Texts"). They are not in
/// AllternitShortcuts (its 10 slots are full); they still show under the
/// Allternit app in Shortcuts.
///
/// Rules: nothing opens the app, every intent returns a receipt string, and
/// no message text, handle or file name is logged or put in a receipt.

private func receipt(for error: Error) -> String {
    if let e = error as? MessageStoreError { return "failed: \(e)" }
    return "failed: \(type(of: error))"
}

struct ImportMessagesIntent: AppIntent {
    static let title: LocalizedStringResource = "Import Messages to Allternit"
    static let description = IntentDescription("Saves the messages Find Messages found into Allternit, sealed on this device.")
    static let openAppWhenRun: Bool = false

    @Parameter(title: "Text") var text: String?
    @Parameter(title: "File") var file: IntentFile?

    init() {}

    func perform() async throws -> some IntentResult & ReturnsValue<String> {
        do {
            let r = try MessageImporter(store: .shared).importPayload(text: text, file: file?.data, mode: .manual)
            return .result(value: r.summary)
        } catch {
            return .result(value: receipt(for: error))
        }
    }
}

struct GetSyncCursorIntent: AppIntent {
    static let title: LocalizedStringResource = "Get Message Sync Start"
    static let description = IntentDescription("Returns the date Find Messages should start from (ISO 8601), or \"none\" for a first import.")
    static let openAppWhenRun: Bool = false

    init() {}

    func perform() async throws -> some IntentResult & ReturnsValue<String> {
        do {
            let start = try MessageImporter(store: .shared).windowStart()
            return .result(value: start.map { MessageTime.iso($0) } ?? "none")
        } catch {
            return .result(value: receipt(for: error))
        }
    }
}

struct GetPendingSendsIntent: AppIntent {
    static let title: LocalizedStringResource = "Get Texts to Send"
    static let description = IntentDescription("Returns the texts you approved in Allternit as a list, ready for Send Message. Returns [] when there are none.")
    static let openAppWhenRun: Bool = false

    init() {}

    func perform() async throws -> some IntentResult & ReturnsValue<String> {
        guard let queue = MessagesSendQueueRegistry.current else { return .result(value: "[]") }
        do {
            let items = try await queue.pendingSends().map(\.json)
            let data = try JSONSerialization.data(withJSONObject: items, options: [.sortedKeys])
            return .result(value: String(decoding: data, as: UTF8.self))
        } catch {
            return .result(value: "[]")
        }
    }
}

enum SendOutcomeOption: String, AppEnum {
    case sent, failed, cancelled

    static let typeDisplayRepresentation = TypeDisplayRepresentation(name: "Send Result")
    static let caseDisplayRepresentations: [SendOutcomeOption: DisplayRepresentation] = [
        .sent: "Sent", .failed: "Failed", .cancelled: "Cancelled",
    ]
}

struct CompleteSendIntent: AppIntent {
    static let title: LocalizedStringResource = "Mark Text Sent"
    static let description = IntentDescription("Tells Allternit what happened to a text: sent, failed or cancelled.")
    static let openAppWhenRun: Bool = false

    @Parameter(title: "Text ID") var textId: String
    @Parameter(title: "Result", default: .sent) var outcome: SendOutcomeOption
    @Parameter(title: "Detail") var detail: String?

    init() {}

    func perform() async throws -> some IntentResult & ReturnsValue<String> {
        guard let queue = MessagesSendQueueRegistry.current else { return .result(value: "failed: no send queue") }
        guard let mapped = SendOutcome(rawValue: outcome.rawValue) else { return .result(value: "failed: bad result") }
        do {
            try await queue.complete(id: textId, outcome: mapped, detail: detail)
            return .result(value: "recorded \(mapped.rawValue)")
        } catch {
            return .result(value: receipt(for: error))
        }
    }
}

struct ImportAttachmentIntent: AppIntent {
    static let title: LocalizedStringResource = "Import Message Attachments to Allternit"
    static let description = IntentDescription("Saves a file of message attachment details (JSON) into Allternit.")
    static let openAppWhenRun: Bool = false

    @Parameter(title: "File") var file: IntentFile

    init() {}

    func perform() async throws -> some IntentResult & ReturnsValue<String> {
        do {
            let r = try MessageImporter(store: .shared).importPayload(text: nil, file: file.data, mode: .manual)
            return .result(value: r.summary)
        } catch {
            return .result(value: receipt(for: error))
        }
    }
}

struct SyncContactsIntent: AppIntent {
    static let title: LocalizedStringResource = "Sync Contacts to Allternit"
    static let description = IntentDescription("Tells Allternit which phone numbers and emails are in your contacts, so chats can show \"in your contacts\". Only scrambled copies are kept.")
    static let openAppWhenRun: Bool = false

    @Parameter(title: "Text") var text: String?
    @Parameter(title: "File") var file: IntentFile?

    init() {}

    func perform() async throws -> some IntentResult & ReturnsValue<String> {
        var handles: [String] = []
        if let text { handles += MessageContactHandles.parseHandles(Data(text.utf8)) }
        if let data = file?.data { handles += MessageContactHandles.parseHandles(data) }
        do {
            let n = try MessageContactHandles.shared.replace(with: handles)
            return .result(value: "contacts \(n)")
        } catch {
            return .result(value: receipt(for: error))
        }
    }
}
