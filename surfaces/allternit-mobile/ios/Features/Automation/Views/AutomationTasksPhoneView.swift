import SwiftUI
import UIKit

/// Automation Tasks on the phone: ☰ and the capsule Search · Filter · View, the
/// block title, the clock card, one row of pills (All, Tasks, Workflows,
/// Templates), then the list, grid, desk calendar or graph.
///
/// Data: `AutomationItemsStore` (contract format 1). An older computer has no
/// such routes, so its goals, routines and loops (AutomationClient) are drawn
/// in the same rows. Heartbeats are the computer's own cron jobs
/// (`CronJobStore`) on any version.
struct AutomationTasksPhoneView: View {
    @Binding var isSidebarOpen: Bool
    @EnvironmentObject private var modeStore: AppModeStore

    @StateObject private var store = AutomationStore()
    @StateObject private var items = AutomationItemsStore()
    @ObservedObject private var relay = RuntimeRelayStore.shared
    @Environment(\.isViewPreview) private var isViewPreview
    @State private var barHidden = false
    @State private var searching = false
    @State private var choosingNew = false
    /// What the New task sheet picked; it runs once the sheet has closed.
    @State private var afterNewSheet: (() -> Void)? = nil
    @State private var filterOpen = false
    @AppStorage("allternit.automation.layout") private var layoutRaw = AutomationLayout.list.rawValue
    @State private var introShowing = false
    @ObservedObject private var cron = CronJobStore.shared
    @ObservedObject private var bots = BotModeStore.shared
    @ObservedObject private var agentHub = AgentHubStore.shared

    @State private var activeTab: TaskTab = .all
    @State private var startFilter: StartFilter = .any
    @State private var sortBy: TaskSort = .added
    @State private var searchQuery = ""
    @State private var loops: [AutomationLoop] = []
    @State private var isLoading = false
    @State private var error: String? = nil
    @State private var runningTaskId: String? = nil
    @State private var selectedTask: AutomationTaskItem? = nil
    @State private var selectedFlow: AutomationFlowPick? = nil
    /// A switch just tapped on an older kind of task, until the list is read again.
    @State private var tapped: [String: Bool] = [:]
    @State private var newTask: NewTask? = nil
    /// The step by step editor on a new task.
    @State private var building = false
    /// The agent whose heartbeats are open on the Agent Heartbeats tab.
    @State private var selectedHeartbeatAgent: String? = nil
    /// MCP event rules, watches and webhooks: the Events tab (and the end of All).
    @StateObject private var eventsStore = McpEventsStore()
    @ObservedObject private var eventsHub = AgentHubStore.shared
    #if DEBUG
    private let previewEvents: McpEventsOverview?
    #endif

    init(isSidebarOpen: Binding<Bool>) {
        _isSidebarOpen = isSidebarOpen
        #if DEBUG
        previewEvents = nil
        #endif
    }

    #if DEBUG
    /// Fixture init for `-render-watch-fixture`: opens on the Events tab with canned data.
    init(isSidebarOpen: Binding<Bool>, previewEvents: McpEventsOverview, tab: TaskTab = .events) {
        _isSidebarOpen = isSidebarOpen
        self.previewEvents = previewEvents
        let s = McpEventsStore()
        s.overview = .ready(previewEvents)
        _eventsStore = StateObject(wrappedValue: s)
        _activeTab = State(initialValue: tab)
    }
    #endif

    /// A task being added: by hand, or from a calendar slot.
    private struct NewTask: Identifiable {
        let id = UUID()
        let kind: AutomationTaskItem.Kind
        var cron: String? = nil
        var targetDate: String? = nil
        var template: AutomationStarter? = nil
    }

    enum TaskTab: String, CaseIterable {
        case all, task, workflow, templates, goal, heartbeat, events

        /// The pill row; the rest sit in the filter menu.
        static let pills: [TaskTab] = [.all, .task, .workflow, .templates]

        var label: String {
            switch self {
            case .all: return "All"
            case .task: return "Tasks"
            case .workflow: return "Workflows"
            case .templates: return "Templates"
            case .goal: return "Goals"
            case .heartbeat: return "Agent heartbeats"
            case .events: return "Events and webhooks"
            }
        }

        var icon: String {
            switch self {
            case .all: return "calendar.badge.checkmark"
            case .task: return "checkmark.circle"
            case .workflow: return "arrow.triangle.branch"
            case .templates: return "square.on.square"
            case .goal: return "target"
            case .heartbeat: return "waveform.path.ecg"
            case .events: return "bolt"
            }
        }
    }

    enum StartFilter: String, CaseIterable {
        case any, time, event, ask

        var label: String {
            switch self {
            case .any: return "Any start"
            case .time: return "On a time"
            case .event: return "On an event"
            case .ask: return "When you ask"
            }
        }
    }

    /// One button goes round List, Grid, Calendar, Graph.
    enum AutomationLayout: String, CaseIterable {
        case list, grid, calendar, graph
        var label: String { rawValue.prefix(1).uppercased() + rawValue.dropFirst() }
        var icon: String {
            switch self {
            case .list: return "list.bullet"
            case .grid: return "square.grid.2x2"
            case .calendar: return "calendar"
            case .graph: return "point.3.connected.trianglepath.dotted"
            }
        }
        var next: AutomationLayout {
            let all = Self.allCases
            return all[((all.firstIndex(of: self) ?? 0) + 1) % all.count]
        }
    }

    enum TaskSort: String, CaseIterable {
        case added, next, name
        var label: String {
            switch self {
            case .added: return "Newest"
            case .next: return "Next to run"
            case .name: return "Name"
            }
        }
    }

    /// "deck" was a layout until 2026-12; it opens the grid.
    private var layout: AutomationLayout { AutomationLayout(rawValue: layoutRaw) ?? (layoutRaw == "deck" ? .grid : .list) }

    // MARK: - Tasks from the older routes

    private var tasks: [AutomationTaskItem] {
        var out: [AutomationTaskItem] = []
        for goal in store.goals {
            out.append(AutomationTaskItem(
                type: .goal, id: goal.id, name: goal.title, description: goal.description ?? "",
                status: goal.status, isActive: goal.status == "active", frequency: "manual", schedule: nil,
                createdAt: libraryParseDate(goal.createdAt), agentId: goal.agentId,
                executorName: executor(goal.agentId), progress: goal.progress, targetDate: goal.targetDate,
                goalId: nil, nextRun: nil, lastRun: nil
            ))
        }
        for routine in store.routines {
            out.append(AutomationTaskItem(
                type: .routine, id: routine.id, name: AutomationScheduleLogic.displayName(routine.name), description: routine.description ?? "",
                status: routine.status, isActive: routine.isEnabled,
                frequency: routine.scheduleType == "cron" ? AutomationScheduleLogic.cronFrequency(routine.scheduleExpression) : "manual",
                schedule: routine.scheduleExpression, createdAt: libraryParseDate(routine.createdAt),
                agentId: routine.agentId, executorName: executor(routine.agentId), progress: nil, targetDate: nil,
                goalId: routine.goalId, nextRun: routine.nextRunAt, lastRun: routine.lastRunAt,
                instructions: routine.instruction, parentGoalName: goalName(routine.goalId)
            ))
        }
        for loop in loops {
            out.append(AutomationTaskItem(
                type: .loop, id: loop.id, name: AutomationScheduleLogic.displayName(loop.name), description: loop.description ?? "",
                status: loop.status, isActive: loop.status == "active",
                frequency: loop.scheduleType == "cron" ? "daily" : "continuous",
                schedule: loop.scheduleExpression, createdAt: libraryParseDate(loop.createdAt),
                agentId: loop.agentId, executorName: executor(loop.agentId), progress: nil, targetDate: nil,
                goalId: loop.goalId, nextRun: loop.nextRunAt, lastRun: loop.lastRunAt,
                instructions: loop.instruction, parentGoalName: goalName(loop.goalId)
            ))
        }
        for job in cron.jobs {
            let expression: String?
            switch job.schedule {
            case .cron(let value, _): expression = value
            case .interval(let seconds, _): expression = "\(seconds)s"
            case .unknown: expression = nil
            }
            out.append(AutomationTaskItem(
                type: .heartbeat, id: job.id, name: job.name, description: job.description ?? "",
                status: job.status, isActive: job.status == "active", frequency: Self.heartbeatFrequency(expression),
                schedule: expression, createdAt: libraryParseDate(job.createdAt),
                agentId: job.agentConfig?.agentId, executorName: executor(job.agentConfig?.agentId),
                progress: nil, targetDate: nil, goalId: nil, nextRun: job.nextRunAt, lastRun: job.lastRunAt
            ))
        }
        return out
    }

    // MARK: - Rows

    private var entries: [AutomationEntry] {
        let old = Dictionary(tasks.map { ("\($0.type.rawValue):\($0.id)", $0) }, uniquingKeysWith: { $1 })
        func legacy(_ task: AutomationTaskItem) -> AutomationEntry {
            var entry = AutomationEntry(task: task, timezone: timezone(of: task), ticks: ticks(of: task))
            if let on = tapped[entry.id] {
                entry.enabled = on
                entry.status = on ? "on" : "off"
            }
            return entry
        }
        switch items.place {
        case .oldComputer:
            return tasks.map(legacy)
        case .account:
            return items.definitions.values
                .sorted { ($0.fields["createdAt"]?.text ?? "") > ($1.fields["createdAt"]?.text ?? "") }
                .map { AutomationEntry(definition: $0, runs: items.runs(of: $0.id), enabled: items.tappedEnabled[$0.id]) }
        case .computer:
            let listed = items.items.map { item -> AutomationEntry in
                let ref = String(item.id.drop { $0 != ":" }.dropFirst())
                let task = old[item.id]
                return AutomationEntry(
                    item: item, definition: items.definitions[ref], task: task, runs: items.runs(of: ref),
                    ticks: task.map(ticks(of:)) ?? [], enabled: items.tappedEnabled[ref] ?? tapped[item.id]
                )
            }
            return listed + tasks.filter { $0.type == .heartbeat }.map(legacy)
        }
    }

    private func timezone(of task: AutomationTaskItem) -> String? {
        switch task.type {
        case .routine: return store.routines.first { $0.id == task.id }?.timezone
        case .heartbeat:
            if case .cron(_, let zone)? = cron.job(withId: task.id)?.schedule { return zone }
            return nil
        default: return nil
        }
    }

    private func ticks(of task: AutomationTaskItem) -> [AutomationRunTick] {
        switch task.type {
        case .routine: return store.routines.first { $0.id == task.id }?.recentRuns ?? []
        case .loop: return loops.first { $0.id == task.id }?.recentRuns ?? []
        default: return []
        }
    }

    private var query: String { searchQuery.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() }

    private var shownEntries: [AutomationEntry] {
        let query = self.query
        let rows = entries.filter { entry in
            switch activeTab {
            case .task: if entry.isGoal || entry.kind == "workflow" { return false }
            case .workflow: if entry.kind != "workflow" { return false }
            case .goal: if !entry.isGoal { return false }
            case .heartbeat: if entry.source != "heartbeat" { return false }
            default: break
            }
            if startFilter != .any, entry.start?.kind != startFilter.rawValue { return false }
            return query.isEmpty || entry.name.lowercased().contains(query) || entry.startWords.lowercased().contains(query)
        }
        switch sortBy {
        case .added: return rows
        case .name: return rows.sorted { $0.name.localizedCompare($1.name) == .orderedAscending }
        case .next:
            return rows.sorted { a, b in
                (a.enabled ? a.nextRun ?? a.dueDay : nil) ?? .distantFuture < (b.enabled ? b.nextRun ?? b.dueDay : nil) ?? .distantFuture
            }
        }
    }

    /// The name of the computer a task runs on; nil while none is chosen.
    private func computer(_ entry: AutomationEntry) -> String? {
        entry.runsOn.flatMap { id in relay.devices.first { $0.id == id }?.displayName }
    }

    private func task(of entry: AutomationEntry) -> AutomationTaskItem? {
        tasks.first { "\($0.type.rawValue):\($0.id)" == entry.id }
    }

    private func open(_ entry: AutomationEntry) {
        Haptics.light()
        if entry.isFlow {
            // A run that needs the person opens on that run.
            selectedFlow = AutomationFlowPick(flowId: entry.refId, runId: entry.needsYou ? entry.activeRun?.id : nil)
        } else if let task = task(of: entry) {
            selectedTask = task
        } else {
            error = "Couldn't open \(entry.name). Pull down to load it again."
        }
    }

    private func setEnabled(_ entry: AutomationEntry, _ on: Bool) {
        Haptics.light()
        Task {
            if entry.isFlow { return await items.setEnabled(entry.refId, on) }
            guard let task = task(of: entry) else { return }
            tapped[entry.id] = on
            await setActive(task, on)
            tapped[entry.id] = nil
        }
    }

    private func move(_ entry: AutomationEntry, to rule: AutomationRoutineRule) {
        let cron = entry.cron(for: rule)
        Task {
            if entry.isFlow {
                await items.move(entry.refId, cron: cron, timezone: entry.start?.schedule?.timezone ?? TimeZone.current.identifier)
            } else if let task = task(of: entry) {
                await move(task, cron: cron)
                await items.load()
            }
        }
    }

    private func goalName(_ id: String?) -> String? {
        id.flatMap { id in store.goals.first { $0.id == id }?.title }
    }

    private func executor(_ agentId: String?) -> String {
        guard let agentId else { return "Default Model" }
        return bots.bot(agentId)?.botDisplayName ?? "Default Model"
    }

    private static func cronFrequency(_ expression: String) -> String {
        switch expression {
        case "0 * * * *": return "hourly"
        case "0 9 * * *": return "daily"
        case "0 9 * * 1-5": return "weekdays"
        case "0 9 * * 1": return "weekly"
        default: return "custom"
        }
    }

    private static func heartbeatFrequency(_ expression: String?) -> String {
        guard let expression else { return "manual" }
        let value = cronFrequency(expression)
        return value == "custom" ? "manual" : value
    }

    // MARK: - Body

    var body: some View {
        ZStack(alignment: .bottom) {
            NavigationStack {
                PolishedTabPage(
                    title: "Automation Tasks",
                    introKey: .automation,
                    hero: { AutomationIntroHero() }
                ) {
                    VStack(alignment: .leading, spacing: 12) {
                        if activeTab != .templates, activeTab != .events, query.isEmpty {
                            AutomateTaskHero(onCreate: { text in
                                newTask = NewTask(kind: .routine, template: AutomationStarter(id: "typed", name: text, summary: "", icon: "clock", prompt: text))
                            })
                        }
                        kindPills
                        placeLine
                        if let message = error ?? store.actionError ?? items.notice { errorBanner(message) }
                        mainContent
                    }
                }
                .scrollDismissesKeyboard(.interactively)
                .refreshable { await loadAll() }
                .phoneTopSearch(active: $searching, query: $searchQuery, placeholder: "Search automation tasks")
                // The docked title sits between ☰ and the three-icon capsule.
                .phoneToolbarDock(icons: 3)
                .toolbar {
                    ToolbarItem(placement: .topBarLeading) {
                        PhoneMenuButton(round: true, onOpen: { openLibraryDrawer($isSidebarOpen) })
                            .opacity(introShowing ? 0 : 1)
                            .allowsHitTesting(!introShowing)
                    }
                    ToolbarItem(placement: .topBarTrailing) {
                        // The capsule: Search, Filter (its menu is the overlay
                        // below and drops from the capsule), then View.
                        HStack(spacing: 8) {
                            Button {
                                Haptics.light()
                                filterOpen = false
                                searching = true
                            } label: {
                                Image(systemName: "magnifyingglass")
                                    .font(.system(size: 17))
                                    .foregroundColor(Color("TextPrimary"))
                                    .frame(width: 44, height: 44)
                                    .contentShape(Circle())
                            }
                            .buttonStyle(.plain)
                            .accessibilityLabel("Search automation tasks")
                            PhoneFilterSlotButton(open: $filterOpen, dot: filtersOn,
                                                  accessibilityLabelText: "Filter automation tasks")
                            PhoneCapsuleIcon(systemName: layout.icon, label: "Show as \(layout.next.label.lowercased())") {
                                withAnimation(.easeOut(duration: 0.16)) { layoutRaw = layout.next.rawValue }
                            }
                            .accessibilityValue(layout.label)
                            .accessibilityIdentifier("phoneViewButton")
                            .frame(width: 44, height: 44)
                        }
                        .opacity(introShowing ? 0 : 1)
                        .allowsHitTesting(!introShowing)
                    }
                }
            }
            PhoneNewPill(title: "New task", hidden: barHidden) { choosingNew = true }
                .opacity(introShowing ? 0 : 1)
                .allowsHitTesting(!introShowing)
            if !(searching || !searchQuery.isEmpty) {
                PhoneFilterMenu(open: $filterOpen, dot: filtersOn, accessibilityLabelText: "Filter automation tasks", inHeader: true) {
                    PhoneFilterGroupTitle(title: "Starts")
                    ForEach(StartFilter.allCases, id: \.self) { start in
                        PhoneFilterRow(title: start.label, selected: startFilter == start) { startFilter = start }
                    }
                    PhoneFilterGroupTitle(title: "Show only")
                    ForEach([TaskTab.goal, .heartbeat, .events], id: \.self) { tab in
                        PhoneFilterRow(title: tab.label, icon: tab.icon, selected: activeTab == tab) {
                            activeTab = activeTab == tab ? .all : tab
                        }
                    }
                    PhoneFilterGroupTitle(title: "Sort by")
                    ForEach(TaskSort.allCases, id: \.self) { sort in
                        PhoneFilterRow(title: sort.label, selected: sortBy == sort) { sortBy = sort }
                    }
                }
                .opacity(introShowing ? 0 : 1)
                .allowsHitTesting(!introShowing)
            }
        }
        .background(Color("BgPrimary").ignoresSafeArea())
        .onPreferenceChange(IntroShowingKey.self) { introShowing = $0 }
        .tracksScrollForHide($barHidden)
        .sheet(isPresented: $choosingNew, onDismiss: {
            let run = afterNewSheet
            afterNewSheet = nil
            run?()
        }) {
            VStack(spacing: 4) {
                newOption("Create with Assistant", icon: "cpu") { afterNewSheet = startWithAssistant }
                newOption("Set up manually", icon: "plus") { afterNewSheet = { newTask = NewTask(kind: activeKind ?? .routine) } }
                // An older computer has no steps, and signed out there is nowhere to keep them.
                if items.place != .oldComputer, items.phase == .ready {
                    newOption("Build it step by step", icon: "point.topleft.down.to.point.bottomright.curvepath") { afterNewSheet = { building = true } }
                }
            }
            .padding(.horizontal, 16)
            .padding(.top, 24)
            .frame(maxHeight: .infinity, alignment: .top)
            .presentationDetents([.height(items.place != .oldComputer && items.phase == .ready ? 240 : 190)])
            .presentationDragIndicator(.visible)
            .presentationBackground(Color("BgPanel"))
        }
        .sheet(item: $newTask, onDismiss: { Task { await loadAll() } }) { new in
            AutomationWizardSheet(
                store: store,
                draft: new.template?.draft()
                    ?? AutomationTaskDraft(kind: new.kind, slotCron: new.cron, targetDate: new.targetDate)
            )
        }
        .sheet(isPresented: $building) { AutomationEditSheet(store: items, definition: .blank(runsOn: nil)) }
        .sheet(item: $selectedTask) { task in
            AutomationTaskDetailSheet(
                task: task,
                isRunning: runningTaskId == task.id,
                onToggle: { active in Task { await setActive(task, active) } },
                onRunNow: { Task { await runNow(task) } },
                onDelete: { Task { await delete(task) } },
                edit: editContext(for: task)
            )
        }
        .sheet(item: $selectedFlow) { pick in
            let entry = entries.first { $0.isFlow && $0.refId == pick.flowId }
            AutomationFlowSheet(store: items, pick: pick, entry: entry, computer: entry.flatMap(computer))
        }
        .task {
            // An ACI home live preview leaves the drawer's pending tab for the real screen.
            if isViewPreview { await loadAll(); return }
            // The drawer's quick scheduled task lands here on heartbeats.
            switch modeStore.automationKind {
            case .cron: activeTab = .heartbeat
            case .routines, .loops: activeTab = .task
            case .overview: break
            }
            modeStore.automationKind = .overview
            await loadAll()
            #if DEBUG
            if let open = launchArgumentValue("automation-open")?.split(separator: "/").map(String.init), let flow = open.first {
                selectedFlow = AutomationFlowPick(flowId: flow, runId: open.count > 1 ? open[1] : nil)
            }
            #endif
            await items.follow()
        }
        // A computer that connects or drops changes where the list comes from.
        .onChange(of: relay.availability) { old, new in
            guard old != new, old != .unknown, !isViewPreview else { return }
            Task { await loadAll() }
        }
    }

    // MARK: - Chrome

    /// `filtersOn`: the filter button's dot.
    private var filtersOn: Bool { !TaskTab.pills.contains(activeTab) || startFilter != .any || sortBy != .added }

    private var kindPills: some View {
        FilterPills(
            items: TaskTab.pills.map { .init(id: $0, title: $0.label, accessibilityID: "automationTab\($0.rawValue)") },
            selection: $activeTab
        )
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Show")
        .padding(.horizontal, -14)
    }

    /// One line when no computer, or an older one, is behind the list.
    @ViewBuilder
    private var placeLine: some View {
        switch (items.phase, items.place) {
        case (.ready, .account):
            NeedsComputerLine(text: "No computer connected. You can set things up now. They start when one connects.", style: .card)
            ForEach(items.waiting) { waitingRow($0) }
        case (.ready, .oldComputer):
            HStack(alignment: .firstTextBaseline, spacing: 10) {
                Image(systemName: "arrow.down.circle").accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 2) {
                    Text(FlowFailure.updateComputer).fontWeight(.medium).foregroundColor(Color("TextPrimary"))
                    Text("Workflows need the newer version. What you have now keeps running.").foregroundColor(Color("TextSecondary"))
                }
                .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 0)
            }
            .font(.system(.footnote))
            .padding(12)
            .background(RoundedRectangle(cornerRadius: 14, style: .continuous).fill(Color("FillNeutral")))
            .accessibilityElement(children: .combine)
        default:
            EmptyView()
        }
    }

    /// An approval that can be answered with the computer off.
    private func waitingRow(_ approval: WaitingApproval) -> some View {
        Button {
            Haptics.light()
            AutomationApprovalReview.open(approval.id) { Task { await loadAll() } }
        } label: {
            HStack(spacing: 10) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(ReviewWords.visible(approval.title)).fontWeight(.medium).foregroundColor(Color("TextPrimary"))
                    if let name = approval.automationName, !name.isEmpty {
                        Text(ReviewWords.visible(name)).font(.system(.footnote)).foregroundColor(Color("TextSecondary"))
                    }
                }
                .multilineTextAlignment(.leading)
                .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 0)
                AutomationNeedsTag(text: "Review")
            }
            .font(.system(.callout))
            .padding(12)
            .frame(minHeight: 48)
            .background(RoundedRectangle(cornerRadius: 14, style: .continuous).fill(Color("FillNeutral")))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }

    private func newOption(_ title: String, icon: String, pick: @escaping () -> Void) -> some View {
        Button {
            Haptics.light()
            pick()
            choosingNew = false
        } label: {
            HStack(spacing: 12) {
                Image(systemName: icon).frame(width: 24).foregroundColor(Color("TextSecondary"))
                Text(title).font(.system(size: 16))
                Spacer(minLength: 0)
            }
            .foregroundColor(Color("TextPrimary"))
            .frame(minHeight: 48)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }

    private func errorBanner(_ message: String) -> some View {
        HStack(spacing: 8) {
            Image(systemName: "exclamationmark.triangle")
            Text(message).fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
            Button("Dismiss") {
                error = nil
                store.actionError = nil
                items.notice = nil
            }
            .font(.system(size: 12))
        }
        .font(.system(size: 13))
        .foregroundColor(Theme.statusError)
        .padding(.horizontal, 16)
        .padding(.vertical, 12)
        .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Theme.statusError.opacity(0.08)))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(Theme.statusError.opacity(0.3), lineWidth: 1))
        .padding(.bottom, 16)
    }

    // MARK: - Main content

    /// What the task's Edit form starts from, read from its full record.
    private func editContext(for task: AutomationTaskItem) -> AutomationTaskEditContext? {
        let draft: AutomationTaskDraft?
        switch task.type {
        case .goal: draft = store.goals.first { $0.id == task.id }.map { AutomationTaskDraft(goal: $0) }
        case .routine: draft = store.routines.first { $0.id == task.id }.map { AutomationTaskDraft(routine: $0) }
        case .loop: draft = loops.first { $0.id == task.id }.map { AutomationTaskDraft(loop: $0) }
        case .heartbeat: draft = cron.job(withId: task.id).map { AutomationTaskDraft(job: $0) }
        }
        return draft.map { draft in
            AutomationTaskEditContext(draft: draft, store: store, onSaved: { Task { await loadAll() } })
        }
    }

    /// Heartbeats no listed agent runs: the default model's, a bot's own chat
    /// jobs, or a deleted agent's. The agent list can't reach these.
    private var unassignedHeartbeats: [AutomationEntry] {
        shownEntries.filter { entry in
            guard let id = entry.botIds.first else { return true }
            return agentHub.agent(withId: id) == nil
        }
    }

    /// The kind New task starts on: goals and heartbeats have their own.
    private var activeKind: AutomationTaskItem.Kind? { AutomationTaskItem.Kind(rawValue: activeTab.rawValue) }

    private static func ymd(_ day: Date) -> String {
        let c = Calendar.current.dateComponents([.year, .month, .day], from: day)
        return String(format: "%04d-%02d-%02d", c.year ?? 0, c.month ?? 0, c.day ?? 0)
    }

    @ViewBuilder
    private var mainContent: some View {
        switch (layout, activeTab) {
        case (_, .templates):
            templatesList
        case (_, .events):
            // Every layout shows events as rows; grid as cards.
            eventsContent
        case (.list, .heartbeat):
            if let id = selectedHeartbeatAgent, let agent = agentHub.agent(withId: id) {
                HeartbeatSchedulerView(agent: agent, onClose: { selectedHeartbeatAgent = nil })
            } else {
                VStack(alignment: .leading, spacing: 20) {
                    HeartbeatAgentPicker(query: searchQuery, onPick: { selectedHeartbeatAgent = $0.id })
                    let unassigned = unassignedHeartbeats
                    if !unassigned.isEmpty {
                        VStack(alignment: .leading, spacing: 0) {
                            Text("Not assigned to an agent")
                                .font(.system(.footnote, weight: .medium))
                                .foregroundColor(Color("TextSecondary"))
                            rows(unassigned)
                        }
                    }
                }
            }
        default:
            let shown = shownEntries
            if shown.isEmpty, !(items.phase == .ready && layout == .calendar && query.isEmpty) {
                nothingToShow
                eventsAfterTasks
            } else {
                switch layout {
                case .list:
                    VStack(alignment: .leading, spacing: 20) { rows(shown); eventsAfterTasks }
                case .grid:
                    VStack(alignment: .leading, spacing: 20) { grid(shown); eventsAfterTasks }
                case .calendar:
                    AutomationEntriesCalendar(
                        entries: shown,
                        onNew: { day, minute in
                            newTask = NewTask(kind: activeKind ?? .routine, cron: AutomationRoutineRule.forSlot(day: day, at: minute).cron,
                                              targetDate: Self.ymd(day))
                        },
                        onMove: move(_:to:),
                        onOpen: open,
                        row: row
                    )
                case .graph:
                    AutomationEntryGraph(entries: shown, onOpen: open)
                }
            }
        }
    }

    private func row(_ entry: AutomationEntry) -> some View {
        AutomationEntryRow(entry: entry, computer: computer(entry), isBusy: items.busy.contains(entry.refId),
                           onOpen: { open(entry) }, onToggle: { setEnabled(entry, $0) })
    }

    private func rows(_ list: [AutomationEntry]) -> some View {
        LazyVStack(spacing: 0) {
            ForEach(Array(list.enumerated()), id: \.element.id) { index, entry in
                if index > 0 { Divider().background(Color("BorderSubtle")) }
                row(entry)
            }
        }
    }

    @Environment(\.dynamicTypeSize) private var typeSize

    private func grid(_ list: [AutomationEntry]) -> some View {
        // Two columns can't hold the largest text sizes.
        let columns = Array(repeating: GridItem(.flexible(), spacing: 12, alignment: .top), count: typeSize.isAccessibilitySize ? 1 : 2)
        return LazyVGrid(columns: columns, spacing: 12) {
            ForEach(list) { entry in
                AutomationEntryCard(entry: entry, isBusy: items.busy.contains(entry.refId),
                                    onOpen: { open(entry) }, onToggle: { setEnabled(entry, $0) })
            }
        }
    }

    /// Loading, signed out, failed, or nothing there.
    @ViewBuilder
    private var nothingToShow: some View {
        switch items.phase {
        case .loading:
            HStack(spacing: 8) {
                ProgressView().controlSize(.small)
                Text("Loading your tasks…")
            }
            .font(.system(.footnote))
            .foregroundColor(Color("TextTertiary"))
            .frame(maxWidth: .infinity)
            .padding(.vertical, 40)
        case .signedOut:
            SettingsSignedOutView(message: "Sign in to see your tasks and workflows.")
        case .failed(let message):
            FriendlyStateView(style: .error, icon: "exclamationmark.triangle", title: "Couldn't load your tasks",
                              message: message, actionTitle: "Try again", action: { Task { await loadAll() } })
        case .ready:
            if !query.isEmpty {
                emptyState(title: "No tasks match your search", message: "Try another word.")
            } else if activeTab == .all, startFilter == .any {
                // Events under it already say something is set up.
                if eventRows.isEmpty { emptyState(title: "No tasks yet", message: "Say what should happen, or tap New task.") }
            } else {
                emptyState(title: startFilter == .any ? "No \(activeTab.label.lowercased()) yet" : "Nothing here", message: startFilter == .any ? "Tap New task to add one." : "Nothing starts this way yet.")
            }
        }
    }

    // MARK: - Events

    /// The event rows the search leaves, by title and sub.
    private var eventRows: [McpEventTask] {
        let query = searchQuery.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let all = McpEventTask.from(eventsStore.overviewValue) { id in eventsHub.agents.first { $0.id == id }?.botDisplayName }
        return all.filter { query.isEmpty || $0.title.lowercased().contains(query) || $0.sub.lowercased().contains(query) }
    }

    /// All tab, list and grid: the web merges events after the tasks.
    @ViewBuilder
    private var eventsAfterTasks: some View {
        if activeTab == .all, startFilter == .any, !eventRows.isEmpty {
            VStack(alignment: .leading, spacing: 8) {
                Text("When something happens")
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundColor(Color("TextSecondary"))
                eventRowsBlock(eventRows)
            }
        }
    }

    @ViewBuilder
    private var eventsContent: some View {
        switch eventsStore.overview {
        case .loading:
            HStack(spacing: 8) {
                ProgressView().controlSize(.small)
                Text("Loading events…")
            }
            .font(.system(size: 13))
            .foregroundColor(Color("TextTertiary"))
            .frame(maxWidth: .infinity)
            .padding(.vertical, 40)
        case .failed:
            FriendlyStateView(style: .error, icon: "exclamationmark.triangle", title: "Couldn't load events",
                              message: "Check your connection and try again.", actionTitle: "Try again",
                              action: { Task { await eventsStore.loadOverview() } })
        case .ready:
            let rows = eventRows
            if rows.isEmpty {
                if searchQuery.isEmpty {
                    emptyState(title: "No events or webhooks yet", message: "Add event rules and webhooks from the Catalog.")
                        .padding(.vertical, 40)
                } else {
                    emptyState(title: "No events match your search", message: "Try another word.")
                        .padding(.vertical, 40)
                }
            } else {
                eventRowsBlock(rows)
            }
        }
    }

    @ViewBuilder
    private func eventRowsBlock(_ rows: [McpEventTask]) -> some View {
        if layout == .grid {
            LazyVGrid(columns: [GridItem(.flexible(), spacing: 12, alignment: .top), GridItem(.flexible(), spacing: 12, alignment: .top)], spacing: 12) {
                ForEach(rows) { McpEventRow(task: $0, store: eventsStore, card: true) }
            }
        } else {
            VStack(spacing: 0) {
                ForEach(Array(rows.enumerated()), id: \.element.id) { index, task in
                    if index > 0 { Divider().background(Color("BorderSubtle")) }
                    McpEventRow(task: task, store: eventsStore).padding(.vertical, 6)
                }
            }
        }
    }

    /// Templates tab: starter automations that open the wizard prefilled.
    private var templatesList: some View {
        let query = searchQuery.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let rows = AutomationStarter.all.filter {
            query.isEmpty || $0.name.lowercased().contains(query) || $0.summary.lowercased().contains(query)
        }
        return VStack(spacing: 0) {
            if rows.isEmpty {
                emptyState(title: "No templates match your search", message: "Try another word.")
                    .padding(.vertical, 40)
            } else {
                ForEach(Array(rows.enumerated()), id: \.element.id) { index, starter in
                    if index > 0 { Divider().background(Color("BorderSubtle")) }
                    Button {
                        Haptics.light()
                        newTask = NewTask(kind: starter.kind, template: starter)
                    } label: {
                        HStack(spacing: 12) {
                            Image(systemName: starter.icon).font(.system(size: 16))
                                .foregroundColor(Color("TextSecondary")).frame(width: 28)
                            VStack(alignment: .leading, spacing: 2) {
                                Text(starter.name).font(.system(size: 15, weight: .semibold))
                                    .foregroundColor(Color("TextPrimary"))
                                Text(starter.summary).font(.system(size: 13))
                                    .foregroundColor(Color("TextSecondary")).lineLimit(2)
                            }
                            Spacer(minLength: 0)
                        }
                        .padding(.vertical, 10)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("\(starter.name), template")
                }
            }
        }
    }

    private func emptyState(title: String, message: String) -> some View {
        EmptyBox(title: title, line: message, art: .calendar)
    }

    // MARK: - Actions

    private func loadAll() async {
        isLoading = true
        defer { isLoading = false }
        await items.load()
        #if DEBUG
        if previewEvents == nil { await eventsStore.loadOverview() }
        #else
        await eventsStore.loadOverview()
        #endif
        eventsHub.fetchAgentsIfNeeded()
        // The rest lives on the computer.
        guard items.place != .account, items.phase == .ready else { return }
        await store.load()
        await cron.refresh()
        var failed = store.loadError != nil || store.goalsError != nil
        do {
            loops = try await AutomationClient.shared.listLoops()
        } catch {
            failed = true
        }
        if failed { error = "Couldn't load some of your tasks. Pull down to try again." }
    }

    /// The run happens on the server; pick up its result shortly.
    private func refreshAfterRun() {
        Task {
            for delay in [4, 11] {
                try? await Task.sleep(for: .seconds(delay))
                await loadAll()
            }
        }
    }

    /// A dragged task's new cron, through the same update route as the web's save.
    private func move(_ task: AutomationTaskItem, cron expression: String) async {
        do {
            switch task.type {
            case .goal: return
            case .routine:
                if let routine = store.routines.first(where: { $0.id == task.id }) {
                    await store.moveRoutine(routine, cron: expression)
                }
            case .loop:
                try await AutomationClient.shared.updateLoopSchedule(id: task.id, cron: expression)
                await loadAll()
            case .heartbeat:
                try await cron.updateSchedule(id: task.id, schedule: expression)
            }
        } catch {
            self.error = "Failed to update automation"
        }
    }

    private func startWithAssistant() {
        // The web opens Chat with "/schedule " typed; here a fresh chat opens.
        modeStore.selectBarItem(.chats)
        NotificationCenter.default.post(name: .shellNewChat, object: nil)
    }

    private func runNow(_ task: AutomationTaskItem) async {
        runningTaskId = task.id
        defer { runningTaskId = nil }
        do {
            switch task.type {
            case .goal: return
            case .routine:
                if let routine = store.routines.first(where: { $0.id == task.id }) { await store.runNow(routine) }
            case .loop: try await AutomationClient.shared.runLoop(id: task.id)
            case .heartbeat: try await cron.runNow(id: task.id)
            }
            refreshAfterRun()
        } catch {
            self.error = "Failed to run \(task.name)"
        }
    }

    private func setActive(_ task: AutomationTaskItem, _ active: Bool) async {
        do {
            switch task.type {
            case .goal:
                if let goal = store.goals.first(where: { $0.id == task.id }) {
                    await store.setGoalStatus(goal, active ? "active" : "paused")
                }
            case .routine:
                if let routine = store.routines.first(where: { $0.id == task.id }) { await store.setEnabled(routine, active) }
            case .loop:
                try await AutomationClient.shared.setLoopEnabled(id: task.id, enabled: active)
            case .heartbeat:
                if active { try await cron.resume(id: task.id) } else { try await cron.pause(id: task.id) }
            }
            await loadAll()
        } catch {
            self.error = "Failed to update status for \(task.name)"
        }
    }

    private func delete(_ task: AutomationTaskItem) async {
        do {
            switch task.type {
            case .goal:
                if let goal = store.goals.first(where: { $0.id == task.id }) { await store.deleteGoal(goal) }
            case .routine:
                if let routine = store.routines.first(where: { $0.id == task.id }) { await store.delete(routine) }
            case .loop:
                try await AutomationClient.shared.deleteLoop(id: task.id)
                loops.removeAll { $0.id == task.id }
            case .heartbeat:
                try await cron.deleteJob(id: task.id)
            }
            selectedTask = nil
        } catch {
            self.error = "Failed to delete \(task.name)"
        }
    }
}

// MARK: - Model

/// One row of the unified list (the web's UnifiedTask).
struct AutomationTaskItem: Identifiable, Hashable {
    enum Kind: String {
        case goal, routine, loop, heartbeat

        var label: String {
            switch self {
            case .goal: return "Goal"
            case .routine, .loop: return "Task"
            case .heartbeat: return "Heartbeat"
            }
        }

        /// Phosphor Target / Clock / Repeat / Heartbeat (AutomationSchedule TYPE_ICON).
        var icon: String {
            switch self {
            case .goal: return "target"
            case .routine: return "clock"
            case .loop: return "repeat"
            case .heartbeat: return "waveform.path.ecg"
            }
        }
    }

    let type: Kind
    let id: String
    let name: String
    let description: String
    let status: String
    let isActive: Bool
    let frequency: String
    let schedule: String?
    let createdAt: Date?
    let agentId: String?
    let executorName: String
    let progress: Double?
    let targetDate: String?
    /// The goal this task serves.
    let goalId: String?
    let nextRun: String?
    let lastRun: String?
    /// What the bot is told to do, for the details.
    var instructions: String? = nil
    /// The goal this task serves, by name.
    var parentGoalName: String? = nil

    /// The raw cron or interval the calendar and graph read.
    var scheduleExpression: String? { schedule }

    var key: String { "\(type.rawValue)-\(id)" }

    var targetLine: String {
        if type == .goal, let targetDate, let date = libraryParseDate(targetDate) ?? Self.day(targetDate) {
            return "Target: \(date.formatted(date: .numeric, time: .omitted))"
        }
        if let schedule, !schedule.isEmpty { return schedule }
        return "Manual"
    }

    private static func day(_ raw: String) -> Date? {
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.dateFormat = "yyyy-MM-dd"
        return formatter.date(from: raw)
    }
}

// MARK: - Detail

/// TaskDetailOverlay: what the task is and does, its switch, Edit, Run now and
/// Delete.
struct AutomationTaskDetailSheet: View {
    let task: AutomationTaskItem
    let isRunning: Bool
    let onToggle: (Bool) -> Void
    let onRunNow: () -> Void
    let onDelete: () -> Void
    /// Nil when the task's full record hasn't loaded, so there's nothing to edit yet.
    let edit: AutomationTaskEditContext?

    @Environment(\.dismiss) private var dismiss
    @State private var active: Bool
    @State private var confirmDelete = false
    @State private var editDraft: AutomationTaskDraft? = nil

    init(task: AutomationTaskItem, isRunning: Bool, onToggle: @escaping (Bool) -> Void,
         onRunNow: @escaping () -> Void, onDelete: @escaping () -> Void,
         edit: AutomationTaskEditContext? = nil) {
        self.edit = edit
        self.task = task
        self.isRunning = isRunning
        self.onToggle = onToggle
        self.onRunNow = onRunNow
        self.onDelete = onDelete
        _active = State(initialValue: task.isActive)
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 0) {
                header
                Rectangle().fill(Color("BorderSubtle")).frame(height: 1)
                detailsList.padding(24)
            }
        }
        .background(Color("BgPanel"))
        .presentationDetents([.medium, .large])
        .presentationDragIndicator(.visible)
        .presentationBackground(Color("BgPanel"))
        .confirmationDialog("Delete \(task.name)?", isPresented: $confirmDelete, titleVisibility: .visible) {
            Button(holdTitle: "Delete", role: .destructive, action: onDelete)
        } message: {
            Text("This can't be undone.")
        }
        .sheet(item: $editDraft) { draft in
            if let edit {
                // As on the web, a save closes the details too: its copy is now old.
                AutomationWizardSheet(store: edit.store, draft: draft, onSaved: {
                    edit.onSaved()
                    dismiss()
                })
            }
        }
    }

    private var header: some View {
        VStack(alignment: .leading, spacing: 16) {
            HStack(alignment: .top, spacing: 8) {
                VStack(alignment: .leading, spacing: 6) {
                    Text(task.name)
                        .font(.system(size: 18, weight: .bold))
                        .foregroundColor(Color("TextPrimary"))
                        .fixedSize(horizontal: false, vertical: true)
                    HStack(spacing: 8) {
                        Text(task.type.label)
                            .font(.system(size: 12, weight: .semibold))
                            .foregroundColor(Color("TextPrimary"))
                            .padding(.horizontal, 10)
                            .padding(.vertical, 2)
                            .background(Capsule().fill(Color(hex: "#71717A").opacity(0.1)))
                        if task.type != .goal, task.isActive, let next = libraryParseDate(task.nextRun) {
                            Text("Next run: \(AutomationScheduleLogic.when(next))")
                                .font(.system(size: 12))
                                .foregroundColor(Color("TextTertiary"))
                                .lineLimit(1)
                        }
                    }
                }
                Spacer(minLength: 0)
                Button { dismiss() } label: {
                    Image(systemName: "xmark")
                        .font(.system(size: 16))
                        .foregroundColor(Color("TextSecondary"))
                        .frame(width: 44, height: 44)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .padding(.top, -10)
                .padding(.trailing, -10)
                .accessibilityLabel("Close")
            }
            HStack(spacing: 8) {
                if let edit {
                    actionButton("Edit", icon: "pencil") { editDraft = edit.draft }
                }
                actionButton("Delete", icon: "trash") { confirmDelete = true }
                if task.type != .goal {
                    actionButton(isRunning ? "Running…" : "Run Now", icon: "play", primary: true, busy: isRunning, perform: onRunNow)
                }
            }
        }
        .padding(24)
    }

    private var detailsList: some View {
        VStack(alignment: .leading, spacing: 20) {
            HStack {
                Text("Status (\(active ? "Active" : "Paused"))")
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundColor(Color("TextSecondary"))
                Spacer()
                AutomationToggleSwitch(isOn: $active, label: "Status")
            }
            .padding(14)
            .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Color("BgPanel")))
            .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(Color("BorderStrong"), lineWidth: 1))
            .onChange(of: active) { _, value in onToggle(value) }

            VStack(alignment: .leading, spacing: 16) {
                item("Description", task.description.isEmpty ? "No description provided." : task.description)
                if task.type == .goal {
                    VStack(alignment: .leading, spacing: 4) {
                        itemLabel("Progress")
                        AutomationProgressBar(progress: task.progress ?? 0)
                    }
                    item("Target Date", task.targetLine.replacingOccurrences(of: "Target: ", with: ""))
                } else {
                    if let instructions = task.instructions, !instructions.isEmpty {
                        item("Instructions / Prompt", instructions)
                    }
                    item("Executor", task.executorName, icon: task.agentId == nil ? "sparkle" : "cpu")
                    if let goal = task.parentGoalName { item("Parent Goal", goal) }
                    item("Frequency", task.frequency)
                    if let schedule = task.schedule, !schedule.isEmpty { item("Expression", schedule) }
                    if let last = libraryParseDate(task.lastRun) {
                        item("Last Run", AutomationScheduleLogic.when(last))
                    }
                }
            }

            if task.type == .loop {
                LoopRunHistorySection(loopId: task.id)
            } else if task.type == .routine {
                RoutineRunHistorySection(runs: edit?.store.routines.first { $0.id == task.id }?.recentRuns ?? [], onStop: { runId in
                    Task {
                        do {
                            try await AutomationClient.shared.cancelRun(routineId: task.id, runId: runId)
                        } catch {
                            edit?.store.actionError = "Couldn't stop \(task.name)."
                        }
                        edit?.onSaved()
                    }
                })
            }
        }
    }

    private func itemLabel(_ title: String) -> some View {
        Text(title.uppercased())
            .font(.system(size: 10, weight: .bold))
            .tracking(0.5)
            .foregroundColor(Color("TextTertiary"))
    }

    /// DetailItem: a small upper-case label over its value.
    private func item(_ title: String, _ value: String, icon: String? = nil) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            itemLabel(title)
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                if let icon { Image(systemName: icon).font(.system(size: 12)) }
                Text(value)
                    .font(.system(size: 13))
                    .lineSpacing(5)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .foregroundColor(Color("TextSecondary"))
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    /// ActionButton: one of a row of equal buttons.
    private func actionButton(_ title: String, icon: String, primary: Bool = false, busy: Bool = false, perform: @escaping () -> Void) -> some View {
        Button(action: perform) {
            HStack(spacing: 6) {
                if busy { ProgressView().controlSize(.mini) } else { Image(systemName: icon).font(.system(size: 13)) }
                Text(title).font(.system(size: 12, weight: .semibold))
            }
            .foregroundColor(busy ? Color("TextTertiary") : (primary ? Color("BgPanel") : Color("TextSecondary")))
            .frame(maxWidth: .infinity, minHeight: 36)
            .background(RoundedRectangle(cornerRadius: 8, style: .continuous).fill(busy ? Color(hex: "#71717A").opacity(0.1) : (primary ? Color("TextPrimary") : Color("BgPanel"))))
            .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).stroke(primary || busy ? Color.clear : Color("BorderStrong"), lineWidth: 1))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(busy)
    }
}

/// `ToggleSwitch` (AutomationTasksView.tsx): green when on, in a 44 pt tap area.
struct AutomationToggleSwitch: View {
    @Binding var isOn: Bool
    let label: String

    var body: some View {
        Button { isOn.toggle() } label: {
            Capsule()
                .fill(isOn ? Color(hex: "#10B981").opacity(0.2) : Color(hex: "#71717A").opacity(0.2))
                .frame(width: 40, height: 22)
                .overlay(alignment: isOn ? .trailing : .leading) {
                    Circle()
                        .fill(isOn ? Color(hex: "#059669") : Color("TextTertiary"))
                        .frame(width: 16, height: 16)
                        .padding(.horizontal, 3)
                }
                .animation(.easeOut(duration: 0.15), value: isOn)
                .frame(height: 44)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
        .accessibilityValue(isOn ? "On" : "Off")
    }
}

/// One run in the details' history: status chip, date, error (TaskDetailOverlay).
private struct AutomationRunHistoryCard: View {
    let status: String
    let trailing: String?
    let date: String
    let detail: String?
    let detailIsError: Bool
    var onStop: (() -> Void)? = nil

    private var tint: Color {
        switch status {
        case "completed", "succeeded", "success": return Color(hex: "#10B981")
        case "failed": return Color(hex: "#EF4444")
        default: return Color(hex: "#F59E0B")
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 8) {
                Text(status.uppercased())
                    .font(.system(size: 10, weight: .semibold))
                    .foregroundColor(tint)
                    .padding(.horizontal, 6)
                    .padding(.vertical, 2)
                    .background(RoundedRectangle(cornerRadius: 4, style: .continuous).fill(tint.opacity(0.1)))
                Spacer(minLength: 0)
                if let trailing {
                    Text(trailing).foregroundColor(Color("TextTertiary")).lineLimit(1)
                }
                if let onStop {
                    Button("Stop", action: onStop)
                        .underline()
                        .foregroundColor(Color("TextPrimary"))
                        .frame(minHeight: 44)
                        .buttonStyle(.plain)
                }
            }
            Text(date).foregroundColor(Color("TextSecondary"))
            if let detail, !detail.isEmpty {
                Text(detail)
                    .foregroundColor(detailIsError ? Theme.statusError : Color("TextTertiary"))
                    .lineLimit(3)
            }
        }
        .font(.system(size: 12))
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: 8, style: .continuous).fill(Color("BgPanel")))
        .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).stroke(Color("BorderStrong"), lineWidth: 1))
    }
}

/// The "Run history" block over a rule.
private struct AutomationRunHistoryBlock<Content: View>: View {
    @ViewBuilder var content: () -> Content

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Rectangle().fill(Color("BorderSubtle")).frame(height: 1)
            Label("Run history", systemImage: "clock")
                .font(.system(size: 13, weight: .semibold))
                .foregroundColor(Color("TextPrimary"))
            content()
        }
    }
}

/// A routine's run history, from the runs on its row.
private struct RoutineRunHistorySection: View {
    let runs: [AutomationRunTick]
    let onStop: (String) -> Void

    var body: some View {
        AutomationRunHistoryBlock {
            if runs.isEmpty {
                FriendlyInlineStateView(title: "No runs recorded yet.", art: .bell)
            } else {
                VStack(spacing: 8) {
                    ForEach(runs.prefix(20)) { run in
                        AutomationRunHistoryCard(
                            status: run.status,
                            trailing: nil,
                            date: libraryParseDate(run.startedAt)?.formatted(.dateTime.month(.abbreviated).day().hour().minute()) ?? "—",
                            detail: run.reason,
                            detailIsError: true,
                            onStop: run.status == "running" ? { onStop(run.id) } : nil
                        )
                    }
                }
            }
        }
    }
}

/// A loop's run history, read from `GET …/loops/:id/runs`.
private struct LoopRunHistorySection: View {
    let loopId: String
    @State private var runs: [AutomationRunRecord] = []
    @State private var isLoading = true
    @State private var error: String? = nil

    var body: some View {
        AutomationRunHistoryBlock {
            if let error {
                VStack(alignment: .leading, spacing: 8) {
                    Text(FriendlyErrorMessage.from(error))
                        .font(.system(size: 12))
                        .foregroundColor(Theme.statusError)
                    Button("Try again") { Task { await load() } }
                        .font(.system(size: 13, weight: .medium))
                        .frame(minHeight: 44)
                }
            }
            if isLoading && runs.isEmpty {
                ProgressView().frame(maxWidth: .infinity).padding(.vertical, 16)
            } else if runs.isEmpty {
                if error == nil {
                    FriendlyInlineStateView(title: "No runs recorded yet.", art: .bell)
                }
            } else {
                VStack(spacing: 8) {
                    ForEach(runs.prefix(20)) { run in
                        AutomationRunHistoryCard(
                            status: run.status,
                            trailing: run.triggeredBy,
                            date: libraryParseDate(run.startedAt ?? run.scheduledAt)?.formatted(.dateTime.month(.abbreviated).day().hour().minute()) ?? "—",
                            detail: run.error ?? run.output,
                            detailIsError: run.error != nil,
                            onStop: run.status == "running" ? { stop(run) } : nil
                        )
                    }
                }
            }
        }
        .task { await load() }
    }

    private func stop(_ run: AutomationRunRecord) {
        Task {
            do {
                try await AutomationClient.shared.cancelLoopRun(loopId: loopId, runId: run.id)
                await load()
            } catch {
                self.error = error.localizedDescription
            }
        }
    }

    private func load() async {
        isLoading = true
        defer { isLoading = false }
        do {
            runs = try await AutomationClient.shared.listLoopRuns(id: loopId)
            error = nil
        } catch {
            self.error = error.localizedDescription
        }
    }
}

// MARK: - Progress

/// A goal's progress: a 4 pt bar and the percent.
struct AutomationProgressBar: View {
    let progress: Double

    private var percent: Int { Int(max(0, min(100, progress.rounded()))) }

    var body: some View {
        HStack(spacing: 8) {
            GeometryReader { geo in
                ZStack(alignment: .leading) {
                    Capsule().fill(Color("FillNeutral"))
                    Capsule().fill(Color("AccentPrimary")).frame(width: geo.size.width * CGFloat(percent) / 100)
                }
            }
            .frame(height: 4)
            Text("\(percent)%")
                .font(.system(size: 11).monospacedDigit())
                .foregroundColor(Color("TextTertiary"))
        }
    }
}

// MARK: - Intro hero

/// First-visit intro hero: the real task-row look. The filter pill moves
/// All -> Goals -> Tasks -> Workflows, the rows filter with it, and the workflow
/// row turns to Passed. Reduce Motion shows the Workflows state, still.
private struct AutomationIntroHero: View {
    private struct Row: Identifiable {
        let id: String
        let kind: String
        let icon: String
        let title: String
        let note: String
        var trailing: String?
        var bar = false
        var loop = false
    }

    private let order: [(key: String, label: String)] = [("all", "All"), ("goals", "Goals"), ("routines", "Tasks"), ("loops", "Workflows")]
    private let rows: [Row] = [
        Row(id: "r", kind: "routines", icon: "clock", title: "Morning inbox triage", note: "Task · weekdays 9:00", trailing: "in 14h"),
        Row(id: "g", kind: "goals", icon: "target", title: "Ship the FAQ", note: "Goal · 3 of 5 steps", bar: true),
        Row(id: "l", kind: "loops", icon: "repeat", title: "Fix failing tests", note: "Workflow · until green", loop: true),
    ]

    @State private var index = 0
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Namespace private var ns

    private var current: String { order[index].key }
    private var visible: [Row] { rows.filter { current == "all" || $0.kind == current } }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            BlockText("AUTOMATION TASKS", height: 7)
                .padding(.bottom, 8)
            HStack(spacing: 4) {
                ForEach(order, id: \.key) { item in
                    let on = item.key == current
                    Text(item.label)
                        .font(.system(size: 10, weight: .medium))
                        .foregroundStyle(on ? Color("BgPrimary") : PolishTokens.ink)
                        .padding(.horizontal, 8)
                        .padding(.vertical, 3)
                        .background {
                            if on {
                                Capsule().fill(PolishTokens.ink).matchedGeometryEffect(id: "heroPick", in: ns)
                            } else {
                                Capsule().fill(PolishTokens.neutralFill)
                            }
                        }
                }
            }
            Text("Your tasks")
                .font(.system(size: 10, weight: .medium))
                .foregroundStyle(Color("TextSecondary"))
                .padding(.top, 9)
                .padding(.bottom, 5)
            VStack(spacing: 5) {
                ForEach(visible) { row in
                    heroRow(row)
                        .transition(reduceMotion ? .opacity : .opacity.combined(with: .scale(scale: 0.95)))
                }
            }
            Spacer(minLength: 0)
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .topLeading)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Preview: the task list filters as the pill moves, and a workflow turns to Passed.")
        .task {
            if reduceMotion { index = order.count - 1; return }
            let hold: [UInt64] = [1_500, 1_500, 1_500, 2_200]
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: hold[index] * 1_000_000)
                if Task.isCancelled { return }
                withAnimation(PolishTokens.base) { index = (index + 1) % order.count }
            }
        }
    }

    private func heroRow(_ row: Row) -> some View {
        HStack(spacing: 8) {
            Image(systemName: row.icon)
                .font(.system(size: 11, weight: .semibold))
                .foregroundStyle(PolishTokens.ink)
                .frame(width: 22, height: 22)
                .background(RoundedRectangle(cornerRadius: 7, style: .continuous).fill(Color.white))
            VStack(alignment: .leading, spacing: 1) {
                Text(row.title).font(.system(size: 11, weight: .semibold)).foregroundStyle(PolishTokens.ink)
                Text(row.note).font(.system(size: 9.5)).foregroundStyle(Color("TextSecondary"))
                if row.bar {
                    GeometryReader { geo in
                        ZStack(alignment: .leading) {
                            Capsule().fill(Color.white)
                            Capsule().fill(PolishTokens.ink).frame(width: geo.size.width * (index % 2 == 0 ? 0.4 : 0.6))
                        }
                    }
                    .frame(height: 3)
                    .padding(.top, 3)
                    .padding(.trailing, 30)
                }
            }
            Spacer(minLength: 0)
            if let trailing = row.trailing {
                Text(trailing).font(.system(size: 9.5)).foregroundStyle(Color("TextSecondary"))
            }
            if row.loop {
                if current == "loops" {
                    HStack(spacing: 3) {
                        Image(systemName: "checkmark").font(.system(size: 9, weight: .bold))
                        Text("Passed").font(.system(size: 9.5, weight: .semibold))
                    }
                    .foregroundStyle(Color(hex: "#16A34A"))
                    .transition(.scale.combined(with: .opacity))
                } else {
                    Image(systemName: "arrow.clockwise").font(.system(size: 10)).foregroundStyle(Color("TextSecondary"))
                }
            }
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 6)
        .background(RoundedRectangle(cornerRadius: 11, style: .continuous).fill(PolishTokens.neutralFill))
    }
}


/// A starter automation shown on the Templates tab. Picking one opens the
/// new-task wizard with these fields filled in; nothing runs until Save.
struct AutomationStarter: Identifiable {
    let id: String
    let name: String
    let summary: String
    let icon: String
    let prompt: String
    /// Web: picking one opens a routine pre-filled with name, description, prompt.
    var kind: AutomationTaskItem.Kind { .routine }

    func draft() -> AutomationTaskDraft {
        var d = AutomationTaskDraft(kind: .routine)
        d.name = name
        d.description = summary
        d.prompt = prompt
        return d
    }

    /// TASK_TEMPLATES from the web's CronJobWizard.tsx (custom-task left out, as
    /// the web Templates panel does): name, description and prompt word for word.
    static let all: [AutomationStarter] = [
        .init(id: "code-review", name: "Review Recent Code", summary: "Review recent commits and provide feedback",
              icon: "chevron.left.forwardslash.chevron.right", prompt: "Review the recent code changes and provide constructive feedback:"),
        .init(id: "generate-docs", name: "Update Documentation", summary: "Generate or update docs from code changes",
              icon: "doc.text", prompt: "Review recent code changes and update the documentation accordingly:"),
        .init(id: "dependency-check", name: "Check Dependencies", summary: "Check for outdated or vulnerable dependencies",
              icon: "gearshape", prompt: "Check the project dependencies and report on status:"),
        .init(id: "summarize-activity", name: "Summarize Activity", summary: "Summarize recent project activity for stakeholders",
              icon: "doc.text", prompt: "Summarize the recent project activity for stakeholders:"),
        .init(id: "monitor-alerts", name: "Monitor & Alert", summary: "Monitor metrics/logs and alert on conditions",
              icon: "terminal", prompt: "Monitor the specified metrics and report any issues:"),
        .init(id: "organize-files", name: "Organize Files", summary: "Auto-organize files based on rules",
              icon: "doc.text", prompt: "Organize files according to the specified rules:"),
        .init(id: "content-curation", name: "Content Curation", summary: "Find and summarize relevant content",
              icon: "globe", prompt: "Search for and summarize relevant content on the topic:"),
        .init(id: "pr-prep", name: "Prepare PR Summary", summary: "Generate PR description from branch changes",
              icon: "chevron.left.forwardslash.chevron.right", prompt: "Review the branch changes and prepare a comprehensive PR summary:"),
        .init(id: "smart-backup", name: "Smart Project Backup", summary: "Intelligent backup of important project files",
              icon: "externaldrive", prompt: "Create a backup of the project, prioritizing important files:"),
    ]
}
