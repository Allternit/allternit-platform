import SwiftUI

/// One entry on the calendar.
struct SchedulerItem: Identifiable, Equatable {
    let id: String
    let title: String
    /// The app or kind it stands for, drawn on its day and in lists.
    let mark: AutomationMark
    /// "Task", "Workflow" or "Goal".
    let kind: String
    let rule: AutomationRoutineRule
    /// A one-day item: a goal's due date (all day) or a one-time start (at `rule.at`).
    var on: Date? = nil
    var allDay = false
    /// Can't be dragged to a new time.
    var locked = false
    /// Days on which its run finished.
    var doneDays: Set<Date> = []

    func runs(on day: Date) -> Bool {
        if let on { return Calendar.current.isDate(on, inSameDayAs: day) }
        return rule.runs(on: day)
    }

    /// Repeats about daily: a dot on month days, not a tile on every one.
    var isDaily: Bool {
        on == nil && rule.repeatKind != .monthly && (rule.repeatKind == .interval || rule.days.count >= 5)
    }

    /// "9:00a", "every 5 min", or "" for all-day items.
    var timeLabel: String {
        if allDay { return "" }
        if rule.repeatKind == .interval { return "every \(AutomationRoutineRule.everyLabel(rule.every ?? 60))" }
        return AutomationRoutineRule.fmtClock(rule.at)
    }
}

/// The desk calendar (allternit-ai src/components/desk-calendar at phone
/// width): binding rings over a page with two more behind it, Day, Week and
/// Month through one button, a flip when the month changes. Month shows each
/// day's app on the day, a check once its run finished, today in a solid
/// circle and a dot for daily work. Day and Week keep the hour grid: tap an
/// empty time to add, tap an item to open it, hold and drag to move it
/// (15-minute steps).
struct AutomationDeskCalendar: View {
    enum Mode: String, CaseIterable {
        case day, week, month

        var next: Mode {
            let all = Self.allCases
            return all[((all.firstIndex(of: self) ?? 0) + 1) % all.count]
        }

        /// The view it shows now, as the web's mode button draws it.
        var icon: String {
            switch self {
            case .day: return "calendar.day.timeline.left"
            case .week: return "calendar"
            case .month: return "square.grid.3x3"
            }
        }
    }

    let items: [SchedulerItem]
    /// The day whose list shows under the month.
    @Binding var picked: Date
    @Binding var mode: Mode
    let onNew: (Date, Int) -> Void
    let onMove: (String, Int) -> Void
    let onOpen: (String) -> Void

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.colorScheme) private var scheme
    @State private var anchor = Calendar.current.startOfDay(for: Date())
    /// The page's tilt about its rings, in degrees.
    @State private var tilt = 0.0
    @State private var turning = false

    private static let ink = Color("TextPrimary")
    private static let h0 = 6
    private static let h1 = 22

    private var px: CGFloat { mode == .day ? 44 : 40 }
    private var calendar: Calendar { Calendar.current }
    private var today: Date { calendar.startOfDay(for: Date()) }

    private func addDays(_ day: Date, _ n: Int) -> Date {
        calendar.date(byAdding: .day, value: n, to: day) ?? day
    }

    /// Weeks start on Monday.
    private func startOfWeek(_ day: Date) -> Date {
        let weekday = calendar.component(.weekday, from: day) - 1
        return addDays(calendar.startOfDay(for: day), -((weekday + 6) % 7))
    }

    private var days: [Date] {
        switch mode {
        case .day: return [anchor]
        case .week:
            let start = startOfWeek(anchor)
            return (0..<7).map { addDays(start, $0) }
        case .month:
            let c = calendar.dateComponents([.year, .month], from: anchor)
            let first = calendar.date(from: c) ?? anchor
            let last = calendar.date(byAdding: DateComponents(month: 1, day: -1), to: first) ?? first
            let from = startOfWeek(first)
            let to = addDays(startOfWeek(last), 7)
            let count = calendar.dateComponents([.day], from: from, to: to).day ?? 35
            return (0..<count).map { addDays(from, $0) }
        }
    }

    /// The page's name, its year in a lighter ink.
    private var title: (String, String) {
        let year = anchor.formatted(.dateTime.year())
        switch mode {
        case .day:
            return (anchor.formatted(.dateTime.weekday(.wide).month(.abbreviated).day()), "")
        case .month:
            return (anchor.formatted(.dateTime.month(.wide)), year)
        case .week:
            let list = days
            let f: (Date) -> String = { $0.formatted(.dateTime.month(.abbreviated).day()) }
            return ("\(f(list[0])) to \(f(list[6]))", "")
        }
    }

    private var timed: [SchedulerItem] { items.filter { !$0.allDay } }
    private var allDay: [SchedulerItem] { items.filter(\.allDay) }

    // MARK: - Turning pages

    private func step(_ direction: Int) {
        let next: Date
        switch mode {
        case .day: next = addDays(anchor, direction)
        case .week: next = addDays(anchor, 7 * direction)
        case .month:
            let first = calendar.date(from: calendar.dateComponents([.year, .month], from: anchor)) ?? anchor
            next = calendar.date(byAdding: .month, value: direction, to: first) ?? anchor
        }
        go(to: next)
    }

    /// Shows `day`, with the pick on it. In a month the pick only follows to today's own month.
    private func go(to day: Date) {
        Haptics.light()
        let change = {
            anchor = day
            picked = mode == .month && calendar.isDate(day, equalTo: today, toGranularity: .month) ? today : day
        }
        guard !calendar.isDate(day, equalTo: anchor, toGranularity: .month), !reduceMotion, !turning else { return change() }
        turning = true
        withAnimation(.timingCurve(0.4, 0, 1, 1, duration: 0.2)) {
            tilt = 80
        } completion: {
            change()
            tilt = 70
            withAnimation(.timingCurve(0.16, 1, 0.3, 1, duration: 0.3)) { tilt = 0 } completion: { turning = false }
        }
    }

    // MARK: - Body

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            header
            Group {
                if mode == .month { monthGrid } else { hourGrid.frame(height: 440) }
            }
        }
        .padding(.horizontal, 8)
        .padding(.top, 20)
        .padding(.bottom, 10)
        // Only the page turns; the rings hold still.
        .rotation3DEffect(.degrees(-tilt), axis: (1, 0, 0), anchor: .top, perspective: 0.5)
        .opacity(tilt == 0 ? 1 : max(0, 1 - tilt / 80))
        .background { page }
        .overlay(alignment: .top) { rings }
        .padding(.top, 10)
        .padding(.bottom, 8)
        .onAppear { anchor = picked }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Calendar")
    }

    /// The page, and the edges of the two behind it.
    private var page: some View {
        let shape = RoundedRectangle(cornerRadius: 18, style: .continuous)
        return ZStack {
            ForEach([6.0, 3.0, 0.0], id: \.self) { drop in
                shape.fill(Color("BgPanel"))
                    .overlay(shape.stroke(Color("BorderStrong"), lineWidth: 1))
                    .padding(.horizontal, drop)
                    .offset(y: drop)
            }
        }
        .accessibilityHidden(true)
    }

    private var rings: some View {
        let edge = scheme == .dark ? Color(white: 0.36) : Color(white: 0.55)
        let shine = scheme == .dark ? Color(white: 0.66) : Color(white: 0.90)
        return HStack(spacing: 0) {
            ForEach(0..<11, id: \.self) { index in
                if index > 0 { Spacer(minLength: 0) }
                Capsule()
                    .fill(LinearGradient(colors: [edge, shine, edge], startPoint: .leading, endPoint: .trailing))
                    .frame(width: 5, height: 20)
            }
        }
        .padding(.horizontal, 20)
        .offset(y: -10)
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }

    private var header: some View {
        HStack(spacing: 6) {
            (Text(title.0).foregroundColor(Color("TextPrimary"))
                + Text(title.1.isEmpty ? "" : " \(title.1)").foregroundColor(Color("TextTertiary")))
                .font(.system(.callout, weight: .semibold))
                .lineLimit(1)
                .minimumScaleFactor(0.7)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.leading, 6)
                .accessibilityAddTraits(.isHeader)
            if !calendar.isDate(anchor, equalTo: today, toGranularity: mode == .month ? .month : (mode == .week ? .weekOfYear : .day)) {
                Button { go(to: today) } label: {
                    Text("Today")
                        .font(.system(.footnote, weight: .medium))
                        .foregroundColor(Color("TextPrimary"))
                        .fixedSize()
                        .padding(.horizontal, 10)
                        .modifier(DeskButtonLook())
                }
                .buttonStyle(.plain)
            }
            headerButton("chevron.left", "Previous \(mode.rawValue)") { step(-1) }
            headerButton("chevron.right", "Next \(mode.rawValue)") { step(1) }
            headerButton(mode.icon, "Show by \(mode.next.rawValue)") {
                Haptics.light()
                anchor = picked
                withAnimation(reduceMotion ? nil : .easeOut(duration: 0.16)) { mode = mode.next }
            }
            .accessibilityValue(mode.rawValue.capitalized)
            .accessibilityIdentifier("deskMode")
        }
    }

    private func headerButton(_ icon: String, _ label: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: icon)
                .font(.system(size: 14, weight: .medium))
                .foregroundColor(Color("TextSecondary"))
                .frame(width: 34)
                .modifier(DeskButtonLook())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
    }

    // MARK: - Day / Week

    private var hourGrid: some View {
        let shownDays = days
        let shownAllDay = allDay
        let gridHeight = CGFloat(Self.h1 - Self.h0) * px
        return VStack(spacing: 0) {
            if mode == .week { weekHeader(shownDays) }
            if shownDays.contains(where: { day in shownAllDay.contains { $0.runs(on: day) } }) {
                allDayRow(shownDays, shownAllDay)
            }
            GeometryReader { geo in
                let columnWidth = max(1, (geo.size.width - 40) / CGFloat(shownDays.count))
                ScrollViewReader { proxy in
                    ScrollView(.vertical, showsIndicators: false) {
                        ZStack(alignment: .topLeading) {
                            // Scroll anchors: the grid opens at 7 AM.
                            VStack(spacing: 0) {
                                ForEach(Self.h0..<Self.h1, id: \.self) { hour in
                                    Color.clear.frame(height: px).id("hour-\(hour)")
                                }
                            }
                            HStack(spacing: 0) {
                                hourLabels(height: gridHeight)
                                ForEach(shownDays, id: \.self) { day in
                                    column(day, width: columnWidth, height: gridHeight, narrow: mode == .week)
                                }
                            }
                        }
                        .frame(height: gridHeight)
                    }
                    .onAppear {
                        DispatchQueue.main.async { proxy.scrollTo("hour-7", anchor: UnitPoint(x: 0, y: 0.04)) }
                    }
                    .onChange(of: mode) { _, _ in
                        DispatchQueue.main.async { proxy.scrollTo("hour-7", anchor: UnitPoint(x: 0, y: 0.04)) }
                    }
                }
            }
        }
        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
        .frame(maxHeight: .infinity)
    }

    private func weekHeader(_ list: [Date]) -> some View {
        HStack(spacing: 0) {
            Color.clear.frame(width: 40, height: 1)
            ForEach(list, id: \.self) { day in
                let isToday = calendar.isDate(day, inSameDayAs: today)
                let weekday = AutomationRoutineRule.dayShort[calendar.component(.weekday, from: day) - 1]
                Button {
                    Haptics.light()
                    picked = day
                    anchor = day
                    withAnimation(reduceMotion ? nil : .easeOut(duration: 0.16)) { mode = .day }
                } label: {
                    VStack(spacing: 2) {
                        Text(weekday.prefix(1)).foregroundColor(Color("TextSecondary"))
                        Text("\(calendar.component(.day, from: day))")
                            .fontWeight(isToday ? .semibold : .regular)
                            .monospacedDigit()
                            .foregroundColor(isToday ? Color("BgPrimary") : Color("TextPrimary"))
                            .frame(width: 24, height: 24)
                            .background { if isToday { Circle().fill(Color("TextPrimary")) } }
                    }
                        .font(.system(size: 12))
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, 4)
                        .contentShape(Rectangle().inset(by: -10))
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Open \(day.formatted(.dateTime.weekday(.wide).month(.wide).day()))")
            }
        }
        .overlay(alignment: .bottom) { Rectangle().fill(Color("BorderSubtle")).frame(height: 1) }
    }

    private func allDayRow(_ list: [Date], _ all: [SchedulerItem]) -> some View {
        HStack(spacing: 0) {
            Text("All day")
                .font(.system(size: 10))
                .foregroundColor(Color("TextTertiary"))
                .frame(width: 34, alignment: .trailing)
                .padding(.trailing, 6)
            ForEach(list, id: \.self) { day in
                VStack(alignment: .leading, spacing: 2) {
                    ForEach(all.filter { $0.runs(on: day) }) { item in
                        Button { onOpen(item.id) } label: {
                            HStack(spacing: 4) {
                                AutomationMarkView(mark: item.mark, size: 14, bare: true)
                                if mode == .day {
                                    Text(item.title).font(.system(size: 11, weight: .medium)).lineLimit(1)
                                }
                            }
                            .foregroundColor(Color("TextPrimary"))
                            .padding(.horizontal, 6)
                            .padding(.vertical, 2)
                            .frame(maxWidth: .infinity, alignment: mode == .day ? .leading : .center)
                            .schedulerTint(Self.ink, percent: 8, radius: 6)
                            .contentShape(Rectangle().inset(by: -10))
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel("\(item.title), all day. Show details.")
                    }
                }
                .padding(2)
                .frame(maxWidth: .infinity, alignment: .topLeading)
                .overlay(alignment: .leading) { Rectangle().fill(Color("BorderSubtle")).frame(width: 1) }
            }
        }
        .overlay(alignment: .bottom) { Rectangle().fill(Color("BorderSubtle")).frame(height: 1) }
    }

    private func hourLabels(height: CGFloat) -> some View {
        ZStack(alignment: .topLeading) {
            Color.clear
            ForEach(1..<(Self.h1 - Self.h0), id: \.self) { h in
                Text(AutomationRoutineRule.fmtShort((Self.h0 + h) * 60))
                    .font(.system(size: 10).monospacedDigit())
                    .foregroundColor(Color("TextTertiary"))
                    .frame(width: 34, alignment: .trailing)
                    .position(x: 17, y: CGFloat(h) * px)
            }
        }
        .frame(width: 40, height: height)
        .accessibilityHidden(true)
    }

    private func column(_ day: Date, width: CGFloat, height: CGFloat, narrow: Bool) -> some View {
        let list = timed.filter { $0.rule.runs(on: day) }
        let bands = list.filter { $0.rule.repeatKind == .interval }
        let singles = list.filter { $0.rule.repeatKind != .interval }.sorted { $0.rule.at < $1.rule.at }
        // Side-by-side lanes for items within 30 minutes of each other.
        var laneOf: [String: Int] = [:]
        var lanes: [[SchedulerItem]] = []
        for item in singles {
            var k = 0
            while k < lanes.count, lanes[k].contains(where: { abs($0.rule.at - item.rule.at) < 30 }) { k += 1 }
            if k == lanes.count { lanes.append([]) }
            lanes[k].append(item)
            laneOf[item.id] = k
        }
        let laneCount = max(1, lanes.count) + (!bands.isEmpty && !narrow ? 1 : 0)
        let isToday = calendar.isDate(day, inSameDayAs: today)
        let nowParts = calendar.dateComponents([.hour, .minute], from: Date())
        let nowMinute = (nowParts.hour ?? 0) * 60 + (nowParts.minute ?? 0)

        let lanesById = laneOf
        let rowCount = Self.h1 - Self.h0
        let rowHeight = px
        let border = Color("BorderSubtle")

        return ZStack(alignment: .topLeading) {
            // Empty time: the tap target under everything.
            Color.clear
                .contentShape(Rectangle())
                .onTapGesture(coordinateSpace: .local) { point in
                    let raw = (Double(point.y / px) * 60 / 30).rounded() * 30
                    let minute = Int(raw) + Self.h0 * 60
                    onNew(day, min(Self.h1 * 60 - 30, max(Self.h0 * 60, minute)))
                }
                .accessibilityElement()
                .accessibilityLabel(day.formatted(.dateTime.weekday(.wide).month(.wide).day()))
                .accessibilityHint("Adds a task at the time you tap")
                .accessibilityAddTraits(.isButton)

            Canvas { context, size in
                for h in 0..<rowCount {
                    let y = CGFloat(h) * rowHeight
                    context.fill(Path(CGRect(x: 0, y: y, width: size.width, height: 1)), with: .color(border.opacity(0.6)))
                }
                context.fill(Path(CGRect(x: 0, y: 0, width: 1, height: size.height)), with: .color(border))
            }
            .allowsHitTesting(false)
            .accessibilityHidden(true)

            ForEach(bands) { item in
                band(item, day: day, width: width, narrow: narrow, laneCount: laneCount)
            }
            ForEach(singles) { item in
                if item.rule.at >= Self.h0 * 60, item.rule.at < Self.h1 * 60 {
                    SchedulerChip(
                        item: item, px: px, narrow: narrow, lane: lanesById[item.id] ?? 0, laneCount: laneCount,
                        columnWidth: width, hour0: Self.h0, hour1: Self.h1, color: Self.ink,
                        avatar: AnyView(AutomationMarkView(mark: item.mark, size: 16, bare: true)),
                        onOpen: { onOpen(item.id) },
                        onMove: { onMove(item.id, $0) }
                    )
                }
            }
            if isToday, nowMinute > Self.h0 * 60, nowMinute < Self.h1 * 60 {
                nowLine(top: CGFloat(nowMinute - Self.h0 * 60) / 60 * px, width: width)
            }
        }
        .frame(width: width, height: height)
    }

    private func nowLine(top: CGFloat, width: CGFloat) -> some View {
        Rectangle()
            .fill(Color("TextPrimary"))
            .frame(width: width, height: 2)
            .overlay(alignment: .leading) {
                Circle().fill(Color("TextPrimary")).frame(width: 8, height: 8).offset(x: -4)
            }
            .offset(y: top)
            .zIndex(20)
            .allowsHitTesting(false)
            .accessibilityHidden(true)
    }

    private func band(_ item: SchedulerItem, day: Date, width: CGFloat, narrow: Bool, laneCount: Int) -> some View {
        let color = Self.ink
        let every = item.rule.every ?? 60
        let top = CGFloat(max(item.rule.at, Self.h0 * 60) - Self.h0 * 60) / 60 * px
        let bottom = CGFloat(min((item.rule.until ?? item.rule.at) + 30, Self.h1 * 60) - Self.h0 * 60) / 60 * px
        let height = max(px / 2, bottom - top)
        let bandWidth = narrow ? width * 0.34 - 2 : width / CGFloat(laneCount) - 4
        let words = "every \(AutomationRoutineRule.everyLabel(every))"
        return Button { onOpen(item.id) } label: {
            ZStack(alignment: .topLeading) {
                RoundedRectangle(cornerRadius: 8, style: .continuous).fill(Color("BgPanel"))
                RoundedRectangle(cornerRadius: 8, style: .continuous).fill(color.opacity(0.06))
                RoundedRectangle(cornerRadius: 8, style: .continuous)
                    .strokeBorder(color.opacity(0.35), style: StrokeStyle(lineWidth: 1, dash: [3, 3]))
                if !narrow {
                    HStack(alignment: .top, spacing: 4) {
                        AutomationMarkView(mark: item.mark, size: 14, bare: true)
                        VStack(alignment: .leading, spacing: 0) {
                            Text(item.title).lineLimit(2)
                            Text(words).opacity(0.75)
                        }
                    }
                    .font(.system(size: 11, weight: .medium))
                    .foregroundColor(color)
                    .padding(.horizontal, 6)
                    .padding(.top, 4)
                }
            }
            .frame(width: bandWidth, height: height)
            .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .offset(x: width - bandWidth - 2, y: top)
        .zIndex(10)
        .accessibilityLabel("\(item.title), \(words). Show details.")
    }

    // MARK: - Month

    private var monthGrid: some View {
        let columns = Array(repeating: GridItem(.flexible(minimum: 0), spacing: 0), count: 7)
        return LazyVGrid(columns: columns, spacing: 2) {
            ForEach(Array(["M", "T", "W", "T", "F", "S", "S"].enumerated()), id: \.offset) { _, letter in
                Text(letter)
                    .font(.system(size: 12))
                    .foregroundColor(Color("TextSecondary"))
                    .frame(height: 22)
                    .accessibilityHidden(true)
            }
            ForEach(days, id: \.self) { day in
                if calendar.isDate(day, equalTo: anchor, toGranularity: .month) {
                    monthCell(day)
                } else {
                    Color.clear.frame(height: 50).accessibilityHidden(true)
                }
            }
        }
    }

    private func monthCell(_ day: Date) -> some View {
        let list = Self.items(items, on: day)
        let marks = list.filter { !$0.isDaily }
        let isToday = calendar.isDate(day, inSameDayAs: today)
        let isPicked = calendar.isDate(day, inSameDayAs: picked)
        // Every tile's run finished on this day.
        let done = !marks.isEmpty && marks.allSatisfy { $0.doneDays.contains(calendar.startOfDay(for: day)) }
        let number = "\(calendar.component(.day, from: day))"
        return Button {
            Haptics.selection()
            picked = day
        } label: {
            ZStack {
                if isPicked, !isToday {
                    RoundedRectangle(cornerRadius: 14, style: .continuous).fill(Color("FillNeutral"))
                }
                if let mark = marks.first, !isToday {
                    AutomationMarkView(mark: mark.mark, size: 30, raised: true)
                        .overlay(alignment: .bottomTrailing) {
                            HStack(spacing: 1) {
                                if done { Image(systemName: "checkmark").font(.system(size: 8, weight: .bold)) }
                                Text(number).font(.system(size: 11).monospacedDigit())
                            }
                            .fixedSize()
                            .foregroundColor(Color("TextPrimary"))
                            .padding(.horizontal, 3)
                            .padding(.vertical, 1)
                            .background(RoundedRectangle(cornerRadius: 6, style: .continuous).fill(Color(isPicked ? "FillNeutral" : "BgPanel")))
                            .offset(x: 10, y: 5)
                        }
                } else {
                    Text(number)
                        .font(.system(size: 15, weight: isToday ? .bold : .regular).monospacedDigit())
                        .foregroundColor(isToday ? Color("BgPrimary") : Color("TextPrimary"))
                        .frame(width: 36, height: 36)
                        .background { if isToday { Circle().fill(Color("TextPrimary")) } }
                }
            }
            .frame(maxWidth: .infinity)
            .frame(height: 50)
            .overlay(alignment: .bottom) {
                if list.contains(where: \.isDaily) || (isToday && !marks.isEmpty) {
                    Circle().fill(Color("TextTertiary")).frame(width: 4, height: 4).padding(.bottom, 1)
                }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(Self.dayLabel(day, list, done: done, today: isToday))
        .accessibilityAddTraits(isPicked ? .isSelected : [])
    }

    /// A day's items: all-day first, then by time, then by name.
    static func items(_ items: [SchedulerItem], on day: Date) -> [SchedulerItem] {
        items.filter { $0.runs(on: day) }.sorted { a, b in
            if a.allDay != b.allDay { return a.allDay }
            if a.rule.at != b.rule.at { return a.rule.at < b.rule.at }
            return a.title.localizedCompare(b.title) == .orderedAscending
        }
    }

    private static func dayLabel(_ day: Date, _ list: [SchedulerItem], done: Bool, today: Bool) -> String {
        let date = day.formatted(.dateTime.weekday(.wide).month(.wide).day())
        let names = list.isEmpty ? "nothing set" : list.map(\.title).joined(separator: ", ")
        return "\(today ? "Today, " : "")\(date), \(names)\(done ? ", finished" : "")"
    }
}

/// The desk calendar's small buttons: 34 pt high in a 44 pt tap area.
private struct DeskButtonLook: ViewModifier {
    func body(content: Content) -> some View {
        content
            .frame(height: 34)
            .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).stroke(Color("BorderStrong"), lineWidth: 1))
            .contentShape(Rectangle().inset(by: -5))
    }
}

// MARK: - Chip

/// A timed block in Day / Week: name and time, draggable unless locked. A bare
/// drag scrolls the grid on a phone, so moving starts with a short press.
private struct SchedulerChip: View {
    let item: SchedulerItem
    let px: CGFloat
    let narrow: Bool
    let lane: Int
    let laneCount: Int
    let columnWidth: CGFloat
    let hour0: Int
    let hour1: Int
    let color: Color
    let avatar: AnyView
    let onOpen: () -> Void
    let onMove: (Int) -> Void

    private struct DragState: Equatable {
        var active = false
        var y: CGFloat = 0
    }

    @GestureState private var drag = DragState()

    private func snapped(_ y: CGFloat) -> Int {
        Int((Double(y / px) * 60 / 15).rounded()) * 15
    }

    private func move(by delta: Int) {
        guard delta != 0 else { return }
        onMove(max(hour0 * 60, min(hour1 * 60 - 15, item.rule.at + delta)))
    }

    private var dragGesture: some Gesture {
        LongPressGesture(minimumDuration: 0.25)
            .sequenced(before: DragGesture(minimumDistance: 0, coordinateSpace: .global))
            .updating($drag) { value, state, _ in
                if case .second(true, let moved) = value {
                    state.active = true
                    state.y = moved?.translation.height ?? 0
                }
            }
            .onEnded { value in
                guard case .second(true, let moved?) = value else { return }
                move(by: snapped(moved.translation.height))
            }
    }

    var body: some View {
        let height = max(22, px / 2 - 2)
        let width = narrow ? columnWidth - 4 : columnWidth / CGFloat(laneCount) - 6
        let x = narrow ? 2 : columnWidth * CGFloat(lane) / CGFloat(laneCount) + 3
        let top = CGFloat(item.rule.at - hour0 * 60) / 60 * px
        let time = AutomationRoutineRule.fmtClock(item.rule.at)
        let inset = max(0, (44 - height) / 2)

        HStack(spacing: 4) {
            avatar.clipShape(RoundedRectangle(cornerRadius: 4, style: .continuous))
            // A week's column holds the icon; its place on the grid is the time.
            if !narrow {
                Text(item.title)
                    .font(.system(size: 11, weight: .semibold))
                    .lineLimit(1)
                    .frame(maxWidth: .infinity, alignment: .leading)
                Text(time)
                    .font(.system(size: 10.5).monospacedDigit())
                    .opacity(0.75)
                    .fixedSize()
            }
        }
        .foregroundColor(color)
        .padding(.leading, 7)
        .padding(.trailing, 6)
        .frame(width: width, height: height)
        .schedulerTint(color, percent: 8, radius: 6)
        .overlay(alignment: .leading) { Rectangle().fill(color).frame(width: 3) }
        .clipShape(RoundedRectangle(cornerRadius: 6, style: .continuous))
        .contentShape(Rectangle().inset(by: -inset))
        .onTapGesture(perform: onOpen)
        .gesture(item.locked ? nil : dragGesture)
        .scaleEffect(drag.active ? 1.03 : 1)
        .shadow(color: .black.opacity(drag.active ? 0.35 : 0), radius: 12, y: 10)
        .offset(x: x, y: top + drag.y)
        .zIndex(drag.active ? 30 : 10)
        .animation(.easeOut(duration: 0.12), value: drag.active)
        .onChange(of: drag.active) { _, active in
            if active { Haptics.light() }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(item.title), \(AutomationRoutineRule.fmtTime(item.rule.at)). Show details\(item.locked ? "" : ", swipe up or down to move").")
        .accessibilityAddTraits(.isButton)
        .accessibilityAction { onOpen() }
        .accessibilityAdjustableAction { direction in
            guard !item.locked else { return }
            switch direction {
            case .increment: move(by: 15)
            case .decrement: move(by: -15)
            @unknown default: break
            }
        }
    }
}

// MARK: - Tint

extension View {
    /// `tintBg`: a soft tint of `color` over the card surface; readable in light and dark.
    func schedulerTint(_ color: Color, percent: Double, radius: CGFloat) -> some View {
        background(
            RoundedRectangle(cornerRadius: radius, style: .continuous)
                .fill(color.opacity(percent / 100))
                .background(RoundedRectangle(cornerRadius: radius, style: .continuous).fill(Color("BgPanel")))
        )
    }
}
