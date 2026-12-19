import SwiftUI

/// Code threads have one screen: `CodeSessionsOverview`.
/// The Code header's sessions button: a task list, opening the sessions
/// overview (open threads, and the way to Terminal and Shell).
/// Home and Bots use the same icon for their sessions views (batch 2).
struct CodeSessionsButton: View {
    var tint: Color = Color("TextPrimary")
    var label: String = "Code sessions"
    let action: () -> Void

    var body: some View {
        Button {
            Haptics.light()
            action()
        } label: {
            Image(systemName: "checklist")
                .font(.system(size: 18))
                .foregroundColor(tint)
                .frame(width: PhoneHeaderMetrics.capsuleIcon, height: PhoneHeaderMetrics.barHeight)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
        .accessibilityIdentifier("phoneSessionsButton")
    }
}

struct MessageRecordPreview: Identifiable, Equatable {
    let id: String
    let text: String
    let isUser: Bool
}

// MARK: - Code sessions view (phone calm I9)

/// Which screen the Code sessions view shows.
enum CodeSessionsScreen: Equatable {
    case sessions, scheduled, start
}

/// Where the Code sessions view opens (DEBUG launch arguments set these).
struct CodeSessionsOpening: Equatable {
    var screen: CodeSessionsScreen = .sessions
    var filter: CodeSessionFilter = .all
    /// Open the first computer's device sheet once the list is read.
    var deviceSheet = false
    var connectSheet = false
}

/// The ONE Code sessions screen (brief item 7, contract C6; web
/// `PhoneCodeSessionsView`). Code home's top-right icon and the drawer entry
/// both open this, zoomed out of the icon (CodeModeView). Top right: plain
/// search and Filter icons (G1). Search is the shared top field; Filter is
/// the shared `PhoneFilterMenu` with Status (with counts), Show: Scheduled
/// tasks and View (List · Grid · Deck). It shows:
/// - Computers (`RuntimeRelayStore`, the list the chip reads), + opens the
///   connect kit with its pair paths. A row opens the device sheet.
/// - Sessions with their C6 status icon (spinner Working, hand Needs input,
///   eye Ready for review, check Done) and the unread dot. Opening one goes
///   to Code, where `CodeModeView.open` clears Ready for review (9a).
/// - Terminal sessions: every Allternit terminal on the computer with its
///   last screen rows and the agent's state read off them (web
///   terminal-overview.ts). A row opens that exact terminal.
/// - On your computer: Claude Code and other CLI sessions running outside
///   Allternit, with Move here / Open a copy / New session here
///   (`OnYourComputerRow`). Both come from `TerminalSessionsStore`, polled
///   only while this screen is up and the app is active, and are hidden on a
///   runtime without the routes.
/// - The dark "+ New session" pill: the start screen (`CodeStartScreen`).
struct CodeSessionsOverview: View {
    /// Every Code-surface session, archived ones too.
    let sessions: [AgentSession]
    let folder: CodeFolderInfo?
    var opening = CodeSessionsOpening()
    let onClose: () -> Void
    let onOpenSession: (AgentSession) -> Void
    let onArchive: (AgentSession) -> Void
    /// Hold-to-delete on archived sessions; nil hides it.
    var onDelete: ((AgentSession) -> Void)? = nil
    let onStart: (String) -> Void
    let onRefresh: () async -> Void
    /// Opens a terminal on the computer by its session id (and title) in
    /// the Code terminal. nil hides the terminal sections.
    var onOpenTerminal: ((String, String) -> Void)? = nil
    /// Owned by the Code screen, not this sheet, so a Move keeps being followed
    /// (and opens its terminal) after the sheet closes. This view only starts
    /// and stops its polling with its own visibility.
    let terminalSessions: TerminalSessionsStore

    @Environment(\.scenePhase) private var scenePhase
    @ObservedObject private var relay = RuntimeRelayStore.shared
    @ObservedObject private var shellSessions = ShellSessionsStore.shared
    @ReducedMotion private var reduced
    @State private var activityError: String?

    private func changeActivity(_ session: AgentSession, snoozed: Bool, completed: Bool) {
        Task {
            do {
                try await CodeSessionsClient().activity(sessionId: session.id, snoozed: snoozed, completed: completed)
                activityError = nil
                await onRefresh()
            } catch { activityError = error.localizedDescription }
        }
    }

    @ViewBuilder private func activityActions(_ session: AgentSession) -> some View {
        if !session.completed {
            Menu("Auto-settle") {
                ForEach(["manual", "idle", "merge"], id: \.self) { rule in
                    let label = rule == "idle" ? "After 7 idle days" : rule == "merge" ? "When all linked PRs merge" : "Off"
                    Button(((session.settleRule ?? "manual") == rule ? "✓ " : "") + label) {
                        Task {
                            do {
                                try await CodeSessionsClient().metadata(session.id, ["settleRule": rule])
                                activityError = nil
                                await onRefresh()
                            } catch { activityError = error.localizedDescription }
                        }
                    }
                }
            }
            Button(session.snoozed ? "Wake session" : "Snooze session") {
                changeActivity(session, snoozed: !session.snoozed, completed: false)
            }
        }
        Button(session.completed ? "Reopen session" : "Settle session") {
            changeActivity(session, snoozed: false, completed: !session.completed)
        }
    }

    @State private var screen: CodeSessionsScreen = .sessions
    @State private var filter: CodeSessionFilter = .all
    @AppStorage("allternit.code.sessions-layout") private var layoutRaw = "list"
    @State private var query = ""
    @State private var searching = false
    @State private var filterOpen = false
    @State private var previews: [String: [MessageRecordPreview]] = [:]
    @State private var chatPhaseTick = 0
    @State private var sheet: Sheet? = nil
    @State private var didApplyOpening = false

    enum Sheet: Identifiable, Equatable {
        case connect
        case device(String)
        var id: String {
            switch self {
            case .connect: return "connect"
            case .device(let id): return "device-\(id)"
            }
        }
    }

    @ViewBuilder private func activityRows(_ items: [AgentSession]) -> some View {
        switch layout {
        case .list:
            ForEach(items) { session in
                sessionRow(session)
            }
        case .grid:
            LazyVGrid(columns: [GridItem(.flexible(), spacing: 12), GridItem(.flexible(), spacing: 12)], spacing: 12) {
                ForEach(items) { sessionCell($0, tall: false) }
            }
            .padding(.vertical, 4)
            .plainCodeRow()
        case .deck:
            // Whole cards that wrap and scroll down (Desktop 12-02).
            LazyVGrid(columns: OverviewDeck.wrapColumns, spacing: 12) {
                ForEach(items) { sessionCell($0, tall: true).frame(width: OverviewDeck.sessionWidth, height: OverviewDeck.sessionHeight) }
            }
            .padding(.vertical, 8)
            .plainCodeRow()
        }
    }

    private func status(_ session: AgentSession) -> CodeSessionFilterStatus {
        codeSessionFilterStatus(session, streaming: shellSessions.isStreaming(session.id))
    }

    private var screenAnimation: Animation {
        reduced ? Motion.fade : .spring(response: 0.34, dampingFraction: 0.88)
    }

    var body: some View {
        ZStack {
            Color("BgPrimary").ignoresSafeArea()
            switch screen {
            case .sessions:
                sessionsScreen
                    .transition(.opacity)
            case .scheduled:
                CodeScheduledScreen(onBack: { go(.sessions) })
                    .transition(reduced ? .opacity : .move(edge: .trailing).combined(with: .opacity))
            case .start:
                CodeStartScreen(folder: folder,
                                onBack: { go(.sessions) },
                                onConnect: { sheet = .connect },
                                onStart: onStart)
                    .transition(reduced ? .opacity : .scale(scale: 0.96, anchor: .bottom).combined(with: .opacity))
            }
        }
        .accessibilityAddTraits(.isModal)
        .sheet(item: $sheet) { sheet in
            switch sheet {
            case .connect:
                ConnectComputerSheet(showsPairPaths: true)
                    .presentationDragIndicator(.visible)
            case .device(let id):
                if let device = relay.devices.first(where: { $0.id == id }) {
                    CodeDeviceSheet(
                        device: device,
                        isActive: relay.activeRuntimeId == id,
                        folder: folder,
                        sessions: activeSessions,
                        status: status,
                        onOpen: { session in
                            self.sheet = nil
                            onOpenSession(session)
                        },
                        onNewSession: {
                            if device.isOnline { relay.select(device.id) }
                            self.sheet = nil
                            go(.start)
                        }
                    )
                    .presentationDetents([.medium, .large])
                    .presentationDragIndicator(.visible)
                }
            }
        }
        .task {
            await relay.refresh()
            applyOpening()
        }
    }

    private func go(_ next: CodeSessionsScreen) {
        withAnimation(screenAnimation) { screen = next }
    }

    /// Sessions running or waiting on the computer Code runs on.
    private var activeSessions: [AgentSession] {
        sessions.filter {
            let s = status($0)
            return s == .working || s == .needsInput
        }
    }

    private func applyOpening() {
        guard !didApplyOpening else { return }
        didApplyOpening = true
        screen = opening.screen
        filter = opening.filter
        if opening.connectSheet {
            sheet = .connect
        } else if opening.deviceSheet, let first = relay.activeDevice ?? relay.devices.first {
            sheet = .device(first.id)
        }
    }

    // MARK: Sessions screen

    private var layout: OverviewLayout { OverviewLayout(stored: layoutRaw) ?? .list }

    private var searchOpen: Bool { searching || !query.isEmpty }

    private var sessionsScreen: some View {
        let result = filterCodeSessionRows(sessions, filter: filter, status: status)
        let q = query.trimmingCharacters(in: .whitespaces).lowercased()
        let items = q.isEmpty ? result.items : result.items.filter { ($0.name ?? "").lowercased().contains(q) }
        return ZStack(alignment: .top) {
            // The block title docks into the header, 12 pt after the back button, as the list scrolls (A1).
            DockingTitleList(title: "Sessions",
                             // A full-screen cover: the title's frame starts at the status bar and the header
                             // row (8 pt padding + a 44 pt button) is centred 30 pt under it. A fixed 30
                             // put the resting title under the back button.
                             chrome: .overlayBelowStatusBar(barOffset: 30, leading: CodeGlassRoundButton.dockLeading)) {
                if let activityError { Text(activityError).foregroundStyle(.secondary) }
                computersSection
                if onOpenTerminal != nil {
                    terminalsSection
                    onYourComputerSection
                }
                Section {
                    if items.isEmpty {
                        // One "New session" button: the floating one at the bottom (same as Projects).
                        VStack(spacing: 12) {
                            FriendlyStateView(title: q.isEmpty ? filter.emptyText : "No code sessions match.", art: .search, size: .panel)
                        }
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, 16)
                        .plainCodeRow()
                    } else {
                        ForEach(["Needs you", "Working", "Active", "Snoozed", "Settled", "Archived"], id: \.self) { group in
                            let rows = items.filter { session in
                                switch status(session) {
                                case .needsInput: return group == "Needs you"
                                case .readyForReview, .idle, .done:
                                    if session.completed { return group == "Settled" }
                                    if session.snoozed { return group == "Snoozed" }
                                    return group == (status(session) == .readyForReview ? "Needs you" : "Active")
                                case .working: return group == "Working"
                                case .archived: return group == "Archived"
                                }
                            }
                            if !rows.isEmpty {
                                sectionLabel(group).plainCodeRow()
                                activityRows(rows)
                            }
                        }
                    }
                } header: {
                    sectionLabel(filter == .all ? "Sessions" : "Sessions · \(filter.label)")
                }
                Color.clear.frame(height: 72).plainCodeRow()
            }
            .safeAreaInset(edge: .top, spacing: 0) { Color.clear.frame(height: searchOpen ? 0 : 60) }
            // The docked title stops left of the capsule (12 pt inset + 3 icons).
            .dockTrailingReserve(PhoneHeaderMetrics.capsuleWidth(icons: 3) + 12)
            .scrollDismissesKeyboard(.interactively)
            .refreshable {
                await onRefresh()
                await relay.refresh()
                if onOpenTerminal != nil { await terminalSessions.refresh() }
            }
            .animation(reduced ? nil : .spring(response: 0.3, dampingFraction: 0.86), value: filter)
            // The top search field takes the header's row while it is open.
            if !searchOpen { header }
        }
        .phoneTopSearch(active: $searching, query: $query, placeholder: "Search code")
        .overlay(alignment: .bottom) {
            PhoneNewPill(title: "New session") { go(.start) }
        }
        .overlay {
            if !searchOpen {
                // Drops from the capsule (12 pt inset), right-aligned, under
                // the header row: never over the block title (night N8).
                PhoneFilterMenu(open: $filterOpen, activeIcon: filterIcon(filter), accessibilityLabelText: "Filter code sessions",
                                inHeader: true, headerTrailing: 12) {
                    filterMenuRows(counts: result.counts)
                }
                .padding(.top, 8)
            }
        }
        // Poll the computer's terminals only while this screen is up and the
        // app is in front (web: only while visible).
        .onAppear { terminalSessions.setActive(onOpenTerminal != nil && scenePhase == .active) }
        .onDisappear { terminalSessions.setActive(false) }
        .onChange(of: scenePhase) { _, phase in
            terminalSessions.setActive(onOpenTerminal != nil && phase == .active)
        }
    }

    // MARK: Terminals on the computer

    @ViewBuilder
    private var terminalsSection: some View {
        let terminals = terminalSessions.terminals
        if terminalSessions.listSupport == .yes, !terminals.isEmpty {
            Section {
                switch layout {
                case .list:
                    ForEach(terminals) { terminal in
                        terminalRow(terminal).plainCodeRow()
                    }
                case .grid:
                    LazyVGrid(columns: [GridItem(.flexible(), spacing: 12), GridItem(.flexible(), spacing: 12)], spacing: 12) {
                        ForEach(terminals) { terminalRow($0) }
                    }
                    .padding(.vertical, 4)
                    .plainCodeRow()
                case .deck:
                    LazyVGrid(columns: OverviewDeck.wrapColumns, spacing: 12) {
                        ForEach(terminals) { terminalRow($0).frame(width: OverviewDeck.sessionWidth, height: 266) }
                    }
                    .padding(.vertical, 8)
                    .plainCodeRow()
                }
            } header: {
                sectionLabel("Terminal sessions")
            }
        }
    }

    private func terminalRow(_ terminal: TerminalListItem) -> some View {
        CodeTerminalPreviewRow(terminal: terminal, layout: layout) {
            onOpenTerminal?(terminal.sessionId, TerminalPreview.title(terminal))
        }
        .holdToDelete("End and delete this terminal?", enabled: true,
                      peek: AnyView(TerminalHoldPreview(title: TerminalPreview.title(terminal),
                                                        rows: TerminalPreview.rows(terminal.preview, title: terminal.title, max: 10)))) {
            let id = terminal.sessionId
            Task { await terminalSessions.closeTerminal(sessionId: id) }
        }
    }

    @ViewBuilder
    private var onYourComputerSection: some View {
        let external = terminalSessions.rowSessions
        if terminalSessions.adoptSupport == .yes, !external.isEmpty {
            Section {
                switch layout {
                case .list:
                    ForEach(external) { session in
                        externalRow(session).plainCodeRow()
                    }
                case .grid:
                    LazyVGrid(columns: [GridItem(.flexible(), spacing: 12), GridItem(.flexible(), spacing: 12)], spacing: 12) {
                        ForEach(external) { externalRow($0) }
                    }
                    .padding(.vertical, 4)
                    .plainCodeRow()
                case .deck:
                    LazyVGrid(columns: OverviewDeck.wrapColumns, spacing: 12) {
                        ForEach(external) { externalRow($0).frame(width: OverviewDeck.sessionWidth) }
                    }
                    .padding(.vertical, 8)
                    .plainCodeRow()
                }
            } header: {
                sectionLabel(onYourComputerTitle)
            }
        }
    }

    private func externalRow(_ session: LiveSession) -> some View {
        OnYourComputerRow(session: session, store: terminalSessions, layout: layout) { id, title in
            onOpenTerminal?(id, title)
        }
        .contextMenu {
            if !session.cwd.isEmpty {
                Button { UIPasteboard.general.string = session.cwd } label: { Label("Copy folder path", systemImage: "doc.on.doc") }
            }
        } preview: {
            TerminalHoldPreview(title: OnYourComputer.displayName(session), rows: OnYourComputer.bodyLines(session))
        }
    }

    /// "On Joe's MacBook Pro" when the computer's name is known, else "On your computer" (web sectionTitle).
    private var onYourComputerTitle: String {
        let name = terminalSessions.machineName?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        return name.isEmpty ? "On your computer" : "On \(name)"
    }

    /// Batch 2 standard header: ‹ back, then the capsule Search · Filter ·
    /// View. Filter is a flat capsule icon; its menu is the `PhoneFilterMenu`
    /// overlay, which drops from the capsule under this row.
    private var header: some View {
        HStack(spacing: 8) {
            CodeGlassRoundButton(icon: "chevron.left", label: "Back to Code", action: onClose)
            Spacer()
            PhoneHeaderCapsule {
                PhoneCapsuleIcon(systemName: "magnifyingglass", label: "Search code") {
                    filterOpen = false
                    searching = true
                }
                PhoneFilterSlotButton(open: $filterOpen, activeIcon: filterIcon(filter),
                                      accessibilityLabelText: "Filter code sessions",
                                      width: PhoneHeaderMetrics.capsuleIcon)
                PhoneViewButton(raw: $layoutRaw, fallback: .list)
            }
        }
        .padding(.horizontal, 12)
        .padding(.top, 8)
        .padding(.bottom, 4)
    }

    /// The status's own icon on the coral Filter button; nil for All.
    private func filterIcon(_ filter: CodeSessionFilter) -> String? {
        switch filter {
        case .all: return nil
        case .needsInput: return "hand.raised"
        case .readyForReview: return "eye"
        case .working: return "circle.dashed"
        case .done: return "checkmark.circle"
        case .archived: return "archivebox"
        }
    }

    /// The Filter menu's rows: Status (with counts) and Show: Scheduled tasks.
    /// List · Grid · Deck is the capsule's View button.
    @ViewBuilder
    private func filterMenuRows(counts: CodeSessionFilterCounts) -> some View {
        PhoneFilterGroupTitle(title: "Status")
        ForEach(CodeSessionFilter.allCases) { option in
            PhoneFilterRow(title: "\(option.label) · \(counts[option])", icon: filterIcon(option) ?? "tray.full",
                           selected: filter == option) { filter = option }
        }
        PhoneFilterGroupTitle(title: "Show")
        PhoneFilterRow(title: "Scheduled tasks", icon: "clock", selected: false) {
            filterOpen = false
            go(.scheduled)
        }
    }

    /// A Grid / Deck card; press and hold the card to delete.
    private func sessionCell(_ session: AgentSession, tall: Bool) -> some View {
        sessionCard(session, tall: tall)
            .holdToDelete("Delete this session?", enabled: onDelete != nil,
                      peek: AnyView(SessionHoldPreview(sessionId: session.id, title: session.displayTitle))) { onDelete?(session) }
    }

    /// A card for Grid and Deck: title, ⋯ menu, the last exchange, its age.
    private func sessionCard(_ session: AgentSession, tall: Bool) -> some View {
        let title = session.displayTitle
        let s = status(session)
        return Button(action: { onOpenSession(session) }) {
            VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 4) {
                    Text(title)
                        .font(.system(size: tall ? 15.5 : 13, weight: .semibold))
                        .foregroundColor(Color("TextPrimary"))
                        .lineLimit(2)
                    Spacer(minLength: 4)
                    if s != .archived {
                        Menu {
                            Button(action: { onOpenSession(session) }) { Label("Open", systemImage: "arrow.up.right") }
                            activityActions(session)
                            Button(role: .destructive, action: { onArchive(session) }) { Label("Archive", systemImage: "archivebox") }
                        } label: {
                            Image(systemName: "ellipsis")
                                .font(.system(size: 12))
                                .foregroundColor(Color("TextTertiary"))
                                .frame(width: 28, height: 28)
                        }
                        .accessibilityLabel("More actions for \(title)")
                    }
                }
                cardPreview(for: session, tall: tall)
                    .frame(maxWidth: .infinity, minHeight: 100, maxHeight: tall ? .infinity : nil, alignment: .topLeading)
                HStack(spacing: 6) {
                    CodeSessionStatusIcon(status: s).scaleEffect(0.8)
                    Text([s.label, CodeSessionDates.age(session)].filter { !$0.isEmpty }.joined(separator: " · "))
                        .font(.system(size: 10))
                        .foregroundColor(Color("BrandAccent"))
                        .lineLimit(1)
                    Spacer()
                }
            }
            .padding(tall ? 14 : 10)
            .frame(maxHeight: tall ? .infinity : nil, alignment: .top)
            .background(Color("BgPanel"))
            .clipShape(RoundedRectangle(cornerRadius: 14))
            .overlay(RoundedRectangle(cornerRadius: 14).stroke(Color("BorderSubtle"), lineWidth: 1))
            .shadow(color: .black.opacity(tall ? 0.10 : 0), radius: 15, y: 10)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .task(id: "\(session.id)@\(session.updatedAt ?? "")") {
            await SessionHoldPreviewStore.shared.load(session.id, version: session.updatedAt)
            chatPhaseTick += 1
            await loadPreview(session)
        }
    }

    /// FEEDBACK 45 (based on #3446): the session's latest lines as a mini
    /// chat, never blank ("No messages yet" when it has none). Code sessions
    /// carry no terminal output on the card, so the chat is the preview.
    @ViewBuilder
    private func cardPreview(for session: AgentSession, tall: Bool) -> some View {
        SessionMiniChat(phase: SessionHoldPreviewStore.shared.phase(session.id),
                        maxLines: tall ? 6 : 3, assistantLines: tall ? 4 : 2)
            .id(chatPhaseTick)
    }

    /// The card's last exchange: the newest user message and the reply after it.
    @MainActor
    private func loadPreview(_ session: AgentSession) async {
        guard previews[session.id] == nil, session.messageCount > 0 else { return }
        guard let records = try? await AgentChatClient().listMessages(sessionId: session.id) else { return }
        let lastUser = records.lastIndex { $0.role == "user" }
        let slice = lastUser.map { Array(records[$0...].prefix(2)) } ?? Array(records.suffix(1))
        previews[session.id] = slice.enumerated().compactMap { index, record in
            let text = record.content.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !text.isEmpty else { return nil }
            return MessageRecordPreview(id: "\(session.id)-\(index)", text: text, isUser: record.role == "user")
        }
    }

    private func sectionLabel(_ text: String, trailing: AnyView? = nil) -> some View {
        HStack {
            Text(text)
                .font(.system(size: 13, weight: .semibold))
                .foregroundColor(Color("TextSecondary"))
            Spacer()
            if let trailing { trailing }
        }
        .textCase(nil)
        .padding(.top, 8)
    }

    // MARK: Computers

    private var codeComputers: [RelayRuntimeDevice] { CodeComputers.list(relay.devices) }

    @ViewBuilder
    private var computersSection: some View {
        Section {
            if codeComputers.isEmpty {
                FriendlyInlineStateView(title: "No computers yet", actionTitle: "Connect", action: { sheet = .connect }, art: .connectScene)
                .plainCodeRow()
            } else {
                ForEach(codeComputers) { device in
                    computerRow(device)
                }
            }
        } header: {
            sectionLabel("Computers", trailing: AnyView(
                Button(action: { sheet = .connect }) {
                    Image(systemName: "plus")
                        .font(.system(size: 15, weight: .medium))
                        .foregroundColor(Color("TextPrimary"))
                        .frame(width: 44, height: 36)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Connect a computer")
            ))
        }
    }

    private func computerRow(_ device: RelayRuntimeDevice) -> some View {
        let active = relay.activeRuntimeId == device.id
        let state = device.isOnline ? (device.status == "busy" ? "Busy" : "Online") : "Offline"
        let line = [state, active ? "Code runs here" : nil].compactMap { $0 }.joined(separator: " · ")
        return Button(action: { sheet = .device(device.id) }) {
            HStack(spacing: 12) {
                Image(systemName: "laptopcomputer")
                    .font(.system(size: 15))
                    .foregroundColor(Color("TextPrimary"))
                    .frame(width: 24)
                VStack(alignment: .leading, spacing: 2) {
                    Text(device.displayName)
                        .font(.system(size: 15))
                        .foregroundColor(Color("TextPrimary"))
                        .lineLimit(1)
                    Text(line)
                        .font(.system(size: 12))
                        .foregroundColor(Color("TextSecondary"))
                        .lineLimit(1)
                }
                Spacer()
                Circle()
                    .fill(device.isOnline ? Theme.statusSuccess : Color("TextTertiary").opacity(0.5))
                    .frame(width: 8, height: 8)
                    .accessibilityHidden(true)
                Image(systemName: "chevron.right")
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundColor(Color("TextTertiary"))
            }
            .frame(minHeight: 52)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .plainCodeRow()
        .accessibilityLabel("\(device.displayName), \(line)")
    }

    // MARK: Sessions

    private func sessionRow(_ session: AgentSession) -> some View {
        sessionRowBody(session)
    }

    private func sessionRowBody(_ session: AgentSession) -> some View {
        let s = status(session)
        let unread = shellSessions.isUnread(session) && s != .working
        return Button(action: { onOpenSession(session) }) {
            CodeSessionStatusRow(session: session, status: s, unread: unread,
                                 preview: previews[session.id]?.last?.text)
        }
        .buttonStyle(.plain)
        .holdToDelete("Delete this session?", enabled: onDelete != nil,
                      peek: AnyView(SessionHoldPreview(sessionId: session.id, title: session.displayTitle))) { onDelete?(session) }
        .task(id: session.id) { await loadPreview(session) }
        .plainCodeRow()
        .swipeActions(edge: .leading, allowsFullSwipe: false) {
            if s != .archived { activityActions(session) }
        }
        .swipeActions(edge: .trailing, allowsFullSwipe: true) {
            if s != .archived {
                Button(holdRole: .destructive) { onArchive(session) } label: {
                    Label("Archive", systemImage: "archivebox")
                }
            }
        }
    }
}

/// One Code session row: status mark, title and relative time, the last
/// message on one line, unread dot. Shared by the sessions list and the
/// device sheet (which passes no preview, so it shows "Status" there).
struct CodeSessionStatusRow: View {
    let session: AgentSession
    let status: CodeSessionFilterStatus
    var unread = false
    /// The newest message's text; nil while loading or when there is none.
    var preview: String? = nil

    private var title: String { session.displayTitle }
    private var age: String { CodeSessionDates.age(session) }
    private var line: String {
        let text = (preview ?? "").replacingOccurrences(of: "\n", with: " ").trimmingCharacters(in: .whitespaces)
        return text.isEmpty ? status.label : text
    }

    var body: some View {
        HStack(spacing: 12) {
            CodeSessionStatusIcon(status: status)
                .frame(width: 24)
            VStack(alignment: .leading, spacing: 2) {
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    Text(title)
                        .font(.system(size: 15, weight: unread ? .semibold : .regular))
                        .foregroundColor(Color("TextPrimary"))
                        .lineLimit(1)
                    Spacer(minLength: 4)
                    if !age.isEmpty {
                        Text(age)
                            .font(.system(size: 12))
                            .foregroundColor(Color("TextTertiary"))
                            .lineLimit(1)
                    }
                }
                Text(line)
                    .font(.system(size: 13))
                    .foregroundColor(Color("TextSecondary"))
                    .lineLimit(1)
            }
            if unread {
                Circle().fill(Color.blue).frame(width: 8, height: 8)
                    .accessibilityHidden(true)
            }
        }
        .frame(minHeight: 56)
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
        .accessibilityLabel([title, status.label, age, unread ? "New" : ""].filter { !$0.isEmpty }.joined(separator: ", "))
    }
}

/// The C6 status icon: spinner Working, hand Needs input, eye Ready for
/// review, check Done; a plain dot for idle and archived.
struct CodeSessionStatusIcon: View {
    let status: CodeSessionFilterStatus

    var body: some View {
        switch status {
        case .working:
            ProgressView()
                .controlSize(.small)
                .tint(GizziCodeWordmark.coral)
        case .needsInput:
            Image(systemName: "hand.raised.fill")
                .font(.system(size: 14))
                .foregroundColor(Theme.statusWarning)
        case .readyForReview:
            Image(systemName: "eye")
                .font(.system(size: 14))
                .foregroundColor(Color("AccentPrimary"))
        case .done:
            Image(systemName: "checkmark.circle")
                .font(.system(size: 15))
                .foregroundColor(Theme.statusSuccess)
        case .idle, .archived:
            Circle()
                .strokeBorder(Color("TextTertiary"), lineWidth: 1.5)
                .frame(width: 10, height: 10)
        }
    }
}

/// Press and hold a row to delete it: a haptic, then one confirmation.
private struct HoldToDelete: ViewModifier {
    let title: String
    let enabled: Bool
    var peek: AnyView? = nil
    let onDelete: () -> Void
    @State private var confirming = false

    /// Hold lifts the card into its content preview (R45.4: last messages, last screen lines) with Delete under it.
    @ViewBuilder
    private func held(_ content: Content) -> some View {
        if let peek {
            content.contextMenu {
                Button(role: .destructive) { confirming = true } label: { Label("Delete", systemImage: "trash") }
            } preview: { peek }
        } else {
            content.simultaneousGesture(LongPressGesture(minimumDuration: 0.6).onEnded { _ in
                Haptics.medium()
                confirming = true
            })
        }
    }

    func body(content: Content) -> some View {
        if enabled {
            held(content)
                .confirmationDialog(title, isPresented: $confirming, titleVisibility: .visible) {
                    Button(holdTitle: "Delete", role: .destructive, action: onDelete)
                    Button("Cancel", role: .cancel) {}
                }
                .accessibilityAction(named: "Delete") { NativeDeleteCenter.shared.confirm(label: AnyView(Text("Delete")), action: onDelete) }
        } else {
            content
        }
    }
}

private extension View {
    func holdToDelete(_ title: String, enabled: Bool, peek: AnyView? = nil, onDelete: @escaping () -> Void) -> some View {
        modifier(HoldToDelete(title: title, enabled: enabled, peek: peek, onDelete: onDelete))
    }

    /// A List row with no inset background or separator (the view draws its own).
    func plainCodeRow() -> some View {
        self.listRowBackground(Color.clear)
            .listRowSeparator(.hidden)
            .listRowInsets(EdgeInsets(top: 0, leading: 16, bottom: 0, trailing: 16))
    }
}

// MARK: - Device sheet

/// A computer's sheet (web DeviceSheetBody): its status, the folder, the
/// sessions running or waiting on it, and New session. Sessions don't record
/// their computer, so only the computer Code runs on lists them.
struct CodeDeviceSheet: View {
    let device: RelayRuntimeDevice
    let isActive: Bool
    let folder: CodeFolderInfo?
    let sessions: [AgentSession]
    let status: (AgentSession) -> CodeSessionFilterStatus
    let onOpen: (AgentSession) -> Void
    let onNewSession: () -> Void

    @Environment(\.dismiss) private var dismiss

    private var here: [AgentSession] { isActive ? sessions : [] }

    private var statusLine: String {
        let state = device.isOnline ? "Online" : (device.isWakeable ? "Asleep · wakes when used" : "Offline")
        return [state, device.hostname].compactMap { $0 }.joined(separator: " · ")
    }

    /// "…/allternit-workspace/allternit-ai"
    private var folderText: String {
        guard isActive, let folder else { return "No folder picked" }
        let parts = folder.directory.split(separator: "/")
        return parts.count > 2 ? "…/" + parts.suffix(2).joined(separator: "/") : folder.directory
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack {
                Button(action: { dismiss() }) {
                    Image(systemName: "xmark")
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundColor(Color("TextSecondary"))
                        .frame(width: 32, height: 32)
                        .background(Color("FillNeutral"), in: Circle())
                        .frame(width: 44, height: 44)
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Close")
                Spacer()
            }
            .overlay {
                Text(device.displayName)
                    .font(.system(size: 17, weight: .semibold))
                    .foregroundColor(Color("TextPrimary"))
                    .lineLimit(1)
                    .padding(.horizontal, 52)
                    .accessibilityAddTraits(.isHeader)
            }
            Text(statusLine)
                .font(.system(size: 12))
                .foregroundColor(Color("TextSecondary"))
            VStack(alignment: .leading, spacing: 4) {
                Text("Folder")
                    .font(.system(size: 11))
                    .foregroundColor(Color("TextSecondary"))
                HStack(spacing: 8) {
                    Image(systemName: "folder").font(.system(size: 14))
                    Text(folderText).font(.system(size: 14)).lineLimit(1).truncationMode(.middle)
                    Spacer()
                }
                .foregroundColor(Color("TextPrimary"))
                .padding(.horizontal, 12)
                .frame(minHeight: 44)
                .background(Color("FillNeutral"), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
            }
            if here.isEmpty {
                FriendlyStateView(title: "No active sessions on this computer", art: .connectScene, size: .panel)
                .frame(maxWidth: .infinity)
                .padding(.vertical, 18)
            } else {
                ScrollView {
                    VStack(spacing: 0) {
                        ForEach(here) { session in
                            Button(action: { onOpen(session) }) {
                                CodeSessionStatusRow(session: session, status: status(session))
                            }
                            .buttonStyle(.plain)
                        }
                    }
                }
            }
            Button(action: {
                Haptics.light()
                onNewSession()
            }) {
                HStack(spacing: 6) {
                    Image(systemName: "plus").font(.system(size: 14, weight: .bold))
                    Text("New session").font(.system(size: 15, weight: .semibold))
                }
                .foregroundColor(Color("BgPrimary"))
                .frame(maxWidth: .infinity, minHeight: 48)
                .background(Color("TextPrimary"), in: RoundedRectangle(cornerRadius: 14, style: .continuous))
            }
            .buttonStyle(.plain)
            Spacer(minLength: 0)
        }
        .padding(.horizontal, 16)
        .padding(.top, 8)
        .background(Color("BgPanel").ignoresSafeArea())
    }
}

// MARK: - Scheduled

/// Clock → Scheduled: the routines on the computer Code runs on (gizzi
/// `v1/automations/routines`, `RoutineStore`, the same server Code threads
/// run on). A refused or failed read shows the empty state, never error text
/// (C5). New task opens the existing New routine sheet.
struct CodeScheduledScreen: View {
    let onBack: () -> Void

    @ObservedObject private var store = RoutineStore.shared
    @State private var creating = false
    @State private var loaded = false
    @State private var createError: String? = nil

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                CodeGlassRoundButton(icon: "chevron.left", label: "Back to Code sessions", action: onBack)
                Spacer()
            }
            .overlay {
                Text("Scheduled")
                    .font(.system(size: 17, weight: .semibold))
                    .foregroundColor(Color("TextPrimary"))
                    .accessibilityAddTraits(.isHeader)
            }
            .padding(.horizontal, 12)
            .padding(.top, 8)

            if !store.routines.isEmpty {
                List {
                    ForEach(store.routines) { routine in
                        HStack(spacing: 12) {
                            Image(systemName: "clock")
                                .font(.system(size: 15))
                                .foregroundColor(Color("TextSecondary"))
                                .frame(width: 24)
                            VStack(alignment: .leading, spacing: 2) {
                                Text(routine.name)
                                    .font(.system(size: 15))
                                    .foregroundColor(Color("TextPrimary"))
                                    .lineLimit(1)
                                Text(Self.line(routine))
                                    .font(.system(size: 12))
                                    .foregroundColor(Color("TextSecondary"))
                                    .lineLimit(1)
                            }
                        }
                        .frame(minHeight: 52)
                        .plainCodeRow()
                    }
                    Color.clear.frame(height: 72).plainCodeRow()
                }
                .listStyle(.plain)
                .scrollContentBackground(.hidden)
                .refreshable { await store.refresh() }
            } else if loaded {
                Spacer()
EmptyBox(icon: "clock", title: "No scheduled tasks",
                         line: "Scheduled tasks on your computer show here.",
                         art: .bell)
                    .padding(.horizontal, 16)
                Spacer()
            } else {
                Spacer()
                ProgressView()
                Spacer()
            }
            if let createError {
                Text(createError)
                    .font(.system(size: 13))
                    .foregroundColor(Color("TextSecondary"))
                    .padding(.horizontal, 24)
                    .padding(.bottom, 72)
            }
        }
        .overlay(alignment: .bottom) {
            PhoneNewPill(title: "New task") { creating = true }
        }
        .task {
            await store.refresh()
            loaded = true
        }
        .sheet(isPresented: $creating) {
            CreateRoutineSheet { name, steps, trigger, schedule in
                Task {
                    do {
                        createError = nil
                        try await store.createRoutine(name: name, steps: steps, trigger: trigger, schedule: schedule)
                    } catch {
                        createError = plainErrorText(error, fallback: "Couldn't create the task.")
                    }
                }
            }
        }
    }

    /// "Every day 9:00 · Running", "Manual · Done".
    static func line(_ routine: Routine) -> String {
        let when = routine.schedule.flatMap { $0.isEmpty ? nil : $0 } ?? routine.trigger.flatMap { $0.isEmpty ? nil : $0 } ?? "Manual"
        let state: String?
        switch routine.state {
        case "running": state = "Running"
        case "failed": state = "Stopped"
        case "completed": state = "Done"
        default: state = nil
        }
        return [when, state].compactMap { $0 }.joined(separator: " · ")
    }
}

/// The computers Code can run on, shared by the Code overview's Computers
/// section and the composer's environment sheet ("Runs on"): one row per
/// device id, and never a phone (the iPhone in hand is not a computer for Code).
enum CodeComputers {
    static func list(_ devices: [RelayRuntimeDevice]) -> [RelayRuntimeDevice] {
        var seen = Set<String>()
        return devices.filter { device in
            let platform = (device.platform ?? "").lowercased()
            let label = "\(device.name) \(device.hostname ?? "")".lowercased()
            let isPhone = ["ios", "ipados", "iphone", "ipad", "android"].contains(platform)
                || label.contains("iphone") || label.contains("ipad")
            return !isPhone && seen.insert(device.id).inserted
        }
    }
}
