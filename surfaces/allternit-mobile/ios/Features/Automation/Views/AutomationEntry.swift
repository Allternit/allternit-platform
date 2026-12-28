import SwiftUI

/// One row of Automation Tasks, whatever it is stored as: a contract item, or
/// a heartbeat kept by the computer's own job store.
struct AutomationEntry: Identifiable, Equatable {
    /// `flow:…`, `routine:…`, `loop:…`, `goal:…` or `heartbeat:…`.
    let id: String
    let source: String
    let kind: String
    let name: String
    let start: FlowStart?
    var startWords: String
    var nextRun: Date? = nil
    var dueDay: Date? = nil
    var progress: Double? = nil
    var enabled: Bool
    var status: String
    var lastRunState: String? = nil
    var lastRunAt: Date? = nil
    var runsOn: String? = nil
    var brain: String? = nil
    var stepCount: Int = 1
    var steps: [FlowStep] = []
    var botIds: [String] = []
    /// Days on which a run finished.
    var doneDays: Set<Date> = []
    /// False for the account's copy, which has no word on runs.
    var knowsRuns = true
    /// The run to open from the row: the one in progress.
    var activeRun: FlowRun? = nil

    var refId: String { String(id.drop { $0 != ":" }.dropFirst()) }
    var isGoal: Bool { kind == "goal" }
    var isFlow: Bool { source == "flow" }
    var kindWord: String { isGoal ? "Goal" : (kind == "workflow" ? "Workflow" : "Task") }
    var canToggle: Bool { !isGoal }
    var needsYou: Bool { status == "needs_you" }
    var needsBrain: Bool { activeRun?.needsYou?.reason == "brain" }

    private static let ranWell: Set<String> = ["done", "completed", "succeeded", "success"]

    // MARK: Building

    init(item: FlowListItem, definition: FlowDefinition?, task: AutomationTaskItem?, runs: [FlowRun],
         ticks: [AutomationRunTick], enabled tapped: Bool?) {
        let on = tapped ?? item.enabled ?? true
        id = item.id
        source = item.source
        kind = item.kind
        name = AutomationScheduleLogic.displayName(item.name)
        start = item.start
        nextRun = libraryParseDate(item.nextRunAt)
        dueDay = item.dueDate.flatMap(AutomationWords.day)
        progress = item.progress
        enabled = on
        runsOn = item.runsOn
        brain = item.brain ?? definition?.brain
        stepCount = item.stepCount ?? 1
        steps = definition?.steps ?? []
        botIds = Self.bots(definition, task?.agentId)
        lastRunState = item.lastRun?.state
        lastRunAt = libraryParseDate(item.lastRun?.at)
        activeRun = runs.first { $0.state == "needs_you" } ?? runs.first { !$0.isFinal }
        // A run heard about since the list was read says more than the list.
        let listed = item.status ?? "on"
        if let state = activeRun?.state {
            status = state == "queued" ? "running" : state
        } else if let last = runs.first, last.id == item.lastRun?.id, ["running", "waiting", "needs_you"].contains(listed) {
            status = on ? "on" : "off"
            lastRunState = last.state
        } else {
            status = on ? (listed == "off" ? "on" : listed) : "off"
        }
        startWords = item.kind == "goal"
            ? (dueDay.map { "Goal, due \($0.formatted(.dateTime.month(.abbreviated).day()))" } ?? "Goal")
            : (item.summary?.isEmpty == false ? item.summary! : AutomationWords.start(item.start))
        doneDays = Self.doneDays(runs, ticks)
        if let state = lastRunState, Self.ranWell.contains(state), let at = lastRunAt {
            doneDays.insert(Calendar.current.startOfDay(for: at))
        }
    }

    /// The account's copy: no live status and no last run.
    init(definition: FlowDefinition, runs: [FlowRun], enabled tapped: Bool?) {
        let count = definition.steps.filter { $0.kind != "ask" }.count
        id = "flow:\(definition.id)"
        source = "flow"
        kind = count > 1 ? "workflow" : "task"
        name = definition.name
        start = definition.start
        startWords = AutomationWords.start(definition.start)
        enabled = tapped ?? definition.isEnabled
        status = enabled ? "on" : "off"
        runsOn = definition.runsOn
        brain = definition.brain
        stepCount = count
        steps = definition.steps
        botIds = Self.bots(definition, nil)
        knowsRuns = false
        doneDays = Self.doneDays(runs, [])
    }

    /// A row from today's routes: everything on an older computer, and
    /// heartbeats from the computer's job store on any.
    init(task: AutomationTaskItem, timezone: String?, ticks: [AutomationRunTick]) {
        let expression = task.schedule?.trimmingCharacters(in: .whitespaces) ?? ""
        let goal = task.type == .goal
        id = "\(task.type.rawValue):\(task.id)"
        source = task.type.rawValue
        kind = goal ? "goal" : "task"
        name = task.name
        let start: FlowStart? = goal ? nil : (expression.isEmpty ? FlowStart(kind: "ask") : FlowStart(
            kind: "time",
            schedule: .init(type: expression.contains(" ") ? "cron" : "interval", expression: expression, timezone: timezone)
        ))
        self.start = start
        dueDay = AutomationScheduleLogic.goalDay(task)
        startWords = goal
            ? (dueDay.map { "Goal, due \($0.formatted(.dateTime.month(.abbreviated).day()))" } ?? "Goal")
            : AutomationWords.start(start)
        nextRun = libraryParseDate(task.nextRun)
        progress = task.progress
        enabled = task.isActive
        status = task.status == "running" ? "running" : (goal && task.status == "completed" ? "done" : (task.isActive ? "on" : "off"))
        lastRunAt = libraryParseDate(task.lastRun)
        lastRunState = ticks.first?.status
        stepCount = goal ? 0 : 1
        botIds = [task.agentId].compactMap { $0 }.filter { !$0.isEmpty }
        doneDays = Self.doneDays([], ticks)
    }

    private static func bots(_ definition: FlowDefinition?, _ agentId: String?) -> [String] {
        var out: [String] = []
        for id in (definition?.steps.compactMap(\.botId) ?? []) + [agentId].compactMap({ $0 }) where !id.isEmpty && !out.contains(id) {
            out.append(id)
        }
        return out
    }

    private static func doneDays(_ runs: [FlowRun], _ ticks: [AutomationRunTick]) -> Set<Date> {
        let ends = runs.filter { $0.state == "done" }.map { $0.endedAt ?? $0.startedAt }
            + ticks.filter { ranWell.contains($0.status) }.map { $0.finishedAt ?? $0.startedAt }
        return Set(ends.compactMap { libraryParseDate($0) }.map { Calendar.current.startOfDay(for: $0) })
    }

    // MARK: Words

    /// The one status line. "Needs you" and the like are drawn as a tag.
    var statusWords: String {
        if isGoal { return status == "done" ? "Done" : "\(Int((progress ?? 0).rounded()))% done" }
        switch status {
        case "off": return "Off"
        case "running": return "Running"
        case "waiting": return "Waiting"
        case "needs_you": return needsBrain ? "Needs a brain" : "Needs you"
        default: break
        }
        guard knowsRuns else { return "On" }
        guard let lastRunAt else { return status == "done" ? "Done" : "Not run yet" }
        let failed = lastRunState == "failed" || lastRunState == "out_of_tries"
        return "\(failed ? "Failed" : "Ran") \(AutomationWords.dayWord(lastRunAt))"
    }

    /// "Next today at 9:00 AM", "Off", or the start for work with no set time.
    var nextWords: String {
        guard enabled else { return "Off" }
        guard let nextRun, nextRun > Date() else { return startWords }
        return "Next \(AutomationWords.when(nextRun))"
    }

    /// Minutes this phone's clock is ahead of the task's own zone.
    private var zoneShift: Int {
        guard let schedule = start?.schedule, schedule.type == "cron", let name = schedule.timezone,
              let zone = TimeZone(identifier: name) else { return 0 }
        return (TimeZone.current.secondsFromGMT() - zone.secondsFromGMT()) / 60
    }

    /// The calendar's rule in this phone's own time, or nil when it has no day of its own.
    var rule: AutomationRoutineRule? {
        guard let schedule = start?.schedule, start?.kind == "time", schedule.type != "once",
              let rule = AutomationScheduleLogic.taskRule(schedule.expression) else { return nil }
        return zoneShift == 0 ? rule : rule.shifted(by: zoneShift)
    }

    /// A rule from the calendar, as a cron in the task's own zone.
    func cron(for rule: AutomationRoutineRule) -> String {
        (zoneShift == 0 ? rule : rule.shifted(by: -zoneShift)).cron
    }

    /// A one-time start's moment.
    var onceAt: Date? {
        guard let schedule = start?.schedule, schedule.type == "once" else { return nil }
        return libraryParseDate(schedule.expression)
    }
}

extension AutomationRoutineRule {
    /// The same moments read in a zone `minutes` ahead.
    func shifted(by minutes: Int) -> AutomationRoutineRule {
        var next = self
        let raw = at + minutes
        let days = Int((Double(raw) / 1440).rounded(.down))
        next.at = raw - days * 1440
        if let until {
            // A window that would cross midnight keeps its length up to the day's end.
            next.until = min(next.at + (until - at), 1439)
        }
        if days != 0 {
            next.days = Array(Set(self.days.map { (($0 + days) % 7 + 7) % 7 })).sorted()
            if repeatKind == .weekdays { next.repeatKind = .weekly }
            if let dom { next.dom = dom.map { max(1, min(31, $0 + days)) } }
        }
        return next
    }
}

// MARK: - Words

enum AutomationWords {
    private static let allternit = [
        "call.ended": "A call with a bot ends", "bot.needs_you": "A bot needs you",
        "bot.message_received": "A message reaches a bot", "bot.run_completed": "A bot finishes a run",
        "task.failed": "A task fails", "computer.offline": "A computer goes offline",
        "spend.alert": "Cloud spend passes your alert", "reminder.due": "A reminder comes due",
    ]
    private static let iphone = [
        "alarm_stopped": "When my alarm stops", "arrived": "When I arrive", "left": "When I leave",
        "focus_on": "When a Focus turns on", "message_received": "When I get a text",
        "app_opened": "When I open an app", "nfc_tag": "When I tap an NFC tag",
        "carplay_connected": "When CarPlay connects", "charging": "When I plug in to charge",
    ]

    static func start(_ start: FlowStart?) -> String {
        guard let start else { return "" }
        switch (start.kind, start.source ?? "") {
        case ("ask", _): return "When you ask"
        case ("time", _): return start.schedule.map(time) ?? "On a schedule"
        case ("event", "allternit"): return allternit[start.event ?? ""] ?? "When something happens in Allternit"
        case ("event", "app"): return "When \(appName(start.connectorId)) has something new"
        case ("event", "github"):
            if let label = start.label, !label.isEmpty { return "When an issue is labelled \(label)" }
            return "When something happens in \(start.repo ?? "GitHub")"
        case ("event", "webhook"): return "A webhook arrives"
        case ("event", "iphone"):
            let words = iphone[start.event ?? ""] ?? "From your iPhone"
            return start.detail.map { "\(words) (\($0))" } ?? words
        default: return "Update Allternit to see this"
        }
    }

    /// "Weekdays at 9:00 AM", "Every 30 min", "Once, Jan 4 at 9:00 AM".
    static func time(_ schedule: FlowStart.Schedule) -> String {
        if schedule.type == "once" {
            guard let at = libraryParseDate(schedule.expression) else { return "Once" }
            return "Once, \(at.formatted(.dateTime.month(.abbreviated).day())) at \(at.formatted(date: .omitted, time: .shortened))"
        }
        guard let rule = AutomationScheduleLogic.taskRule(schedule.expression) else { return "On a schedule" }
        let at = AutomationRoutineRule.fmtTime(rule.at)
        switch rule.repeatKind {
        case .daily: return "Every day at \(at)"
        case .weekdays: return "Weekdays at \(at)"
        case .weekly:
            let names = ["Sundays", "Mondays", "Tuesdays", "Wednesdays", "Thursdays", "Fridays", "Saturdays"]
            let days = rule.days.count == 1 ? names[rule.days[0]] : rule.days.map { AutomationRoutineRule.dayShort[$0] }.joined(separator: ", ")
            return "\(days) at \(at)"
        case .monthly: return rule.label.replacingOccurrences(of: " · ", with: " at ")
        case .interval:
            let every = rule.every ?? 60
            let words = every % 60 == 0 ? (every == 60 ? "hour" : "\(every / 60) hours") : "\(every) min"
            guard schedule.type == "cron" else { return "Every \(words)" }
            return "Every \(words), \(hour(rule.at)) to \(hour(rule.until ?? rule.at))"
        }
    }

    /// "8 AM", as the web says a window's hours.
    private static func hour(_ minute: Int) -> String {
        let hour = minute / 60
        return "\(hour % 12 == 0 ? 12 : hour % 12) \(hour < 12 ? "AM" : "PM")"
    }

    /// A moment inside a sentence: "today at 9:00 AM", "Mon, Dec 4 at 9:00 AM".
    static func when(_ date: Date) -> String {
        AutomationScheduleLogic.when(date)
            .replacingOccurrences(of: "Today", with: "today")
            .replacingOccurrences(of: "Tomorrow", with: "tomorrow")
    }

    static func appName(_ id: String?) -> String {
        guard let id, !id.isEmpty else { return "an app" }
        if id == "github" { return "GitHub" }
        return id.split(whereSeparator: { $0 == "_" || $0 == "-" }).map(\.capitalized).joined(separator: " ")
    }

    /// A plain name for a `provider/model` id. No id means the computer's own default.
    static func brain(_ id: String?) -> String {
        guard let id, !id.isEmpty else { return "Default brain" }
        let parts = id.split(separator: "/").map(String.init)
        switch parts[0] {
        case "chatgpt", "codex", "codex-cli": return "ChatGPT plan"
        case "claude-cli", "claude", "claude-code", "claude-org": return "Claude plan"
        case let p where p.hasPrefix("copilot"): return "Copilot plan"
        case let p where p.hasPrefix("allternit"): return "Allternit Cloud"
        default: return parts.last ?? id
        }
    }

    /// "today", "yesterday", "Monday" or "Dec 4".
    static func dayWord(_ date: Date) -> String {
        let calendar = Calendar.current
        if calendar.isDateInToday(date) { return "today" }
        if calendar.isDateInYesterday(date) { return "yesterday" }
        if date > Date().addingTimeInterval(-6 * 86_400) { return date.formatted(.dateTime.weekday(.wide)) }
        return date.formatted(.dateTime.month(.abbreviated).day())
    }

    /// `YYYY-MM-DD` as a day in this phone's calendar, not UTC midnight.
    static func day(_ raw: String) -> Date? {
        let parts = raw.prefix(10).split(separator: "-").compactMap { Int($0) }
        guard parts.count == 3 else { return nil }
        return Calendar.current.date(from: DateComponents(year: parts[0], month: parts[1], day: parts[2]))
    }

    static func runState(_ state: String) -> String {
        switch state {
        case "queued": return "Starting"
        case "running": return "Running"
        case "waiting": return "Waiting"
        case "needs_you": return "Needs you"
        case "done": return "Done"
        case "failed": return "Failed"
        case "out_of_tries": return "Out of tries"
        case "stopped": return "Stopped"
        default: return "Update Allternit to see this"
        }
    }
}
