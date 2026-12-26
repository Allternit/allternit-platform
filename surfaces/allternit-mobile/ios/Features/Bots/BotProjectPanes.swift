import SwiftUI

// The project's pane on the phone (ProjectSidePanel + the Factory views, shown
// full screen by openPhonePane on the web): a menu title switches Threads ·
// Delegate · Library · Routines · Team graph · Board · Flow. Plus the sheets
// the project page opens: settings, edit details, save as template, thread
// graph, memory, needs you, add a bot, status page.

struct ProjectPaneContext: Hashable {
    let id: String
    let title: String
    let botIds: [String]
}

enum ProjectPaneKind: String, CaseIterable, Hashable {
    case threads, delegate, library, routines, team, board, flow

    var label: String {
        switch self {
        case .threads: return "Threads"
        case .delegate: return "Delegate"
        case .library: return "Library"
        case .routines: return "Routines"
        case .team: return "Team graph"
        case .board: return "Board"
        case .flow: return "Flow"
        }
    }
}

struct ProjectPaneScreen: View {
    let context: ProjectPaneContext
    @State private var kind: ProjectPaneKind
    /// Optional views added with "+ Add view", saved per project.
    @State private var added: [ProjectPaneKind]

    private static let addable: [ProjectPaneKind] = [.delegate, .board, .flow]
    private static func defaultsKey(_ id: String) -> String { "project.views.\(id)" }

    init(context: ProjectPaneContext, initialKind: ProjectPaneKind) {
        self.context = context
        _kind = State(initialValue: initialKind)
        let saved = (UserDefaults.standard.stringArray(forKey: Self.defaultsKey(context.id)) ?? [])
            .compactMap(ProjectPaneKind.init(rawValue:)).filter { Self.addable.contains($0) }
        _added = State(initialValue: saved)
    }

    private var shownKinds: [ProjectPaneKind] {
        var base: [ProjectPaneKind] = [.threads, .library, .routines]
        base += added
        // A pane opened directly (e.g. team graph) stays reachable.
        if !base.contains(kind) { base.append(kind) }
        return base
    }

    private func saveAdded() {
        UserDefaults.standard.set(added.map(\.rawValue), forKey: Self.defaultsKey(context.id))
    }

    var body: some View {
        Group {
            switch kind {
            case .threads: ProjectThreadsPane(projectId: context.id)
            case .delegate: ProjectDelegatePane(projectId: context.id)
            case .library: ProjectLibraryPane(projectId: context.id)
            case .routines: ProjectRoutinesPane(context: context)
            case .team: ProjectTeamPane(projectId: context.id, botIds: context.botIds)
            case .board: ProjectBoardPane(projectId: context.id)
            case .flow: ProjectFlowPane(projectId: context.id)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(Color("BgPrimary").ignoresSafeArea())
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .principal) {
                Menu {
                    ForEach(shownKinds, id: \.self) { option in
                        Button {
                            kind = option
                        } label: {
                            if option == kind {
                                Label(option.label, systemImage: "checkmark")
                            } else {
                                Text(option.label)
                            }
                        }
                    }
                    Divider()
                    Menu("+ Add view") {
                        ForEach(Self.addable.filter { !added.contains($0) }, id: \.self) { option in
                            Button(option.label) {
                                added.append(option)
                                saveAdded()
                                kind = option
                            }
                        }
                    }
                    .disabled(Self.addable.allSatisfy { added.contains($0) })
                    if !added.isEmpty {
                        Menu("Remove view") {
                            ForEach(added, id: \.self) { option in
                                Button(holdTitle: option.label, role: .destructive) {
                                    added.removeAll { $0 == option }
                                    saveAdded()
                                    if kind == option { kind = .threads }
                                }
                            }
                        }
                    }
                } label: {
                    HStack(spacing: 4) {
                        Text(kind.label)
                            .font(.system(size: 15, weight: .semibold))
                        Image(systemName: "chevron.down")
                            .font(.system(size: 10, weight: .semibold))
                    }
                    .foregroundColor(Color("TextPrimary"))
                    .frame(minHeight: 44)
                    .contentShape(Rectangle())
                }
                .accessibilityLabel("Pane: \(kind.label)")
            }
        }
    }
}

// MARK: - Threads

struct ProjectThreadsPane: View {
    let projectId: String

    @EnvironmentObject private var navigator: BotNavigator
    @State private var threads: [BotThread] = []
    @State private var isLoading = true
    @State private var error: String?
    @State private var graphOpen = false
    @State private var activity: [Int] = []

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 0) {
                HStack {
                    if activity.count > 1, activity.contains(where: { $0 > 0 }), error == nil {
                        ProjectActivitySparkline(counts: activity)
                    }
                    Spacer()
                    Button { graphOpen = true } label: {
                        HStack(spacing: 4) {
                            Image(systemName: "point.3.connected.trianglepath.dotted").font(.system(size: 12))
                            Text("Graph").font(.system(size: 12.5))
                        }
                        .foregroundColor(threads.isEmpty ? Color("TextTertiary") : Color("TextPrimary"))
                        .frame(minHeight: 44)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .disabled(threads.isEmpty)
                }
                .padding(.horizontal, 16)
                if isLoading && threads.isEmpty {
                    ProgressView().frame(maxWidth: .infinity).padding(.vertical, 24)
                } else if let error, threads.isEmpty {
                    ProjectInlineError(text: error) { Task { await load() } }.padding(.horizontal, 16)
                } else {
                    BotThreadsPanel(
                        botId: nil,
                        greeting: threads.contains { $0.isWaitingOnYou } ? "Needs you" : "All on track",
                        threadsOverride: threads,
                        onOpen: { navigator.openThread($0) },
                        onReopen: { thread in
                            Task {
                                try? await BotProjectClient.shared.reopenThread(thread)
                                await load()
                            }
                        },
                        onChanged: { await load() }
                    )
                }
            }
        }
        .refreshable { await load() }
        .task {
            await load()
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 5_000_000_000)
                if Task.isCancelled { break }
                await load()
            }
        }
        .sheet(isPresented: $graphOpen) {
            ProjectThreadGraphSheet(threads: threads) { thread in
                graphOpen = false
                navigator.openThread(thread)
            }
        }
    }

    private func load() async {
        defer { isLoading = false }
        do {
            threads = try await BotModeClient.shared.listProjectThreads(projectId: projectId)
            error = nil
            if let a = try? await BotProjectClient.shared.activity(projectId: projectId) {
                activity = a.days.map(\.count)
            }
        } catch is CancellationError {
        } catch {
            self.error = FriendlyErrorMessage.from(error.localizedDescription)
        }
    }
}

/// 14-day activity line (web ActivitySparkline). Hidden by the caller on error/empty.
struct ProjectActivitySparkline: View {
    let counts: [Int]

    var body: some View {
        let total = counts.reduce(0, +)
        GeometryReader { geo in
            let peak = CGFloat(max(counts.max() ?? 1, 1))
            Path { path in
                for (i, c) in counts.enumerated() {
                    let x = geo.size.width * CGFloat(i) / CGFloat(max(counts.count - 1, 1))
                    let y = geo.size.height * (1 - CGFloat(c) / peak)
                    if i == 0 { path.move(to: CGPoint(x: x, y: y)) } else { path.addLine(to: CGPoint(x: x, y: y)) }
                }
            }
            .stroke(Color("TextTertiary"), style: StrokeStyle(lineWidth: 1.5, lineCap: .round, lineJoin: .round))
        }
        .frame(width: 72, height: 20)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(total) updates in the last 14 days")
    }
}

/// A thread with no chat yet (ProjectSidePanel `threadChat`): what it's about
/// and where it stands; once it has a session it IS the chat.
struct BotProjectThreadPage: View {
    @State private var thread: BotThread
    @ObservedObject private var store = BotModeStore.shared
    @EnvironmentObject private var navigator: BotNavigator
    @State private var reopenError: String?
    @State private var siblings: [BotThread] = []
    @State private var barDismissed = false
    @State private var barNote: String?
    @State private var barNoteIsError = false
    @State private var barBusy = false

    init(thread: BotThread) {
        _thread = State(initialValue: thread)
    }

    var body: some View {
        VStack(spacing: 0) {
            branchBar
            if thread.awaitsApproval {
                ThreadApprovalBar(thread: thread, siblings: siblings) { await reloadThread() }
                    .padding(.horizontal, 16)
                    .padding(.vertical, 8)
                    .background(Color("BgPrimary"))
            } else if let title = ThreadApprovalLogic.blockedOnTitle(thread, in: siblings) {
                Text("Waiting for approval of \(title)")
                    .font(.system(size: 12.5))
                    .foregroundColor(Theme.statusWarning)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 16)
                    .padding(.vertical, 8)
                    .background(Color("BgPrimary"))
            }
            if let sessionId = thread.currentSessionId, let bot = store.bot(thread.botId) {
                BotChatSessionView(bot: bot, explicitSessionId: sessionId)
            } else {
                waiting
            }
        }
        .task {
            await reloadThread()
        }
        .task(id: thread.id) {
            barDismissed = UserDefaults.standard.bool(forKey: Self.dismissKey(thread.id))
        }
        .task {
            while !Task.isCancelled, thread.currentSessionId == nil {
                if let fresh = try? await BotProjectClient.shared.thread(id: thread.id) { thread = fresh }
                try? await Task.sleep(nanoseconds: 5_000_000_000)
            }
        }
    }

    private static func dismissKey(_ id: String) -> String { "thread.branchBar.dismissed.\(id)" }

    @ViewBuilder private var branchBar: some View {
        let pr = thread.prs?.first
        let branch = thread.branch?.trimmingCharacters(in: .whitespaces) ?? ""
        if !barDismissed, !branch.isEmpty || pr != nil {
            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 8) {
                    if !branch.isEmpty {
                        Label(branch, systemImage: "arrow.triangle.branch")
                            .font(.system(size: 12.5, design: .monospaced))
                            .foregroundColor(Color("TextPrimary"))
                            .lineLimit(1)
                            .truncationMode(.middle)
                    }
                    if let pr {
                        prMark(pr)
                    } else {
                        Menu {
                            Button("Create PR") { createPR(draft: false) }
                            Button("Create draft PR") { createPR(draft: true) }
                        } label: {
                            Label("Create PR", systemImage: "chevron.down")
                                .labelStyle(.titleAndIcon)
                                .font(.system(size: 12.5, weight: .medium))
                                .padding(.horizontal, 10)
                                .frame(minHeight: 32)
                                .background(.thinMaterial, in: Capsule())
                        }
                        .disabled(barBusy)
                    }
                    Spacer(minLength: 0)
                    Button {
                        UserDefaults.standard.set(true, forKey: Self.dismissKey(thread.id))
                        barDismissed = true
                    } label: {
                        Image(systemName: "xmark").font(.system(size: 12, weight: .medium))
                            .frame(width: 44, height: 44)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .foregroundColor(Color("TextTertiary"))
                    .accessibilityLabel("Dismiss branch bar")
                }
                if let barNote {
                    Text(barNote)
                        .font(.system(size: 12))
                        .foregroundColor(barNoteIsError ? Theme.statusError : Color("TextSecondary"))
                }
            }
            .padding(.leading, 16).padding(.trailing, 4)
            .padding(.vertical, 2)
            .background(Color("BgPrimary"))
        }
    }

    @ViewBuilder private func prMark(_ pr: ThreadPrRef) -> some View {
        let label = HStack(spacing: 5) {
            Image(systemName: "arrow.triangle.pull")
            Text("#\(pr.number)")
            if let state = pr.state, !state.isEmpty { Text(state.capitalized) }
            if let checks = pr.checks, checks != "none", !checks.isEmpty {
                Image(systemName: checks == "passing" ? "checkmark.circle.fill" : checks == "failing" ? "xmark.circle.fill" : "circle.dotted")
                    .foregroundColor(checks == "passing" ? Theme.statusSuccess : checks == "failing" ? Theme.statusError : Color("TextTertiary"))
            }
        }
        .font(.system(size: 12.5, weight: .medium))
        .padding(.horizontal, 10)
        .frame(minHeight: 32)
        .background(.thinMaterial, in: Capsule())
        if let urlString = pr.url, let url = URL(string: urlString) {
            Link(destination: url) { label }.foregroundColor(Color("TextPrimary"))
        } else {
            label.foregroundColor(Color("TextPrimary"))
        }
    }

    private func createPR(draft: Bool) {
        barBusy = true
        Task {
            do {
                _ = try await ThreadsClient.shared.createPullRequest(threadId: thread.id, draft: draft)
                barNote = "Asked the thread to open a PR"; barNoteIsError = false
            } catch let error as ProjectsGapError {
                barNoteIsError = true
                switch error {
                case .noBranch: barNote = "No branch yet"
                case .turnRunning: barNote = "Wait for the current turn to finish"
                default: barNote = error.errorDescription
                }
            } catch {
                barNote = "Couldn't ask the thread. Try again."; barNoteIsError = true
            }
            barBusy = false
        }
    }

    private func reloadThread() async {
        if let fresh = try? await BotProjectClient.shared.thread(id: thread.id) { thread = fresh }
        if let projectId = thread.projectId,
           let all = try? await BotModeClient.shared.listProjectThreads(projectId: projectId) { siblings = all }
    }

    private var waiting: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                if let bot = store.bot(thread.botId) {
                    Button { navigator.open(.page(bot.id)) } label: {
                        HStack(spacing: 8) {
                            BotAvatarView(bot: bot, size: 26)
                            BotNameText(bot.botDisplayName, size: 14)
                        }
                        .frame(minHeight: 44)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                }
                Text(thread.displayTitle)
                    .font(.system(size: 22, design: .serif))
                    .foregroundColor(Color("TextPrimary"))
                    .fixedSize(horizontal: false, vertical: true)
                if let line = thread.statusLine, !line.isEmpty {
                    Text(line)
                        .font(.system(size: 13))
                        .foregroundColor(Color("TextSecondary"))
                        .fixedSize(horizontal: false, vertical: true)
                }
                if let todo = thread.todo, !todo.isEmpty {
                    VStack(alignment: .leading, spacing: 6) {
                        ForEach(Array(todo.enumerated()), id: \.offset) { _, item in
                            HStack(alignment: .firstTextBaseline, spacing: 8) {
                                Image(systemName: item.state == "done" ? "checkmark.circle.fill"
                                      : item.state == "active" ? "circle.dotted" : "circle")
                                    .font(.system(size: 13))
                                    .foregroundColor(item.state == "done" ? Theme.statusSuccess : Color("TextTertiary"))
                                Text(item.text)
                                    .font(.system(size: 13))
                                    .foregroundColor(Color("TextPrimary"))
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                        }
                    }
                }
                Text("This thread hasn't started yet. It opens here once it has.")
                    .font(.system(size: 13))
                    .foregroundColor(Color("TextTertiary"))
                    .frame(maxWidth: .infinity)
                    .multilineTextAlignment(.center)
                    .padding(.top, 16)
                if thread.group == "resolved" {
                    Button("Reopen") {
                        Task {
                            do {
                                try await BotProjectClient.shared.reopenThread(thread)
                                thread = try await BotProjectClient.shared.thread(id: thread.id)
                            } catch {
                                reopenError = "Couldn't reopen the thread. Try again."
                            }
                        }
                    }
                    .font(.system(size: 13, weight: .medium))
                    .frame(maxWidth: .infinity, minHeight: 44)
                    if let reopenError {
                        Text(reopenError).font(.system(size: 12)).foregroundColor(Theme.statusError)
                    }
                }
            }
            .padding(16)
        }
        .background(Color("BgPrimary").ignoresSafeArea())
        .navigationTitle("Thread")
        .navigationBarTitleDisplayMode(.inline)
    }
}

/// Bot thread Details (Shell IA D3): what the thread header used to carry.
/// Same order as web ThreadEnvironmentDetails + ThreadControls: Runs on, Tools
/// (count) with its list, then Resolve thread. Purpose has no iOS thread
/// field, so it has no row. Rows without data hide; Resolve shows only for a
/// task that is not resolved or proposed.
struct BotThreadDetailsSheet: View {
    enum LoadState { case loading, loaded, failed }
    let title: String
    let status: String
    let kind: String
    let botName: String
    /// Shown only when the server sent one.
    var orderedBy: OrderedBy? = nil
    let environmentState: LoadState
    let environment: ThreadEnvironment?
    let resolvable: Bool
    let acting: Bool
    let onResolve: () -> Void
    @Environment(\.dismiss) private var dismiss

    static func toolCount(_ env: ThreadEnvironment) -> Int {
        guard let t = env.tools else { return 0 }
        return (t.skills ?? []).count + (t.memory != nil ? 1 : 0) + (t.connectors ?? []).count
    }

    var body: some View {
        NavigationStack {
            List {
                // Always present: before this, every section hid when the
                // environment fetch had no data (or failed silently), so the
                // sheet opened blank.
                Section("Thread") {
                    LabeledContent("Name", value: title)
                    LabeledContent("Bot", value: botName)
                    if !kind.isEmpty { LabeledContent("Type", value: kind.capitalized) }
                    if !status.isEmpty { LabeledContent("Status", value: status.capitalized) }
                    if let orderedBy { LabeledContent("Ordered by", value: orderedBy.text) }
                }
                if environmentState == .loading {
                    Section { HStack(spacing: 8) { ProgressView(); Text("Loading details…").foregroundColor(.secondary) } }
                } else if environmentState == .failed {
                    Section { Text("Couldn't load where this runs and its tools. Close and reopen to try again.").foregroundColor(.secondary) }
                }
                if let on = environment?.runsOn {
                    Section("Runs on") {
                        HStack {
                            Text(on.label)
                            if let online = on.online {
                                Spacer()
                                Text(online ? "Online" : "Offline").foregroundColor(.secondary)
                            }
                        }
                    }
                }
                if let env = environment, Self.toolCount(env) > 0 {
                    Section("Tools (\(Self.toolCount(env)))") {
                        ForEach(env.tools?.skills ?? [], id: \.id) { s in
                            HStack { Text(s.name); Spacer(); Text("Skill").foregroundColor(.secondary) }
                        }
                        if let memory = env.tools?.memory {
                            HStack {
                                Text("Memory · \(memory.scope.capitalized)")
                                if let count = memory.count { Spacer(); Text("\(count)").foregroundColor(.secondary) }
                            }
                        }
                        ForEach(env.tools?.connectors ?? [], id: \.id) { c in
                            HStack {
                                Text(c.name)
                                Spacer()
                                Text(c.connected ? "Connected" : "Not connected").foregroundColor(.secondary)
                            }
                        }
                    }
                }
                if resolvable {
                    Section {
                        Button { dismiss(); onResolve() } label: {
                            Text("Resolve thread").frame(maxWidth: .infinity)
                        }
                        .disabled(acting)
                    }
                }
            }
            .navigationTitle("Details")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
        }
        .presentationDetents([.medium, .large])
    }
}

/// The plan as an animated steps list (work views): steps in dependency-depth
/// order, "Waits for" lines indented under each, a lock that turns into a
/// check once an approval it waits on lands. Rows stagger in; the working step
/// pulses. Reduce Motion keeps fades only.
struct ProjectThreadGraphSheet: View {
    let threads: [BotThread]
    let onOpen: (BotThread) -> Void

    @ObservedObject private var store = BotModeStore.shared
    @Environment(\.dismiss) private var dismiss
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var live: [BotThread] = []
    @State private var shown = false
    @State private var reviewing: BotThread?
    @State private var busy = false
    @State private var note: String?

    private struct Step: Identifiable {
        let thread: BotThread
        let depth: Int
        var id: String { thread.id }
    }

    private var current: [BotThread] { live.isEmpty ? threads : live }

    private var steps: [Step] {
        let task = current.filter { $0.kind == "task" && !$0.incognito }
        let byId = Dictionary(task.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        var depth: [String: Int] = [:]
        func visit(_ thread: BotThread, _ seen: inout Set<String>) -> Int {
            if let known = depth[thread.id] { return known }
            if seen.contains(thread.id) { return 0 }
            seen.insert(thread.id)
            var deepest = 0
            for id in thread.dependsOn ?? [] {
                if let dep = byId[id] { deepest = max(deepest, visit(dep, &seen) + 1) }
            }
            depth[thread.id] = deepest
            return deepest
        }
        for thread in task {
            var seen = Set<String>()
            _ = visit(thread, &seen)
        }
        return task.enumerated()
            .map { (index: $0.offset, step: Step(thread: $0.element, depth: depth[$0.element.id] ?? 0)) }
            .sorted { ($0.step.depth, $0.index) < ($1.step.depth, $1.index) }
            .map(\.step)
    }

    var body: some View {
        NavigationStack {
            Group {
                let list = steps
                if list.isEmpty {
                    FriendlyStateView(title: "No plan yet. Ask Al for something and the threads show here.", art: .envelope)
                        .padding(24)
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                } else {
                    ScrollView {
                        VStack(alignment: .leading, spacing: 8) {
                            if let note {
                                ErrorRetryRow(message: note, retryTitle: "Dismiss") { self.note = nil }
                            }
                            ForEach(Array(list.enumerated()), id: \.element.id) { index, step in
                                row(step)
                                    .opacity(shown ? 1 : 0)
                                    .offset(y: shown || reduceMotion ? 0 : 8)
                                    .animation(reduceMotion ? .easeOut(duration: 0.15)
                                               : .timingCurve(0.16, 1, 0.3, 1, duration: 0.24).delay(Double(min(index, 12)) * 0.04),
                                               value: shown)
                            }
                        }
                        .padding(16)
                    }
                }
            }
            .background(Color("BgPrimary").ignoresSafeArea())
            .navigationTitle("Steps")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } }
            }
            .sheet(item: $reviewing) { thread in reviewSheet(thread) }
            .task {
                shown = true
                await reload()
            }
        }
        .presentationDetents([.medium, .large])
    }

    private func titleOf(_ id: String) -> String {
        current.first { $0.id == id }?.displayTitle ?? "another step"
    }

    private func isApproved(_ thread: BotThread) -> Bool {
        !thread.awaitsApproval && (thread.approvedRevision ?? 0) >= max(thread.resultRevision ?? 0, 1)
    }

    private func row(_ step: Step) -> some View {
        let thread = step.thread
        let mark = ProjectStepDetailSheet.statusMark(thread.status)
        let bot = store.bot(thread.botId)
        return VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .top, spacing: 8) {
                Button { onOpen(thread) } label: {
                    HStack(alignment: .top, spacing: 8) {
                        StepMark(icon: mark.icon, pulsing: thread.status == "working")
                        VStack(alignment: .leading, spacing: 2) {
                            Text(thread.displayTitle)
                                .font(.system(size: 14, weight: .medium))
                                .foregroundColor(Color("TextPrimary"))
                                .multilineTextAlignment(.leading)
                                .lineLimit(2)
                            Text([mark.text, bot?.botDisplayName, thread.progressLabel].compactMap { $0 }.joined(separator: " · "))
                                .font(.system(size: 11.5))
                                .foregroundColor(Color("TextTertiary"))
                                .lineLimit(1)
                        }
                        Spacer(minLength: 4)
                        if let bot { BotAvatarView(bot: bot, size: 24) }
                    }
                    .frame(minHeight: 44)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityHint("Opens the thread")
            }
            ForEach(thread.dependsOn ?? [], id: \.self) { id in
                waitsLine(id, thread: thread)
            }
            if thread.awaitsApproval {
                HStack {
                    if thread.resultKind == "short" {
                        stepAction("Approve") { approve(thread) }
                    } else {
                        stepAction("Review") { reviewing = thread }
                    }
                    Spacer()
                }
            }
        }
        .padding(.leading, 12 + CGFloat(min(step.depth, 3)) * 12)
        .padding(.trailing, 12)
        .padding(.vertical, 8)
        .background(RoundedRectangle(cornerRadius: 10).fill(Color("BgPanel")))
        .overlay(RoundedRectangle(cornerRadius: 10).stroke(Color("BorderSubtle"), lineWidth: 1))
    }

    private func waitsLine(_ id: String, thread: BotThread) -> some View {
        let gate = thread.dependencyConditions?[id] == "approval"
        let dep = current.first { $0.id == id }
        let approved = dep.map(isApproved) ?? false
        let finished = dep.map { $0.status == "done" || $0.group == "resolved" } ?? false
        let cleared = gate ? approved : finished
        return HStack(spacing: 6) {
            if gate {
                ZStack {
                    Image(systemName: "lock").opacity(cleared ? 0 : 1)
                    Image(systemName: "checkmark").opacity(cleared ? 1 : 0)
                }
                .font(.system(size: 11, weight: .semibold))
                .animation(.easeOut(duration: reduceMotion ? 0.15 : 0.24), value: cleared)
                .accessibilityHidden(true)
            }
            Text("Waits for \(titleOf(id))\(gate ? (cleared ? ", approved" : ", needs approval") : "")")
                .font(.system(size: 12))
                .lineLimit(1)
        }
        .foregroundColor(Color("TextTertiary"))
        .padding(.leading, 26)
        .accessibilityElement(children: .combine)
    }

    private func stepAction(_ title: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(title)
                .font(.system(size: 13, weight: .semibold))
                .foregroundColor(Color("TextPrimary"))
                .padding(.horizontal, 12)
                .frame(minHeight: 44)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(busy)
        .padding(.leading, 14)
    }

    private func reviewSheet(_ thread: BotThread) -> some View {
        ProjectStepDetailSheet(
            title: thread.displayTitle, status: thread.status, estimateText: nil,
            result: ProjectStepDetailSheet.resultText(thread),
            waits: (thread.dependsOn ?? []).map { .init(title: titleOf($0), approval: thread.dependencyConditions?[$0] == "approval") },
            awaitsApproval: thread.awaitsApproval, canOpenThread: true, busy: busy,
            onApprove: { reviewing = nil; approve(thread) },
            onAskChanges: { text in reviewing = nil; askChanges(thread, text) },
            onOpenThread: { reviewing = nil; onOpen(thread) })
    }

    private func reload() async {
        guard let projectId = threads.first(where: { $0.projectId != nil })?.projectId,
              let fresh = try? await BotModeClient.shared.listProjectThreads(projectId: projectId) else { return }
        live = fresh
    }

    private func approve(_ thread: BotThread) {
        busy = true
        Task {
            defer { busy = false }
            do {
                try await ThreadsClient.shared.approveResult(threadId: thread.id, resultRevision: thread.resultRevision ?? 0)
                await reload()
            } catch {
                note = "Couldn't approve \(thread.displayTitle). Try again."
            }
        }
    }

    private func askChanges(_ thread: BotThread, _ text: String) {
        busy = true
        Task {
            defer { busy = false }
            do {
                try await ProjectStepDetailSheet.sendChanges(thread, text)
                await reload()
            } catch {
                note = "Couldn't send your changes to \(thread.displayTitle). Try again."
            }
        }
    }
}

/// A step's status icon; the working one breathes (a fade, so Reduce Motion
/// keeps it still).
private struct StepMark: View {
    let icon: String
    let pulsing: Bool
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var dim = false

    var body: some View {
        Image(systemName: icon)
            .font(.system(size: 14))
            .foregroundColor(Color("TextTertiary"))
            .frame(width: 18, height: 20)
            .opacity(pulsing && !reduceMotion && dim ? 0.4 : 1)
            .animation(pulsing && !reduceMotion ? .easeInOut(duration: 1.1).repeatForever(autoreverses: true) : nil, value: dim)
            .onAppear { if pulsing && !reduceMotion { dim = true } }
            .accessibilityHidden(true)
    }
}

/// The step detail (Result, Waits for, Starts when, Approve / Ask for changes
/// / Open thread). Shared by the Delegate cards and the steps list.
struct ProjectStepDetailSheet: View {
    struct Wait { let title: String; let approval: Bool }

    let title: String
    let status: String?
    let estimateText: String?
    let result: String?
    let waits: [Wait]
    let awaitsApproval: Bool
    let canOpenThread: Bool
    let busy: Bool
    let onApprove: () -> Void
    let onAskChanges: (String) -> Void
    let onOpenThread: () -> Void

    @State private var asking = false
    @State private var changes = ""

    static func statusMark(_ status: String?) -> (icon: String, text: String) {
        switch status {
        case "queued": return ("clock", "Next in line")
        case "planning": return ("circle.dotted", "Planning")
        case "working": return ("circle.lefthalf.filled", "Working")
        case "blocked", "needs_you", "paused", "review": return ("hand.raised", "Needs you")
        case "done": return ("checkmark.circle", "Done")
        case "failed": return ("exclamationmark.circle", "Didn't finish")
        default: return ("circle", "Not handed out")
        }
    }

    static func resultText(_ thread: BotThread) -> String? {
        let text = (thread.summary ?? thread.statusLine)?.trimmingCharacters(in: .whitespacesAndNewlines)
        return (text?.isEmpty ?? true) ? nil : text
    }

    /// "Ask for changes": the person's text goes into the task thread's chat
    /// session as a user message (`POST agent-sessions/:id/messages`), which
    /// starts a new turn, so the thread goes back to working like any message.
    static func sendChanges(_ thread: BotThread, _ text: String) async throws {
        guard let sessionId = thread.currentSessionId else { throw APIError.invalidResponse }
        try await BotModeClient.shared.sendUserMessage(sessionId: sessionId, text: text)
    }

    var body: some View {
        let mark = Self.statusMark(status)
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                HStack(alignment: .top, spacing: 8) {
                    Image(systemName: mark.icon)
                        .font(.system(size: 16))
                        .foregroundColor(Color("TextTertiary"))
                        .accessibilityHidden(true)
                    Text(title)
                        .font(.system(size: 17, weight: .semibold))
                        .foregroundColor(Color("TextPrimary"))
                        .fixedSize(horizontal: false, vertical: true)
                }
                Text([mark.text, estimateText].compactMap { $0 }.joined(separator: " · "))
                    .font(.system(size: 12.5))
                    .foregroundColor(Color("TextTertiary"))
                if let result { section("Result", result) }
                if !waits.isEmpty {
                    section("Waits for", waits.map { "• \($0.title)" }.joined(separator: "\n"))
                    section("Starts when", waits.map { "• \($0.title) \($0.approval ? "is approved" : "is done")" }.joined(separator: "\n"))
                }
                if awaitsApproval {
                    HStack(spacing: 8) {
                        Button(action: onApprove) { button("Approve", primary: true) }
                            .buttonStyle(.plain).disabled(busy)
                        Button { changes = ""; asking = true } label: { button("Ask for changes", primary: false) }
                            .buttonStyle(.plain).disabled(busy)
                    }
                }
                if canOpenThread {
                    Button(action: onOpenThread) { button("Open thread", primary: false) }
                        .buttonStyle(.plain)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(20)
        }
        .background(Color("BgPrimary"))
        .presentationDetents([.medium, .large])
        .alert("Ask for changes", isPresented: $asking) {
            TextField("What should change?", text: $changes)
            Button("Cancel", role: .cancel) {}
            Button("Send") {
                let text = changes.trimmingCharacters(in: .whitespacesAndNewlines)
                if !text.isEmpty { onAskChanges(text) }
            }
        } message: {
            Text("Your note goes to the thread and the work starts again.")
        }
    }

    private func section(_ title: String, _ text: String) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(title).font(.system(size: 12, weight: .medium)).foregroundColor(Color("TextTertiary"))
            Text(text)
                .font(.system(size: 14))
                .foregroundColor(Color("TextPrimary"))
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private func button(_ title: String, primary: Bool) -> some View {
        Text(title)
            .font(.system(size: 14, weight: .semibold))
            .foregroundColor(primary ? Color("BgPrimary") : Color("TextPrimary"))
            .frame(maxWidth: .infinity, minHeight: 44)
            .background(RoundedRectangle(cornerRadius: 10).fill(primary ? Color("TextPrimary") : Color("FillNeutral")))
            .contentShape(Rectangle())
    }
}

// MARK: - Delegate

/// The Delegate view on the phone (work views): By worker (a section per
/// worker, "Not handed out" on top) or List (a row per task). Calm cards: one
/// grey status mark, title 2 lines, result 3 lines; tap opens the detail sheet.
/// Short results get Approve on the card, documents get Review.
struct ProjectDelegatePane: View {
    let projectId: String

    @ObservedObject private var store = BotModeStore.shared
    @EnvironmentObject private var navigator: BotNavigator
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var board: DelegateBoard?
    @State private var threads: [BotThread] = []
    @State private var loadError: String?
    @State private var note: String?
    @State private var mode: Mode = .worker
    @State private var detail: Card?
    @State private var newTask = ""
    @State private var estimate: Int?
    @State private var busy = false
    @State private var namingFor: DelegateTask?
    @State private var subagentName = "Researcher"

    private enum Mode: String, CaseIterable, Identifiable {
        case worker, list
        var id: String { rawValue }
        var title: String { self == .worker ? "By worker" : "List" }
    }

    /// One task or lane thread on the board.
    struct Card: Identifiable {
        var task: DelegateTask? = nil
        var threadId: String? = nil
        let title: String
        var status: String? = nil
        let estimate: Int?
        var workerId: String? = nil
        var thread: BotThread? = nil
        var id: String { task?.id ?? threadId ?? title }

        /// The result text the cards and the detail sheet show.
        var resultText: String? {
            let text = (thread?.summary ?? thread?.statusLine ?? task?.notes)?.trimmingCharacters(in: .whitespacesAndNewlines)
            return (text?.isEmpty ?? true) ? nil : text
        }

        var awaitsApproval: Bool { thread?.awaitsApproval ?? false }
    }

    private var now: Date { board.flatMap { BotTime.date($0.now) } ?? Date() }

    private func card(_ item: DelegateLaneItem, worker: String) -> Card {
        Card(threadId: item.threadId, title: item.title, status: item.status, estimate: item.estimateMin,
             workerId: worker, thread: threads.first { $0.id == item.threadId })
    }

    /// Tasks nobody has yet.
    private var unassigned: [Card] {
        (board?.tasks ?? []).map { Card(task: $0, title: $0.title, estimate: $0.estimateMin) }
    }

    /// A worker's lane, plus its finished and waiting threads (the board
    /// returns only open lane threads).
    private func cards(for worker: DelegateWorker) -> [Card] {
        let inLane = Set(worker.queue.map(\.threadId))
        var out = worker.queue.map { card($0, worker: worker.id) }
        for thread in threads where thread.kind == "task" && thread.botId == worker.id && !inLane.contains(thread.id) {
            guard ["blocked", "needs_you", "paused", "review", "done", "failed"].contains(thread.status) || thread.awaitsApproval else { continue }
            out.append(Card(threadId: thread.id, title: thread.displayTitle, status: thread.status, estimate: nil,
                            workerId: worker.id, thread: thread))
        }
        return out
    }

    private var team: [DelegateWorker] { (board?.allWorkers ?? []).filter(\.isOnTeam) }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                if let board {
                    content(board)
                } else if let loadError {
                    ErrorRetryRow(message: loadError) { Task { await load() } }
                } else {
                    ProjectFactorySkeleton(rows: 4, label: "Loading Delegate")
                }
            }
            .padding(16)
        }
        .refreshable { await load() }
        .sheet(item: $detail) { card in detailSheet(card) }
        .alert("Name the new subagent", isPresented: Binding(get: { namingFor != nil }, set: { if !$0 { namingFor = nil } })) {
            TextField("Researcher", text: $subagentName)
            Button("Cancel", role: .cancel) { namingFor = nil }
            Button("Start") {
                let name = subagentName.trimmingCharacters(in: .whitespacesAndNewlines)
                if let task = namingFor { assign(task, to: .startSubagent(name: name.isEmpty ? "Researcher" : name)) }
                namingFor = nil
            }
        } message: {
            Text("Al starts it and hands this task over.")
        }
        .task {
            await load()
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 10_000_000_000)
                if Task.isCancelled { break }
                await load()
            }
        }
    }

    @ViewBuilder
    private func content(_ board: DelegateBoard) -> some View {
        HStack {
            Text(board.auto ? "New tasks go to whoever is free first" : "Tap Assign to hand a task to a worker")
                .font(.system(size: 12.5))
                .foregroundColor(Color("TextSecondary"))
            Spacer(minLength: 8)
            Toggle("Auto", isOn: Binding(get: { board.auto }, set: { on in setAuto(on) }))
                .labelsHidden()
                .disabled(busy)
            Text("Auto").font(.system(size: 12.5)).foregroundColor(Color("TextSecondary"))
        }
        SlidingSegmented(items: Mode.allCases.map { .init(id: $0, title: $0.title) }, selection: $mode)
        addRow
        Group {
            switch mode {
            case .worker: byWorker(board)
            case .list: list(board)
            }
        }
        .transition(.opacity)
        .animation(reduceMotion ? nil : .easeOut(duration: 0.24), value: mode)
        if let note {
            Text(note).font(.system(size: 12)).foregroundColor(Color("TextSecondary"))
        }
        if let queued = board.queuedCostCents {
            Text("≈ \(DelegateWords.cents(queued)) in lanes · estimate")
                .font(.system(size: 11.5).monospacedDigit())
                .foregroundColor(Color("TextTertiary"))
        }
    }

    // MARK: By worker

    @ViewBuilder
    private func byWorker(_ board: DelegateBoard) -> some View {
        let waiting = unassigned
        if !waiting.isEmpty {
            sectionHeader("Not handed out", detail: "\(waiting.count)")
            ForEach(waiting) { card in cardView(card, board: board) }
        }
        if team.isEmpty {
            if waiting.isEmpty {
                FriendlyInlineStateView(title: "Nothing handed out yet", message: "Add a task, then hand it to a worker.", art: .sheets)
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 16)
            } else {
                Text("Add a bot to this project to hand tasks to.")
                    .font(.system(size: 12.5))
                    .foregroundColor(Color("TextSecondary"))
            }
        }
        ForEach(team) { worker in
            workerHeader(worker)
            let lane = cards(for: worker)
            if lane.isEmpty {
                Text("Nothing in this lane.")
                    .font(.system(size: 12.5))
                    .foregroundColor(Color("TextTertiary"))
            }
            ForEach(lane) { card in cardView(card, board: board) }
        }
    }

    private func sectionHeader(_ title: String, detail: String) -> some View {
        HStack {
            Text(title).font(.system(size: 12, weight: .medium)).foregroundColor(Color("TextTertiary"))
            Spacer()
            Text(detail).font(.system(size: 12).monospacedDigit()).foregroundColor(Color("TextTertiary"))
        }
        .padding(.top, 8)
        .accessibilityElement(children: .combine)
    }

    /// Kind label, load (running / in line) and cost ("your Claude plan").
    private func workerHeader(_ worker: DelegateWorker) -> some View {
        let lane = worker.lane
        let running = worker.queue.filter { $0.status == "working" || $0.status == "planning" }.count
        let inLine = worker.queue.filter { $0.status == "queued" }.count
        let cost = worker.costBasis == "plan" ? "your \(worker.planName ?? "subscription") plan" : DelegateWords.costLine(lane)
        return Button { navigator.open(.page(worker.id)) } label: {
            HStack(spacing: 10) {
                if let record = store.bot(worker.id) { BotAvatarView(bot: record, size: 26) }
                VStack(alignment: .leading, spacing: 1) {
                    BotNameText(store.bot(worker.id)?.botDisplayName ?? worker.name, size: 13.5)
                    Text([worker.kindLabel, cost].compactMap { $0 }.joined(separator: " · "))
                        .font(.system(size: 11.5))
                        .foregroundColor(Color("TextTertiary"))
                        .lineLimit(1)
                }
                Spacer(minLength: 4)
                VStack(alignment: .trailing, spacing: 1) {
                    Text(DelegateWords.load(lane, now: now))
                        .font(.system(size: 11.5))
                        .foregroundColor(Color("TextSecondary"))
                    Text("\(running) running · \(inLine) in line")
                        .font(.system(size: 11).monospacedDigit())
                        .foregroundColor(Color("TextTertiary"))
                }
            }
            .frame(minHeight: 44)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .padding(.top, 8)
    }

    // MARK: List

    @ViewBuilder
    private func list(_ board: DelegateBoard) -> some View {
        let all = unassigned + team.flatMap { cards(for: $0) }
        if all.isEmpty {
            FriendlyInlineStateView(title: "Nothing here", message: "Add a task to get started.", art: .sheets)
                .frame(maxWidth: .infinity)
                .padding(.vertical, 16)
        }
        ForEach(all) { card in cardView(card, board: board, showWorker: true) }
    }

    // MARK: Cards

    private func statusMark(_ status: String?) -> (icon: String, text: String) {
        ProjectStepDetailSheet.statusMark(status)
    }

    @ViewBuilder
    private func cardView(_ card: Card, board: DelegateBoard, showWorker: Bool = false) -> some View {
        let mark = statusMark(card.status)
        let worker = card.workerId.flatMap { id in board.allWorkers.first { $0.id == id } }
        VStack(alignment: .leading, spacing: 0) {
            Button { detail = card } label: {
                VStack(alignment: .leading, spacing: 6) {
                    HStack(alignment: .top, spacing: 8) {
                        Image(systemName: mark.icon)
                            .font(.system(size: 14))
                            .foregroundColor(Color("TextTertiary"))
                            .frame(width: 18, height: 20)
                            .accessibilityHidden(true)
                        Text(card.title)
                            .font(.system(size: 14, weight: .medium))
                            .foregroundColor(Color("TextPrimary"))
                            .multilineTextAlignment(.leading)
                            .lineLimit(2)
                    }
                    if let result = card.resultText {
                        Text(result)
                            .font(.system(size: 12.5))
                            .foregroundColor(Color("TextSecondary"))
                            .multilineTextAlignment(.leading)
                            .lineLimit(3)
                    }
                    Text([mark.text, card.estimate.map(DelegateWords.minutes), showWorker ? worker?.name : nil]
                        .compactMap { $0 }.joined(separator: " · "))
                        .font(.system(size: 11.5))
                        .foregroundColor(Color("TextTertiary"))
                        .lineLimit(1)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .frame(minHeight: 44)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityHint("Opens the details")
            actions(card, board: board)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .background(RoundedRectangle(cornerRadius: 10).fill(Color("BgPanel")))
        .overlay(RoundedRectangle(cornerRadius: 10).stroke(Color("BorderSubtle"), lineWidth: 1))
    }

    /// Hybrid approval: a short result gets Approve here, anything longer gets
    /// Review, which opens the detail sheet. Tasks nobody has yet get Assign.
    @ViewBuilder
    private func actions(_ card: Card, board: DelegateBoard) -> some View {
        if let task = card.task {
            HStack(spacing: 4) {
                assignMenu(task, board: board)
                Spacer()
                ProjectIconButton(systemName: "trash", label: "Remove \(task.title)") { remove(task) }
                    .disabled(busy)
            }
        } else if card.awaitsApproval {
            HStack {
                if card.thread?.resultKind == "short" {
                    textAction("Approve") { approve(card) }
                } else {
                    textAction("Review") { detail = card }
                }
                Spacer()
            }
        }
    }

    private func textAction(_ title: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(title)
                .font(.system(size: 13, weight: .semibold))
                .foregroundColor(Color("TextPrimary"))
                .padding(.horizontal, 12)
                .frame(minHeight: 44)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(busy)
        .padding(.leading, -12)
    }

    private static let kindGroups: [(kind: String, title: String)] = [
        ("bot", "Bots"), ("subagent", "Subagents of Al"), ("terminal", "Terminal agents"), ("vendor", "Vendor agents"),
    ]

    /// Grouped by kind; workers that can't take tasks show why, disabled.
    private func assignMenu(_ task: DelegateTask, board: DelegateBoard) -> some View {
        let workers = board.allWorkers
        return Menu {
            ForEach(Self.kindGroups, id: \.kind) { group in
                let inGroup = workers.filter { $0.kindKey == group.kind }
                if !inGroup.isEmpty {
                    Section(group.title) {
                        ForEach(inGroup) { worker in
                            if worker.isAssignable {
                                Button("\(worker.name) · \(DelegateWords.dropPreview(worker.lane, estimate: task.estimateMin, now: now))") {
                                    assign(task, to: .worker(worker.id))
                                }
                            } else {
                                Button("\(worker.name) · \(worker.unavailableReason ?? "Not available") ") {}
                                    .disabled(true)
                            }
                        }
                    }
                }
            }
            if board.canStartSubagent == true {
                Divider()
                Button("Let Al start a new subagent") { subagentName = "Researcher"; namingFor = task }
            }
        } label: {
            Text("Assign to…")
                .font(.system(size: 12.5))
                .foregroundColor(Color("TextPrimary"))
                .frame(minHeight: 44)
                .contentShape(Rectangle())
        }
        .disabled(busy || (workers.isEmpty && board.canStartSubagent != true))
    }

    // MARK: Detail sheet

    private func titleOf(_ threadId: String) -> String {
        threads.first { $0.id == threadId }?.displayTitle ?? "another step"
    }

    private func detailSheet(_ card: Card) -> some View {
        let deps = card.thread?.dependsOn ?? []
        return ProjectStepDetailSheet(
            title: card.title, status: card.status, estimateText: card.estimate.map(DelegateWords.minutes),
            result: card.resultText,
            waits: deps.map { .init(title: titleOf($0), approval: card.thread?.dependencyConditions?[$0] == "approval") },
            awaitsApproval: card.awaitsApproval, canOpenThread: card.threadId != nil, busy: busy,
            onApprove: { approve(card); detail = nil },
            onAskChanges: { text in askChanges(card, text); detail = nil },
            onOpenThread: { openThread(card); detail = nil })
    }

    private var addRow: some View {
        HStack(spacing: 6) {
            TextField("Add a task", text: $newTask)
                .font(.system(size: 14))
                .submitLabel(.done)
                .onSubmit { addTask() }
            Menu {
                Button("No estimate") { estimate = nil }
                ForEach([10, 15, 20, 30, 45, 60, 90, 120], id: \.self) { minutes in
                    Button(DelegateWords.minutes(minutes)) { estimate = minutes }
                }
            } label: {
                HStack(spacing: 3) {
                    Text(estimate.map(DelegateWords.minutes) ?? "Estimate")
                    Image(systemName: "chevron.down").font(.system(size: 9))
                }
                .font(.system(size: 12.5))
                .foregroundColor(Color("TextSecondary"))
                .frame(minHeight: 44)
                .contentShape(Rectangle())
            }
            ProjectIconButton(systemName: "plus", label: "Add task") { addTask() }
                .disabled(busy || newTask.trimmingCharacters(in: .whitespaces).isEmpty)
        }
        .padding(.leading, 12)
        .background(RoundedRectangle(cornerRadius: 10).fill(Color("BgPanel")))
        .overlay(RoundedRectangle(cornerRadius: 10).stroke(Color("BorderSubtle"), lineWidth: 1))
    }

    // MARK: Actions

    private func load() async {
        do {
            let loaded = try await BotProjectClient.shared.delegateBoard(projectId: projectId)
            board = loaded
            threads = (try? await BotModeClient.shared.listProjectThreads(projectId: projectId)) ?? threads
            loadError = nil
        } catch is CancellationError {
        } catch {
            loadError = "Couldn't load Delegate. \(FriendlyErrorMessage.from(error.localizedDescription))"
        }
    }

    private func openThread(_ card: Card) {
        guard let threadId = card.threadId else { return }
        Task {
            if let thread = threads.first(where: { $0.id == threadId }) {
                navigator.openThread(thread)
            } else if let thread = try? await BotProjectClient.shared.thread(id: threadId) {
                navigator.openThread(thread)
            } else {
                note = "Couldn't open \(card.title). Try again."
            }
        }
    }

    private func run(_ failure: String, _ work: @escaping @MainActor () async throws -> Void) {
        busy = true
        note = nil
        Task {
            defer { busy = false }
            do {
                try await work()
                await load()
            } catch {
                note = failure
            }
        }
    }

    private func approve(_ card: Card) {
        guard let thread = card.thread else { return }
        run("Couldn't approve \(card.title). Try again.") {
            try await ThreadsClient.shared.approveResult(threadId: thread.id, resultRevision: thread.resultRevision ?? 0)
        }
    }

    private func askChanges(_ card: Card, _ text: String) {
        guard let thread = card.thread else { return }
        run("Couldn't send your changes. Try again.") {
            try await ProjectStepDetailSheet.sendChanges(thread, text)
        }
    }

    private func addTask() {
        let title = newTask.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !title.isEmpty, !busy else { return }
        let minutes = estimate
        newTask = ""
        estimate = nil
        run("Couldn't add that task. Try again.") {
            let updated = try await BotProjectClient.shared.addDelegateTask(projectId: projectId, title: title, estimateMin: minutes)
            if let autoError = updated.autoError { note = "Auto couldn't hand that out: \(autoError)" }
        }
    }

    private func remove(_ task: DelegateTask) {
        run("Couldn't remove \(task.title). Try again.") {
            try await BotProjectClient.shared.removeDelegateTask(projectId: projectId, taskId: task.id)
        }
    }

    private func assign(_ task: DelegateTask, to target: DelegateAssignTarget) {
        run("Couldn't hand \(task.title) over. Try again.") {
            try await BotProjectClient.shared.assignDelegateTask(projectId: projectId, taskId: task.id, to: target)
        }
    }

    private func setAuto(_ on: Bool) {
        run("Couldn't change Auto. Try again.") {
            try await BotProjectClient.shared.setDelegateAuto(projectId: projectId, auto: on)
        }
    }
}

// MARK: - Library

struct ProjectLibraryPane: View {
    let projectId: String

    @State private var items: [ArtifactV2Summary] = []
    @State private var isLoading = true
    @State private var error: String?
    @State private var opened: ArtifactV2Summary?

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 4) {
                if isLoading && items.isEmpty {
                    ProgressView().frame(maxWidth: .infinity).padding(.vertical, 24)
                } else if let error, items.isEmpty {
                    ProjectInlineError(text: error) { Task { await load() } }
                } else if items.isEmpty {
                    Text("Documents, sites and files the threads make show here.")
                        .font(.system(size: 13))
                        .foregroundColor(Color("TextTertiary"))
                        .frame(maxWidth: .infinity)
                        .multilineTextAlignment(.center)
                        .padding(.vertical, 40)
                } else {
                    ForEach(items) { item in
                        Button { opened = item } label: { ProjectArtifactRow(item: item) }
                            .buttonStyle(.plain)
                    }
                }
            }
            .padding(16)
        }
        .refreshable { await load() }
        .task { await load() }
        .sheet(item: $opened) { item in
            V2ArtifactView(artifactId: item.id, initialTitle: item.title) {
                items.removeAll { $0.id == item.id }
            }
        }
    }

    private func load() async {
        defer { isLoading = false }
        do {
            let threads = try await BotModeClient.shared.listProjectThreads(projectId: projectId)
            let sessions = Set(threads.compactMap(\.currentSessionId))
            var query = ArtifactV2ListQuery()
            query.limit = 100
            let page = try await ArtifactsV2Client.shared.list(query)
            items = page.items.filter { $0.origin?.sessionId.map(sessions.contains) ?? false }
            error = nil
        } catch is CancellationError {
        } catch {
            self.error = FriendlyErrorMessage.from(error.localizedDescription)
        }
    }
}

// MARK: - Routines

struct ProjectRoutinesPane: View {
    let context: ProjectPaneContext

    @State private var routines: [ProjectRoutineRow] = []
    @State private var isLoading = true
    @State private var error: String?
    @State private var isAdding = false
    /// Loaded once for the whole screen; every event row checks against it.
    @StateObject private var webhooks = WebhookTriggersStore.shared
    @State private var setup: WebhookSetupPrefill?

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 4) {
                if isLoading && routines.isEmpty {
                    ProgressView().frame(maxWidth: .infinity).padding(.vertical, 24)
                } else if let error, routines.isEmpty {
                    ProjectInlineError(text: error) { Task { await load() } }
                } else if routines.isEmpty {
                    VStack(spacing: 12) {
                        Image(systemName: "clock.arrow.circlepath")
                            .font(.system(size: 22))
                            .foregroundColor(Color("TextTertiary"))
                        Text("Use routines to schedule recurring work in this project, like a morning summary or a weekly report.")
                            .font(.system(size: 13))
                            .foregroundColor(Color("TextSecondary"))
                            .multilineTextAlignment(.center)
                        addButton
                    }
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 60)
                } else {
                    ForEach(routines) { routine in
                        VStack(alignment: .leading, spacing: 2) {
                            Text(routine.name)
                                .font(.system(size: 13.5))
                                .foregroundColor(Color("TextPrimary"))
                            Text(routine.scheduleLine)
                                .font(.system(size: 11.5))
                                .foregroundColor(Color("TextTertiary"))
                            if let event = routine.eventTrigger, let botId = routine.agentId,
                               webhooks.hasLoaded, webhooks.loadError == nil,
                               !EventRoutine.hasWebhook(botId: botId, event: event, triggers: webhooks.triggers) {
                                EventRoutineNeedsWebhook(event: event) {
                                    setup = WebhookSetupPrefill(botId: botId, event: event)
                                }
                            }
                        }
                        .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                    }
                    addButton.padding(.top, 8)
                }
            }
            .padding(16)
        }
        .refreshable { await load() }
        .task { await load() }
        .task { webhooks.fetchTriggersIfNeeded() }
        .sheet(isPresented: $isAdding) {
            ProjectNewRoutineSheet(context: context) { await load() }
        }
        .sheet(item: $setup) { prefill in
            WebhookTriggerEditorSheet(trigger: nil, bots: AgentHubStore.shared.agents.filter(\.isBot), prefill: prefill)
        }
    }

    private var addButton: some View {
        Button { isAdding = true } label: {
            HStack(spacing: 6) {
                Image(systemName: "plus").font(.system(size: 12, weight: .semibold))
                Text("New routine").font(.system(size: 13, weight: .medium))
            }
            .foregroundColor(Color("OnAccent"))
            .padding(.horizontal, 14)
            .frame(minHeight: 44)
            .background(RoundedRectangle(cornerRadius: 10).fill(Color("AccentPrimary")))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }

    private func load() async {
        defer { isLoading = false }
        do {
            routines = try await BotProjectClient.shared.routines(projectId: context.id)
            error = nil
        } catch is CancellationError {
        } catch {
            self.error = FriendlyErrorMessage.from(error.localizedDescription)
        }
    }
}

/// A routine for this project (openScheduledTaskModal with `projectId`):
/// the row carries `metadata.projectId`, which is what the project lists by.
struct ProjectNewRoutineSheet: View {
    let context: ProjectPaneContext
    let onSaved: @MainActor () async -> Void

    @ObservedObject private var store = BotModeStore.shared
    @Environment(\.dismiss) private var dismiss
    @State private var name = ""
    @State private var instruction = ""
    @State private var botId: String?
    @State private var frequency: CronWords.Frequency = .daily
    @State private var time = Calendar.current.date(bySettingHour: 9, minute: 0, second: 0, of: Date()) ?? Date()
    @State private var weekday = 1
    @State private var isSaving = false
    @State private var error: String?

    private var bots: [AgentRecord] {
        let team = context.botIds.compactMap { store.bot($0) }
        return team.isEmpty ? store.bots : team
    }

    private var cron: String {
        let c = Calendar.current.dateComponents([.hour, .minute], from: time)
        return CronWords.cron(frequency, hour: c.hour ?? 9, minute: c.minute ?? 0, weekday: weekday)
    }

    private var canSave: Bool {
        !name.trimmingCharacters(in: .whitespaces).isEmpty
            && !instruction.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            && botId != nil && !isSaving
    }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    TextField("Name", text: $name)
                    TextField("What should the bot do?", text: $instruction, axis: .vertical)
                        .lineLimit(3...8)
                }
                Section {
                    Picker("Bot", selection: $botId) {
                        Text("Choose").tag(String?.none)
                        ForEach(bots) { Text($0.botDisplayName).tag(String?.some($0.id)) }
                    }
                }
                Section {
                    Picker("Repeats", selection: $frequency) {
                        ForEach(CronWords.Frequency.allCases) { Text($0.rawValue).tag($0) }
                    }
                    if frequency == .weekly {
                        Picker("Day", selection: $weekday) {
                            ForEach(0..<7, id: \.self) { Text(Calendar.current.weekdaySymbols[$0]).tag($0) }
                        }
                    }
                    DatePicker(frequency == .hourly ? "Minute" : "Time", selection: $time, displayedComponents: .hourAndMinute)
                } footer: {
                    Text(CronWords.describe(type: "cron", expression: cron))
                }
                if let error {
                    Text(error).font(.caption).foregroundColor(Theme.statusError)
                }
            }
            .navigationTitle("New routine")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button(isSaving ? "Saving…" : "Save") { Task { await save() } }
                        .disabled(!canSave)
                }
            }
        }
    }

    private func save() async {
        guard let botId else { return }
        isSaving = true
        error = nil
        defer { isSaving = false }
        do {
            _ = try await AutomationClient.shared.createRoutine(CreateAutomationRoutineRequest(
                name: name.trimmingCharacters(in: .whitespaces),
                description: nil,
                agentId: botId,
                scheduleType: "cron",
                scheduleExpression: cron,
                timezone: TimeZone.current.identifier,
                executionDomain: "local",
                config: ["jobType": "agent", "prompt": instruction.trimmingCharacters(in: .whitespacesAndNewlines)],
                metadata: ["projectId": .string(context.id), "projectTitle": .string(context.title)]
            ))
            await onSaved()
            dismiss()
        } catch {
            self.error = FriendlyErrorMessage.from(error.localizedDescription)
        }
    }
}

// MARK: - Factory panes

private struct ProjectPaneHeading: View {
    let text: String
    init(_ text: String) { self.text = text }

    var body: some View {
        Text(text)
            .font(.system(size: 12, weight: .semibold))
            .foregroundColor(Color("TextSecondary"))
            .padding(.top, 10)
    }
}

/// A Factory node (factoryNodePane): status, intent, requirements, proof, progress.
struct ProjectNodePageView: View {
    let dagId: String
    let nodeId: String
    let title: String

    @State private var page: FactoryNodePage?
    @State private var prs: [ThreadPrRef] = []
    @State private var isLoading = true
    @State private var error: String?

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 10) {
                Text(page?.card.title ?? title)
                    .font(.system(size: 22, design: .serif))
                    .foregroundColor(Color("TextPrimary"))
                    .fixedSize(horizontal: false, vertical: true)
                if let page {
                    Text([page.card.statusLabel, page.card.assignee].compactMap { $0 }.joined(separator: " · "))
                        .font(.system(size: 12.5))
                        .foregroundColor(Color("TextSecondary"))
                    Text("Ordered by: \(page.card.orderedBy?.text ?? "Not recorded")")
                        .font(.system(size: 12.5))
                        .foregroundColor(Color("TextSecondary"))
                    ForEach(prs, id: \.self) { pullRequest($0) }
                    if let intent = page.spec?.intent, !intent.isEmpty {
                        Text(intent)
                            .font(.system(size: 13.5))
                            .foregroundColor(Color("TextPrimary"))
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    if let requirements = page.spec?.miniRequirements, !requirements.isEmpty {
                        ProjectPaneHeading("Requirements")
                        ForEach(requirements, id: \.self) { line in
                            Text("• \(line)").font(.system(size: 13)).foregroundColor(Color("TextPrimary"))
                        }
                    }
                    if let proof = page.spec?.proofContract, !proof.isEmpty {
                        ProjectPaneHeading("Proof")
                        ForEach(proof, id: \.self) { line in
                            Label(line.line, systemImage: line.checkedBy == nil ? "circle" : "checkmark.circle.fill")
                                .font(.system(size: 13))
                                .foregroundColor(Color("TextPrimary"))
                        }
                    }
                    if let progress = page.progressMd, !progress.isEmpty {
                        ProjectPaneHeading("Progress")
                        Text(progress).font(.system(size: 13)).foregroundColor(Color("TextPrimary"))
                    }
                } else if isLoading {
                    ProgressView().frame(maxWidth: .infinity).padding(.vertical, 24)
                } else if let error {
                    ProjectInlineError(text: error) { Task { await load() } }
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(16)
        }
        .background(Color("BgPrimary").ignoresSafeArea())
        .navigationTitle("Node")
        .navigationBarTitleDisplayMode(.inline)
        .task { await load() }
    }

    @ViewBuilder
    private func pullRequest(_ pr: ThreadPrRef) -> some View {
        let label = HStack(spacing: 6) {
            Image(systemName: "arrow.triangle.pull").font(.system(size: 12))
            Text("PR #\(String(pr.number))").foregroundColor(Color("TextPrimary")) + Text("  \(pr.statusText)").foregroundColor(Color("TextSecondary"))
        }
        .font(.system(size: 13))
        .foregroundColor(Color("TextPrimary"))
        .frame(minHeight: 44)
        .contentShape(Rectangle())
        if let url = pr.url.flatMap(URL.init(string:)), url.scheme == "https" {
            Link(destination: url) { label }.accessibilityHint("Opens the pull request")
        } else {
            label
        }
    }

    private func load() async {
        defer { isLoading = false }
        do {
            page = try await BotProjectClient.shared.node(dagId: dagId, nodeId: nodeId)
            error = nil
            prs = await BotProjectClient.shared.jobFacts(dagId: dagId)?.prs(nodeId) ?? []
        } catch is CancellationError {
        } catch {
            self.error = "Couldn't load this node. \(FriendlyErrorMessage.from(error.localizedDescription))"
        }
    }
}

// MARK: - Sheets

/// Project settings (P-settings): Appearance and the coordinator's instructions.
struct ProjectSettingsSheet: View {
    let projectId: String
    let scope: BackdropScope
    let colors: [String?]
    let note: String
    let placeholder: String

    @Environment(\.dismiss) private var dismiss
    @State private var instructions = ""
    @State private var loaded = false
    @State private var saving = false
    @State private var error: String?
    @State private var appearanceOpen = false

    var body: some View {
        NavigationStack {
            DockingTitleList(title: "Project settings", grouped: true) {
                Section("Appearance") {
                    Button("Background") { appearanceOpen = true }
                        .foregroundColor(Color("TextPrimary"))
                }
                Section {
                    if loaded {
                        TextField(placeholder, text: $instructions, axis: .vertical)
                            .lineLimit(5...12)
                    } else {
                        ProgressView().frame(maxWidth: .infinity)
                    }
                } header: {
                    Text("Coordinator instructions")
                } footer: {
                    Text(note)
                }
                if let error {
                    Text(error).font(.caption).foregroundColor(Theme.statusError)
                }
            }
            .navigationTitle("Project settings")
            .navigationBarTitleDisplayMode(.inline)
            .dockSheetBar(leadingText: true, trailingText: true)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button(saving ? "Saving…" : "Done") { save() }
                        .disabled(saving || !loaded)
                }
            }
            .sheet(isPresented: $appearanceOpen) {
                StageBackdropScopeSheet(scope: scope, title: "Customize appearance", colors: colors)
            }
            .task {
                instructions = (try? await BotProjectClient.shared.instructions(projectId: projectId)) ?? ""
                loaded = true
            }
        }
    }

    private func save() {
        saving = true
        error = nil
        Task {
            defer { saving = false }
            do {
                try await BotProjectClient.shared.saveInstructions(projectId: projectId, instructions: instructions)
                dismiss()
            } catch {
                self.error = "Couldn't save the instructions. Try again."
            }
        }
    }
}

struct ProjectEditDetailsSheet: View {
    let onSave: @MainActor (String, String) async throws -> Void

    @Environment(\.dismiss) private var dismiss
    @State private var title: String
    @State private var details: String
    @State private var saving = false
    @State private var error: String?

    init(title: String, details: String, onSave: @escaping @MainActor (String, String) async throws -> Void) {
        self.onSave = onSave
        _title = State(initialValue: title)
        _details = State(initialValue: details)
    }

    private var trimmedTitle: String { title.trimmingCharacters(in: .whitespacesAndNewlines) }

    var body: some View {
        NavigationStack {
            Form {
                Section("Name") {
                    TextField("Name this project", text: $title)
                }
                Section("Description") {
                    TextField("What is this project about?", text: $details, axis: .vertical)
                        .lineLimit(3...8)
                }
                if let error {
                    Text(error).font(.caption).foregroundColor(Theme.statusError)
                }
            }
            .navigationTitle("Edit details")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button(saving ? "Saving…" : "Save") {
                        saving = true
                        error = nil
                        Task {
                            defer { saving = false }
                            do {
                                try await onSave(trimmedTitle, details.trimmingCharacters(in: .whitespacesAndNewlines))
                                dismiss()
                            } catch {
                                self.error = "Couldn't save the project details. Try again."
                            }
                        }
                    }
                    .disabled(saving || trimmedTitle.isEmpty)
                }
            }
        }
        .presentationDetents([.medium, .large])
    }
}

/// Save as template (SaveAsTemplateDialog + from-live.ts `projectToTemplate`):
/// the team's bots and the plan from the project's task threads.
struct ProjectSaveTemplateSheet: View {
    let projectId: String
    let title: String
    let details: String?
    let botIds: [String]
    let threads: [BotThread]

    @ObservedObject private var store = BotModeStore.shared
    @Environment(\.dismiss) private var dismiss
    @State private var name: String
    @State private var visibility = "private"
    @State private var saving = false
    @State private var error: String?

    init(projectId: String, title: String, details: String?, botIds: [String], threads: [BotThread]) {
        self.projectId = projectId
        self.title = title
        self.details = details
        self.botIds = botIds
        self.threads = threads
        _name = State(initialValue: title)
    }

    var body: some View {
        NavigationStack {
            Form {
                Section("Name") { TextField("Template name", text: $name) }
                Section {
                    Picker("Who can use it", selection: $visibility) {
                        Text("Only me").tag("private")
                        Text("My organization").tag("org")
                    }
                    .pickerStyle(.segmented)
                } footer: {
                    Text("Saves the team's bots and this project's plan to Templates. Conversations and files stay out of it.")
                }
                if let error {
                    Text(error).font(.caption).foregroundColor(Theme.statusError)
                }
            }
            .navigationTitle("Save as template")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button(saving ? "Saving…" : "Save") { save() }
                        .disabled(saving || name.trimmingCharacters(in: .whitespaces).isEmpty)
                }
            }
        }
        .presentationDetents([.medium])
    }

    private func save() {
        saving = true
        error = nil
        let payload = template()
        let chosen = visibility
        Task {
            defer { saving = false }
            do {
                try await BotProjectClient.shared.saveTeamTemplate(visibility: chosen, template: payload)
                dismiss()
            } catch {
                self.error = "Couldn't save the template: \(FriendlyErrorMessage.from(error.localizedDescription))"
            }
        }
    }

    private func slug(_ text: String) -> String {
        let cleaned = BotModeStore.slugify(text)
        return cleaned.isEmpty ? "template" : String(cleaned.prefix(40))
    }

    private func unique(_ prefix: String, _ text: String) -> String {
        "\(prefix)-\(slug(text))-\(UUID().uuidString.prefix(6).lowercased())"
    }

    private func strings(_ values: [String]) -> JSONValue { .array(values.map { .string($0) }) }

    private func template() -> [String: JSONValue] {
        let team = botIds.compactMap { store.bot($0) }
        var templateIdByBot: [String: String] = [:]
        let bots: [JSONValue] = team.map { bot in
            let botName = bot.botDisplayName
            let id = unique("bot", botName)
            templateIdByBot[bot.id] = id
            let starter = "Introduce yourself in two lines and say what you'd do first as \(botName)."
            return .object([
                "id": .string(id), "version": .string("1.0.0"), "source": .string("mine"), "category": .string("ops"),
                "name": .string(botName), "tagline": .string(bot.botTagline), "description": .string(bot.description ?? ""),
                "color": .string("#6b7280"), "instructions": .string(bot.systemPrompt ?? ""),
                "model": .object(["tier": .string("auto")]),
                "tools": .array([]), "skills": .array([]), "connections": .array([]), "routines": .array([]),
                "computer": .string("none"), "approvals": .array([]), "memorySeed": .array([]), "starterPrompts": .array([]),
                "firstTask": .object(["prompt": .string(starter), "expect": .string("A short reply in the role")]),
                "keywords": strings([botName.lowercased()]),
            ])
        }
        let planThreads = threads.filter { $0.kind == "task" && !$0.incognito && templateIdByBot[$0.botId] != nil }
        var stepIds: [String: String] = [:]
        var seen = Set<String>()
        for thread in planThreads {
            var id = slug(thread.title)
            while seen.contains(id) { id += "-2" }
            seen.insert(id)
            stepIds[thread.id] = id
        }
        let plan: [JSONValue] = planThreads.map { thread in
            var step: [String: JSONValue] = [
                "id": .string(stepIds[thread.id] ?? thread.id),
                "title": .string(thread.title),
                "bot": .string(templateIdByBot[thread.botId] ?? ""),
                "objective": .string(thread.title),
                "dependsOn": strings((thread.dependsOn ?? []).compactMap { stepIds[$0] }),
            ]
            if let todo = thread.todo, !todo.isEmpty { step["checklist"] = strings(todo.map(\.text)) }
            return .object(step)
        }
        let brief = details?.isEmpty == false ? details! : title
        let finalName = name.trimmingCharacters(in: .whitespaces)
        let teamTemplate: [String: JSONValue] = [
            "id": .string(unique("team", title)), "version": .string("1.0.0"), "source": .string("mine"),
            "category": .string("ops"), "title": .string(finalName),
            "tagline": .string(details?.isEmpty == false ? details! : "\(team.count) bots, saved from a project"),
            "description": .string(details ?? ""),
            "bots": strings(team.compactMap { templateIdByBot[$0.id] }),
            "brief": .object(["label": .string("What should the team do?"), "placeholder": .string(brief)]),
            "plan": .array(plan), "sharedContext": .array([]), "routines": .array([]), "exampleGoal": .string(brief),
        ]
        return ["team": .object(teamTemplate), "bots": .array(bots)]
    }
}

/// Project memory (ProjectMemoryModal): the facts learned in this project's sessions.
struct ProjectMemorySheet: View {
    let sessionIds: Set<String>

    @Environment(\.dismiss) private var dismiss
    @State private var facts: [String] = []
    @State private var isLoading = true

    var body: some View {
        NavigationStack {
            Group {
                if isLoading {
                    ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
                } else if facts.isEmpty {
                    FriendlyStateView(title: "No memory yet", message: "Facts from this project's chats show here after a few turns.", art: .memory)
                    .padding(24)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                } else {
                    List(facts, id: \.self) { fact in
                        Text(fact).font(.system(size: 14)).foregroundColor(Color("TextPrimary"))
                    }
                }
            }
            .background(Color("BgPrimary").ignoresSafeArea())
            .navigationTitle("Memory")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } }
            }
            .task {
                facts = (try? await BotProjectClient.shared.memoryFacts(sessionIds: sessionIds)) ?? []
                isLoading = false
            }
        }
        .presentationDetents([.medium, .large])
    }
}

/// Every thread waiting on you (ProjectNeedsYou's popover).
struct ProjectNeedsYouSheet: View {
    let threads: [BotThread]
    let onOpen: (BotThread) -> Void

    @ObservedObject private var store = BotModeStore.shared

    var body: some View {
        NavigationStack {
            List(threads) { thread in
                Button { onOpen(thread) } label: {
                    HStack(spacing: 10) {
                        if let bot = store.bot(thread.botId) { BotAvatarView(bot: bot, size: 22) }
                        VStack(alignment: .leading, spacing: 1) {
                            Text(thread.displayTitle)
                                .font(.system(size: 13))
                                .foregroundColor(Color("TextPrimary"))
                                .lineLimit(1)
                            Text([store.bot(thread.botId)?.botDisplayName, thread.statusLine ?? "Waiting on you"]
                                .compactMap { $0 }.joined(separator: " · "))
                                .font(.system(size: 11.5))
                                .foregroundColor(Color("TextTertiary"))
                                .lineLimit(1)
                        }
                    }
                    .frame(minHeight: 44)
                }
            }
            .navigationTitle("Needs you")
            .navigationBarTitleDisplayMode(.inline)
        }
        .presentationDetents([.medium, .large])
    }
}

/// "Add a bot" (ProjectBotLauncher): any other bot on a new thread in this project.
struct ProjectAddBotSheet: View {
    let bots: [AgentRecord]
    let onPick: (AgentRecord) -> Void

    var body: some View {
        NavigationStack {
            List(bots) { bot in
                Button { onPick(bot) } label: {
                    HStack(spacing: 10) {
                        BotAvatarView(bot: bot, size: 24)
                        BotNameText(bot.botDisplayName, size: 14)
                    }
                    .frame(minHeight: 44)
                }
            }
            .navigationTitle("Starts a new thread in this project")
            .navigationBarTitleDisplayMode(.inline)
        }
        .presentationDetents([.medium, .large])
    }
}

/// The status page (ProjectStatusPanel, full view): state, next action, the
/// sections, the log with its archive and proof links, and Close / Reopen.
/// Edits go in as "you".
struct ProjectStatusSheet: View {
    let projectId: String
    /// A close or reopen landed; the project lists show the lifecycle.
    var onLifecycleChanged: (@MainActor () async -> Void)? = nil

    @Environment(\.dismiss) private var dismiss
    @State private var status: ProjectStatusRecord?
    @State private var loadError: String?
    @State private var actionError: String?
    @State private var saving = false
    @State private var editing: String?
    @State private var draft = ""
    @State private var showArchive = false
    @State private var closing = false
    @State private var outcome = ""
    @State private var lessons = ""
    @State private var doneProof: String?

    private var closed: Bool { status?.lifecycle == "closed" }

    var body: some View {
        NavigationStack {
            Group {
                if let status {
                    form(status)
                } else if let loadError {
                    ProjectInlineError(text: "Couldn't load the status page. \(loadError)") { Task { await load() } }
                        .padding(16)
                        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                } else {
                    ProgressView("Loading status…").frame(maxWidth: .infinity, maxHeight: .infinity)
                }
            }
            .navigationTitle("Status page")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } }
            }
            .task { await load() }
        }
    }

    private func form(_ status: ProjectStatusRecord) -> some View {
        Form {
            Section {
                if closed {
                    ProjectStateChip(state: status.state, closed: true)
                } else {
                    Picker("State", selection: Binding(get: { status.state }, set: { setState($0) })) {
                        ForEach(ProjectStatusRecord.stateLabels, id: \.key) { Text($0.label).tag($0.key) }
                    }
                    .disabled(saving)
                }
                if !status.nextAction.isEmpty {
                    (Text("Next · ").foregroundColor(Color("TextTertiary")) + Text(status.nextAction))
                        .font(.system(size: 14))
                }
                if isEmptyPage(status) {
                    FriendlyInlineStateView(title: "No status yet. Bots fill it on their first task.", art: .bell)
                }
            }
            if doneProof != nil {
                doneProofSection
            }
            if let actionError {
                Section {
                    Text(actionError).font(.system(size: 13)).foregroundColor(Theme.statusError)
                }
            }
            ForEach(ProjectStatusRecord.sectionOrder, id: \.key) { section in
                sectionRows(section.key, label: section.label, value: status.sections[section.key])
            }
            logSection(status)
            lifecycleSection(status)
        }
    }

    private func isEmptyPage(_ status: ProjectStatusRecord) -> Bool {
        !closed && status.log.isEmpty && status.nextAction.isEmpty
            && ProjectStatusRecord.sectionOrder.allSatisfy {
                (status.sections[$0.key]?.text ?? "").trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            }
    }

    /// Done takes a proof link, so choosing it asks for one before anything is saved.
    private var doneProofSection: some View {
        Section("Done needs a proof link (PR, doc, deploy)") {
            TextField("https://", text: Binding(get: { doneProof ?? "" }, set: { doneProof = $0 }))
                .keyboardType(.URL)
                .textContentType(.URL)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
            HStack {
                Button("Cancel") {
                    doneProof = nil
                    actionError = nil
                }
                .buttonStyle(.borderless)
                .frame(minHeight: 44)
                Spacer()
                Button(saving ? "Saving…" : "Mark done") { confirmDone() }
                    .buttonStyle(.borderless)
                    .frame(minHeight: 44)
                    .disabled(saving)
            }
        }
    }

    @ViewBuilder
    private func sectionRows(_ key: String, label: String, value: ProjectStatusSection?) -> some View {
        let text = value?.text ?? ""
        Section {
            if editing == key {
                TextField(label, text: $draft, axis: .vertical)
                    .lineLimit(3...10)
                HStack {
                    Button("Cancel") {
                        editing = nil
                        actionError = nil
                    }
                    .buttonStyle(.borderless)
                    .frame(minHeight: 44)
                    Spacer()
                    Button(saving ? "Saving…" : "Save") { saveSection(key) }
                        .buttonStyle(.borderless)
                        .frame(minHeight: 44)
                        .disabled(saving)
                }
            } else if text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                FriendlyInlineStateView(title: "Nothing yet.", art: .sheets)
            } else {
                VStack(alignment: .leading, spacing: 3) {
                    Text(text).font(.system(size: 14))
                    if let value, !value.updatedBy.isEmpty {
                        Text("\(value.updatedBy) · \(BotTime.relative(value.updatedAt))")
                            .font(.system(size: 11))
                            .foregroundColor(Color("TextTertiary"))
                    }
                }
            }
        } header: {
            HStack {
                Text(label)
                Spacer()
                if !closed && editing != key {
                    Button("Edit") {
                        editing = key
                        draft = text
                        actionError = nil
                    }
                    .font(.system(size: 13))
                    .textCase(nil)
                    .frame(minWidth: 44, minHeight: 32, alignment: .trailing)
                    .accessibilityLabel("Edit \(label)")
                }
            }
        }
    }

    private func logSection(_ status: ProjectStatusRecord) -> some View {
        Section("Log") {
            if status.log.isEmpty {
                FriendlyInlineStateView(title: "No updates yet.", art: .sheets)
            }
            ForEach(Array(status.log.prefix(10).enumerated()), id: \.offset) { _, entry in
                logRow(entry)
            }
            if !status.archive.isEmpty {
                Button(showArchive ? "Hide archive" : "Show archive · \(status.archive.count)") { showArchive.toggle() }
                    .buttonStyle(.borderless)
                    .frame(minHeight: 44)
                if showArchive {
                    ForEach(Array(status.archive.enumerated()), id: \.offset) { _, entry in
                        logRow(entry)
                    }
                }
            }
        }
    }

    private func logRow(_ entry: ProjectStatusLogEntry) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            VStack(alignment: .leading, spacing: 2) {
                Text(entry.note.replacingOccurrences(of: "_", with: " ")).font(.system(size: 13))
                Text("\(entry.by) · \(BotTime.relative(entry.at))")
                    .font(.system(size: 11))
                    .foregroundColor(Color("TextTertiary"))
            }
            Spacer(minLength: 0)
            if let link = entry.proofLink {
                Link(destination: link) {
                    HStack(spacing: 3) {
                        Image(systemName: "link").font(.system(size: 11))
                        Text("proof").font(.system(size: 13)).underline()
                    }
                    .foregroundColor(Color("TextPrimary"))
                    .frame(minWidth: 44, minHeight: 44)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.borderless)
                .accessibilityLabel("Open proof for \(entry.note.replacingOccurrences(of: "_", with: " "))")
            }
        }
    }

    @ViewBuilder
    private func lifecycleSection(_ status: ProjectStatusRecord) -> some View {
        if closing {
            Section {
                VStack(alignment: .leading, spacing: 4) {
                    Text("Outcome").font(.system(size: 12)).foregroundColor(Color("TextSecondary"))
                    TextField("Outcome", text: $outcome, axis: .vertical).lineLimit(2...6)
                }
                VStack(alignment: .leading, spacing: 4) {
                    Text("Lessons").font(.system(size: 12)).foregroundColor(Color("TextSecondary"))
                    TextField("Lessons", text: $lessons, axis: .vertical).lineLimit(2...6)
                }
                Text("Closing pauses this project's routines.")
                    .font(.system(size: 12))
                    .foregroundColor(Color("TextTertiary"))
                HStack {
                    Button("Cancel") { closing = false }
                        .buttonStyle(.borderless)
                        .frame(minHeight: 44)
                    Spacer()
                    Button(saving ? "Closing…" : "Close project") { submitClose(reopen: false) }
                        .buttonStyle(.borderless)
                        .frame(minHeight: 44)
                        .disabled(saving)
                }
            }
        } else {
            Section {
                if closed {
                    Button(saving ? "Reopening…" : "Reopen project") { submitClose(reopen: true) }
                        .frame(minHeight: 44)
                        .disabled(saving)
                } else {
                    Button("Close project") {
                        outcome = status.sections["outcome"]?.text ?? ""
                        lessons = status.sections["lessons"]?.text ?? ""
                        actionError = nil
                        closing = true
                    }
                    .frame(minHeight: 44)
                }
            }
        }
    }

    // MARK: Loading + actions

    private func load() async {
        do {
            status = try await BotProjectClient.shared.status(projectId: projectId)
            loadError = nil
        } catch is CancellationError {
        } catch {
            loadError = errorText(error)
        }
    }

    /// ProjectStatusPanel errorText: the server's two refusals in plain words.
    private func errorText(_ error: Error) -> String {
        let text = error.localizedDescription
        if text.contains("proof_required") { return "Marking this done needs a proof link. Add one and try again." }
        if text.contains("project_closed") { return "This project is closed. Reopen it to edit." }
        return FriendlyErrorMessage.from(text)
    }

    /// Runs one change; the answer is the page as it now stands.
    private func apply(_ run: @escaping @MainActor () async throws -> ProjectStatusRecord,
                       then done: @escaping @MainActor () async -> Void = {}) {
        saving = true
        actionError = nil
        Task { @MainActor in
            defer { saving = false }
            do {
                status = try await run()
                await done()
            } catch {
                actionError = errorText(error)
            }
        }
    }

    private func setState(_ state: String) {
        if state == "done" {
            doneProof = ""
            return
        }
        let id = projectId
        apply({ try await BotProjectClient.shared.patchStatus(projectId: id, state: state) })
    }

    private func confirmDone() {
        let proof = (doneProof ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        let id = projectId
        apply({
            try await BotProjectClient.shared.patchStatus(projectId: id, state: "done", done: true, proofUrl: proof.isEmpty ? nil : proof)
        }, then: { doneProof = nil })
    }

    private func saveSection(_ key: String) {
        let text = draft
        let id = projectId
        apply({ try await BotProjectClient.shared.patchStatus(projectId: id, section: key, text: text) },
              then: { editing = nil })
    }

    private func submitClose(reopen: Bool) {
        let id = projectId
        let outcomeText = outcome
        let lessonsText = lessons
        let changed = onLifecycleChanged
        apply({
            try await BotProjectClient.shared.closeProject(projectId: id, outcome: outcomeText, lessons: lessonsText, reopen: reopen)
        }, then: {
            closing = false
            await changed?()
        })
    }
}
