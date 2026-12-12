import ActivityKit
import Foundation

/// Lock Screen + Dynamic Island activity for a live Interpret session.
/// The stage calls `start` when the session goes live, `update` on phase or
/// headset changes, `end` when it stops. The Talk/Pause and Stop buttons post
/// `.interpretToggleTalk` / `.interpretStop` (see InterpretIntents.swift); set
/// `onToggleTalk` / `onStop` to act on them.
@MainActor
final class InterpretActivityManager {
    static let shared = InterpretActivityManager()

    var onToggleTalk: (() -> Void)?
    var onStop: (() -> Void)?

    private var activity: Activity<InterpretActivityAttributes>?
    private var startedAt = Date()
    private var observers: [NSObjectProtocol] = []

    private init() {
        let center = NotificationCenter.default
        observers.append(center.addObserver(forName: .interpretToggleTalk, object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.onToggleTalk?() }
        })
        observers.append(center.addObserver(forName: .interpretStop, object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.onStop?() }
        })
    }

    /// Phase is `listening|paused|speaking|ended`; language codes like "en", "so".
    func start(languageA: String, languageB: String, headsetConnected: Bool, phase: String = "listening") {
        guard ActivityAuthorizationInfo().areActivitiesEnabled else { return }
        if activity != nil { end() }
        startedAt = Date()
        let state = InterpretActivityAttributes.ContentState(
            phase: phase, startedAt: startedAt, headsetConnected: headsetConnected)
        let attributes = InterpretActivityAttributes(languageA: languageA, languageB: languageB)
        activity = try? Activity.request(
            attributes: attributes, content: ActivityContent(state: state, staleDate: nil))
    }

    func update(phase: String, headsetConnected: Bool) {
        guard let activity else { return }
        let state = InterpretActivityAttributes.ContentState(
            phase: phase, startedAt: startedAt, headsetConnected: headsetConnected)
        let id = activity.id
        Task { await Self.publish(id, state: state, ending: false) }
    }

    func end() {
        guard let activity else { return }
        self.activity = nil
        let final = InterpretActivityAttributes.ContentState(
            phase: "ended", startedAt: startedAt, headsetConnected: false)
        let id = activity.id
        Task { await Self.publish(id, state: final, ending: true) }
    }

    // Transfer only the identifier and immutable state across isolation domains.
    nonisolated private static func publish(_ id: String, state: InterpretActivityAttributes.ContentState, ending: Bool) async {
        guard let handle = Activity<InterpretActivityAttributes>.activities.first(where: { $0.id == id }) else { return }
        let content = ActivityContent(state: state, staleDate: nil)
        if ending {
            await handle.end(content, dismissalPolicy: .after(.now.addingTimeInterval(10)))
        } else {
            await handle.update(content)
        }
    }
}
