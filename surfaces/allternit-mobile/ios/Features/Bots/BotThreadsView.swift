import SwiftUI

/// Threads on the phone (allternit-ai src/components/dispatch/
/// FabricThreadsPage.tsx → ThreadsPanel): every bot's threads grouped by
/// what they need — Waiting on you, Working, Queued, Idle, Resolved — or one
/// bot's threads from its page. Polls every 15s like the web.
struct BotThreadsView: View {
    let botId: String?

    @ObservedObject private var store = BotModeStore.shared
    @ObservedObject private var colors = BotColorStore.shared

    var body: some View {
        BotThreadsOverview(botId: botId)
            // One bot's threads wear its colour; all threads stay neutral.
            .background { BotWashedBackground(color: .some(colors.hex(for: botId.flatMap { store.bot($0) }))).ignoresSafeArea() }
            .claimsBotTint(botId)
            .navigationTitle(botId.flatMap { store.bot($0)?.botDisplayName } ?? "Threads")
            .navigationBarTitleDisplayMode(.inline)
    }
}

/// The threads overview with the List · Grid · Deck switch (web
/// BotThreadsOverview, SessionOverview): the Threads screen, the Threads
/// sheet on the Bots home and a bot chat's Threads tab. Rows and cards open
/// through `onOpen`, or the navigator.
struct BotThreadsOverview: View {
    let botId: String?
    var title = "Threads"
    var onOpen: ((BotThread) -> Void)? = nil

    @ObservedObject private var store = BotModeStore.shared
    @ObservedObject private var colors = BotColorStore.shared
    @EnvironmentObject private var navigator: BotNavigator
    /// List · Grid · Deck, like the web's Threads tab (BotThreadsOverview).
    @AppStorage("allternit.session-overview.layout.bot-threads") private var layoutRaw = OverviewLayout.list.rawValue

    private var layout: OverviewLayout { OverviewLayout(stored: layoutRaw) ?? .list }
    @State private var searching = false
    @State private var query = ""

    /// The open threads as cards; resolved ones stay out (BotThreadsOverview).
    private var cards: [OverviewCardItem] {
        let all = botId.map { id in store.threads.filter { $0.botId == id } } ?? store.threads
        let needle = query.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return all.filter { !$0.incognito && $0.group != "resolved" && !$0.isMainChat }
            .filter { needle.isEmpty || $0.displayTitle.lowercased().contains(needle) }
            .sorted(by: BotModeStore.threadOrder)
            .map { thread in
                let tone: OverviewCardItem.Tone = {
                    switch thread.group {
                    case "waiting": return .waiting
                    case "working": return .working
                    default: return .idle
                    }
                }()
                return OverviewCardItem(
                    id: thread.id,
                    title: thread.displayTitle,
                    group: botId == nil ? store.bot(thread.botId)?.botDisplayName : nil,
                    status: tone == .idle ? (thread.group == "queued" ? "Queued" : nil) : BotThreadGroup(rawValue: thread.group)?.title,
                    tone: tone,
                    preview: thread.statusLine,
                    meta: BotTime.relative(thread.lastActivityAt),
                    footer: thread.progressLabel
                )
            }
    }

    private func open(_ thread: BotThread) {
        if let onOpen { onOpen(thread) } else { navigator.openThread(thread) }
    }

    var body: some View {
        ScrollView {
            let waiting = botId.map { store.waitingCount(for: $0) } ?? store.waitingCount
            HStack(alignment: .bottom) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(title)
                        .font(.system(size: 21, weight: .semibold, design: .serif))
                        .foregroundColor(Color("TextPrimary"))
                    Text(waiting == 0 ? "Nothing is waiting on you."
                         : waiting == 1 ? "1 thread is waiting on you." : "\(waiting) threads are waiting on you.")
                        .font(.system(size: 13))
                        .foregroundColor(Color("TextSecondary"))
                }
                Spacer()
                ProjectsPill(searching: $searching, filtersActive: false, searchLabel: "Search threads",
                             filterLabel: "Layout") {
                    OverviewLayoutSwitch(raw: $layoutRaw, fallback: .list).padding(12)
                }
            }
            .padding(.horizontal, 16)
            .padding(.top, 16)
            .padding(.bottom, 4)
            if searching || !query.isEmpty {
                ProjectsSearchField(query: $query, placeholder: "Search threads")
            }
            if cards.isEmpty {
                if let error = store.threadsError, !store.isLoadingThreads {
                    FriendlyStateView(style: .error, icon: "exclamationmark.triangle", title: "Couldn't load threads",
                                      message: error, actionTitle: "Retry", action: { Task { await store.refreshThreads() } })
                } else {
                if store.isLoadingThreads {
                    Text("Loading threads…")
                        .font(.system(size: 13))
                        .foregroundColor(Color("TextTertiary"))
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, 24)
                } else {
                    FriendlyStateView(title: "No open threads. Start one from the composer.", art: .envelope, size: .panel)
                        .padding(.vertical, 24)
                }
                }
            } else {
                let accent = colors.hex(for: botId.flatMap { store.bot($0) }).map { Color(hex: $0) } ?? Theme.accentChat
                OverviewCards(items: cards, layout: layout, accent: accent) { item in
                    if let thread = store.threads.first(where: { $0.id == item.id }), let bot = store.bot(thread.botId), botId == nil {
                        BotStatusAvatar(bot: bot, size: layout.faceSize, tiled: true)
                    }
                } onOpen: { item in
                    if let thread = store.threads.first(where: { $0.id == item.id }) { open(thread) }
                }
                .padding(.vertical, 8)
            }
        }
        .refreshable { await store.refreshThreads() }
        .task {
            await store.refreshThreads()
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 15_000_000_000)
                await store.refreshThreads()
            }
        }
    }
}

/// The Threads panel (components/threads/ThreadsPanel.tsx): a serif greeting
/// with what waits on you, then collapsible groups with counts; Resolved
/// starts folded. Rows open through `onOpen`.
struct BotThreadsPanel: View {
    /// One bot's threads (its avatar is then hidden), or every bot's.
    let botId: String?
    var greeting: String? = "Threads"
    /// Threads to show instead of the store's (a project's).
    var threadsOverride: [BotThread]? = nil
    let onOpen: (BotThread) -> Void
    /// Resolved rows get a Reopen (ThreadsPanel `onReopen`).
    var onReopen: ((BotThread) -> Void)? = nil
    /// An approval landed; reload the list (default: the store's threads).
    var onChanged: (() async -> Void)? = nil

    @ObservedObject private var store = BotModeStore.shared
    @State private var collapsed: Set<String> = ["resolved"]

    private var threads: [BotThread] {
        let all = threadsOverride ?? (botId.map { id in store.threads.filter { $0.botId == id } } ?? store.threads)
        return all.filter { !$0.incognito }.sorted(by: BotModeStore.threadOrder)
    }

    private func waitingLine(_ count: Int) -> String {
        if count == 0 { return "Nothing is waiting on you." }
        return count == 1 ? "1 thread is waiting on you." : "\(count) threads are waiting on you."
    }

    var body: some View {
        let rows = threads
        // Review-status threads get their own "Ready for review" group.
        let grouped = Dictionary(grouping: rows) { $0.status == "review" && $0.group != "resolved" ? "review" : $0.group }
        VStack(alignment: .leading, spacing: 0) {
            if let greeting {
                VStack(alignment: .leading, spacing: 2) {
                    Text(greeting)
                        .font(.system(size: 21, weight: .semibold, design: .serif))
                        .foregroundColor(Color("TextPrimary"))
                    Text(waitingLine(rows.filter(\.isWaitingOnYou).count))
                        .font(.system(size: 13))
                        .foregroundColor(Color("TextSecondary"))
                }
                .padding(.horizontal, 16)
                .padding(.top, 16)
                .padding(.bottom, 8)
            }
            if rows.isEmpty {
                if store.isLoadingThreads && threadsOverride == nil {
                    ProgressView().frame(maxWidth: .infinity).padding(.vertical, 24)
                } else if let error = store.threadsError, threadsOverride == nil {
                    FriendlyStateView(style: .error, icon: "exclamationmark.triangle", title: "Couldn't load threads",
                                      message: error, actionTitle: "Retry", action: { Task { await store.refreshThreads() } })
                } else {
                    FriendlyStateView(title: "No threads yet. Start one from the composer.", art: .envelope, size: .panel)
                        .padding(.horizontal, 16)
                        .padding(.vertical, 24)
                }
            }
            ForEach(BotThreadGroup.allCases, id: \.self) { group in
                if let items = grouped[group.rawValue], !items.isEmpty {
                    section(group, items)
                }
            }
        }
    }

    private func section(_ group: BotThreadGroup, _ items: [BotThread]) -> some View {
        let folded = collapsed.contains(group.rawValue)
        return VStack(alignment: .leading, spacing: 2) {
            Button {
                withAnimation(.easeOut(duration: 0.16)) {
                    if folded { collapsed.remove(group.rawValue) } else { collapsed.insert(group.rawValue) }
                }
            } label: {
                HStack(spacing: 6) {
                    Image(systemName: "chevron.down")
                        .font(.system(size: 10, weight: .semibold))
                        .rotationEffect(.degrees(folded ? -90 : 0))
                    Text(group.title)
                        .font(.system(size: 12, weight: .semibold))
                        .foregroundColor(Color("TextPrimary"))
                    Text("\(items.count)")
                        .font(.system(size: 12, weight: .medium))
                        .foregroundColor(Color("TextTertiary"))
                    Spacer()
                }
                .foregroundColor(Color("TextPrimary"))
                .padding(.horizontal, 8)
                .padding(.vertical, 4)
                .background(RoundedRectangle(cornerRadius: 6).fill(Color("FillNeutral")))
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("\(group.title), \(items.count)")
            .accessibilityValue(folded ? "Collapsed" : "Expanded")
            if !folded {
                ForEach(items) { thread in
                    VStack(alignment: .leading, spacing: 0) {
                        HStack(spacing: 4) {
                            Button { onOpen(thread) } label: {
                                BotThreadRow(thread: thread, showsBot: botId == nil,
                                             blockedOn: ThreadApprovalLogic.blockedOnTitle(thread, in: threads),
                                             waits: ThreadApprovalLogic.waitTitles(thread, in: threads))
                            }
                            .buttonStyle(.plain)
                            if group == .resolved, let onReopen {
                                Button("Reopen") { onReopen(thread) }
                                    .font(.system(size: 12, weight: .medium))
                                    .foregroundColor(Color("TextPrimary"))
                                    .frame(minHeight: 44)
                                    .contentShape(Rectangle())
                                    .buttonStyle(.plain)
                            }
                        }
                        if thread.awaitsApproval && thread.resultKind == "document" {
                            // A document result is read first: Review opens the thread.
                            HStack {
                                Text("Waiting for your review")
                                    .font(.system(size: 12.5))
                                    .foregroundColor(Theme.statusWarning)
                                Spacer()
                                Button { onOpen(thread) } label: {
                                    Text("Review")
                                        .font(.system(size: 13, weight: .semibold))
                                        .foregroundColor(Color("TextPrimary"))
                                        .padding(.horizontal, 14)
                                        .frame(minHeight: 44)
                                        .background(RoundedRectangle(cornerRadius: 10).fill(Color("FillNeutral")))
                                        .contentShape(Rectangle())
                                }
                                .buttonStyle(.plain)
                                .accessibilityLabel("Review \(thread.displayTitle)")
                            }
                            .padding(.horizontal, 8)
                            .padding(.bottom, 6)
                        } else if thread.awaitsApproval {
                            ThreadApprovalBar(thread: thread, siblings: threads) {
                                if let onChanged { await onChanged() } else { await store.refreshThreads() }
                            }
                            .padding(.horizontal, 8)
                            .padding(.bottom, 6)
                        }
                    }
                }
            }
        }
        .padding(.horizontal, 8)
        .padding(.top, 8)
        .padding(.bottom, 4)
    }
}

enum BotThreadGroup: String, CaseIterable {
    case waiting, review, working, queued, idle, resolved

    var title: String {
        switch self {
        case .waiting: return "Waiting on you"
        case .review: return "Ready for review"
        case .working: return "Working"
        case .queued: return "Queued"
        case .idle: return "Idle"
        case .resolved: return "Resolved"
        }
    }

    var color: Color {
        switch self {
        case .waiting: return Theme.statusWarning
        case .review: return Theme.statusInfo
        case .working: return Theme.statusSuccess
        case .queued: return Theme.statusInfo
        case .idle, .resolved: return Color("TextTertiary")
        }
    }
}

/// One thread row (ThreadsPanel): bot avatar, title, the live status line,
/// the k/n progress and the time.
struct BotThreadRow: View {
    let thread: BotThread
    var showsBot = true
    /// Title of the thread whose approval this one is waiting on, if any.
    var blockedOn: String? = nil
    /// Titles of the other steps this one waits on (result edges).
    var waits: [String] = []

    @ObservedObject private var store = BotModeStore.shared

    /// "Pull request 123, merged, checks passing" for VoiceOver.
    static func prLabel(_ pr: ThreadPrRef) -> String {
        var parts = ["Pull request \(pr.number)"]
        if let state = pr.state { parts.append(state) }
        if let checks = pr.checks, checks != "none" { parts.append("checks \(checks)") }
        return parts.joined(separator: ", ")
    }

    /// The status badge on the avatar: a check when done, a hand when it needs
    /// you, a dotted ring while it works. Nothing for idle.
    private var badge: String? {
        if thread.awaitsApproval || thread.group == "waiting" { return "hand.raised.fill" }
        switch thread.status {
        case "done": return "checkmark"
        case "failed": return "exclamationmark"
        case "working": return "circle.dotted"
        default: return nil
        }
    }

    var body: some View {
        let bot = store.bot(thread.botId)
        let group = BotThreadGroup(rawValue: thread.group) ?? .idle
        HStack(spacing: 8) {
            ZStack(alignment: .bottomTrailing) {
                if showsBot, let bot {
                    BotAvatarView(bot: bot, size: 22)
                } else {
                    Circle().fill(group.color).frame(width: 8, height: 8).frame(width: 22)
                }
                if let badge {
                    Image(systemName: badge)
                        .font(.system(size: 6, weight: .bold))
                        .foregroundColor(Color("TextPrimary"))
                        .frame(width: 11, height: 11)
                        .background(Circle().fill(Color("BgPanel")))
                        .overlay(Circle().stroke(Color("BorderSubtle"), lineWidth: 1))
                        .offset(x: 3, y: 3)
                        .accessibilityHidden(true)
                }
            }
            .frame(width: 22, height: 22)
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 6) {
                    if thread.kind == "task" {
                        Text("TASK")
                            .font(.system(size: 9, weight: .semibold))
                            .foregroundColor(Theme.statusInfo)
                            .padding(.horizontal, 4)
                            .padding(.vertical, 1)
                            .background(RoundedRectangle(cornerRadius: 3).fill(Theme.statusInfo.opacity(0.14)))
                    }
                    Text(thread.displayTitle)
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundColor(Color("TextPrimary"))
                        .lineLimit(1)
                }
                if let line = thread.statusLine, !line.isEmpty {
                    Text(line)
                        .font(.system(size: 11.5))
                        .foregroundColor(group == .waiting ? Theme.statusWarning : Color("TextTertiary"))
                        .lineLimit(1)
                }
                if let blockedOn {
                    Text("Waiting for approval of \(blockedOn)")
                        .font(.system(size: 11.5))
                        .foregroundColor(Theme.statusWarning)
                        .lineLimit(1)
                }
                ForEach(waits, id: \.self) { title in
                    Text("Waits for \(title)")
                        .font(.system(size: 11.5))
                        .foregroundColor(Color("TextTertiary"))
                        .lineLimit(1)
                }
            }
            Spacer(minLength: 6)
            HStack(spacing: 8) {
                if let progress = thread.progressLabel {
                    HStack(spacing: 4) {
                        // The thread's progress ring (ThreadProgressRing).
                        ZStack {
                            Circle().stroke(Color("FillNeutral"), lineWidth: 2)
                            Circle()
                                .trim(from: 0, to: CGFloat(thread.progress[0]) / CGFloat(max(thread.progress[1], 1)))
                                .stroke(group.color, style: StrokeStyle(lineWidth: 2, lineCap: .round))
                                .rotationEffect(.degrees(-90))
                        }
                        .frame(width: 13, height: 13)
                        Text(progress)
                    }
                }
                if let pr = thread.prs?.first {
                    HStack(spacing: 2) {
                        Image(systemName: "arrow.triangle.pull")
                        Text("#\(pr.number)")
                    }
                    .accessibilityElement(children: .ignore)
                    .accessibilityLabel(Self.prLabel(pr))
                }
                if let files = thread.artifactCount, files > 0 {
                    Text(files == 1 ? "1 file" : "\(files) files")
                }
                Text(BotTime.relative(thread.lastActivityAt))
            }
            .font(.system(size: 11).monospacedDigit())
            .foregroundColor(Color("TextTertiary"))
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 8)
        .frame(minHeight: 44)
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
    }
}

/// The Tasks tab (web thread-deck/ThreadTasksPanel.tsx): the steps the bot
/// is doing, one folding row per thread with its todo list inside. The open
/// thread comes first; the main chat usually has none of its own, so it lists
/// the bot's threads that do. Tapping a thread or a step opens that thread.
struct BotThreadTasksView: View {
    let bot: AgentRecord
    /// The chat this tab sits in, so its thread leads.
    var currentSessionId: String? = nil
    var onOpen: ((BotThread) -> Void)? = nil

    @ObservedObject private var store = BotModeStore.shared
    @EnvironmentObject private var navigator: BotNavigator
    @State private var folded: Set<String> = []

    private var threads: [BotThread] {
        store.threads
            .filter { $0.botId == bot.id && !$0.incognito && $0.group != "resolved" && !($0.todo ?? []).isEmpty }
            .sorted { a, b in
                let aOpen = a.currentSessionId != nil && a.currentSessionId == currentSessionId
                let bOpen = b.currentSessionId != nil && b.currentSessionId == currentSessionId
                if aOpen != bOpen { return aOpen }
                return BotModeStore.threadOrder(a, b)
            }
    }

    private func open(_ thread: BotThread) {
        if let onOpen { onOpen(thread) } else { navigator.openThread(thread) }
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 8) {
                let rows = threads
                if rows.isEmpty {
                    if store.isLoadingThreads {
                        ProgressView().frame(maxWidth: .infinity).padding(.vertical, 24)
                    } else if let error = store.threadsError {
                        FriendlyStateView(style: .error, icon: "exclamationmark.triangle", title: "Couldn't load tasks",
                                          message: error, actionTitle: "Retry", action: { Task { await store.refreshThreads() } })
                    } else {
                        FriendlyStateView(title: "No tasks yet. When \(bot.botDisplayName) plans work in a thread, its steps show here.", art: .log, size: .panel)
                            .frame(maxWidth: .infinity)
                            .padding(.horizontal, 32)
                            .padding(.vertical, 24)
                    }
                }
                ForEach(rows) { thread in
                    taskGroup(thread)
                }
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 12)
        }
        .refreshable { await store.refreshThreads() }
        .task { await store.refreshThreads() }
    }

    private func taskGroup(_ thread: BotThread) -> some View {
        let steps = thread.todo ?? []
        let done = steps.filter { $0.state == "done" }.count
        let isFolded = folded.contains(thread.id)
        let group = BotThreadGroup(rawValue: thread.group) ?? .idle
        return VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 8) {
                Button {
                    withAnimation(.easeOut(duration: 0.16)) {
                        if isFolded { folded.remove(thread.id) } else { folded.insert(thread.id) }
                    }
                } label: {
                    Image(systemName: "chevron.down")
                        .font(.system(size: 11, weight: .semibold))
                        .rotationEffect(.degrees(isFolded ? -90 : 0))
                        .foregroundColor(Color("TextSecondary"))
                        .frame(width: 32, height: 44)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(isFolded ? "Show steps" : "Hide steps")
                Button { open(thread) } label: {
                    HStack(spacing: 8) {
                        Circle().fill(group.color).frame(width: 7, height: 7)
                        Text(thread.displayTitle)
                            .font(.system(size: 14, weight: .semibold))
                            .foregroundColor(Color("TextPrimary"))
                            .lineLimit(1)
                        Spacer(minLength: 6)
                        Text("\(done)/\(steps.count)")
                            .font(.system(size: 12).monospacedDigit())
                            .foregroundColor(Color("TextTertiary"))
                        Image(systemName: "chevron.right")
                            .font(.system(size: 11, weight: .semibold))
                            .foregroundColor(Color("TextTertiary"))
                    }
                    .frame(minHeight: 44)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("\(thread.displayTitle), \(done) of \(steps.count) done")
                .accessibilityHint("Opens the thread")
            }
            .padding(.trailing, 12)
            if !isFolded {
                ForEach(Array(steps.enumerated()), id: \.offset) { _, step in
                    Button { open(thread) } label: {
                        HStack(alignment: .firstTextBaseline, spacing: 8) {
                            Image(systemName: step.state == "done" ? "checkmark.circle.fill"
                                  : step.state == "active" ? "circle.dotted" : "circle")
                                .font(.system(size: 13))
                                .foregroundColor(step.state == "done" ? Theme.statusSuccess
                                                 : step.state == "active" ? Theme.statusInfo : Color("TextTertiary"))
                            Text(step.text)
                                .font(.system(size: 13, weight: step.state == "active" ? .medium : .regular))
                                .foregroundColor(step.state == "done" ? Color("TextTertiary") : Color("TextPrimary"))
                                .strikethrough(step.state == "done", color: Color("TextTertiary"))
                                .multilineTextAlignment(.leading)
                            Spacer(minLength: 0)
                        }
                        .padding(.leading, 40)
                        .padding(.trailing, 12)
                        .padding(.vertical, 7)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                }
                .padding(.bottom, 6)
            }
        }
        .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Color("BgPanel")))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(Color("BorderSubtle")))
    }
}

/// Approval-gate helpers shared by the thread rows and the open thread screen.
enum ThreadApprovalLogic {
    /// Steps that start after `thread` is approved.
    static func dependentCount(of thread: BotThread, in threads: [BotThread]) -> Int {
        threads.filter { $0.approvalDependencyIds.contains(thread.id) }.count
    }

    /// Titles of unfinished steps this one waits on, except the one a
    /// "Waiting for approval of" line already names.
    static func waitTitles(_ thread: BotThread, in threads: [BotThread]) -> [String] {
        let named = blockedOnTitle(thread, in: threads)
        return (thread.dependsOn ?? []).compactMap { id in
            guard let dep = threads.first(where: { $0.id == id }), dep.status != "done", dep.group != "resolved",
                  dep.displayTitle != named else { return nil }
            return dep.displayTitle
        }
    }

    /// Title of the first thread this one waits on through an approval edge
    /// that still needs the owner's approval.
    static func blockedOnTitle(_ thread: BotThread, in threads: [BotThread]) -> String? {
        for id in thread.approvalDependencyIds {
            if let dep = threads.first(where: { $0.id == id }), dep.awaitsApproval { return dep.displayTitle }
        }
        return nil
    }
}

/// "Waiting for your approval" line plus the Approve button for a thread whose
/// current result an approval edge waits on. `onChanged` reloads the caller's
/// threads; on a 409 it runs too so the current state shows.
struct ThreadApprovalBar: View {
    let thread: BotThread
    var siblings: [BotThread] = []
    let onChanged: () async -> Void

    @State private var busy = false
    @State private var error: String?
    @State private var signInRequired = false

    private var line: String {
        let n = ThreadApprovalLogic.dependentCount(of: thread, in: siblings)
        if n == 0 { return "Waiting for your approval: steps start after this" }
        return "Waiting for your approval: \(n) step\(n == 1 ? "" : "s") start after this"
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(line)
                .font(.system(size: 12.5))
                .foregroundColor(Theme.statusWarning)
                .fixedSize(horizontal: false, vertical: true)
            Button { Task { await approve() } } label: {
                HStack(spacing: 6) {
                    if busy { ProgressView().controlSize(.small) }
                    Text(signInRequired ? "Sign in to approve" : "Approve")
                        .font(.system(size: 13, weight: .semibold))
                }
                .frame(maxWidth: .infinity, minHeight: 44)
                .background(RoundedRectangle(cornerRadius: 10).fill(Color("FillNeutral")))
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .foregroundColor(Color("TextPrimary"))
            .disabled(busy || signInRequired)
            .accessibilityLabel("Approve \(thread.displayTitle)")
            if let error {
                Text(error).font(.system(size: 12)).foregroundColor(Theme.statusError)
            }
        }
    }

    private func approve() async {
        guard !busy else { return }
        busy = true
        error = nil
        defer { busy = false }
        do {
            try await ThreadsClient.shared.approveResult(threadId: thread.id, resultRevision: thread.resultRevision ?? 0)
        } catch APIError.httpError(let status, let message) where status == 403 {
            if (message ?? "").contains("signed-in owner") { signInRequired = true } else { error = "Only the owner can approve this step." }
            return
        } catch APIError.httpError(let status, _) where status == 409 {
            error = "This result changed. Check the latest and approve again."
        } catch {
            self.error = "Couldn't approve. Try again."
            return
        }
        await onChanged()
    }
}
