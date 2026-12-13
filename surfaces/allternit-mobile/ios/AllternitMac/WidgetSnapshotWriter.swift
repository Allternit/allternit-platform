import EventKit
import Foundation
import WidgetKit

extension TodaySnapshot.State: Error {}

/// Writes `widget-today.json` for the "Allternit Today" widget (native-mac
/// PLAN step 16). Reads go through the same registry as the bots (caller
/// `local:widget`), so a switch that is off or a macOS refusal leaves that
/// half empty. Refreshes at start, every 15 minutes, on calendar or
/// reminder changes, and right after a switch changes.
@MainActor
final class WidgetSnapshotWriter {
    private weak var host: Host?
    private var timer: Timer?
    private var pending: Task<Void, Never>?
    /// Kept alive only to receive `EKEventStoreChanged`.
    private let changeStore = EKEventStore()
    private var lastWritten: TodaySnapshot?

    init(host: Host) {
        self.host = host
    }

    func start() {
        NotificationCenter.default.addObserver(forName: .EKEventStoreChanged, object: changeStore, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.refreshSoon() }
        }
        timer = Timer.scheduledTimer(withTimeInterval: 15 * 60, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.refreshSoon() }
        }
        refreshSoon()
    }

    /// Coalesces bursts (a sync can post many change notifications).
    func refreshSoon() {
        pending?.cancel()
        pending = Task { [weak self] in
            try? await Task.sleep(nanoseconds: 500_000_000)
            guard !Task.isCancelled else { return }
            await self?.refresh()
        }
    }

    func refresh() async {
        guard let host else { return }
        let now = Date()
        let iso = ISO8601DateFormatter()
        let endOfDay = Calendar.current.startOfDay(for: now.addingTimeInterval(86_400))

        var snap = TodaySnapshot(updatedAt: now, calendar: .off, events: [], reminders: .off, reminderItems: [])

        switch await read(host, "device.calendar.list",
                          ["from": iso.string(from: Calendar.current.startOfDay(for: now)),
                           "to": iso.string(from: endOfDay), "limit": 50]) {
        case .success(let result):
            snap.calendar = .ok
            snap.events = (result["events"] as? [[String: Any]] ?? []).compactMap { row in
                guard let start = (row["start"] as? String).flatMap(MacIntentWording.parse),
                      let end = (row["end"] as? String).flatMap(MacIntentWording.parse) else { return nil }
                return .init(title: row["title"] as? String ?? "", start: start, end: end,
                             allDay: row["allDay"] as? Bool ?? false)
            }
        case .failure(let state):
            snap.calendar = state
        }

        switch await read(host, "device.reminders.list", ["completed": false, "limit": 200]) {
        case .success(let result):
            snap.reminders = .ok
            snap.reminderItems = (result["reminders"] as? [[String: Any]] ?? []).map { row in
                .init(title: row["title"] as? String ?? "", due: (row["due"] as? String).flatMap(MacIntentWording.parse))
            }
            .sorted { ($0.due ?? .distantFuture) < ($1.due ?? .distantFuture) }
            .prefix(20).map { $0 }
        case .failure(let state):
            snap.reminders = state
        }

        write(snap)
    }

    private func read(_ host: Host, _ method: String, _ params: [String: Any]) async -> Result<[String: Any], TodaySnapshot.State> {
        var p = params
        p["principal"] = "local:widget"
        do {
            return .success(try await host.registry.handle(method: method, params: p) as? [String: Any] ?? [:])
        } catch let e as AppPhoneRPCError where e.code == "device_access_off" {
            return .failure(.off)
        } catch {
            return .failure(.noAccess)
        }
    }

    private func write(_ snap: TodaySnapshot) {
        // Skip the write and the reload when only the time changed.
        var same = snap
        same.updatedAt = lastWritten?.updatedAt ?? snap.updatedAt
        if let lastWritten, lastWritten == same { return }
        guard let url = TodaySnapshot.fileURL(in: MacAppGroup.containerURL()),
              let data = try? TodaySnapshot.coder.encoder.encode(snap) else { return }
        do {
            try data.write(to: url, options: .atomic)
            try? FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: url.path)
            lastWritten = snap
            WidgetCenter.shared.reloadTimelines(ofKind: TodaySnapshot.kind)
        } catch {
            NSLog("[native-host] widget snapshot write failed: %@", String(describing: error))
        }
    }
}
