import Foundation
import SwiftUI

/// Product activity (CONTRACT: admin-console-split §1-§4). Names and ids only.
///
/// - Signed-in users only, and only while `share_usage` is on (read from
///   `GET /api/v1/me/usage-prefs`, cached 1 h, default on).
/// - Props are the fixed keys of the §3 catalog; values are short lowercase
///   ids, enums, integers or booleans. Never free text.
/// - Batches of up to 50 events, flushed every 30 s, when the app goes to
///   the background and on sign-out. Three tries, then the batch is dropped.
/// - Never blocks the UI: `ProductActivity.track` returns at once.
enum ProductActivity {
    /// Queue one event. Safe to call from any thread.
    static func track(_ event: String, _ props: [String: any Sendable] = [:]) {
        let at = Date()
        Task { await ActivityClient.shared.enqueue(event: event, props: props, at: at) }
    }

    /// `StagedAttachment.mediaType` to the catalog's `kind` enum.
    static func attachmentKind(_ mediaType: String) -> String {
        let t = mediaType.lowercased()
        if t.hasPrefix("image/") { return "image" }
        if t.hasPrefix("audio/") { return "audio" }
        if t.hasPrefix("video/") { return "video" }
        if t.contains("pdf") { return "pdf" }
        if t.contains("sheet") || t.contains("excel") || t.contains("csv") { return "sheet" }
        if t.contains("word") || t.contains("document") || t.hasPrefix("text/") { return "doc" }
        return "other"
    }

    static func flush() {
        Task { await ActivityClient.shared.flush() }
    }

    /// Sign-out: flush what was queued, then clear.
    static func signedOut() {
        Task { await ActivityClient.shared.flushThenClear() }
    }
}

/// The three Privacy toggles' source of truth (`/api/v1/me/usage-prefs`).
@MainActor
final class UsagePrefsStore: ObservableObject {
    static let shared = UsagePrefsStore()

    @Published private(set) var shareUsage = true
    @Published private(set) var tipsEmail = true
    @Published private(set) var newsletter = false
    @Published private(set) var loadedAt: Date?

    private struct Prefs: Codable {
        var share_usage: Bool?
        var tips_email: Bool?
        var newsletter: Bool?
    }

    var isFresh: Bool {
        guard let loadedAt else { return false }
        return Date().timeIntervalSince(loadedAt) < 3600
    }

    /// Reads the prefs when the cache is older than 1 h (or `force`).
    func refresh(force: Bool = false) async {
        guard force || !isFresh else { return }
        guard let prefs: Prefs = try? await APIClient.shared.get(path: "me/usage-prefs") else { return }
        apply(prefs)
    }

    private func apply(_ prefs: Prefs) {
        if let v = prefs.share_usage { shareUsage = v }
        if let v = prefs.tips_email { tipsEmail = v }
        if let v = prefs.newsletter { newsletter = v }
        loadedAt = Date()
    }

    enum Key: String { case shareUsage = "share_usage", tipsEmail = "tips_email", newsletter }

    func value(_ key: Key) -> Bool {
        switch key {
        case .shareUsage: return shareUsage
        case .tipsEmail: return tipsEmail
        case .newsletter: return newsletter
        }
    }

    private func set(_ key: Key, local value: Bool) {
        switch key {
        case .shareUsage: shareUsage = value
        case .tipsEmail: tipsEmail = value
        case .newsletter: newsletter = value
        }
    }

    /// Optimistic: flips now, reverts when the save fails. Returns false on failure.
    @discardableResult
    func update(_ key: Key, to value: Bool) async -> Bool {
        let previous = self.value(key)
        set(key, local: value)
        do {
            try await APIClient.shared.put(path: "me/usage-prefs", body: [key.rawValue: value])
            loadedAt = Date()
            return true
        } catch {
            set(key, local: previous)
            return false
        }
    }
}

actor ActivityClient {
    static let shared = ActivityClient()

    private struct Event: Encodable {
        let event: String
        let at: String
        let props: [String: PropValue]
    }

    private enum PropValue: Encodable {
        case string(String), int(Int), bool(Bool)
        func encode(to encoder: Encoder) throws {
            var c = encoder.singleValueContainer()
            switch self {
            case .string(let v): try c.encode(v)
            case .int(let v): try c.encode(v)
            case .bool(let v): try c.encode(v)
            }
        }
    }

    private struct Batch: Encodable {
        let surface = "ios"
        let app_version: String
        let events: [Event]
    }

    /// Catalog allow-list (§3). Anything else is dropped before it is queued.
    private static let catalog: [String: Set<String>] = [
        "signed_in": [], "app.opened": [],
        "onboarding.step": ["step"], "onboarding.skipped": ["step"],
        "chat.sent": ["model_id", "count"], "model.switched": ["model_id"],
        "attachment.added": ["kind"], "bot.created": ["template_id"],
        "bot.run": ["template_id", "count"], "routine.created": ["template_id"],
        "approval.answered": ["decision"], "code.session_started": ["harness"],
        "computer.started": ["kind"], "aci.task_run": ["count"],
        "artifact.created": ["kind"], "connector.connected": ["connector_id"],
        "connector.failed": ["connector_id", "error_code"], "voice.session": ["count"],
        "phone.linked": [], "meeting.joined": [], "plan.viewed": ["plan_id"],
        "checkout.started": ["plan_id"], "limit.reached": ["limit_id"],
        "error.shown": ["error_code"], "deeplink.opened": ["link", "target_id"],
    ]

    private static let maxBatch = 50
    private static let maxQueue = 500
    private var queue: [Event] = []
    private var timer: Task<Void, Never>?
    private var lastOpened: Date?
    private let iso = ISO8601DateFormatter()
    private let appVersion = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "0"

    /// Lowercase, `[a-z0-9._:-]`, 64 chars. nil when nothing usable is left.
    static func clean(_ raw: String) -> String? {
        let allowed = Set("abcdefghijklmnopqrstuvwxyz0123456789._:-")
        let s = String(raw.lowercased().filter { allowed.contains($0) }.prefix(64))
        return s.isEmpty ? nil : s
    }

    private func eligible() async -> Bool {
        let signedIn = await MainActor.run { AuthManager.shared.isSignedIn }
        guard signedIn else { return false }
        await UsagePrefsStore.shared.refresh()
        return await MainActor.run { UsagePrefsStore.shared.shareUsage }
    }

    func enqueue(event: String, props: [String: any Sendable], at: Date) async {
        guard let allowed = Self.catalog[event] else { return }
        // app.opened: once per 30 minutes (§3).
        if event == "app.opened" {
            if let last = lastOpened, at.timeIntervalSince(last) < 1800 { return }
            lastOpened = at
        }
        guard await eligible() else { return }
        var clean: [String: PropValue] = [:]
        for (key, value) in props where allowed.contains(key) {
            switch value {
            case let v as Bool: clean[key] = .bool(v)
            case let v as Int: clean[key] = .int(v)
            case let v as String: if let s = Self.clean(v) { clean[key] = .string(s) }
            default: break
            }
        }
        if queue.count >= Self.maxQueue { queue.removeFirst(queue.count - Self.maxQueue + 1) }
        queue.append(Event(event: event, at: iso.string(from: at), props: clean))
        startTimer()
        if queue.count >= Self.maxBatch { await flush() }
    }

    private func startTimer() {
        guard timer == nil else { return }
        timer = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 30_000_000_000)
                await self?.flush()
            }
        }
    }

    func flushThenClear() async {
        await flush()
        queue.removeAll()
    }

    func flush() async {
        while !queue.isEmpty {
            let batch = Array(queue.prefix(Self.maxBatch))
            queue.removeFirst(batch.count)
            guard await send(batch) else { return }
        }
    }

    /// Three tries, then the batch is dropped (the queue moves on).
    private func send(_ events: [Event]) async -> Bool {
        let body = Batch(app_version: appVersion, events: events)
        for attempt in 0..<3 {
            do {
                try await APIClient.shared.post(path: "activity", body: body)
                return true
            } catch {
                if attempt < 2 { try? await Task.sleep(nanoseconds: 2_000_000_000) }
            }
        }
        return true
    }
}
