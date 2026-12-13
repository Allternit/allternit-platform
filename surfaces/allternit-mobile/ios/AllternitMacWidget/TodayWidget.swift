import SwiftUI
import WidgetKit

// "Allternit Today": the Mac widget (native-mac PLAN step 16). Shows the
// rest of today's events and open reminders from the snapshot the host
// writes. Read-only: no buttons, no approvals (§7). A click opens Allternit
// Desktop through its allternit:// link.

@main
struct AllternitMacWidgetBundle: WidgetBundle {
    var body: some Widget { TodayWidget() }
}

struct TodayWidget: Widget {
    var body: some WidgetConfiguration {
        StaticConfiguration(kind: TodaySnapshot.kind, provider: TodayProvider()) { entry in
            TodayWidgetView(entry: entry)
                .containerBackground(.background, for: .widget)
                .widgetURL(URL(string: "allternit://"))
        }
        .configurationDisplayName("Allternit Today")
        .description("The rest of today's events and your open reminders on this Mac.")
        .supportedFamilies([.systemSmall, .systemMedium])
    }
}

struct TodayEntry: TimelineEntry {
    let date: Date
    let snapshot: TodaySnapshot
    var isSample = false

    /// Events not over yet at `date`, all-day first.
    var upcoming: [TodaySnapshot.Event] {
        snapshot.events.filter { $0.allDay || $0.end > date }
    }
}

struct TodayProvider: TimelineProvider {
    func placeholder(in context: Context) -> TodayEntry { Self.sample }

    func getSnapshot(in context: Context, completion: @escaping (TodayEntry) -> Void) {
        let snap = TodaySnapshot.load()
        completion(context.isPreview && snap == nil ? Self.sample : TodayEntry(date: Date(), snapshot: snap ?? .empty))
    }

    func getTimeline(in context: Context, completion: @escaping (Timeline<TodayEntry>) -> Void) {
        let now = Date()
        let snap = TodaySnapshot.load() ?? .empty
        // One entry now and one as each timed event ends, so the list moves
        // on without the host; the host also reloads when data changes.
        let ends = snap.events.filter { !$0.allDay && $0.end > now }.map(\.end).sorted().prefix(12)
        let entries = [TodayEntry(date: now, snapshot: snap)] + ends.map { TodayEntry(date: $0, snapshot: snap) }
        let midnight = Calendar.current.startOfDay(for: now.addingTimeInterval(86_400))
        completion(Timeline(entries: entries, policy: .after(min(now.addingTimeInterval(30 * 60), midnight))))
    }

    static var sample: TodayEntry {
        let now = Date()
        return TodayEntry(date: now, snapshot: TodaySnapshot(
            updatedAt: now, calendar: .ok,
            events: [.init(title: "Team sync", start: now.addingTimeInterval(1800), end: now.addingTimeInterval(3600), allDay: false),
                     .init(title: "Design review", start: now.addingTimeInterval(7200), end: now.addingTimeInterval(9000), allDay: false)],
            reminders: .ok,
            reminderItems: [.init(title: "Send the invoice", due: now.addingTimeInterval(3600))]), isSample: true)
    }
}

struct TodayWidgetView: View {
    let entry: TodayEntry
    @Environment(\.widgetFamily) private var family

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(entry.date, format: .dateTime.weekday(.wide).day())
                .font(.caption.weight(.semibold))
                .foregroundStyle(.secondary)
            if entry.snapshot.calendar != .ok && entry.snapshot.reminders != .ok {
                setupText
            } else if family == .systemSmall {
                smallBody
            } else {
                HStack(alignment: .top, spacing: 12) {
                    eventsColumn(limit: 3).frame(maxWidth: .infinity, alignment: .leading)
                    remindersColumn(limit: 3).frame(maxWidth: .infinity, alignment: .leading)
                }
            }
            Spacer(minLength: 0)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }

    private var setupText: some View {
        Text(entry.snapshot.calendar == .noAccess || entry.snapshot.reminders == .noAccess
             ? "Allternit needs macOS access. Open Allternit Desktop: Settings, Devices, This Mac."
             : "Turn on Calendar or Reminders in Allternit Desktop: Settings, Devices, This Mac.")
            .font(.callout)
            .foregroundStyle(.secondary)
    }

    @ViewBuilder private var smallBody: some View {
        if entry.snapshot.calendar == .ok {
            eventsColumn(limit: 2)
        } else {
            remindersColumn(limit: 3)
        }
    }

    @ViewBuilder private func eventsColumn(limit: Int) -> some View {
        let events = entry.upcoming
        VStack(alignment: .leading, spacing: 4) {
            Label("Events", systemImage: "calendar").font(.caption2).foregroundStyle(.secondary)
            switch entry.snapshot.calendar {
            case .off: Text("Calendar is off").font(.caption).foregroundStyle(.secondary)
            case .noAccess: Text("No Calendar access").font(.caption).foregroundStyle(.secondary)
            case .ok:
                if events.isEmpty {
                    Text("No more events today").font(.callout)
                } else {
                    ForEach(Array(events.prefix(limit).enumerated()), id: \.offset) { _, e in
                        VStack(alignment: .leading, spacing: 0) {
                            Text(e.title).font(.callout.weight(.medium)).lineLimit(1)
                            Text(e.allDay ? "All day" : e.start.formatted(date: .omitted, time: .shortened))
                                .font(.caption).foregroundStyle(.secondary)
                        }
                    }
                    if events.count > limit {
                        Text("\(events.count - limit) more").font(.caption2).foregroundStyle(.secondary)
                    }
                }
            }
        }
    }

    @ViewBuilder private func remindersColumn(limit: Int) -> some View {
        let items = entry.snapshot.reminderItems
        VStack(alignment: .leading, spacing: 4) {
            Label("Reminders", systemImage: "checklist").font(.caption2).foregroundStyle(.secondary)
            switch entry.snapshot.reminders {
            case .off: Text("Reminders is off").font(.caption).foregroundStyle(.secondary)
            case .noAccess: Text("No Reminders access").font(.caption).foregroundStyle(.secondary)
            case .ok:
                if items.isEmpty {
                    Text("Nothing open").font(.callout)
                } else {
                    ForEach(Array(items.prefix(limit).enumerated()), id: \.offset) { _, r in
                        Text(r.title).font(.callout).lineLimit(1)
                    }
                    if items.count > limit {
                        Text("\(items.count - limit) more").font(.caption2).foregroundStyle(.secondary)
                    }
                }
            }
        }
    }
}
