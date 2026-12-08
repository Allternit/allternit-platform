import SwiftUI

/// Additive to the overview's List/Grid/Deck layout; switching never changes filters.
enum SessionDateMode: String, CaseIterable, Identifiable {
    case list = "List", week = "Week", month = "Month", year = "Year"
    var id: String { rawValue }
}

struct SessionDateModeControl: View {
    @Binding var mode: SessionDateMode

    private var next: SessionDateMode {
        let options = SessionDateMode.allCases
        let index = options.firstIndex(of: mode) ?? 0
        return options[(index + 1) % options.count]
    }

    private var icon: String {
        switch next {
        case .list: return "list.bullet"
        case .week: return "rectangle.split.1x2"
        case .month: return "calendar"
        case .year: return "square.grid.2x2"
        }
    }

    var body: some View {
        HStack {
            Spacer(minLength: 0)
            Button {
                Haptics.light()
                mode = next
            } label: {
                Image(systemName: icon)
                    .font(.system(size: 15, weight: .regular))
                    .foregroundColor(Color("TextSecondary"))
                    .frame(width: 44, height: 44)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Show as \(next.rawValue.lowercased())")
            .accessibilityValue(mode.rawValue)
            .accessibilityIdentifier("sessionDateMode")
        }
    }
}

/// Dates are actual last-activity instants, grouped by local Gregorian days.
/// Missing timestamps deliberately never use the store's “now” fallback.
struct SessionDateBrowser: View {
    let sessions: [AgentSession]
    @Binding var mode: SessionDateMode
    let onOpen: (AgentSession) -> Void
    var loading: Bool = false
    var error: String? = nil
    @State private var anchor = Date()
    @State private var selectedDay: Date?
    @Environment(\.dynamicTypeSize) private var typeSize
    @Environment(\.timeZone) private var timeZone

    private var calendar: Calendar {
        var value = Calendar(identifier: .gregorian)
        value.timeZone = timeZone
        value.firstWeekday = 2
        value.minimumDaysInFirstWeek = 4
        return value
    }

    private struct Activity {
        var days: [Date: [AgentSession]] = [:]
        var unavailable: [AgentSession] = []
    }

    private var activity: Activity {
        let fractional = ISO8601DateFormatter()
        fractional.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        let plain = ISO8601DateFormatter()
        var result = Activity()
        let dated = sessions.map { session in
            (session, fractional.date(from: session.updatedAt) ?? plain.date(from: session.updatedAt))
        }.sorted { ($0.1 ?? .distantPast) > ($1.1 ?? .distantPast) }
        for (session, date) in dated {
            if let date {
                result.days[calendar.startOfDay(for: date), default: []].append(session)
            } else {
                result.unavailable.append(session)
            }
        }
        return result
    }

    private var component: Calendar.Component {
        switch mode {
        case .week: return .weekOfYear
        case .year: return .year
        default: return .month
        }
    }

    var body: some View {
        let data = activity
        VStack(alignment: .leading, spacing: 12) {
            Text("Loaded sessions by last activity")
                .font(.caption)
                .foregroundColor(Color("TextSecondary"))
            if loading { ProgressView("Loading sessions…") }
            if let error { Text(error).font(.caption).foregroundColor(Color("TextSecondary")) }
            navigation
            Text("Darker days have more loaded sessions.")
                .font(.caption)
                .foregroundColor(Color("TextSecondary"))
            switch mode {
            case .year: year(data)
            case .month: month(anchor, data: data)
            case .week: week(data)
            case .list: EmptyView()
            }
            if selectedDay != nil {
                Button("Show whole \(mode.rawValue.lowercased())") { selectedDay = nil }
                    .frame(minHeight: 44)
            }
            if mode != .year, let interval = calendar.dateInterval(of: component, for: anchor) {
                let days = data.days.keys.filter { day in
                    day >= interval.start && day < interval.end && (selectedDay == nil || selectedDay == day)
                }.sorted(by: >)
                if days.isEmpty {
                    Text("No loaded sessions for \(selectedDay == nil ? "this period" : "this day").")
                        .font(.subheadline)
                        .foregroundColor(Color("TextSecondary"))
                        .padding(.vertical, 16)
                }
                ForEach(days, id: \.self) { day in
                    sessionGroup(dateLabel(day, template: "EEEE MMMM d yyyy"), sessions: data.days[day] ?? [])
                }
            }
            if !data.unavailable.isEmpty {
                sessionGroup("Date unavailable", sessions: data.unavailable)
            }
        }
        .foregroundColor(Color("TextPrimary"))
        .onChange(of: mode) { _, _ in selectedDay = nil }
        .onChange(of: timeZone) { _, _ in selectedDay = nil }
    }

    private var navigation: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(periodTitle).font(.headline).accessibilityAddTraits(.isHeader)
            HStack {
                Button { move(-1) } label: {
                    Image(systemName: "chevron.left").frame(minWidth: 44, minHeight: 44)
                }
                .accessibilityLabel("Previous \(mode.rawValue.lowercased())")
                Spacer()
                Button("Today") { anchor = Date(); selectedDay = nil }
                    .frame(minWidth: 60, minHeight: 44)
                Spacer()
                Button { move(1) } label: {
                    Image(systemName: "chevron.right").frame(minWidth: 44, minHeight: 44)
                }
                .accessibilityLabel("Next \(mode.rawValue.lowercased())")
            }
            .buttonStyle(.plain)
        }
    }

    private var periodTitle: String {
        switch mode {
        case .year: return dateLabel(anchor, template: "yyyy")
        case .week:
            guard let start = calendar.dateInterval(of: .weekOfYear, for: anchor)?.start,
                  let end = calendar.date(byAdding: .day, value: 6, to: start) else { return "Week" }
            return "\(dateLabel(start, template: "MMM d yyyy")) – \(dateLabel(end, template: "MMM d yyyy"))"
        default: return dateLabel(anchor, template: "MMMM yyyy")
        }
    }

    private func move(_ amount: Int) {
        // Normalize first, so Jan 31 → February → March keeps whole-month navigation.
        guard let start = calendar.dateInterval(of: component, for: anchor)?.start,
              let next = calendar.date(byAdding: component, value: amount, to: start) else { return }
        anchor = next
        selectedDay = nil
    }

    private func choose(_ day: Date) {
        selectedDay = selectedDay == day ? nil : day
    }

    private func week(_ data: Activity) -> some View {
        let start = calendar.dateInterval(of: .weekOfYear, for: anchor)?.start ?? calendar.startOfDay(for: anchor)
        return ScrollView(.horizontal) {
            HStack(spacing: 2) {
                ForEach(0..<7, id: \.self) { offset in
                    if let day = calendar.date(byAdding: .day, value: offset, to: start) {
                        Button { choose(day) } label: {
                            VStack(spacing: 4) {
                                Text(dateLabel(day, template: "EEE"))
                                Text("\(calendar.component(.day, from: day))").font(.headline)
                                Text("\(data.days[day]?.count ?? 0)")
                            }
                            .font(.caption)
                            .frame(minWidth: 44, minHeight: 76)
                            .background(dayColor(day, data: data), in: RoundedRectangle(cornerRadius: 8))
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel(dayLabel(day, data: data))
                        .accessibilityAddTraits(selectedDay == day ? .isSelected : [])
                    }
                }
            }
        }
    }

    /// nil cells are leading/trailing padding, never fictitious dates.
    private func cells(_ date: Date) -> [Date?] {
        guard let start = calendar.dateInterval(of: .month, for: date)?.start,
              let range = calendar.range(of: .day, in: .month, for: start) else { return [] }
        let leading = (calendar.component(.weekday, from: start) + 5) % 7
        var result: [Date?] = Array(repeating: nil, count: leading)
        result += range.map { calendar.date(byAdding: .day, value: $0 - 1, to: start) }
        result += Array(repeating: nil, count: (7 - result.count % 7) % 7)
        return result
    }

    private func month(_ date: Date, data: Activity) -> some View {
        ScrollView(.horizontal) {
            LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 0), count: 7), spacing: 2) {
                ForEach(0..<7, id: \.self) { index in
                    Text(calendar.veryShortStandaloneWeekdaySymbols[(index + 1) % 7])
                        .font(.caption).foregroundColor(Color("TextSecondary"))
                        .accessibilityHidden(true)
                }
                ForEach(Array(cells(date).enumerated()), id: \.offset) { _, day in
                    if let day {
                        Button { choose(day) } label: {
                            VStack(spacing: 2) {
                                Text("\(calendar.component(.day, from: day))")
                                Text("\(data.days[day]?.count ?? 0)").font(.caption2)
                            }
                            .frame(maxWidth: .infinity, minHeight: 48)
                            .background(dayColor(day, data: data), in: RoundedRectangle(cornerRadius: 6))
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel(dayLabel(day, data: data))
                        .accessibilityAddTraits(selectedDay == day ? .isSelected : [])
                    } else {
                        Color.clear.frame(height: 48).accessibilityHidden(true)
                    }
                }
            }
            .containerRelativeFrame(.horizontal)
            .frame(minWidth: 308)
        }
    }

    private func year(_ data: Activity) -> some View {
        let start = calendar.dateInterval(of: .year, for: anchor)?.start ?? anchor
        return LazyVGrid(columns: [GridItem(.adaptive(minimum: typeSize.isAccessibilitySize ? 280 : 140), spacing: 12)], spacing: 12) {
            ForEach(0..<12, id: \.self) { index in
                if let date = calendar.date(byAdding: .month, value: index, to: start) {
                    Button {
                        anchor = date
                        selectedDay = nil
                        mode = .month
                    } label: {
                        VStack(alignment: .leading, spacing: 6) {
                            Text(dateLabel(date, template: "MMMM")).font(.subheadline)
                            LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 2), count: 7), spacing: 2) {
                                ForEach(Array(cells(date).enumerated()), id: \.offset) { _, day in
                                    RoundedRectangle(cornerRadius: 2)
                                        .fill(day.map { (data.days[$0]?.isEmpty ?? true) ? Color("BorderSubtle") : dayColor($0, data: data) } ?? .clear)
                                        .frame(height: 8)
                                }
                            }
                            .accessibilityHidden(true)
                            Text("\(monthCount(date, data: data)) sessions").font(.caption)
                                .foregroundColor(Color("TextSecondary"))
                        }
                        .padding(8)
                        .frame(maxWidth: .infinity, minHeight: 100, alignment: .topLeading)
                        .background(Color("BgPanel"), in: RoundedRectangle(cornerRadius: 8))
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("\(dateLabel(date, template: "MMMM yyyy")), \(monthCount(date, data: data)) loaded sessions. Open month")
                }
            }
        }
    }

    private func monthCount(_ date: Date, data: Activity) -> Int {
        cells(date).compactMap { $0 }.reduce(0) { $0 + (data.days[$1]?.count ?? 0) }
    }

    private func dayColor(_ day: Date, data: Activity) -> Color {
        if selectedDay == day { return Color("AccentPrimary").opacity(0.35) }
        let count = data.days[day]?.count ?? 0
        return count == 0 ? Color("BgPanel") : Color("AccentPrimary").opacity(min(0.75, 0.15 + Double(count) * 0.1))
    }

    private func dateLabel(_ date: Date, template: String) -> String {
        let formatter = DateFormatter()
        formatter.locale = .autoupdatingCurrent
        formatter.calendar = calendar
        formatter.timeZone = timeZone
        formatter.setLocalizedDateFormatFromTemplate(template)
        return formatter.string(from: date)
    }

    private func dayLabel(_ day: Date, data: Activity) -> String {
        "\(dateLabel(day, template: "EEEE MMMM d yyyy")), \(data.days[day]?.count ?? 0) loaded sessions\(calendar.isDateInToday(day) ? ", today" : "")"
    }

    private func sessionGroup(_ title: String, sessions: [AgentSession]) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(title).font(.subheadline.weight(.semibold)).accessibilityAddTraits(.isHeader)
            ForEach(sessions) { session in
                Button { onOpen(session) } label: {
                    HStack(spacing: 12) {
                        Image(systemName: ShellSearchView.icon(for: session))
                            .foregroundColor(Color("TextSecondary"))
                        Text(session.displayTitle).multilineTextAlignment(.leading)
                        Spacer(minLength: 0)
                        Image(systemName: "chevron.right").foregroundColor(Color("TextSecondary"))
                    }
                    .font(.subheadline)
                    .padding(12)
                    .frame(maxWidth: .infinity, minHeight: 48, alignment: .leading)
                    .background(Color("BgPanel"), in: RoundedRectangle(cornerRadius: 8))
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
        }
    }
}
