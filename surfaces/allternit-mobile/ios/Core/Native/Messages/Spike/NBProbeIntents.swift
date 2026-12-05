import AppIntents
import Foundation

/// Probes for Native Bridge P0 (T1-T10). They run only in Debug and TestFlight builds. Not in AllternitShortcuts
/// (slots full); they still show in Shortcuts under the Allternit app.

struct NBProbeImportIntent: AppIntent {
    static let title: LocalizedStringResource = "NB Probe Import"
    static let description = IntentDescription("Debug probe: saves whatever Shortcuts passes in (text and/or file) so its shape can be inspected.")
    static let openAppWhenRun: Bool = false

    @Parameter(title: "Text") var text: String?
    @Parameter(title: "File") var file: IntentFile?

    init() {}

    func perform() async throws -> some IntentResult & ReturnsValue<String> {
        guard NBProbeStore.isAvailable else { return .result(value: NBProbeStore.unavailableMessage) }
        var parts: [String] = []
        if let text {
            let t = NBProbeStore.write(kind: "text", header: ["received": ISO8601DateFormatter().string(from: Date())],
                                       body: Data(text.utf8))
            parts.append("text -> \(t.summary)")
        }
        if let file {
            let name = file.filename
            let f = NBProbeStore.write(kind: "file", header: [
                "received": ISO8601DateFormatter().string(from: Date()),
                "filename": name, "type": file.type?.identifier ?? "unknown"], body: file.data)
            parts.append("file -> \(f.summary)")
        }
        return .result(value: parts.isEmpty ? "nothing received" : parts.joined(separator: "; "))
    }
}

struct NBProbeGetPendingActionsIntent: AppIntent {
    static let title: LocalizedStringResource = "NB Probe Get Pending Actions"
    static let description = IntentDescription("Debug probe: returns one pending test send as JSON, to the recipient set on the NB Probe screen. Returns [] until a recipient is set.")
    static let openAppWhenRun: Bool = false

    init() {}

    func perform() async throws -> some IntentResult & ReturnsValue<String> {
        guard NBProbeStore.isAvailable else { return .result(value: NBProbeStore.unavailableMessage) }
        guard let recipient = NBProbeStore.testRecipient else { return .result(value: "[]") }
        let item: [String: String] = [
            "id": "nb-probe-1", "recipient": recipient,
            "body": NBProbeStore.testBody, "idempotency_key": "nb-probe-idem-0001",
        ]
        let data = (try? JSONSerialization.data(withJSONObject: [item], options: [.sortedKeys])) ?? Data("[]".utf8)
        return .result(value: String(decoding: data, as: UTF8.self))
    }
}

struct NBProbeCompleteActionIntent: AppIntent {
    static let title: LocalizedStringResource = "NB Probe Complete Action"
    static let description = IntentDescription("Debug probe: records the outcome (sent, failed or unknown) of a pending action.")
    static let openAppWhenRun: Bool = false

    @Parameter(title: "Action ID") var actionId: String
    @Parameter(title: "Outcome", description: "sent, failed or unknown") var outcome: String

    init() {}

    func perform() async throws -> some IntentResult & ReturnsValue<String> {
        guard NBProbeStore.isAvailable else { return .result(value: NBProbeStore.unavailableMessage) }
        let r = NBProbeStore.write(kind: "outcome", header: [
            "action_id": actionId, "outcome": outcome,
            "received": ISO8601DateFormatter().string(from: Date())], body: Data("\(actionId)=\(outcome)".utf8))
        return .result(value: r.summary)
    }
}
