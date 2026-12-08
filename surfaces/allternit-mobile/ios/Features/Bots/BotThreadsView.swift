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
        if botId == nil {
            // Every bot's threads: the Bot sessions view (batch 2), the Bots
            // home's Sessions icon opens it.
            BotSessionsScreen()
        } else {
            oneBot
        }
    }

    private var oneBot: some View {
        BotThreadsOverview(botId: botId, title: botId.flatMap { store.bot($0)?.botDisplayName } ?? "Threads",
                           showsTitleRow: false, dockChrome: .navigationBar)
            // One bot's threads wear its colour; all threads stay neutral.
            .background { BotWashedBackground(color: .some(colors.hex(for: botId.flatMap { store.bot($0) }))).ignoresSafeArea() }
            .claimsBotTint(botId)
    }
}

/// Bot sessions (SPEC batch 2 section 2): the standard header with ‹ back
/// and the capsule Search · Filter · View over every bot's open threads.
/// Same screen type as Code sessions and Home's Sessions view.
struct BotSessionsScreen: View {
    @Environment(\.dismiss) private var dismiss
    @State private var searching = false
    @State private var query = ""
    /// nil = every status; else a thread group ("waiting", "working", "queued", "idle").
    @State private var status: String? = nil
    @AppStorage("allternit.session-overview.layout.bot-threads") private var layoutRaw = OverviewLayout.list.rawValue

    /// The Filter menu's thread groups; the bot chat's Threads and Tasks tabs use them too.
    static let statuses: [(id: String?, label: String, icon: String)] = [
        (nil, "All", "tray.full"), ("waiting", "Waiting on you", "hand.raised"),
        ("working", "Working", "circle.dashed"), ("queued", "Queued", "clock"), ("idle", "Idle", "moon"),
    ]

    private var searchOpen: Bool { searching || !query.isEmpty }

    var body: some View {
        // The block title BOT SESSIONS docks into the header, 12 pt after ‹, and stops
        // left of the capsule (same setup as Code sessions).
        BotThreadsOverview(botId: nil, title: "Sessions", showsTitleRow: false,
                           externalQuery: query, statusFilter: status,
                           // The docking title's layer starts at the status bar; the header row (44 pt) sits right under it.
                           dockChrome: .overlayBelowStatusBar(barOffset: PhoneHeaderMetrics.barHeight / 2,
                                                              leading: CodeGlassRoundButton.dockLeading))
            .safeAreaInset(edge: .top, spacing: 0) { Color.clear.frame(height: searchOpen ? 0 : PhoneHeaderMetrics.barHeight + 4) }
            .dockTrailingReserve(PhoneHeaderMetrics.capsuleWidth(icons: 3) + 12)
            .background(Color("BgPrimary").ignoresSafeArea())
            .toolbar(.hidden, for: .navigationBar)
            // One header: this screen's own back + capsule row, no system back button above it.
            .navigationBarBackButtonHidden(true)
            .overlay(alignment: .top) {
                // The top search field takes this row's place while it is open.
                if !searchOpen {
                    // No bar fill: the docked title is drawn behind this row, as in Code sessions.
                    HStack(spacing: 8) {
                        PhoneBackButton(label: "Back to Bots") { dismiss() }
                        Spacer()
                        PhoneHeaderCapsule {
                            PhoneCapsuleIcon(systemName: "magnifyingglass", label: "Search bot sessions") { searching = true }
                            Menu {
                                ForEach(Self.statuses, id: \.label) { option in
                                    Button { status = option.id } label: {
                                        if status == option.id { Label(option.label, systemImage: "checkmark") }
                                        else { Label(option.label, systemImage: option.icon) }
                                    }
                                }
                            } label: {
                                Image(systemName: "slider.horizontal.3")
                                    .font(.system(size: 17))
                                    .foregroundColor(Color("TextPrimary"))
                                    .frame(width: PhoneHeaderMetrics.capsuleIcon, height: PhoneHeaderMetrics.barHeight)
                                    .overlay(alignment: .topTrailing) {
                                        if status != nil { PhoneRoundDot().offset(x: -7, y: 9) }
                                    }
                                    .contentShape(Rectangle())
                            }
                            .accessibilityLabel("Filter bot sessions")
                            PhoneViewButton(raw: $layoutRaw, fallback: .list)
                        }
                    }
                    .padding(.horizontal, 12)
                }
            }
            .phoneTopSearch(active: $searching, query: $query, placeholder: "Search bot sessions")
    }
}

/// The threads overview with the List · Grid · Deck switch (web
/// BotThreadsOverview, SessionOverview): the Threads screen, the Threads
/// sheet on the Bots home and a bot chat's Threads tab. Rows and cards open
/// through `onOpen`, or the navigator.
struct BotThreadsOverview: View {
    let botId: String?
    var title = "Threads"
    /// false: the screen's own header holds search and View (Bot sessions).
    var showsTitleRow = true
    /// The screen's search text when it owns the search field.
    var externalQuery: String? = nil
    /// Only threads in this group ("waiting", "working", ...); nil = all open.
    var statusFilter: String? = nil
    var onOpen: ((BotThread) -> Void)? = nil
    /// Bot sessions: the big block title that docks into the header row as the
    /// list scrolls (same setup as Code sessions). nil = a plain ScrollView.
    var dockChrome: DockChrome? = nil
    /// With `dockChrome`: the rest-row capsule, the docking callback and the
    /// backdrop (a bot chat's Threads tab). Default: none.
    var dockOptions = DockPageOptions()
    /// The layouts this screen offers; a stored layout outside them shows as
    /// Grid (else the first). The bot chat's Threads tab offers List and Grid:
    /// a Deck card is 384 pt tall, so a lone thread filled the tab (FEEDBACK 101).
    var layoutOptions: [OverviewLayout] = OverviewLayout.allCases

    @ObservedObject private var store = BotModeStore.shared
    @ObservedObject private var colors = BotColorStore.shared
    @EnvironmentObject private var navigator: BotNavigator
    /// List · Grid · Deck, like the web's Threads tab (BotThreadsOverview).
    @AppStorage("allternit.session-overview.layout.bot-threads") private var layoutRaw = OverviewLayout.list.rawValue

    private var layout: OverviewLayout {
        let stored = OverviewLayout(stored: layoutRaw) ?? .list
        if layoutOptions.contains(stored) { return stored }
        return layoutOptions.contains(.grid) ? .grid : (layoutOptions.first ?? .list)
    }
    @State private var searching = false
    @State private var query = ""
    @State private var isConnectPresented = false

    /// The threads call failed because the account has no computer (or the
    /// compute gate refused): an empty list, not an error.
    private func needsComputer(_ message: String) -> Bool {
        let lowered = message.lowercased()
        return message == CalmCopy.computeRequired || lowered.contains("connect a computer")
            || lowered.contains("no computer")
    }

    /// The open threads as cards; resolved ones stay out (BotThreadsOverview).
    private var cards: [OverviewCardItem] {
        let all = botId.map { id in store.threads.filter { $0.botId == id } } ?? store.threads
        let needle = (externalQuery ?? query).trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return all.filter { !$0.incognito && $0.group != "resolved" && !$0.isMainChat }
            .filter { statusFilter == nil || $0.group == statusFilter }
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

    private var waitingLine: String {
        let waiting = botId.map { store.waitingCount(for: $0) } ?? store.waitingCount
        return waiting == 0 ? "Nothing is waiting on you."
            : waiting == 1 ? "1 thread is waiting on you." : "\(waiting) threads are waiting on you."
    }

    var body: some View {
        Group {
            if let dockChrome {
                DockingTitleScrollView(title: title, description: waitingLine, chrome: dockChrome,
                                       options: dockOptions) {
                    VStack(spacing: 0) { content }
                }
            } else {
                ScrollView { content }
            }
        }
        .refreshable { await store.refreshThreads() }
        .sheet(isPresented: $isConnectPresented) { ConnectComputerSheet() }
        .task {
            await store.refreshThreads()
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 15_000_000_000)
                await store.refreshThreads()
            }
        }
    }

    @ViewBuilder
    private var content: some View {
        Group {
            let waiting = botId.map { store.waitingCount(for: $0) } ?? store.waitingCount
            if showsTitleRow {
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
            } else if dockChrome == nil {
                // Bot sessions: what waits on you, under the header.
                Text(waiting == 0 ? "Nothing is waiting on you."
                     : waiting == 1 ? "1 thread is waiting on you." : "\(waiting) threads are waiting on you.")
                    .font(.system(size: 13))
                    .foregroundColor(Color("TextSecondary"))
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 16)
                    .padding(.top, 8)
            }
            if cards.isEmpty {
                if let error = store.threadsError, !store.isLoadingThreads, needsComputer(error) {
                    // No computer: the same quiet empty list as the Bots home, with one
                    // line to connect, never a page-blocking state.
                    VStack(alignment: .leading, spacing: 0) {
                        Text("No bot sessions yet")
                            .font(.system(size: 15))
                            .foregroundColor(Color("TextTertiary"))
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .frame(minHeight: 52, alignment: .leading)
                        Button { isConnectPresented = true } label: {
                            HStack(spacing: 8) {
                                Image(systemName: "desktopcomputer").font(.system(size: 15))
                                Text("Connect a computer").font(.system(size: 15, weight: .medium))
                                Spacer()
                                Image(systemName: "chevron.right").font(.system(size: 12, weight: .semibold))
                                    .foregroundColor(Color("TextTertiary"))
                            }
                            .foregroundColor(Color("TextPrimary"))
                            .frame(minHeight: 44)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel("Connect a computer")
                    }
                    .padding(.horizontal, 16)
                    .padding(.top, 8)
                } else if let error = store.threadsError, !store.isLoadingThreads {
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
    /// Set when the page is its own screen: the dot-word title that docks.
    var dockTitle: String? = nil
    /// With `dockTitle`: where it docks (default the nav bar) and the
    /// opt-in extras (a bot chat's Tasks tab: overlay header, capsule, backdrop).
    var dockChrome: DockChrome = .navigationBar
    var dockOptions = DockPageOptions()
    /// With `dockTitle`: "k of n steps done." under the title.
    var showsProgressLine = false
    /// Search text: a thread's title or any of its steps.
    var query: String = ""
    /// Only threads in this group ("waiting", "working", ...); nil = all.
    var statusFilter: String? = nil
    /// The Tasks tab's Layout control: every thread's steps folded (true) or
    /// shown. A tap on one thread's chevron still flips just that one.
    var stepsFolded = false
    /// List · Grid · Deck: list = stacked groups, grid = two columns, deck = tall
    /// full-width cards with every step shown.
    var layout: OverviewLayout = .list

    @ObservedObject private var store = BotModeStore.shared
    @EnvironmentObject private var navigator: BotNavigator
    /// Threads whose fold differs from `stepsFolded`.
    @State private var flipped: Set<String> = []

    private var threads: [BotThread] {
        let needle = query.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return store.threads
            .filter { $0.botId == bot.id && !$0.incognito && $0.group != "resolved" && !($0.todo ?? []).isEmpty }
            .filter { statusFilter == nil || $0.group == statusFilter }
            .filter { thread in
                needle.isEmpty || thread.displayTitle.lowercased().contains(needle)
                    || (thread.todo ?? []).contains { $0.text.lowercased().contains(needle) }
            }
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
        Group {
            if let dockTitle {
                DockingTitleScrollView(title: dockTitle, description: showsProgressLine ? progressLine : nil,
                                       chrome: dockChrome, options: dockOptions) { tasksColumn }
            } else {
                ScrollView { tasksColumn }
            }
        }
        .refreshable { await store.refreshThreads() }
        .task { await store.refreshThreads() }
        .onChange(of: stepsFolded) { _, _ in flipped = [] }
    }

    /// "k of n steps done." over the threads shown; nil when there are none.
    private var progressLine: String? {
        let steps = threads.flatMap { $0.todo ?? [] }
        guard !steps.isEmpty else { return nil }
        let done = steps.filter { $0.state == "done" }.count
        return "\(done) of \(steps.count) steps done."
    }

    private var tasksColumn: some View {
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
                switch layout {
                case .list:
                    ForEach(rows) { thread in taskGroup(thread) }
                case .grid:
                    LazyVGrid(columns: [GridItem(.flexible(), spacing: 8, alignment: .top),
                                        GridItem(.flexible(), spacing: 8, alignment: .top)], spacing: 8) {
                        ForEach(rows) { thread in taskGroup(thread) }
                    }
                case .deck:
                    ForEach(rows) { thread in
                        taskGroup(thread, forceOpen: true)
                            .frame(maxWidth: .infinity, minHeight: 280, alignment: .top)
                    }
                }
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 12)
    }

    private func taskGroup(_ thread: BotThread, forceOpen: Bool = false) -> some View {
        let steps = thread.todo ?? []
        let done = steps.filter { $0.state == "done" }.count
        let isFolded = !forceOpen && (stepsFolded != flipped.contains(thread.id))
        let group = BotThreadGroup(rawValue: thread.group) ?? .idle
        return VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 8) {
                Button {
                    withAnimation(.easeOut(duration: 0.16)) {
                        if flipped.contains(thread.id) { flipped.remove(thread.id) } else { flipped.insert(thread.id) }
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
