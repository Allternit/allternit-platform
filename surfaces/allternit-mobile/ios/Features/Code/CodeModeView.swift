import SwiftUI
import UIKit

// MARK: - Code mode root

/// Code mode, laid out like the m.allternit.com phone Code screen
/// (fabric-session/phone/screens/LazyScreen.tsx with CodeRoot under it):
///
/// - The "Connect a computer" notice, then the phone header: ☰ on the left,
///   the view button (Code · Terminal · Shell picker) and the sessions
///   button (a task list) on the right, and between them the gizzi code
///   lockup on the launchpad, the session's name (its menu) in a thread, or
///   "Shell". A thread adds the Panes menu (every desktop pane, the session
///   panel and background tasks) before them.
/// - The launchpad (CodeCanvas `LaunchStage`): the greeting, "Run a command
///   or describe a task to start coding.", the What's new pill, the Show
///   usage pill / usage card, and the Code prompt.
/// - A thread: the shared chat feed (CodeThreadChatView), or, with Terminal
///   on (the view picker, or the composer's one-tap Chat/Terminal toggle),
///   the same thread drawn as a terminal session (dark, `❯` prompts, `●`
///   tool lines). The choice is kept per thread.
/// - The shell (PhoneCodeTerminal, from the view picker or the Terminal
///   pane): the computer's raw shell, one dark surface, header included;
///   the view picker leads back to Code or Terminal.
///
/// Threads are tagged `origin_surface='code'` on create because the app
/// mode is `.code` here (ChatViewModel's session context).
struct CodeModeView: View {
    @Binding var isSidebarOpen: Bool
    @Binding var selectedSessionId: String?
    var onChatLink: ((String, String) -> Void)? = nil

    @EnvironmentObject private var modeStore: AppModeStore
    @EnvironmentObject private var agentModeStore: AgentModeStore
    @StateObject private var terminalStore = CodeTerminalStore()
    /// Lives for the whole Code screen so a Move started in the sessions sheet
    /// finishes and opens its terminal even after the sheet is closed.
    @State private var terminalSessions = TerminalSessionsStore()
    @StateObject private var instanceStore = InstanceStore.shared

    @State private var sessions: [AgentSession] = []
    @State private var thread: CodeThreadTarget? = nil
    /// The backend session of the thread on screen (set once it exists).
    @State private var activeSessionId: String? = nil
    /// The computer's raw shell is on screen.
    @State private var shellOpen = false
    /// Threads shown as a terminal session: session ids, or a fresh thread's
    /// key until its session exists.
    @State private var terminalKeys = Set(UserDefaults.standard.stringArray(forKey: CodeModeView.terminalKeysKey) ?? [])
    /// The Code sessions view (phone calm I9), and where it opens.
    @State private var sessionsView: CodeSessionsOpening? = nil
    @Namespace private var sessionsZoom
    @ReducedMotion private var reduceMotion
    @State private var sideThreads: [String: String] = [:]
    @State private var pane: CodePaneKind? = nil
    @State private var isRenamePresented = false
    @State private var renameText = ""
    @State private var actionError: String? = nil
    @State private var folder: CodeFolderInfo? = nil
    @ObservedObject private var backdrops = StageBackdropStore.shared
    @State private var isBackgroundPresented = false
    /// The title menu's Share (the read-only share link), Send to my
    /// devices (the app link in the system share sheet), Edit environment
    /// and Delete (confirmed).
    @State private var shareTarget: CodeShareTarget? = nil
    @State private var isDevicesSharePresented = false
    @State private var isEnvironmentPresented = false
    @State private var isPairingPresented = false
    @State private var isDeleteConfirmPresented = false
    @State private var draft = ""
    @State private var greeting = CodeModeView.greetings.randomElement() ?? "What's up next?"
    @AppStorage("allternit:code:show-usage") private var showUsage = false
    @AppStorage(CodePermissionMode.storageKey) private var permissionRaw = CodePermissionMode.manual.rawValue
    #if DEBUG
    /// One-shot latch for the `-open-code-*` launch args.
    @State private var didApplyDebugArgs = false
    #endif

    static let greetings = [
        "What's up next?",
        "Ready to ship something?",
        "What are we building today?",
        "Pick a task and let's run it.",
        "Need a hand with the codebase?",
    ]

    /// Open code threads: code-surface sessions that aren't archived.
    private var codeSessions: [AgentSession] {
        sessions
            .filter { $0.originSurface == AppMode.code.originSurface && $0.active }
            .sorted { CodeSessionDates.timestamp($0) > CodeSessionDates.timestamp($1) }
    }

    private var inThread: Bool { thread != nil }

    /// FIX-1201 79: a new, empty session (Terminal from the chooser, or back
    /// to Code from it) is the same Code screen as Code from Home: the GIZZI
    /// CODE header and the home capsule, no "New session" title.
    private var emptySession: Bool { thread != nil && activeSessionId == nil }

    /// Every Code-surface session, archived ones too (the sessions view's
    /// Archived filter), newest first.
    private var allCodeSessions: [AgentSession] {
        sessions
            .filter { $0.originSurface == AppMode.code.originSurface }
            .sorted { CodeSessionDates.timestamp($0) > CodeSessionDates.timestamp($1) }
    }

    /// iOS 18+ zooms the sessions view out of its icon
    /// (`.navigationTransition(.zoom)`); iOS 17 scales it from the corner,
    /// and reduced motion cross-fades in 120 ms (section 6).
    private var zoomsFromIcon: Bool {
        if #available(iOS 18.0, *) { return !reduceMotion }
        return false
    }

    static let terminalKeysKey = "allternit:code:terminal-threads"

    /// The thread on screen's key in `terminalKeys`.
    private var threadKey: String? { thread.map { activeSessionId ?? $0.id.uuidString } }

    /// The thread on screen is drawn as a terminal session.
    private var terminalLook: Bool { threadKey.map(terminalKeys.contains) ?? false }

    /// Dark chrome: the shell, or a thread in its terminal look.
    private var darkChrome: Bool { shellOpen || terminalLook }

    /// This workspace's background: its own look, else Settings (Code mode is
    /// off there until switched on). The shell keeps its plain terminal.
    private var backdropScope: BackdropScope { .code(folder?.directory) }
    private var codeBackdrop: String { backdrops.variant(for: .code, scope: backdropScope, shared: lookPage.scope) }
    private var showsBackdrop: Bool { codeBackdrop != "plain" && !shellOpen && !terminalLook }
    @Environment(\.activeLook) private var activeLook
    /// A Look wallpaper is behind this view (never behind the shell or a terminal).
    private var showsLook: Bool { activeLook != nil && !darkChrome }
    private var lookPage: LookScreen {
        let workspace = sessions.first { $0.id == activeSessionId }?.workspaceId
        return LookScreen(surface: .code, scope: .code(workspace, oldId: folder?.directory), solid: darkChrome)
    }

    var body: some View {
        VStack(spacing: 0) {
            ConnectComputerView()
            header
            ZStack {
                Group {
                    if let thread {
                        CodeThreadChatView(
                            target: thread,
                            folder: folder,
                            onSessionChanged: sessionChanged,
                            terminal: terminalLook,
                            onLeaveTerminal: { setTerminalLook(false) },
                            onEnterTerminal: { setTerminalLook(true) },
                            paused: shellOpen || pane != nil,
                            savedSelections: sessions.first { $0.id == thread.sessionId }?.selections ?? []
                        )
                        .id(thread.id)
                    } else {
                        launchpad
                    }
                }
                .opacity(shellOpen ? 0 : 1)
                .allowsHitTesting(!shellOpen)
                if shellOpen {
                    // The computer's own shell: no switch, no floating button,
                    // no bot strip. Back is in the header.
                    PhoneCodeTerminal(store: terminalStore, shellOnly: true)
                }
            }
        }
        .background {
            if showsLook {
                Color.clear
            } else if showsBackdrop {
                // No glass panels in Code: the veil covers the whole view, at least 55%.
                StageBackdropView(variant: codeBackdrop, minVeil: 55,
                                  veilColor: terminalLook ? TerminalPalette.background : Color("BgPrimary"),
                                  darkOverride: terminalLook ? true : nil)
                    .ignoresSafeArea()
            } else {
                (darkChrome ? TerminalPalette.background : Color("BgPrimary")).ignoresSafeArea()
            }
        }
        .preference(key: TerminalChromeKey.self, value: darkChrome)
        .overlay {
            if let opening = sessionsView, !zoomsFromIcon {
                sessionsViewContent(opening)
                    .transition(reduceMotion ? .opacity : .scale(scale: 0.06, anchor: .topTrailing).combined(with: .opacity))
                    .zIndex(10)
            }
        }
        .fullScreenCover(isPresented: Binding(
            get: { sessionsView != nil && zoomsFromIcon },
            set: { if !$0 { sessionsView = nil } }
        )) {
            // Kept drawn while it zooms back into the icon (the opening only
            // matters on first appear).
            sessionsViewContent(sessionsView ?? CodeSessionsOpening())
                .modifier(CodeSessionsZoomDestination(namespace: sessionsZoom))
        }
        .backdropTouches(showsBackdrop && !showsLook)
        .environment(\.backdropUnderneath, showsLook || showsBackdrop)
        .lookOnGlass(showsLook)
        .lookScreen(lookPage)
        .publishesRailBackdrop(showsBackdrop && !showsLook ? RailBackdropStore.Look(colors: [], variant: codeBackdrop, mode: .code) : nil)
        .sheet(isPresented: $isBackgroundPresented) {
            LookSheet(screen: lookPage, startsOnScreen: true)
        }
        .sheet(item: $shareTarget) { target in
            ThreadShareSheet(sessionId: target.id, title: target.title, messages: target.messages)
        }
        .sheet(isPresented: $isDevicesSharePresented) {
            if let link = activeSessionLink {
                ArtifactShareSheet(items: [link])
                    .presentationDetents([.medium, .large])
            }
        }
        .sheet(isPresented: $isEnvironmentPresented) {
            CodeEnvironmentSheet(onPair: {
                isEnvironmentPresented = false
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.4) { isPairingPresented = true }
            })
            .presentationDetents([.medium, .large])
            .presentationDragIndicator(.visible)
        }
        .sheet(isPresented: $isPairingPresented) { RuntimePairingView() }
        .confirmationDialog("Delete this session?", isPresented: $isDeleteConfirmPresented, titleVisibility: .visible) {
            Button(holdTitle: "Delete", role: .destructive) { [pendingId = activeSessionId] in if let pendingId { deleteSession(pendingId) } }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("It can't be restored.")
        }
        .task {
            await instanceStore.refreshIfNeeded()
            await loadSessions()
            await loadFolder()
            openLiveTarget()
            #if DEBUG
            applyDebugArgs()
            #endif
        }
        .onReceive(NotificationCenter.default.publisher(for: .composerNewItem)) { _ in
            guard modeStore.shellMode == .code else { return }
            newThread()
        }
        // Item 60: picking Code on the mode switcher while Code is on screen
        // lands on Code's home (the launchpad): no thread, shell, pane or
        // sessions view. A drawer/hub pick of a session sets the selection
        // right after, and `onChange(of: selectedSessionId)` opens it.
        .onReceive(NotificationCenter.default.publisher(for: .shellModeReset)) { _ in
            guard modeStore.shellMode == .code else { return }
            pane = nil
            shellOpen = false
            if sessionsView != nil { closeSessionsView() }
            if thread != nil {
                thread = nil
                activeSessionId = nil
            }
        }
        .onReceive(NotificationCenter.default.publisher(for: .codePickView)) { note in
            if let kind = note.object as? CodeViewKind { selectView(kind) }
        }
        .onReceive(NotificationCenter.default.publisher(for: .codeOpenLiveSession)) { _ in
            openLiveTarget()
        }
        .onReceive(NotificationCenter.default.publisher(for: .codeOpenShell)) { _ in
            // "Open shell" on a computer row in the environment sheet.
            shellOpen = true
        }
        .onChange(of: activeSessionId) { _, id in
            if let id { onChatLink?(id, threadTitle) }
        }
        .onChange(of: selectedSessionId) { _, id in
            // A code session picked in the drawer opens here.
            if let id, modeStore.mode == .code {
                open(sessionId: id)
                DispatchQueue.main.async { selectedSessionId = nil }
            }
        }
        .onChange(of: permissionRaw) { _, _ in
            if let activeSessionId { applyPermission(to: activeSessionId) }
        }
        .sheet(item: $pane) { kind in
            CodePaneSheet(
                kind: kind,
                sessionId: activeSessionId,
                sideThreads: $sideThreads,
                savedSelections: sessions.first { $0.id == sideThreads[activeSessionId ?? ""] }?.selections ?? [],
                folder: folder,
                instanceStore: instanceStore,
                terminals: terminalStore,
                modeStore: modeStore,
                agentModeStore: agentModeStore,
                onOpenMenu: openDrawer
            )
        }
        .alert("Rename", isPresented: $isRenamePresented) {
            TextField("Session name", text: $renameText)
            Button("Cancel", role: .cancel) {}
            Button("Rename", action: commitRename)
        }
        .alert("Couldn't update the session", isPresented: Binding(get: { actionError != nil }, set: { if !$0 { actionError = nil } })) {
            Button("OK", role: .cancel) {}
        } message: {
            Text(actionError ?? "")
        }
    }

    // MARK: - Header

    private var header: some View {
        let ink = darkChrome ? TerminalPalette.foreground : Color("TextPrimary")
        return HStack(spacing: 0) {
            if shellOpen {
                Button { shellOpen = false } label: {
                    HStack(spacing: 2) {
                        Image(systemName: "chevron.left").font(.system(size: 16, weight: .semibold))
                        Text("Back").font(.system(size: 16))
                    }
                    .foregroundColor(ink)
                    .padding(.horizontal, 10)
                    .frame(height: 44)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Back")
            } else if inThread && !emptySession {
                // I21: "‹ Sessions" goes back to the sessions overview in one tap.
                Button(action: backToSessions) {
                    HStack(spacing: 2) {
                        Image(systemName: "chevron.left").font(.system(size: 16, weight: .semibold))
                        Text("Sessions").font(.system(size: 16))
                    }
                    .foregroundColor(ink)
                    .padding(.horizontal, 10)
                    .frame(height: 44)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Back to Sessions")
            } else {
                // Tap opens the drawer; hold fans the modes out (C8).
                PhoneMenuButton(tint: ink, glyphSize: 19, onOpen: openDrawer)
            }

            // G1: the wordmark / session title sits left, after the menu.
            headerTitle(ink: ink)
                .frame(maxWidth: .infinity, alignment: .leading)

            // Batch 2: the view's icons sit in ONE capsule on the right.
            // Code home: Sessions · Code⇄Terminal · Pages. A thread: Panes ·
            // Code⇄Terminal; its actions live in the title menu (R45). The
            // shell has none (Back instead).
            if !shellOpen {
                PhoneHeaderCapsule(dark: darkChrome) {
                    if inThread && !emptySession {
                        // Panes belong to a session: only once the thread has one.
                        if activeSessionId != nil { panesMenu(ink: ink) }
                    } else {
                        // The Code sessions view, grown out of this icon.
                        CodeSessionsButton(tint: darkChrome ? .white : ink) { openSessionsView() }
                            .modifier(CodeSessionsZoomSource(namespace: sessionsZoom))
                    }
                    // Code <-> Terminal, always visible (it left the composer).
                    CodeViewMenu(current: terminalLook ? .terminal : .code, tint: ink)
                }
                .padding(.trailing, 10)
            }
        }
        .padding(.horizontal, 6)
        .frame(height: PhoneHeaderMetrics.barHeight)
        .background((darkChrome ? TerminalPalette.background : (showsLook ? Color.clear : Color("BgPrimary"))).ignoresSafeArea(edges: .top))
        // Above the page so the button shadows fade out with no edge.
        .zIndex(1)
    }

    /// Between ☰ and the right icons: the gizzi code lockup on the launchpad,
    /// the session's name (its menu) in a thread, the computer's name and
    /// live status in the shell.
    @ViewBuilder
    private func headerTitle(ink: Color) -> some View {
        if shellOpen {
            ShellHeaderTitle(ink: ink)
        } else if inThread && !emptySession && terminalLook {
            // A terminal keeps the GIZZI CODE title (84); its ˅ is the same
            // session menu.
            Menu { sessionMenuContent } label: {
                HStack(spacing: 5) {
                    ShellWordmark(mode: .code)
                    if activeSessionId != nil {
                        Image(systemName: "chevron.down")
                            .font(.system(size: 10, weight: .bold))
                            .foregroundColor(ink.opacity(0.6))
                    }
                }
            }
            .disabled(activeSessionId == nil)
            .accessibilityLabel("Session: \(threadTitle)")
        } else if inThread && !emptySession {
            Menu { sessionMenuContent } label: {
                HStack(spacing: 5) {
                    VStack(alignment: .leading, spacing: 1) {
                        Text(threadTitle)
                            .font(.system(size: 15, weight: .semibold, design: terminalLook && activeSessionId != nil ? .monospaced : .default))
                            .foregroundColor(ink)
                            .lineLimit(1)
                            .truncationMode(.tail)
                        if let status = activeSessionStatus {
                            Text(status)
                                .font(.system(size: 11))
                                .foregroundColor(ink.opacity(0.6))
                                .lineLimit(1)
                        }
                    }
                    if let branch = activeWorktreeBranch {
                        HStack(spacing: 3) {
                            Image(systemName: "arrow.triangle.branch")
                            Text(branch).lineLimit(1).truncationMode(.middle)
                        }
                        .font(.system(size: 10, weight: .semibold))
                        .foregroundColor(ink.opacity(0.75))
                        .padding(.horizontal, 6)
                        .padding(.vertical, 2)
                        .background(Capsule().fill(ink.opacity(0.1)))
                        .frame(maxWidth: 110)
                        .accessibilityLabel("Worktree branch \(branch)")
                    }
                    if activeSessionId != nil {
                        Image(systemName: "chevron.down")
                            .font(.system(size: 10, weight: .bold))
                            .foregroundColor(ink.opacity(0.6))
                    }
                }
            }
            .disabled(activeSessionId == nil)
            .accessibilityLabel("Session: \(threadTitle)")
        } else {
            // Launchpad: the GIZZI CODE wordmark, plain (no ⌄). Code's pages
            // are the capsule's Pages icon.
            ShellWordmark(mode: .code)
                .accessibilityAddTraits(.isHeader)
        }
    }

    /// The session's status line under its name.
    private var activeSessionStatus: String? {
        guard let activeSessionId, let session = sessions.first(where: { $0.id == activeSessionId }) else { return nil }
        if session.needsInput { return "Needs input" }
        if session.readyForReview { return "Ready for review" }
        return "Active"
    }

    /// The session title's ˅ menu (R45, the web's shared session menu):
    /// the switcher, then every action in the shared order, Delete last.
    /// Mark unread, Move to project and Background (the run) have no phone
    /// handler yet, so they are left out rather than shown dead.
    @ViewBuilder
    private var sessionMenuContent: some View {
        Section {
            // I21: jump to any session.
            ForEach(codeSessions.prefix(15)) { session in
                Button { open(sessionId: session.id) } label: {
                    if session.id == activeSessionId {
                        Label(session.displayTitle, systemImage: "checkmark")
                    } else {
                        Text(session.displayTitle)
                    }
                }
            }
            Button(action: backToSessions) { Label("All sessions", systemImage: "list.bullet") }
        }
        Section {
            Button(action: shareActive) { Label("Share", systemImage: "square.and.arrow.up") }
            Button(action: togglePinActive) {
                Label(activeIsPinned ? "Unpin" : "Pin", systemImage: activeIsPinned ? "pin.slash" : "pin")
            }
            Button(action: beginRename) { Label("Rename", systemImage: "pencil") }
            Button(action: forkActive) { Label("Fork", systemImage: "arrow.triangle.branch") }
        }
        Section {
            Button { isDevicesSharePresented = true } label: {
                Label("Send to my devices", systemImage: "iphone.and.arrow.forward")
            }
            Button(action: copyActiveLink) { Label("Copy link", systemImage: "link") }
        }
        Section {
            Menu {
                Button { selectView(.code) } label: {
                    if terminalLook { Text("Code") } else { Label("Code", systemImage: "checkmark") }
                }
                Button { selectView(.terminal) } label: {
                    if terminalLook { Label("Terminal", systemImage: "checkmark") } else { Text("Terminal") }
                }
            } label: {
                Label(terminalLook ? "View: Terminal" : "View: Code",
                      systemImage: terminalLook ? "terminal" : "chevron.left.forwardslash.chevron.right")
            }
            Button { isBackgroundPresented = true } label: { Label("Look", systemImage: "paintbrush") }
            Button { isEnvironmentPresented = true } label: { Label("Edit environment", systemImage: "desktopcomputer") }
            Button(action: archiveActive) { Label("Archive", systemImage: "archivebox") }
        }
        Section {
            Button(role: .destructive) { isDeleteConfirmPresented = true } label: {
                Label("Delete", systemImage: "trash")
            }
        }
    }

    /// The product link to this session (the web's `codeSessionLink`): every
    /// shell opens `?session=<id>` for its signed-in owner.
    private var activeSessionLink: URL? {
        guard let activeSessionId else { return nil }
        var components = URLComponents(string: "https://ai.allternit.com/")
        components?.queryItems = [URLQueryItem(name: "session", value: activeSessionId)]
        return components?.url
    }

    private func copyActiveLink() {
        guard let link = activeSessionLink else { return }
        UIPasteboard.general.url = link
        Haptics.success()
        UIAccessibility.post(notification: .announcement, argument: "Link copied")
    }

    /// Share: the read-only public link (ThreadShareSheet), from the
    /// session's messages, as the drawer and overview hold menus do.
    private func shareActive() {
        guard let activeSessionId else { return }
        let title = threadTitle
        Haptics.light()
        Task {
            do {
                let all = try await AgentChatClient().listMessages(sessionId: activeSessionId)
                let records = all.map { MessageRecord(id: $0.id, role: $0.role, content: $0.content) }
                shareTarget = CodeShareTarget(id: activeSessionId, title: title, messages: records)
            } catch {
                actionError = "Couldn't load “\(title)” to share: \(FriendlyErrorMessage.from(error.localizedDescription))"
            }
        }
    }

    private var activeIsPinned: Bool {
        guard let activeSessionId else { return false }
        return RailPinsStore.shared.isPinned(activeSessionId)
    }

    private func togglePinActive() {
        guard let activeSessionId else { return }
        Haptics.light()
        RailPinsStore.shared.toggle(id: activeSessionId, kind: "code", mode: "code")
    }

    /// Same as the web's fork: a new session named "<name> (fork)" that
    /// records `forkedFrom`, then opens it.
    private func forkActive() {
        guard let activeSessionId,
              let source = sessions.first(where: { $0.id == activeSessionId }) else { return }
        Task {
            do {
                let forked = try await AgentChatClient().createSession(
                    name: "\(source.displayTitle) (fork)",
                    originSurface: AppMode.code.originSurface,
                    sessionMode: agentModeStore.sessionMode(for: .code),
                    projectId: source.projectId,
                    extraMetadata: ["forkedFrom": source.id]
                )
                await loadSessions()
                open(sessionId: forked.id)
            } catch {
                actionError = FriendlyErrorMessage.from(error.localizedDescription)
            }
        }
    }

    /// "‹ Sessions": leave the thread and show the sessions overview.
    private func backToSessions() {
        newThread()
        openSessionsView()
    }

    /// The branch of the worktree this session runs in (`metadata.worktree`).
    private var activeWorktreeBranch: String? {
        guard let activeSessionId else { return nil }
        return sessions.first(where: { $0.id == activeSessionId })?.worktreeBranch
    }

    /// The thread's name; a fresh thread shows its launch prompt until the
    /// session names itself.
    private var threadTitle: String {
        if let activeSessionId, let session = sessions.first(where: { $0.id == activeSessionId }),
           !AgentSession.isRawDefaultName(session.name) {
            return session.displayTitle
        }
        if let prompt = thread?.initialPrompt, !prompt.isEmpty {
            return prompt.prefix(1).uppercased() + prompt.dropFirst()
        }
        return "Gizzi Code"
    }

    /// The session's panes (pane-manager `CODE_PANE_STRIP` plus the session
    /// panel and background tasks), as one drop-down.
    private func panesMenu(ink: Color) -> some View {
        Menu {
            ForEach(CodePaneKind.allCases) { kind in
                Button(action: { openPane(kind) }) { Label(kind.label, systemImage: kind.icon) }
            }
        } label: {
            Image(systemName: "rectangle.split.3x1")
                .font(.system(size: 17))
                .foregroundColor(ink)
                .frame(width: PhoneHeaderMetrics.capsuleIcon, height: PhoneHeaderMetrics.barHeight)
        }
        .accessibilityLabel("Panes")
    }

    private func openPane(_ kind: CodePaneKind) {
        if kind == .terminal {
            shellOpen = true
        } else {
            pane = kind
        }
    }

    // MARK: - Launchpad

    private var launchpad: some View {
        VStack(spacing: 0) {
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    Text(greetingText)
                        .font(.system(size: 28, weight: .semibold, design: .serif))
                        .tracking(-0.56)
                        .foregroundColor(Color("TextPrimary"))
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityAddTraits(.isHeader)

                    Text("Run a command or describe a task to start coding.")
                        .font(.system(size: 14))
                        .lineSpacing(3)
                        .foregroundColor(Color.lookSecondary)
                        .padding(.top, 8)

                    if showUsage {
                        CodeUsageDashboard(sessions: codeSessions) { showUsage = false }
                            .padding(.top, 16)
                    } else {
                        Button(action: { showUsage = true }) {
                            HStack(spacing: 6) {
                                Image(systemName: "chart.bar")
                                    .font(.system(size: 13))
                                Text("Show usage")
                                    .font(.system(size: 13, weight: .semibold))
                            }
                            .foregroundColor(Color("TextPrimary"))
                            .padding(.horizontal, 12)
                            .frame(height: 32)
                            .background(Color("BgTertiary"))
                            .clipShape(RoundedRectangle(cornerRadius: 10))
                        }
                        .buttonStyle(.plain)
                        .padding(.top, 24)
                    }
                }
                .padding(.horizontal, 14)
                .padding(.top, 28)
                .padding(.bottom, 24)
                .frame(maxWidth: .infinity, alignment: .leading)
                .keyboardTapOffPage()
            }
            // What's new sits on its own row right under the top-right capsule.
            .safeAreaInset(edge: .top, spacing: 0) {
                HStack {
                    Spacer()
                    CodeWhatsNewButton()
                }
                .padding(.horizontal, 10)
                // Clear of the capsule above it (item 59: 2 sat it on the capsule).
                .padding(.top, 12)
            }
            .scrollDismissesKeyboard(.interactively)
            .refreshable { await loadSessions() }

            GuidanceInitialPicker().padding(.horizontal, 14)

            CodeLaunchComposer(
                text: $draft,
                folder: folder,
                onSend: { prompt in
                    thread = CodeThreadTarget(sessionId: nil, initialPrompt: prompt)
                    activeSessionId = nil
                },
                onOpenTerminal: openTerminal,
                onAttach: {
                    // Attachments live in the thread composer: carry the
                    // draft there and open a fresh thread.
                    OnboardingStore.shared.pendingPrompt = draft.isEmpty ? nil : draft
                    draft = ""
                    thread = CodeThreadTarget(sessionId: nil)
                    activeSessionId = nil
                }
            )
            .padding(.bottom, 8)
        }
    }

    /// The greeting addresses the user by first name (CodeCanvas `greetingText`).
    private var greetingText: String {
        guard let name = AuthManager.shared.firstName else { return greeting }
        return greeting.hasSuffix("?") ? "\(greeting.dropLast()), \(name)?" : "\(greeting) \(name)"
    }

    // MARK: - Code sessions view

    private func sessionsViewContent(_ opening: CodeSessionsOpening) -> some View {
        CodeSessionsOverview(
            sessions: allCodeSessions,
            folder: folder,
            opening: opening,
            onClose: closeSessionsView,
            onOpenSession: { session in
                closeSessionsView()
                shellOpen = false
                open(sessionId: session.id)
            },
            onArchive: { session in archive(session.id) },
            onDelete: { session in deleteSession(session.id) },
            onStart: { prompt in
                closeSessionsView()
                shellOpen = false
                startFromSessionsView(prompt)
            },
            onRefresh: { await loadSessions() },
            onOpenTerminal: { sessionId, title in
                // Open that exact terminal (attach by session id; nothing new
                // starts on the computer) in the Code shell.
                Task { @MainActor in
                    if await terminalStore.attach(sessionId: sessionId, title: title) {
                        closeSessionsView()
                        shellOpen = true
                    }
                }
            },
            terminalSessions: terminalSessions
        )
    }

    /// A blocked pane's push: its terminal opens in the Code shell; a pane
    /// with no terminal opens "On your computer" with its row.
    private func openLiveTarget() {
        let linkTitle = DeepLinkRouter.shared.takeLiveTitle()
        guard let target = DeepLinkRouter.shared.takeLiveTarget() else { return }
        switch target {
        case .terminal(let id):
            Task { @MainActor in
                if await terminalStore.attach(sessionId: id, title: linkTitle ?? "Terminal") {
                    closeSessionsView()
                    shellOpen = true
                }
            }
        case .factorySession:
            terminalSessions.setActive(true)
            terminalSessions.pushTarget = target
            openSessionsView()
        }
    }

    private func openSessionsView(_ opening: CodeSessionsOpening = CodeSessionsOpening()) {
        Haptics.light()
        Task { await loadSessions() }
        if zoomsFromIcon {
            sessionsView = opening
        } else {
            withAnimation(reduceMotion ? Motion.fade : .spring(response: 0.36, dampingFraction: 0.86)) {
                sessionsView = opening
            }
        }
    }

    private func closeSessionsView() {
        if zoomsFromIcon {
            sessionsView = nil
        } else {
            withAnimation(reduceMotion ? Motion.fade : .spring(response: 0.32, dampingFraction: 0.9)) {
                sessionsView = nil
            }
        }
    }

    /// The start screen's prompt goes through the launchpad's own start path
    /// (`CodeLaunchComposer.onSend`). With no brain picked it only fills the
    /// launchpad composer, as on the web.
    private func startFromSessionsView(_ prompt: String) {
        activeSessionId = nil
        if (ModelStore.shared.selectedModelId ?? "").isEmpty {
            thread = nil
            draft = prompt
        } else {
            thread = CodeThreadTarget(sessionId: nil, initialPrompt: prompt)
        }
    }

    // MARK: - Actions

    private func openDrawer() {
        Haptics.medium()
        withAnimation(.spring(response: 0.35, dampingFraction: 0.86, blendDuration: 0)) {
            isSidebarOpen = true
        }
    }

    /// The view picker's choice. Code closes the shell and leaves the
    /// terminal look; Terminal closes the shell and opens the terminal look.
    /// The computer's shell is opened from the environment sheet instead.
    private func selectView(_ kind: CodeViewKind) {
        switch kind {
        case .code:
            shellOpen = false
            if terminalLook { setTerminalLook(false) }
        case .terminal:
            shellOpen = false
            openTerminal()
        }
    }

    /// Terminal from the launchpad opens a fresh thread in its terminal
    /// look; in a thread it flips that thread.
    private func openTerminal() {
        if thread == nil {
            thread = CodeThreadTarget(sessionId: nil)
            activeSessionId = nil
        }
        setTerminalLook(true)
    }

    private func setTerminalLook(_ on: Bool) {
        guard let key = threadKey else { return }
        if on { terminalKeys.insert(key) } else { terminalKeys.remove(key) }
        saveTerminalKeys()
    }

    private func saveTerminalKeys() {
        // Fresh-thread keys (UUIDs) don't outlive the launch; session ids do.
        UserDefaults.standard.set(terminalKeys.filter { UUID(uuidString: $0) == nil }.sorted(), forKey: Self.terminalKeysKey)
    }

    /// New code thread: back to the launchpad (the web's `setActiveSession(null)`).
    private func newThread() {
        Haptics.light()
        thread = nil
        activeSessionId = nil
        greeting = Self.greetings.randomElement() ?? greeting
    }

    private func open(sessionId: String) {
        thread = CodeThreadTarget(sessionId: sessionId)
        activeSessionId = sessionId
        markReviewed(sessionId)
    }

    /// Opening a session clears its "Ready for review" flag (C6). Only
    /// when it is set, so a plain open makes no extra write; a failure is
    /// silent (the flag just stays until the next open).
    private func markReviewed(_ sessionId: String) {
        if let known = sessions.first(where: { $0.id == sessionId }), !known.readyForReview { return }
        Task { try? await CodeSessionsClient().markReviewed(sessionId: sessionId) }
    }

    private func sessionChanged(_ id: String?) {
        // Guidance's new-session action uses the existing empty-thread flow.
        if id == nil, activeSessionId != nil {
            activeSessionId = nil
            thread = CodeThreadTarget(sessionId: nil)
            return
        }
        guard let id, id != activeSessionId else { return }
        let isNew = activeSessionId == nil
        if isNew, let fresh = thread?.id.uuidString, terminalKeys.remove(fresh) != nil {
            // The fresh thread's terminal look moves to its new session.
            terminalKeys.insert(id)
            saveTerminalKeys()
        }
        activeSessionId = id
        if isNew, CodePermissionMode(rawValue: permissionRaw) != .manual {
            applyPermission(to: id)
        }
        if isNew, UserDefaults.standard.bool(forKey: CodeWorktree.storageKey) {
            // The launch's Worktree pick isolates this thread (CodeCanvas
            // `isolation: pendingWorktree ? 'worktree' : 'none'`).
            UserDefaults.standard.set(false, forKey: CodeWorktree.storageKey)
            Task {
                do {
                    try await AgentChatClient().updateSessionMetadata(sessionId: id, metadata: ["isolation": "worktree"])
                } catch {
                    actionError = FriendlyErrorMessage.from(error.localizedDescription)
                }
            }
        }
        Task {
            // The session names itself from the first turn; pick that up.
            await loadSessions()
            try? await Task.sleep(for: .seconds(4))
            await loadSessions()
        }
    }

    private func applyPermission(to sessionId: String) {
        let mode = CodePermissionMode(rawValue: permissionRaw) ?? .manual
        Task {
            do {
                try await CodeSessionsClient().applyPermission(sessionId: sessionId, mode: mode)
            } catch {
                actionError = FriendlyErrorMessage.from(error.localizedDescription)
            }
        }
    }

    private func beginRename() {
        guard let activeSessionId else { return }
        renameText = sessions.first { $0.id == activeSessionId }?.name ?? ""
        isRenamePresented = true
    }

    private func commitRename() {
        let name = renameText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let activeSessionId, !name.isEmpty else { return }
        Task {
            do {
                try await CodeSessionsClient().rename(sessionId: activeSessionId, name: name)
                await loadSessions()
            } catch {
                actionError = FriendlyErrorMessage.from(error.localizedDescription)
            }
        }
    }

    private func archiveActive() {
        guard let activeSessionId else { return }
        archive(activeSessionId)
    }

    /// Archive (closing a card, or Archive from a menu): it leaves the open
    /// list; the thread on screen goes back to the launchpad.
    private func archive(_ sessionId: String) {
        if sessionId == activeSessionId { newThread() }
        sessions.removeAll { $0.id == sessionId }
        Task {
            do {
                try await CodeSessionsClient().archive(sessionId: sessionId)
            } catch {
                actionError = FriendlyErrorMessage.from(error.localizedDescription)
            }
            await loadSessions()
        }
    }

    /// Hold-to-delete from the sessions view (archived sessions).
    private func deleteSession(_ sessionId: String) {
        if sessionId == activeSessionId { newThread() }
        sessions.removeAll { $0.id == sessionId }
        Task {
            do {
                // Hold-to-delete works on any row: archive first (best effort), then delete.
                try? await CodeSessionsClient().archive(sessionId: sessionId)
                try await CodeSessionsClient().delete(sessionId: sessionId)
            } catch {
                actionError = FriendlyErrorMessage.from(error.localizedDescription)
            }
            await loadSessions()
        }
    }

    // MARK: - Loading

    @MainActor
    private func loadSessions() async {
        // GET /api/v1/agent-sessions → { sessions, count }; a failed read
        // keeps what is on screen.
        if let list = try? await AgentChatClient().listSessions() {
            sessions = list
            for child in list.reversed() where child.active {
                if let parent = child.sideChatOf, parent != child.id { sideThreads[parent] = child.id }
            }
        }
    }

    /// The computer's working folder and branch (gizzi-code `v1/path` + `v1/vcs`).
    @MainActor
    private func loadFolder() async {
        guard let baseURL = await InstanceConnection.resolveBaseURL(from: instanceStore) else {
            folder = nil
            return
        }
        folder = try? await CodeFolderClient.load(baseURL: baseURL)
    }

    #if DEBUG
    /// `-open-code-thread`, `-open-code-thread-id <id>`, `-open-code-terminal`, `-open-code-shell`,
    /// `-open-code-overview`, `-open-code-usage`, `-open-code-pane <kind>`, `-mesh-proxy-selfcheck`
    /// (DEBUG only): land on a state for screenshot verification. One-shot.
    private func applyDebugArgs() {
        guard !didApplyDebugArgs else { return }
        didApplyDebugArgs = true
        if launchArgumentEnabled("open-code-thread") {
            thread = CodeThreadTarget(sessionId: nil)
        }
        if let threadId = UserDefaults.standard.string(forKey: "open-code-thread-id") {
            open(sessionId: threadId)
        }
        if launchArgumentEnabled("open-code-terminal") {
            openTerminal()
        }
        if launchArgumentEnabled("open-code-shell") {
            shellOpen = true
        }
        if launchArgumentEnabled("open-code-overview") {
            openSessionsView()
        }
        if launchArgumentEnabled("open-code-usage") {
            showUsage = true
        }
        // `-open-code-pane <kind>` (session, changes, browser, computer, files,
        // artifacts, transcript, tasks, codemap): opens a thread, then the pane.
        if let raw = UserDefaults.standard.string(forKey: "open-code-pane"), let kind = CodePaneKind(rawValue: raw) {
            if thread == nil { thread = CodeThreadTarget(sessionId: nil) }
            openPane(kind)
        }
        if launchArgumentEnabled("mesh-proxy-selfcheck") {
            MeshClient.runProxySelfCheck()
        }
        // Code sessions view (phone calm I9): `-calm-code-sessions`,
        // `-calm-code-filter=<filter>`, `-calm-code-scheduled`,
        // `-calm-code-start`, `-calm-code-device`, `-calm-code-connect`.
        var opening = CodeSessionsOpening()
        var wantsSessions = launchArgumentEnabled(LaunchArgument.calmCodeSessions)
        if let raw = launchArgumentValue(LaunchArgument.calmCodeFilter), let filter = CodeSessionFilter(argument: raw) {
            opening.filter = filter
            wantsSessions = true
        }
        if launchArgumentEnabled(LaunchArgument.calmCodeScheduled) {
            opening.screen = .scheduled
            wantsSessions = true
        }
        if launchArgumentEnabled(LaunchArgument.calmCodeStart) {
            opening.screen = .start
            wantsSessions = true
        }
        if launchArgumentEnabled(LaunchArgument.calmCodeDevice) {
            opening.deviceSheet = true
            wantsSessions = true
        }
        if launchArgumentEnabled(LaunchArgument.calmCodeConnect) {
            opening.connectSheet = true
            wantsSessions = true
        }
        if wantsSessions { sessionsView = opening }
    }
    #endif
}

// MARK: - View picker

/// Code mode's two views: the thread as a chat, or the thread in its
/// terminal look. The computer's shell lives behind the computer icon.
enum CodeViewKind: CaseIterable {
    case code, terminal

    var label: String {
        switch self {
        case .code: return "Code"
        case .terminal: return "Terminal"
        }
    }

    var detail: String {
        switch self {
        case .code: return "The session as a chat"
        case .terminal: return "The same session, drawn as a terminal"
        }
    }

    var icon: String {
        switch self {
        case .code: return "bubble.left"
        case .terminal: return "apple.terminal"
        }
    }
}

/// The header's view button: shows the view on screen, opens the picker.
extension Notification.Name {
    /// A view picked in the Code composer's view switch (object: CodeViewKind).
    static let codePickView = Notification.Name("allternit.code.pick-view")
    /// "Open shell" on a computer row of the environment sheet.
    static let codeOpenShell = Notification.Name("allternit.code.open-shell")
    /// A blocked-pane push or link: `DeepLinkRouter.takeLiveTarget()` holds where.
    static let codeOpenLiveSession = Notification.Name("allternit.code.open-live-session")
}

/// The Code view switch (bottom right of the composer, or of the shell): one
/// tap opens Code · Terminal with the current one checked.
struct CodeViewMenu: View {
    let current: CodeViewKind
    var tint: Color = Color("TextPrimary")

    private var kinds: [CodeViewKind] { CodeViewKind.allCases }

    var body: some View {
        Menu {
            ForEach(kinds, id: \.self) { kind in
                Button {
                    NotificationCenter.default.post(name: .codePickView, object: kind)
                } label: {
                    if kind == current {
                        Label(kind.label, systemImage: "checkmark")
                    } else {
                        Label(kind.label, systemImage: kind.icon)
                    }
                }
            }
        } label: {
            Image(systemName: current.icon)
                .font(.system(size: 15))
                .foregroundColor(tint)
                .frame(width: PhoneHeaderMetrics.capsuleIcon, height: PhoneHeaderMetrics.barHeight)
                .contentShape(Rectangle())
        }
        .accessibilityLabel("View: \(current.label)")
        .accessibilityHint("Switch between Code and Terminal")
    }
}


// MARK: - Zoom from the sessions icon

/// The sessions icon is the zoom's source on iOS 18+ (no-op on 17).
private struct CodeSessionsZoomSource: ViewModifier {
    let namespace: Namespace.ID

    func body(content: Content) -> some View {
        if #available(iOS 18.0, *) {
            content.matchedTransitionSource(id: CodeSessionsZoomID.value, in: namespace)
        } else {
            content
        }
    }
}

/// The Code sessions view zooms out of the icon on iOS 18+.
private struct CodeSessionsZoomDestination: ViewModifier {
    let namespace: Namespace.ID

    func body(content: Content) -> some View {
        if #available(iOS 18.0, *) {
            content.navigationTransition(.zoom(sourceID: CodeSessionsZoomID.value, in: namespace))
        } else {
            content
        }
    }
}

private enum CodeSessionsZoomID {
    static let value = "code-sessions-icon"
}


/// The shell header's title: the computer's name and a live status dot.
private struct ShellHeaderTitle: View {
    let ink: Color
    @ObservedObject private var relay = RuntimeRelayStore.shared

    var body: some View {
        let device = relay.activeDevice
        HStack(spacing: 6) {
            Circle()
                .fill((device?.isOnline ?? false) ? Theme.statusSuccess : TerminalPalette.secondary)
                .frame(width: 8, height: 8)
            Text(device.map { $0.name.isEmpty ? "Allternit runtime" : $0.name } ?? "Shell")
                .font(.system(size: 15, weight: .semibold, design: .monospaced))
                .foregroundColor(ink)
                .lineLimit(1)
        }
        .accessibilityElement(children: .combine)
        .accessibilityLabel("\(device?.name ?? "Computer"), \((device?.isOnline ?? false) ? "online" : "offline")")
    }
}

/// The session the title menu's Share opens the share-link sheet for.
private struct CodeShareTarget: Identifiable {
    let id: String
    let title: String
    let messages: [MessageRecord]
}
