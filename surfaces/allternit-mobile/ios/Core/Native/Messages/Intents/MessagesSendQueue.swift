import Foundation

/// One approved text the phone holds, waiting for the send Shortcut.
/// Only ever handed out after the full review screen approved it (plan §7).
struct PendingSend: Sendable, Equatable {
    let id: String
    /// Exact recipient handle (phone number or Apple ID) the user approved.
    let recipient: String
    let body: String
    let idempotencyKey: String

    var json: [String: String] {
        ["id": id, "recipient": recipient, "body": body, "idempotency_key": idempotencyKey]
    }
}

enum SendOutcome: String, Sendable, CaseIterable {
    case sent, failed, cancelled
}

/// The seam between the Shortcut intents (this lane) and the send lane (I5),
/// which fills it. Intents never decide approval; they only read what the
/// send lane already approved and report what the Shortcut did.
protocol MessagesSendQueue: AnyObject {
    /// Approved, unexpired sends, oldest first. Each is handed out once.
    func pendingSends() async throws -> [PendingSend]
    /// Records what the Shortcut did for one job. `detail` is free text from
    /// the Shortcut and must never be logged.
    func complete(id: String, outcome: SendOutcome, detail: String?) async throws
}

/// Holds the queue the send lane installs at launch. Until then there is
/// nothing to send, so the intents answer with an empty list.
enum MessagesSendQueueRegistry {
    private static let lock = NSLock()
    nonisolated(unsafe) private static var queue: MessagesSendQueue?

    static var current: MessagesSendQueue? {
        lock.lock(); defer { lock.unlock() }
        return queue
    }

    static func install(_ newQueue: MessagesSendQueue?) {
        lock.lock(); defer { lock.unlock() }
        queue = newQueue
    }
}
