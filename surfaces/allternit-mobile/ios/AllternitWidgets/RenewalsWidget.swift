import SwiftUI
import WidgetKit

/// The Renewals widget: when the Allternit plan renews or ends. The app writes the dates
/// (`RenewalsSnapshot`); the widget reads nothing from the network and never guesses: a date that
/// has passed asks for the app instead of a made-up next one.
struct RenewalsWidget: Widget {
    var body: some WidgetConfiguration {
        StaticConfiguration(kind: RenewalsSnapshot.widgetKind, provider: RenewalsProvider()) { entry in
            RenewalsWidgetView(entry: entry)
                .containerBackground(Color("BgPanel"), for: .widget)
                .widgetURL(URL(string: "allternit://settings/billing"))
        }
        .configurationDisplayName("Renewals")
        .description("When your Allternit plan renews or ends.")
        .supportedFamilies([.systemSmall, .systemMedium])
    }
}

struct RenewalsEntry: TimelineEntry {
    let date: Date
    let signedIn: Bool
    let snapshot: RenewalsSnapshot?
}

struct RenewalsProvider: TimelineProvider {
    /// The gallery and the redacted placeholder: words only, no date or plan that could be read as the person's.
    func placeholder(in context: Context) -> RenewalsEntry { RenewalsEntry(date: Date(), signedIn: true, snapshot: nil) }

    func getSnapshot(in context: Context, completion: @escaping (RenewalsEntry) -> Void) { completion(entry(Date())) }

    func getTimeline(in context: Context, completion: @escaping (Timeline<RenewalsEntry>) -> Void) {
        // The words change once by themselves: at midnight after the date. The app reloads the widget when the plan changes.
        let now = Date()
        let calendar = Calendar.current
        let passed = (AppGroupStore.renewals?.items ?? []).compactMap(\.on)
            .compactMap { calendar.date(byAdding: .day, value: 1, to: calendar.startOfDay(for: $0)) }
            .filter { $0 > now }.sorted()
        completion(Timeline(entries: ([now] + passed).map(entry), policy: .never))
    }

    private func entry(_ date: Date) -> RenewalsEntry {
        // Sign-out removes the plan, so a stored plan means someone is signed in.
        let plan = AppGroupStore.renewals
        return RenewalsEntry(date: date, signedIn: plan != nil || AppGroupStore.signedIn || SharedAccess.readToken() != nil, snapshot: plan)
    }
}

/// The words for one plan on a given day (the same as the Android widget).
struct RenewalWords: Equatable {
    /// "Plus plan", or "Free plan".
    let title: String
    /// "Renews", "Ends", "Free trial until", "Paid until", or a whole sentence when there is no date to show.
    let detail: String
    /// "Jan 17"; nil when there is no date, or it has passed.
    var day: String?
    /// The payment needs the person.
    var warns = false

    init(_ item: RenewalsSnapshot.Item, now: Date, calendar: Calendar = .current) {
        title = "\(item.name) plan"
        switch item.state {
        case .free: detail = "Nothing to renew."; return
        case .pastDue: detail = "Payment past due."; warns = true; return
        case .unpaid: detail = "Payment failed. Your plan is paused."; warns = true; return
        case .renews, .ends, .trial, .paid: break
        }
        guard let on = item.on else { detail = "Active"; return }
        // The stored day has passed and no newer answer came in: never guess the next one.
        guard calendar.startOfDay(for: on) >= calendar.startOfDay(for: now) else { detail = "Open Allternit to update the date."; return }
        detail = switch item.state {
        case .ends: "Ends"
        case .trial: "Free trial until"
        case .renews: "Renews"
        default: "Paid until"
        }
        let sameYear = calendar.component(.year, from: on) == calendar.component(.year, from: now)
        day = on.formatted(sameYear ? .dateTime.month(.abbreviated).day() : .dateTime.month(.abbreviated).day().year())
    }
}

struct RenewalsWidgetView: View {
    let entry: RenewalsEntry
    @Environment(\.widgetFamily) private var family

    private static let amber = Color(red: 0.89, green: 0.67, blue: 0.27)

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Label("Renewals", systemImage: "calendar")
                .font(.system(size: 12, weight: .medium)).foregroundStyle(Color("TextSecondary"))
            Spacer(minLength: 8)
            if !entry.signedIn {
                message("Sign in to Allternit", "Your plan shows here.")
            } else if let items = entry.snapshot?.items, let first = items.first {
                if family == .systemSmall { small(first) } else { rows(items) }
            } else {
                message("Your plan", "Not loaded yet. Tap to open Billing.")
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }

    private func message(_ title: String, _ detail: String) -> some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(title).font(.system(size: 17, weight: .semibold)).foregroundStyle(Color("TextPrimary"))
            Text(detail).font(.system(size: 13)).foregroundStyle(Color("TextSecondary"))
        }
        .accessibilityElement(children: .combine)
    }

    private func small(_ item: RenewalsSnapshot.Item) -> some View {
        let words = RenewalWords(item, now: entry.date)
        return VStack(alignment: .leading, spacing: 3) {
            Text(words.title).font(.system(size: words.day == nil ? 17 : 15, weight: .semibold)).foregroundStyle(Color("TextPrimary")).lineLimit(1)
            detail(words)
            if let day = words.day {
                Text(day).font(.system(size: 26, weight: .bold)).foregroundStyle(Color("TextPrimary"))
                    .lineLimit(1).minimumScaleFactor(0.6)
            }
        }
        .privacySensitive()
        .accessibilityElement(children: .combine)
    }

    private func rows(_ items: [RenewalsSnapshot.Item]) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            ForEach(items.prefix(3)) { item in
                let words = RenewalWords(item, now: entry.date)
                HStack(alignment: .center, spacing: 12) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(words.title).font(.system(size: 17, weight: .semibold)).foregroundStyle(Color("TextPrimary")).lineLimit(1)
                        detail(words)
                    }
                    Spacer(minLength: 0)
                    if let day = words.day {
                        Text(day).font(.system(size: items.count == 1 ? 26 : 17, weight: .bold)).foregroundStyle(Color("TextPrimary"))
                            .lineLimit(1).minimumScaleFactor(0.6)
                    }
                }
                .accessibilityElement(children: .combine)
            }
        }
        .privacySensitive()
    }

    private func detail(_ words: RenewalWords) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 5) {
            if words.warns { Image(systemName: "exclamationmark.circle.fill").font(.system(size: 11)).foregroundStyle(Self.amber).accessibilityHidden(true) }
            Text(words.detail).font(.system(size: 13)).foregroundStyle(Color("TextSecondary"))
                .fixedSize(horizontal: false, vertical: true)
        }
    }
}
