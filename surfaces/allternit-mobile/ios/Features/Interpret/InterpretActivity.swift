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
        let id = activity.id
        let state = InterpretActivityAttributes.ContentState(
            phase: phase, startedAt: startedAt, headsetConnected: headsetConnected)
        Task { await Self.live(id)?.update(ActivityContent(state: state, staleDate: nil)) }
    }

    func end() {
        guard let activity else { return }
        let id = activity.id
        self.activity = nil
        let final = InterpretActivityAttributes.ContentState(
            phase: "ended", startedAt: startedAt, headsetConnected: false)
        Task {
            await Self.live(id)?.end(
                ActivityContent(state: final, staleDate: nil),
                dismissalPolicy: .after(.now.addingTimeInterval(10)))
        }
    }

    /// Activity isn't Sendable; carry its id across the asynchronous boundary.
    private nonisolated static func live(_ id: String) -> Activity<InterpretActivityAttributes>? {
        Activity<InterpretActivityAttributes>.activities.first { $0.id == id }
    }
}
