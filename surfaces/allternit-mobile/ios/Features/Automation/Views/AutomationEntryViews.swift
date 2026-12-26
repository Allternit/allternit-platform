import SwiftUI

// List rows, grid cards, the graph and the calendar page of Automation Tasks.

// MARK: - Marks

/// What stands for a task: an app's logo or a plain symbol. Never a bot's face.
enum AutomationMark: Equatable {
    case app(String)
    case symbol(String)

    /// How it starts, for rows, cards and the graph.
    static func start(of entry: AutomationEntry) -> AutomationMark {
        if entry.isGoal { return .symbol("target") }
        switch (entry.start?.kind ?? "", entry.start?.source ?? "") {
        case ("time", _): return .symbol("clock")
        case ("ask", _): return .symbol("hand.tap")
        case ("event", "github"): return .app("github")
        case ("event", "app"): return .app(entry.start?.connectorId ?? "")
        case ("event", "iphone"): return .symbol("iphone")
        case ("event", "webhook"): return .symbol("link")
        default: return .symbol("bolt")
        }
    }

    /// The app it works in, for its day on the calendar.
    static func day(of entry: AutomationEntry) -> AutomationMark {
        if entry.isGoal { return .symbol("target") }
        if let app = entry.steps.compactMap(\.connectorId).first(where: { !$0.isEmpty && $0 != "replay" }) { return .app(app) }
        if entry.start?.source == "github" { return .app("github") }
        return .symbol(entry.kind == "workflow" ? "arrow.triangle.branch" : "checkmark.circle")
    }

    static func step(_ step: FlowStep) -> AutomationMark {
        switch step.kind {
        case "app": return .app(step.connectorId ?? "")
        case "bot": return .symbol("cpu")
        case "code": return .symbol("chevron.left.forwardslash.chevron.right")
        case "command": return .symbol("terminal")
        case "if": return .symbol("arrow.triangle.branch")
        case "all": return .symbol("arrow.triangle.merge")
        case "wait": return .symbol("hourglass")
        case "ask": return .symbol("hand.raised")
        case "text": return .symbol("message")
        case "draft": return .symbol("square.and.pencil")
        case "call": return .symbol("phone")
        case "iphone": return .symbol("iphone")
        case "replay": return .symbol("arrow.clockwise")
        case "plan": return .symbol("list.bullet.indent")
        default: return .symbol("square.dashed")
        }
    }
}

struct AutomationMarkView: View {
    let mark: AutomationMark
    var size: CGFloat = 40
    /// Only the glyph, no tile.
    var bare = false
    /// The calendar's white tile with an edge, in place of the grey one.
    var raised = false

    var body: some View {
        let side = bare ? size : (size * 0.5).rounded()
        let shape = RoundedRectangle(cornerRadius: (size * 0.3).rounded(), style: .continuous)
        glyph
            .frame(width: side, height: side)
            .frame(width: size, height: size)
            .background {
                if raised {
                    shape.fill(Color("BgPanel"))
                        .shadow(color: .black.opacity(0.08), radius: 1.5, y: 1)
                        .overlay(shape.stroke(Color("BorderStrong"), lineWidth: 1))
                } else if !bare {
                    shape.fill(Color("FillNeutral"))
                }
            }
            .accessibilityHidden(true)
    }

    @ViewBuilder
    private var glyph: some View {
        switch mark {
        case .symbol(let name):
            symbol(name)
        case .app("github"):
            Image("LogoGitHub").renderingMode(.template).resizable().scaledToFit().foregroundColor(Color("TextPrimary"))
        case .app(let id):
            if let logo = AppLogoCatalog.image(id: id, name: AutomationWords.appName(id), url: nil) {
                Image(uiImage: logo).resizable().interpolation(.high).scaledToFit()
            } else {
                symbol("app.connected.to.app.below.fill")
            }
        }
    }

    private func symbol(_ name: String) -> some View {
        Image(systemName: name).resizable().scaledToFit().fontWeight(.medium)
            .padding(bare ? 0 : 1).foregroundColor(Color("TextPrimary"))
    }
}

// MARK: - Rows and cards

/// The amber "Needs you" tag. It only opens the run: nothing is approved from a list.
struct AutomationNeedsTag: View {
    let text: String

    /// The status amber is too pale for words on a light surface.
    static let ink = Color(uiColor: UIColor { $0.userInterfaceStyle == .dark
        ? UIColor(red: 0.98, green: 0.75, blue: 0.14, alpha: 1) : UIColor(red: 0.71, green: 0.33, blue: 0.04, alpha: 1) })

    var body: some View {
        Text(text)
            .font(.system(.footnote, weight: .semibold))
            .foregroundColor(Self.ink)
            .lineLimit(1)
            .fixedSize()
            .padding(.horizontal, 10)
            .padding(.vertical, 4)
            .background(Capsule().fill(Theme.statusWarning.opacity(0.14)))
    }
}

struct AutomationEntryRow: View {
    let entry: AutomationEntry
    let computer: String?
    var isBusy = false
    let onOpen: () -> Void
    let onToggle: (Bool) -> Void
    @Environment(\.dynamicTypeSize) private var typeSize

    var body: some View {
        let large = typeSize.isAccessibilitySize
        HStack(spacing: 12) {
            Button(action: onOpen) {
                HStack(spacing: 12) {
                    AutomationMarkView(mark: .start(of: entry))
                    VStack(alignment: .leading, spacing: 2) {
                        Text(entry.name)
                            .font(.system(.callout, weight: .semibold))
                            .foregroundColor(Color("TextPrimary"))
                            .lineLimit(large ? nil : 2)
                        Text(entry.startWords)
                            .font(.system(.footnote))
                            .foregroundColor(Color("TextSecondary"))
                            .lineLimit(large ? nil : 2)
                        // Two groups on one line when they fit, else one under the other, so no line ends on a dot.
                        ViewThatFits(in: .horizontal) {
                            Text(details).lineLimit(1).fixedSize()
                            VStack(alignment: .leading, spacing: 1) {
                                ForEach(detailGroups, id: \.self) { Text($0).lineLimit(large ? nil : 1) }
                            }
                        }
                        .font(.system(.caption))
                        .foregroundColor(Color("TextTertiary"))
                        if large, entry.needsYou { AutomationNeedsTag(text: entry.statusWords).padding(.top, 4) }
                    }
                    .multilineTextAlignment(.leading)
                    Spacer(minLength: 0)
                    if entry.needsYou, !large { AutomationNeedsTag(text: entry.statusWords) }
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityElement(children: .ignore)
            .accessibilityLabel("\(entry.name), \(entry.kindWord). \(entry.startWords). \(details)")
            .accessibilityHint("Opens it")
            .accessibilityAddTraits(.isButton)
            if entry.canToggle, !entry.needsYou {
                AutomationToggleSwitch(isOn: Binding(get: { entry.enabled }, set: { onToggle($0) }), label: "\(entry.name), on or off")
                    .disabled(isBusy)
            }
        }
        .padding(.vertical, 10)
    }

    private var details: String { detailGroups.joined(separator: " · ") }

    /// State and steps, then computer and brain.
    private var detailGroups: [String] {
        var state: [String] = [], place: [String] = []
        if !entry.needsYou { state.append(entry.statusWords) }
        if !entry.isGoal {
            state.append(entry.stepCount == 1 ? "1 step" : "\(entry.stepCount) steps")
            if let computer { place.append(computer) }
            // The task's own page names the default brain; a row names only a picked one.
            if entry.brain?.isEmpty == false { place.append(AutomationWords.brain(entry.brain)) }
        }
        return [state, place].filter { !$0.isEmpty }.map { $0.joined(separator: " · ") }
    }
}

struct AutomationEntryCard: View {
    let entry: AutomationEntry
    var isBusy = false
    let onOpen: () -> Void
    let onToggle: (Bool) -> Void

    /// The start, then what the steps use, up to three marks.
    private var marks: [AutomationMark] {
        var out = [AutomationMark.start(of: entry)]
        for step in entry.steps {
            let mark = AutomationMark.step(step)
            if !out.contains(mark), out.count < 3 { out.append(mark) }
        }
        return out
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Button(action: onOpen) {
                VStack(alignment: .leading, spacing: 10) {
                    HStack(spacing: 0) {
                        ForEach(Array(marks.enumerated()), id: \.offset) { index, mark in
                            if index > 0 { Rectangle().fill(Color("BorderStrong")).frame(width: 10, height: 1) }
                            AutomationMarkView(mark: mark, size: 34, raised: true)
                        }
                    }
                    .frame(maxWidth: .infinity, minHeight: 78)
                    .background(RoundedRectangle(cornerRadius: 10, style: .continuous).fill(Color("FillNeutral")))
                    VStack(alignment: .leading, spacing: 2) {
                        Text(entry.name)
                            .font(.system(.subheadline, weight: .semibold))
                            .foregroundColor(Color("TextPrimary"))
                            .lineLimit(2)
                        Text(entry.startWords)
                            .font(.system(.footnote))
                            .foregroundColor(Color("TextSecondary"))
                            .lineLimit(2)
                    }
                    .multilineTextAlignment(.leading)
                    .padding(.horizontal, 4)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityElement(children: .ignore)
            .accessibilityLabel("\(entry.name), \(entry.kindWord). \(entry.startWords). \(entry.statusWords)")
            .accessibilityAddTraits(.isButton)
            Spacer(minLength: 0)
            HStack(spacing: 6) {
                if entry.needsYou {
                    AutomationNeedsTag(text: entry.statusWords).frame(minHeight: 44)
                } else {
                    Text(entry.statusWords)
                        .font(.system(.caption))
                        .foregroundColor(Color("TextTertiary"))
                        .lineLimit(1)
                        .accessibilityHidden(true)
                }
                Spacer(minLength: 0)
                if entry.canToggle, !entry.needsYou {
                    AutomationToggleSwitch(isOn: Binding(get: { entry.enabled }, set: { onToggle($0) }), label: "\(entry.name), on or off")
                        .disabled(isBusy)
                }
            }
            .padding(.horizontal, 4)
            .frame(minHeight: 44)
        }
        .padding(8)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous).stroke(Color("BorderStrong"), lineWidth: 1))
    }
}

// MARK: - Graph

/// Who does what: each bot, then the tasks and workflows it works in.
struct AutomationEntryGraph: View {
    let entries: [AutomationEntry]
    let onOpen: (AutomationEntry) -> Void
    @ObservedObject private var bots = BotModeStore.shared

    private struct Runner: Identifiable {
        /// A bot id, or "" for work no bot does.
        let id: String
        var jobs: [AutomationEntry]
    }

    private var runners: [Runner] {
        var out: [Runner] = []
        for entry in entries where !entry.isGoal {
            // A bot this phone doesn't know still groups its own work.
            for id in entry.botIds.isEmpty ? [""] : entry.botIds {
                if let at = out.firstIndex(where: { $0.id == id }) {
                    out[at].jobs.append(entry)
                } else {
                    out.append(Runner(id: id, jobs: [entry]))
                }
            }
        }
        return out.filter { !$0.id.isEmpty } + out.filter(\.id.isEmpty)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 20) {
            ForEach(runners) { runner in
                VStack(alignment: .leading, spacing: 0) {
                    header(runner)
                    VStack(spacing: 10) {
                        ForEach(runner.jobs) { job($0) }
                    }
                    .padding(.top, 10)
                    .padding(.leading, 36)
                    .background(alignment: .leading) {
                        Rectangle().fill(Color(hex: "#10B981").opacity(0.5)).frame(width: 2).padding(.leading, 21)
                            .accessibilityHidden(true)
                    }
                }
            }
        }
    }

    private func header(_ runner: Runner) -> some View {
        let bot = runner.id.isEmpty ? nil : bots.bot(runner.id)
        return HStack(spacing: 12) {
            if let bot { BotAvatarView(bot: bot, size: 36) } else { AutomationMarkView(mark: .symbol(runner.id.isEmpty ? "gearshape" : "cpu"), size: 36) }
            VStack(alignment: .leading, spacing: 1) {
                Text(bot?.botDisplayName ?? (runner.id.isEmpty ? "No bot needed" : "A bot"))
                    .font(.system(.subheadline, weight: .semibold))
                    .foregroundColor(Color("TextPrimary"))
                Text(runner.jobs.count == 1 ? "1 job" : "\(runner.jobs.count) jobs")
                    .font(.system(.footnote))
                    .foregroundColor(Color("TextSecondary"))
            }
            Spacer(minLength: 0)
        }
        .padding(10)
        .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).stroke(Color("BorderStrong"), lineWidth: 1))
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isHeader)
    }

    private func job(_ entry: AutomationEntry) -> some View {
        Button { onOpen(entry) } label: {
            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 6) {
                    AutomationMarkView(mark: .start(of: entry), size: 13, bare: true)
                    Text("\(entry.kindWord) · \(entry.nextWords)").lineLimit(2)
                }
                .font(.system(.footnote))
                .foregroundColor(Color("TextSecondary"))
                Text(entry.name)
                    .font(.system(.subheadline, weight: .semibold))
                    .foregroundColor(Color("TextPrimary"))
            }
            .multilineTextAlignment(.leading)
            .padding(12)
            .frame(maxWidth: .infinity, alignment: .leading)
            .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).stroke(Color("BorderStrong"), lineWidth: 1))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .opacity(entry.enabled ? 1 : 0.6)
    }
}

// MARK: - Calendar

/// The desk calendar with the picked day's rows, Coming up, and what has no
/// day of its own.
struct AutomationEntriesCalendar<Row: View>: View {
    let entries: [AutomationEntry]
    let onNew: (Date, Int) -> Void
    let onMove: (AutomationEntry, AutomationRoutineRule) -> Void
    let onOpen: (AutomationEntry) -> Void
    @ViewBuilder let row: (AutomationEntry) -> Row

    @State private var picked = Calendar.current.startOfDay(for: Date())
    @AppStorage("allternit.automation.deskMode") private var modeRaw = AutomationDeskCalendar.Mode.month.rawValue

    private var mode: Binding<AutomationDeskCalendar.Mode> {
        Binding(get: { .init(rawValue: modeRaw) ?? .month }, set: { modeRaw = $0.rawValue })
    }

    private static func item(_ entry: AutomationEntry) -> SchedulerItem? {
        let anyDay = AutomationRoutineRule(repeatKind: .daily, at: 0, days: AutomationRoutineRule.allDays)
        func make(_ rule: AutomationRoutineRule, on: Date? = nil, allDay: Bool = false, locked: Bool = false) -> SchedulerItem {
            SchedulerItem(id: entry.id, title: entry.name, mark: .day(of: entry), kind: entry.kindWord, rule: rule,
                          on: on, allDay: allDay, locked: locked, doneDays: entry.doneDays)
        }
        if entry.isGoal { return entry.dueDay.map { make(anyDay, on: $0, allDay: true, locked: true) } }
        guard entry.enabled else { return nil }
        if let at = entry.onceAt {
            let time = Calendar.current.dateComponents([.hour, .minute], from: at)
            var rule = anyDay
            rule.at = (time.hour ?? 0) * 60 + (time.minute ?? 0)
            return make(rule, on: at, locked: true)
        }
        return entry.rule.map { make($0, locked: entry.start?.schedule?.type != "cron") }
    }

    private struct Coming: Identifiable {
        let entry: AutomationEntry
        let item: SchedulerItem
        let at: Date
        var id: String { entry.id }
    }

    /// Each one's next time in the next two weeks, soonest first.
    private func comingUp(_ items: [SchedulerItem]) -> [Coming] {
        let calendar = Calendar.current
        let now = Date()
        let today = calendar.startOfDay(for: now)
        var out: [Coming] = []
        for item in items {
            guard let entry = entries.first(where: { $0.id == item.id }) else { continue }
            for offset in 0..<14 {
                guard let day = calendar.date(byAdding: .day, value: offset, to: today), item.runs(on: day) else { continue }
                var minute = item.allDay ? 0 : item.rule.at
                if offset == 0, !item.allDay {
                    let past = calendar.component(.hour, from: now) * 60 + calendar.component(.minute, from: now)
                    if item.rule.repeatKind == .interval, let every = item.rule.every, minute <= past {
                        minute += ((past - minute) / every + 1) * every
                        if minute > item.rule.until ?? minute { continue }
                    }
                    if minute <= past { continue }
                }
                guard let at = calendar.date(byAdding: .minute, value: minute, to: day) else { continue }
                out.append(Coming(entry: entry, item: item, at: at))
                break
            }
        }
        return Array(out.sorted { $0.at < $1.at }.prefix(6))
    }

    var body: some View {
        let items = entries.compactMap(Self.item)
        let placed = Set(items.map(\.id))
        let coming = comingUp(items)
        let loose = entries.filter { !placed.contains($0.id) && $0.enabled }
        VStack(alignment: .leading, spacing: 0) {
            AutomationDeskCalendar(
                items: items, picked: $picked, mode: mode, onNew: onNew,
                onMove: { id, minute in
                    guard let entry = entries.first(where: { $0.id == id }), let rule = entry.rule else { return }
                    onMove(entry, rule.moved(to: minute))
                },
                onOpen: { id in entries.first { $0.id == id }.map(onOpen) }
            )
            if mode.wrappedValue == .month {
                dayList(items)
            } else {
                Text("Tap an empty time to add a task. Hold one and drag it to move it.")
                    .font(.system(.caption))
                    .foregroundColor(Color("TextTertiary"))
                    .padding(.top, 8)
            }
            heading("Coming up")
            if coming.isEmpty { note("Nothing in the next two weeks.") }
            ForEach(coming) { comingRow($0) }
            if !loose.isEmpty {
                heading("Not on the calendar")
                rows(loose)
            }
        }
    }

    @ViewBuilder
    private func dayList(_ items: [SchedulerItem]) -> some View {
        let ids = AutomationDeskCalendar.items(items, on: picked).map(\.id)
        let today = Calendar.current.isDateInToday(picked)
        heading(today ? "Today" : picked.formatted(.dateTime.weekday(.wide).month(.abbreviated).day()))
        if ids.isEmpty { note("Nothing set for this day.") }
        rows(ids.compactMap { id in entries.first { $0.id == id } })
    }

    private func rows(_ list: [AutomationEntry]) -> some View {
        VStack(spacing: 0) {
            ForEach(Array(list.enumerated()), id: \.element.id) { index, entry in
                if index > 0 { Divider().background(Color("BorderSubtle")) }
                row(entry)
            }
        }
    }

    private func heading(_ text: String) -> some View {
        Text(text)
            .font(.system(.footnote, weight: .medium))
            .foregroundColor(Color("TextSecondary"))
            .padding(.top, 20)
            .padding(.bottom, 2)
            .accessibilityAddTraits(.isHeader)
    }

    private func note(_ text: String) -> some View {
        Text(text).font(.system(.footnote)).foregroundColor(Color("TextTertiary")).padding(.vertical, 8)
    }

    private func comingRow(_ coming: Coming) -> some View {
        let when = coming.item.allDay ? "Due \(AutomationScheduleLogic.shortDay(coming.at))" : AutomationScheduleLogic.when(coming.at)
        return Button { onOpen(coming.entry) } label: {
            HStack(spacing: 12) {
                AutomationMarkView(mark: coming.item.mark, size: 32, raised: true)
                VStack(alignment: .leading, spacing: 1) {
                    Text(coming.entry.name)
                        .font(.system(.subheadline, weight: .medium))
                        .foregroundColor(Color("TextPrimary"))
                    Text("\(when) · \(coming.item.kind)")
                        .font(.system(.footnote))
                        .foregroundColor(Color("TextSecondary"))
                }
                .multilineTextAlignment(.leading)
                Spacer(minLength: 0)
            }
            .frame(minHeight: 50)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .combine)
    }
}
