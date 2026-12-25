import SwiftUI
import UIKit

// MARK: - Chat surface (Home)

/// Home chrome (allternit-ai src/fabric-session/phone/screens/ChatsScreen.tsx):
/// the phone header — ☰, the open chat's name (blank on a new chat), the chat
/// ⋯ menu and New chat — above the shared chat content.
/// The Code tab hosts the same `ChatContentView` inside its own navigation
/// chrome (CodeModeView), so code threads reuse the chat UI.
struct ChatView: View {
    @Binding var selectedSessionId: String?
    @Binding var isSidebarOpen: Bool

    @StateObject private var viewModel = ChatViewModel()
    @ObservedObject private var sessions = ShellSessionsStore.shared
    @ObservedObject private var pins = RailPinsStore.shared
    @ObservedObject private var brain = BrainStore.shared
    @State private var isShareLinkPresented = false
    /// The chat ⋯ menu (phone calm pass step 22; web PhoneChatMenu).
    @State private var isChatMenuOpen = false
    @State private var isLookPresented = false
    @Environment(\.activeLook) private var activeLook
    @State private var isBrainCapturePresented = false
    @State private var isSaveTestCasePresented = false
    @State private var isRunOnPhonePresented = false
    @State private var menuError: String?

    private var menuItems: [ChatMenuItem] {
        let id = viewModel.currentSessionId
        return chatMenuItems(ChatMenuInput(
            hasSession: id != nil,
            hasMessages: !viewModel.messages.isEmpty,
            pinned: id.map { pins.isPinned($0) } ?? false,
            allowsPhoneRun: true,
            hasBrain: brain.hasBrain
        ))
    }

    /// The open chat's name, else no title (ChatsScreen `activeChat?.name`).
    /// The launch screen shows the A://TERNIT wordmark in the bar instead.
    private var title: String {
        let id = viewModel.currentSessionId ?? selectedSessionId
        if let name = sessions.session(id: id)?.name, !name.isEmpty { return name }
        // An incognito chat says so in the bar (web: the thread is "Incognito").
        if viewModel.isIncognito { return "Incognito" }
        return ""
    }

    var body: some View {
        VStack(spacing: 0) {
            // Batch 2 standard header: ☰ left, the capsule right with
            // Sessions · Pages. No Search or Filter on a mode home. The open
            // chat's title opens its own menu (Share link, Pin, Save as test
            // case, Archive), so chat actions stay one tap away.
            PhoneHeader(
                title: title,
                onTitleTap: viewModel.currentSessionId != nil ? { isChatMenuOpen = true } : nil,
                onMenu: { isSidebarOpen = true }
            ) {
                PhoneHeaderCapsule {
                    // Home's Sessions view: every session, the same screen
                    // the rail's Recents › View all opens (.shellOpenOverview).
                    CodeSessionsButton(label: "Sessions") {
                        NotificationCenter.default.post(name: .shellOpenOverview, object: nil)
                    }
                }
                .padding(.trailing, 10)
            }
            .popover(isPresented: $isChatMenuOpen, attachmentAnchor: .point(.leading), arrowEdge: .top) {
                ChatMenuPopover(items: menuItems, onSelect: selectMenuItem, onClose: { isChatMenuOpen = false }, onLook: openLook)
                    .presentationCompactAdaptation(.popover)
            }

            ChatContentView(
                sessionId: selectedSessionId,
                viewModel: viewModel,
                launchStyle: true,
                chatMenuHoldsExtras: true,
                onNewChat: startNewChat
            )

        }
        .background(activeLook == nil ? Color("BgPrimary") : Color.clear)
        .lookOnGlass()
        .sheet(isPresented: $isLookPresented) { LookSheet(screen: LookShell.shared.screen) }
        .sheet(isPresented: $isShareLinkPresented) {
            ThreadShareSheet(sessionId: viewModel.currentSessionId, title: title.isEmpty ? "Allternit" : title, messages: viewModel.messages)
        }
        .sheet(isPresented: $isSaveTestCasePresented) {
            if let id = viewModel.currentSessionId {
                SaveTestCaseSheet(sessionId: id)
            }
        }
        .sheet(isPresented: $isBrainCapturePresented) {
            BrainCaptureSheet()
        }
        // "Run on my phone" from the chat menu: the menu closes, then the
        // row's states (no phone, offline, pick a phone) show here and the
        // sheet closes once a phone is armed.
        .sheet(isPresented: $isRunOnPhonePresented) {
            VStack(alignment: .leading, spacing: 12) {
                Text("Run on my phone")
                    .font(.system(size: 17, weight: .semibold))
                    .foregroundColor(Color("TextPrimary"))
                RunOnPhoneRow(onArmed: { isRunOnPhonePresented = false })
                Spacer(minLength: 0)
            }
            .padding(20)
            .presentationDetents([.medium])
            .presentationDragIndicator(.visible)
        }
        .alert("Couldn't archive this chat", isPresented: Binding(
            get: { menuError != nil },
            set: { if !$0 { menuError = nil } }
        )) {
            Button("OK", role: .cancel) { menuError = nil }
        } message: {
            Text(menuError ?? "")
        }
        .onAppear {
            #if DEBUG
            // `-open-chat-menu` (DEBUG only): the ⋯ menu for screenshots.
            if launchArgumentEnabled(LaunchArgument.openChatMenu) {
                Task { @MainActor in
                    try? await Task.sleep(for: .milliseconds(600))
                    isChatMenuOpen = true
                }
            }
            #endif
        }
        // The drawer's New chat / New pill: start fresh even when the
        // selection was already nil (a just-sent chat has no selection).
        .onReceive(NotificationCenter.default.publisher(for: .shellNewChat)) { _ in
            startNewChat()
        }
        // The New pill's Incognito: a fresh chat stamped ephemeral, kept out
        // of history.
        .onReceive(NotificationCenter.default.publisher(for: .shellNewIncognitoChat)) { _ in
            selectedSessionId = nil
            viewModel.startNewSession(ephemeral: true)
        }
        // A sent first message names the chat (after its first reply): pick
        // up the new title when a turn settles.
        .task(id: "\(viewModel.currentSessionId ?? "")|\(viewModel.isStreaming)") {
            // Drawer rows: this chat shows "Working" while it streams and is never unread.
            sessions.setActive(viewModel.currentSessionId, streaming: viewModel.isStreaming)
            guard !viewModel.isStreaming else { return }
            if ACILocalImageStore.isLocal(viewModel.currentSessionId) {
                sessions.loadLocalImages()
                return
            }
            if sessions.session(id: viewModel.currentSessionId) == nil || viewModel.currentSessionId != nil {
                await sessions.load()
                if let id = viewModel.currentSessionId { sessions.markSeen(id) }
            }
        }
        .onDisappear {
            sessions.setActive(nil, streaming: viewModel.isStreaming)
            // The "To:" target belongs to this chat; it never carries into another one.
            RuntimeTargetStore.shared.clear()
        }
    }

    private func startNewChat() {
        selectedSessionId = nil
        viewModel.startNewSession()
    }

    private func openLook() {
        isChatMenuOpen = false
        Task { @MainActor in
            // Let the popover finish closing before a sheet comes up.
            try? await Task.sleep(for: .milliseconds(300))
            isLookPresented = true
        }
    }

    private func selectMenuItem(_ item: ChatMenuItem) {
        switch item {
        case .runOnPhone, .captureToBrain, .shareLink, .saveTestCase:
            isChatMenuOpen = false
            Task { @MainActor in
                // Let the popover finish closing before a sheet comes up.
                try? await Task.sleep(for: .milliseconds(300))
                switch item {
                case .shareLink: isShareLinkPresented = true
                case .captureToBrain: isBrainCapturePresented = true
                case .runOnPhone: isRunOnPhonePresented = true
                default: isSaveTestCasePresented = true
                }
            }
        case .pin, .unpin:
            guard let id = viewModel.currentSessionId else { return }
            Haptics.selection()
            pins.toggle(id: id, kind: "chat", mode: "chat")
            isChatMenuOpen = false
        case .archive:
            guard let id = viewModel.currentSessionId else { return }
            Haptics.light()
            isChatMenuOpen = false
            Task {
                do {
                    try await sessions.archive(id: id)
                    startNewChat()
                } catch {
                    menuError = plainErrorText(error)
                }
            }
        }
    }
}

/// The chat ⋯ menu's rows (web PhoneChatMenu): Run on my phone and Capture
/// to brain (moved from the + sheet), Share link (from the header), then
/// Pin / Unpin and Archive while a saved chat is open. A popover, so it
/// grows from ⋯; glass on iOS 26.
private struct ChatMenuPopover: View {
    let items: [ChatMenuItem]
    let onSelect: (ChatMenuItem) -> Void
    let onClose: () -> Void
    let onLook: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            // Every row closes the menu (selectMenuItem); Run on my phone
            // opens its own sheet after the menu is gone.
            ForEach(items, id: \.self) { item in
                Group {
                    Button(action: { onSelect(item) }) {
                        HStack(spacing: 12) {
                            Image(systemName: icon(item))
                                .font(.system(size: 16))
                                .foregroundColor(Color("TextPrimary"))
                                .frame(width: 24)
                                .accessibilityHidden(true)
                            Text(label(item))
                                .font(.system(size: 15))
                                .foregroundColor(Color("TextPrimary"))
                            Spacer(minLength: 0)
                        }
                        .padding(.horizontal, 12)
                        .frame(minHeight: 44)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                }
            }
            Button(action: onLook) {
                HStack(spacing: 12) {
                    Image(systemName: "paintbrush")
                        .font(.system(size: 16))
                        .foregroundColor(Color("TextPrimary"))
                        .frame(width: 24)
                        .accessibilityHidden(true)
                    Text("Look")
                        .font(.system(size: 15))
                        .foregroundColor(Color("TextPrimary"))
                    Spacer(minLength: 0)
                }
                .padding(.horizontal, 12)
                .frame(minHeight: 44)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
        }
        .padding(8)
        .frame(width: 300)
    }

    private func label(_ item: ChatMenuItem) -> String {
        switch item {
        case .runOnPhone: return "Run on my phone"
        case .captureToBrain: return "Capture to brain"
        case .shareLink: return "Share link"
        case .pin: return "Pin"
        case .unpin: return "Unpin"
        case .saveTestCase: return "Save as test case"
        case .archive: return "Archive"
        }
    }

    private func icon(_ item: ChatMenuItem) -> String {
        switch item {
        case .runOnPhone: return "iphone"
        case .captureToBrain: return "brain.head.profile"
        case .shareLink: return "link"
        case .pin: return "pin"
        case .unpin: return "pin.slash"
        case .saveTestCase: return "flask"
        case .archive: return "archivebox"
        }
    }
}

private struct FreeSwitchConfirmation: ViewModifier {
    @ObservedObject var viewModel: ChatViewModel

    private var isPresented: Binding<Bool> {
        Binding(
            get: { viewModel.freeSwitch != nil },
            set: { visible in
                if !visible { viewModel.answerFreeSwitch(false) }
            }
        )
    }

    func body(content: Content) -> some View {
        content
            .alert("Free key limit reached", isPresented: isPresented, presenting: viewModel.freeSwitch) { next in
                Button("Use " + next.name + " once") { viewModel.answerFreeSwitch(true) }
                Button("Wait", role: .cancel) { viewModel.answerFreeSwitch(false) }
            } message: { next in
                Text("Send this conversation to " + next.name + " once? " + next.disclosure)
            }
            .onDisappear { viewModel.answerFreeSwitch(false) }
    }
}

// MARK: - Shared chat content

/// The chat experience itself — the launch screen or the message feed, and
/// the composer — with no host chrome. The host owns the `ChatViewModel`
/// (as @StateObject) so its chrome can drive it, and supplies the session id
/// to load. Session-create context derives from the current app mode, so
/// hosting this under `.code` stamps new sessions with `origin_surface='code'`.
struct ChatContentView: View {
    let sessionId: String?
    @ObservedObject var viewModel: ChatViewModel
    /// Scroll-to-bottom button: the transcript is more than one screen above its end.
    @State private var jumpFar = false
    /// Follow new text only while the reader is at the bottom.
    @State private var tail = TailFollow()
    @ReducedMotion private var reducedMotion
    /// Chat wait B: the sent message held at the top while the answer grows (see `AnswerRoom`).
    @State private var answerAnchorId: String?
    @State private var answerTurnHeight: CGFloat = 0
    @State private var answerViewport: CGFloat = 0
    /// Home: the web chat launch screen (greeting, composer with its full
    /// deck, the template gallery) and the compact deck in a session. Other
    /// hosts get the plain composer.
    var launchStyle: Bool = false
    /// Code's Terminal choice: this same thread drawn as a terminal session
    /// (dark surface, `❯` prompts, `●` tool lines) with the Code prompt and
    /// its status row in place of the chat composer.
    var terminalLook: Bool = false
    /// The working folder and branch for the terminal's header and status row.
    var codeFolder: CodeFolderInfo? = nil
    /// The status row's "Chat" item on the terminal view.
    var onLeaveTerminal: (() -> Void)? = nil
    /// The status row's "Terminal" item in a Code thread's chat view.
    var onEnterTerminal: (() -> Void)? = nil
    /// A bot thread's tabs, in the tray above the composer card
    /// (BotChatSessionView's BotThreadTopDeck); the compact deck rides under it.
    var composerTopDeck: AnyView? = nil
    /// The composer's hint in place of "Reply…" ("Message Goldie…").
    var composerPlaceholder: String? = nil
    /// A bot thread's stage (face, status, Needs you, Plan): the first rows of
    /// the one transcript scroll, so it scrolls with the page.
    var transcriptHeader: AnyView? = nil
    /// The stage already shows cards: no empty-chat hint under them.
    var hidesStageHint: Bool = false
    /// The stage shows the bot's greeting bubble: no transcript rows (the
    /// stored greeting) and no empty-chat hint until someone speaks.
    var hidesTranscriptForGreeting: Bool = false
    /// The artifact session this chat belongs to. Its context and composer come
    /// from the session, never from what's picked on the home screen.
    var artifactStudio: ArtifactStudioSession? = nil
    /// Artifacts ▾ → All artifacts, in an artifact session.
    var onAllArtifacts: (() -> Void)? = nil
    /// The studio a picked artifact mode just started (Send in the composer).
    @State private var startedStudio: ArtifactStudioSession?
    @State private var artifactStartError: String?
    /// The host has a chat ⋯ menu (ChatView), so Run on my phone and Capture
    /// to brain leave the + sheet. Other hosts keep them in the sheet.
    var chatMenuHoldsExtras: Bool = false
    /// "Start a new chat" on an ended chat. The host clears its selected session; nil starts one in place.
    var onNewChat: (() -> Void)? = nil
    @ObservedObject private var sessions = ShellSessionsStore.shared

    @EnvironmentObject private var modeStore: AppModeStore
    @EnvironmentObject private var agentModeStore: AgentModeStore
    @Environment(\.chatBot) private var chatBot
    /// A background (StageBackdropView) is drawn behind this chat: the page fills step aside.
    @Environment(\.backdropUnderneath) private var backdropUnderneath
    @StateObject private var modelStore = ModelStore.shared
    /// "Run on my phone": the armed phone and this chat's phone task cards.
    @ObservedObject private var phoneRuns = PhoneRunStore.shared
    /// Selected project — stamped into the next session's create metadata
    /// (`metadata.projectId`) so the Projects feature can group it.
    @StateObject private var projectStore = ProjectStore.shared
    /// Ready for you: the new-chat sequence (OpenUI channels step 21).
    @StateObject private var readyModel = ReadySequenceModel()
    @ObservedObject private var permissionStore = ChatPermissionStore.shared
    @ObservedObject private var startStore = SessionStartStore.shared
    /// Staged composer attachments — owned here (next to the view model that
    /// uploads them) and handed to the composer for the pickers and previews.
    @StateObject private var attachmentStore = AttachmentStore()
    @ObservedObject private var usageStore = UsageStore.shared
    @State private var inputText: String = ""
    @State private var isShareLinkPresented = false
    @StateObject private var voiceHost = VoiceHost()
    /// Edit-resend: id of the last user bubble whose "Edit" filled the
    /// composer; non-nil routes the next send through
    /// `ChatViewModel.resendEditedMessage` (truncate + re-send).
    @State private var editingMessageId: String? = nil
    @State private var isCodePlusSheetPresented = false
    @State private var activeArtifact: ArtifactRecord? = nil
    @State private var isModelPickerPresented = false
    /// The ChatGPT sign-in a signed-out error card opens.
    @State private var connectSheet: ConnSheet? = nil
    @Environment(\.scenePhase) private var scenePhase

    /// The mode + agent state the NEXT session create should be stamped
    /// with. Composer-level controls only apply pre-session, so pushing
    /// this into the view model can never mutate a live session.
    private var sessionContext: SessionContext {
        if let artifactStudio {
            return SessionContext(originSurface: "cowork", sessionMode: "agent", agentModeId: artifactStudio.kind.modeId)
        }
        let mode = modeStore.mode
        let agentOn = agentModeStore.isAgentEnabled(for: mode)
        return SessionContext(
            originSurface: mode.originSurface,
            sessionMode: agentModeStore.sessionMode(for: mode),
            agentId: agentOn ? agentModeStore.selectedAgentId(for: mode) : nil,
            agentName: agentOn ? agentModeStore.selectedAgent(for: mode)?.name : nil,
            agentModeId: agentOn ? agentModeStore.selectedTile(for: mode).rawValue : nil,
            projectId: projectStore.selectedProjectId,
            ephemeral: viewModel.isIncognito,
            persona: OnboardingStore.shared.persona?.rawValue,
            permissionMode: (mode == .chat || mode == .cowork) ? permissionStore.pendingMode.rawValue : nil
        )
    }

    /// A bot thread whose bot runs on a runtime other than Allternit's own: its runs go to
    /// that runtime's session without an @ (contract E). nil for Connected bots and custom harnesses.
    private var botRuntimeTargetId: String? {
        guard let bot = chatBot, BotBrainPickerSheet.connectedVendor(bot) == nil else { return nil }
        let runtimes = RuntimeRegistryStore.shared.runtimes
        let brain = RuntimeRegistry.resolveRuntime(bot.config?["botBrain"]?.jObject ?? [:], in: runtimes)
        guard let id = brain["runtime"]?.jString, id != "custom",
              let entry = RuntimeRegistry.get(id, in: runtimes), entry.category != "native" else { return nil }
        return entry.id
    }

    /// Model for the next send: the user's manual picker choice always
    /// wins; a selected agent defers to the SERVER (the bridge applies the
    /// agent's own model when runtimeModelId is absent); otherwise the
    /// persisted/auto-selected model goes out as before.
    /// Image or Artifact mode is the selected deck tile: the send carries the raw text as `image_prompt`.
    private var isImageMode: Bool {
        if artifactStudio?.kind.modeId == "image" { return true }
        let mode = modeStore.mode
        guard agentModeStore.isAgentEnabled(for: mode) else { return false }
        let tile = agentModeStore.selectedTile(for: mode)
        return tile == .image || tile == .artifact
    }

    private var modelForSend: String? {
        // A plain chat on another runtime sends the brain its chip shows (RuntimeChatBrain), never a
        // pick that runtime cannot run. Bot threads (agentId set) keep the existing rule.
        let pick = (modelStore.didManuallySelectModel || sessionContext.agentId == nil) ? modelStore.selectedModelId : nil
        guard sessionContext.agentId == nil else { return pick }
        return RuntimeChatBrain.modelId(runtimeId: ChatRuntimeStore.shared.runtimeId, pick: pick,
                                        in: RuntimeRegistryStore.shared.runtimes)
    }

    /// Code's terminal view renders the thread as a terminal session (dark,
    /// monospace, `❯` prompts) instead of chat messages.
    private var isTerminal: Bool { terminalLook }

    /// A Code thread (chat view): it keeps the Code prompt.
    private var isCodeThread: Bool { modeStore.mode == .code && onEnterTerminal != nil }

    private var showsLaunch: Bool {
        launchStyle && viewModel.messages.isEmpty && !isTerminal
    }

    var body: some View {
        Group {
            if showsLaunch {
                launchLayout
            } else {
                sessionLayout
            }
        }
        .animation(.easeOut(duration: 0.2), value: voiceHost.presentation)
        .sheet(isPresented: $isShareLinkPresented) {
            ThreadShareSheet(
                sessionId: viewModel.currentSessionId,
                title: ShellSessionsStore.shared.session(id: viewModel.currentSessionId)?.displayTitle ?? "Chat",
                messages: viewModel.messages
            )
        }
        .overlay(alignment: .top) {
            if voiceHost.presentation == .floating, let model = voiceHost.viewModel {
                VoiceFloatingControls(host: voiceHost, model: model) {
                    if let seconds = voiceHost.end() { viewModel.appendVoiceSummary(durationSeconds: seconds) }
                }
            }
        }
        .voiceHostWiring(voiceHost, chat: viewModel)
        .onReceive(NotificationCenter.default.publisher(for: .liveRunWatchRequested)) { _ in
            // allternit://live/<runId>/watch: the call with the run's preview.
            if voiceHost.isActive {
                voiceHost.present(.full)
            } else {
                voiceHost.start(chat: viewModel, runtimeModelId: modelStore.selectedModelId,
                                effort: modelStore.effortForSend, bot: chatBot, presentation: .full)
            }
        }
        .fullScreenCover(item: $startedStudio) { session in
            ArtifactStudioView(studio: session)
                .id(session.sessionId)
        }
        .alert("Couldn't start", isPresented: Binding(
            get: { artifactStartError != nil },
            set: { if !$0 { artifactStartError = nil } }
        )) {
            Button("OK", role: .cancel) {}
        } message: {
            Text(artifactStartError ?? "")
        }
        .fullScreenCover(isPresented: Binding(
            get: { voiceHost.presentation == .full && voiceHost.viewModel != nil },
            set: { if !$0, voiceHost.presentation == .full { voiceHost.presentation = voiceHost.isActive ? .bar : .none } }
        )) {
            if let voiceModel = voiceHost.viewModel {
                VoiceModeView(host: voiceHost, viewModel: voiceModel, bot: chatBot, onEnd: { durationSeconds in
                    // Files the "Voice chat ended · Ns" card into the feed; the
                    // conversation itself is already in the thread.
                    viewModel.appendVoiceSummary(durationSeconds: durationSeconds)
                })
                // Clear: the stage fades in round the travelling orb, over this chat.
                .presentationBackground(.clear)
            }
        }
        .onDisappear {
            viewModel.isChatVisible = false
            viewModel.declineBrowserImage()
            // Leaving the thread ends the call (the engine owns the mic) — but
            // not when the full-screen cover is what covered this view.
            if voiceHost.presentation != .full { voiceHost.end() }
        }
        .sheet(item: $activeArtifact) { artifact in
            ArtifactDetailsView(artifact: artifact)
        }
        // The agent's renders (media_generate images and videos,
        // artifact_check) run on this phone while its chat is open, like the
        // web's usePaneRender. An artifact studio runs the same loop itself,
        // with its editor's requests, so it isn't started twice.
        .task(id: artifactStudio == nil ? (viewModel.currentSessionId ?? sessionId ?? "") : "") {
            guard artifactStudio == nil, !SampleWorkspace.isEnabled,
                  let id = viewModel.currentSessionId ?? sessionId, !id.isEmpty, !ACILocalImageStore.isLocal(id) else { return }
            await viewModel.servePaneArtifactRequests(
                sessionId: id,
                run: nil,
                onProblem: { viewModel.transientError = $0 }
            )
        }
        .sheet(isPresented: $viewModel.imageBrowserPresented) {
            ACIWebBrowserView(initialURL: URL(string: "https://chatgpt.com/")!, onExit: { viewModel.imageBrowserPresented = false })
        }
        .sheet(isPresented: $isModelPickerPresented) {
            ModelPickerSheet(modelStore: modelStore)
        }
        // A prompt stashed while this chat is already on screen (the Meet
        // your bots intro's first job) fills the composer too.
        .onReceive(OnboardingStore.shared.$pendingPrompt.compactMap { $0 }) { prompt in
            inputText = prompt
            DispatchQueue.main.async { OnboardingStore.shared.pendingPrompt = nil }
        }
        .onReceive(ACILocalImageStore.shared.$threads) { _ in
            // @Published emits before assignment; refresh on the next main-actor turn.
            Task { @MainActor in viewModel.refreshLocalImageTurns() }
        }
        .onAppear {
            viewModel.isChatVisible = true
            viewModel.sessionContext = sessionContext
            // Files upload as they are attached; Send reuses them.
            viewModel.bind(attachmentStore)
            if let sessionId = sessionId {
                viewModel.loadSession(sessionId)
            }
            // An onboarding starter-task card stashes its prompt in
            // OnboardingStore.pendingPrompt — fill the composer with it once.
            if let prompt = OnboardingStore.shared.pendingPrompt {
                inputText = prompt
                OnboardingStore.shared.pendingPrompt = nil
            }
            #if DEBUG
            // `-stage-test-attachment` (DEBUG only): stages a generated image
            // so the composer previews and the upload path can be verified.
            if launchArgumentEnabled("stage-test-attachment") {
                stageTestAttachment()
            }
            // `-open-voice-mode` (DEBUG only): presents voice mode (idle).
            if launchArgumentEnabled("open-voice-mode") || launchArgumentEnabled("open-voice-settings") {
                voiceHost.start(chat: viewModel, runtimeModelId: modelStore.selectedModelId,
                                effort: modelStore.effortForSend, bot: chatBot, presentation: .full)
            }
            // `-voice-summary <seconds>` (DEBUG only): files a "Voice chat
            // ended · Ns" card into the feed.
            if let raw = UserDefaults.standard.string(forKey: "voice-summary"),
               let seconds = Int(raw), viewModel.messages.isEmpty {
                viewModel.appendVoiceSummary(durationSeconds: seconds)
            }
            // `-autosend <text>` (DEBUG only): sends one message on appear.
            if let text = UserDefaults.standard.string(forKey: "autosend"),
               sessionId == nil, viewModel.messages.isEmpty {
                viewModel.sendMessage(text, attachments: attachmentStore.attachments, runtimeModelId: modelForSend, effort: modelStore.effortForSend)
                attachmentStore.clear()
            }
            #endif
        }
        .onChange(of: sessionContext) { _, newContext in
            // Composer controls changed pre-session: the next create is
            // stamped with the new context.
            viewModel.sessionContext = newContext
        }
        .onChange(of: viewModel.currentSessionId) { _, newId in
            // A chat this composer just started took the pending permission
            // choice on its create; remember it for the pill.
            guard let newId, newId != sessionId else { return }
            permissionStore.bind(sessionId: newId, mode: permissionStore.pendingMode)
        }
        .onChange(of: sessionId) { _, newSessionId in
            // Tapping a history item swaps the session under this view.
            editingMessageId = nil
            if let newSessionId = newSessionId {
                viewModel.loadSession(newSessionId)
            } else if viewModel.currentSessionId != nil || !viewModel.messages.isEmpty {
                viewModel.startNewSession()
            }
        }
        .onChange(of: scenePhase) { _, newPhase in
            viewModel.handleScenePhase(newPhase)
        }
        .onChange(of: viewModel.needsBrainPick) { _, needs in
            // A send answered no_brain: the draft is back; pick a brain.
            guard needs else { return }
            viewModel.needsBrainPick = false
            isModelPickerPresented = true
        }
        .modifier(FreeSwitchConfirmation(viewModel: viewModel))
        .sheet(item: $viewModel.cloudCreditsRequest) { request in
            CloudCreditsSheet(request: request)
        }
        .onChange(of: viewModel.codeQuote) { _, quote in
            guard let quote else { return }
            inputText += (inputText.isEmpty ? "" : "\n") + quote + "\n"
            viewModel.codeQuote = nil
        }
        .onChange(of: viewModel.draftToRestore) { _, draft in
            // A send that never landed hands its text back so the user can
            // retry without retyping.
            guard let draft else { return }
            inputText = draft
            if let files = viewModel.attachmentsToRestore {
                attachmentStore.restore(files)
                viewModel.attachmentsToRestore = nil
            }
            viewModel.draftToRestore = nil
        }
    }

    // MARK: Launch screen

    /// True while the keyboard is up on the launch screen.
    @State private var launchKeyboardUp = false

    /// Web chat launch on the phone: the greeting sits in the middle of the
    /// space above the composer; the composer with its full deck rests at
    /// the bottom, and the template gallery (hidden once there's a draft)
    /// scrolls below it.
    private var launchLayout: some View {
        GeometryReader { proxy in
            ScrollView {
                VStack(spacing: 0) {
                    if let transientError = viewModel.transientError {
                        TransientErrorBanner(message: transientError, onDismiss: {
                            viewModel.transientError = nil
                        })
                    }
                    Spacer(minLength: 16)
                    ReadySequenceHost(model: readyModel)
                    ChatLaunchGreeting(showsMark: false)
                    Spacer(minLength: 16)
                    composer(deck: .full)
                    // Templates stay hidden until a Docs, Slides, Sites or
                    // Sheets mode is picked in Agent mode; then that mode's
                    // templates show.
                    if inputText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
                       agentModeStore.isAgentEnabled(for: modeStore.mode),
                       let tile = agentModeStore.selectedTile(for: modeStore.mode) as AgentModeTile?,
                       ArtifactModeGallery.tabs.contains(where: { $0.mode == tile }) {
                        ArtifactModeGallery(
                            preferredMode: tile,
                            showsTabs: false,
                            onSelectTemplate: { template in
                                agentModeStore.selectTile(template.mode, for: modeStore.mode)
                                agentModeStore.setAgentEnabled(true, for: modeStore.mode)
                                inputText = template.prompt
                            }
                        )
                        .padding(.top, 24)
                        .padding(.bottom, 16)
                        .transition(.opacity)
                    }
                }
                .padding(.horizontal, 14)
                .padding(.bottom, 8)
                .frame(minHeight: proxy.size.height)
                .background { KeyboardTapOffLayer() }
                // The greeting stays centered in the free area when the
                // keyboard rises: the spacers recenter on a spring.
                .animation(reducedMotion ? nil : .spring(response: 0.4, dampingFraction: 0.86), value: launchKeyboardUp)
                .animation(.easeOut(duration: 0.2), value: inputText.isEmpty)
                .animation(.easeOut(duration: 0.2), value: agentModeStore.isAgentEnabled(for: modeStore.mode))
            }
            .scrollDismissesKeyboard(.interactively)
            .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardWillShowNotification)) { _ in launchKeyboardUp = true }
            .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardWillHideNotification)) { _ in launchKeyboardUp = false }
            .background {
                ZStack {
                    BotWashedBackground()
                }
                .ignoresSafeArea()
            }
        }
    }

    // MARK: Session

    private var showJumpButton: Bool {
        guard !viewModel.messages.isEmpty else { return false }
        #if DEBUG
        if launchArgumentEnabled(LaunchArgument.calmJumpButton) { return true }
        #endif
        return jumpFar || tail.hasNew
    }

    /// The 40 pt glass scroll-to-bottom button. Smooth scroll, instant under reduced motion.
    private func jumpButton(_ action: @escaping () -> Void) -> some View {
        TailJumpButton(hasNew: tail.hasNew, action: action)
    }

    private func scrollToBottom(_ proxy: ScrollViewProxy) {
        Haptics.light()
        guard let lastId = viewModel.messages.last?.id else { return }
        if reducedMotion {
            proxy.scrollTo(lastId, anchor: .bottom)
        } else {
            withAnimation(.easeInOut(duration: 0.35)) { proxy.scrollTo(lastId, anchor: .bottom) }
        }
        tail.jumped()
    }

    /// One thread row (terminal or chat).
    @ViewBuilder
    private func threadRow(_ message: MessageRecord, hostedRun: PhoneTaskCardModel?) -> some View {
        if let change = message.codeTransition, viewModel.codeSelections.isEmpty {
            Text(change).font(.caption).foregroundStyle(Color.lookSystemSecondary).frame(maxWidth: .infinity)
        }
        if isTerminal {
            terminalRow(message)
        } else {
            messageRow(message, hostedRun: hostedRun)
        }
        ForEach(viewModel.codeSelections.filter { event in
            event.after == message.id || (!viewModel.messages.contains { $0.id == event.after } &&
                event.position > 0 && event.position <= viewModel.messages.count &&
                viewModel.messages[event.position - 1].id == message.id)
        }, id: \.self) { event in
            Text(event.label).font(.caption).foregroundStyle(Color.lookSystemSecondary).frame(maxWidth: .infinity)
        }
    }

    /// A thread started on a picked computer with a CLI runtime is that
    /// computer's terminal; its composer replaces the chat composer.
    @ViewBuilder
    private var sessionLayout: some View {
        if !isTerminal, let binding = startStore.binding(for: viewModel.currentSessionId),
           binding.kind == .terminal, binding.terminalId != nil {
            VStack(spacing: 0) {
                GuidanceControl(viewModel: viewModel, store: viewModel.guidance, onNewChat: onNewChat)
                BoundTerminalThread(binding: binding)
            }
        } else if let binding = startStore.binding(for: viewModel.currentSessionId),
                  binding.kind == .engine, binding.sessionId != nil {
            // Approvals come from the bound computer, not the app's current one.
            VStack(spacing: 0) {
                BoundEngineApprovals(binding: binding)
                chatSessionLayout
            }
        } else {
            chatSessionLayout
        }
    }

    private var chatSessionLayout: some View {
        VStack(spacing: 0) {
            // Transient load/send failure banner (dismissible).
            if let transientError = viewModel.transientError {
                TransientErrorBanner(message: transientError, onDismiss: {
                    viewModel.transientError = nil
                })
            }

            ScrollViewReader { scrollProxy in
                ScrollView {
                    LazyVStack(spacing: 20) {
                        if let transcriptHeader { transcriptHeader }
                        let runHosts = isTerminal ? [:] : phoneRunHosts
                        if viewModel.messages.isEmpty || hidesTranscriptForGreeting {
                            if hidesTranscriptForGreeting {
                                EmptyView()
                            } else if isTerminal {
                                // Code thread empty state: terminal boot header.
                                TerminalEmptyState(folder: codeFolder)
                                    .padding(.top, 24)
                            } else if isCodeThread {
                                // The Code look keeps Code's own empty state (the
                                // same lockup and hint), never Home's greeting.
                                TerminalEmptyState(folder: codeFolder, terminal: false)
                                    .padding(.top, 24)
                            } else if let artifactStudio {
                                ArtifactSessionEmptyState(kind: artifactStudio.kind)
                                    .padding(.top, 60)
                            } else if transcriptHeader != nil && hidesStageHint {
                                EmptyView()
                            } else {
                                ReadySequenceHost(model: readyModel)
                                    .padding(.top, 24)
                                ChatLaunchGreeting()
                                    .padding(.top, transcriptHeader != nil ? 0 : 60)
                            }
                        } else {
                            if !isTerminal, let parts = AnswerRoom.split(viewModel.messages, anchor: answerAnchorId) {
                                ForEach(parts.head) { message in
                                    threadRow(message, hostedRun: runHosts[message.id])
                                }
                                // The sent message and the answer under it: measured so the
                                // room below shrinks by what the answer adds.
                                VStack(spacing: AnswerRoom.rowSpacing) {
                                    ForEach(parts.turn) { message in
                                        threadRow(message, hostedRun: runHosts[message.id])
                                    }
                                }
                                .background(GeometryReader { Color.clear.preference(key: AnswerRoomTurnHeightKey.self, value: $0.size.height) })
                                Color.clear
                                    .frame(height: AnswerRoom.room(viewport: answerViewport, turnHeight: answerTurnHeight))
                                    .accessibilityHidden(true)
                            } else {
                                ForEach(viewModel.messages) { message in
                                    threadRow(message, hostedRun: runHosts[message.id])
                                }
                            }
                        }
                        if !isTerminal {
                            PhoneTaskCardsSection(sessionId: viewModel.currentSessionId, bot: chatBot,
                                                  hostedRunIds: Set(runHosts.values.map(\.runId)))
                        }
                        // iOS 17 has no scroll geometry callback: this marker leaving the
                        // lazy stack's window means the end is far away.
                        if #unavailable(iOS 18) {
                            Color.clear.frame(height: 1)
                                .onAppear { jumpFar = false }
                                .onDisappear { jumpFar = true }
                        }
                        // The end of the thread is in view: follow again (all iOS versions).
                        Color.clear.frame(height: 1)
                            .onAppear { tail.reachedBottom() }
                    }
                    .padding(.vertical, 16)
                    .keyboardTapOffPage()
                }
                // A thread with a stage above it scrolls from the start, and the
                // keyboard rising moves that offset: .interactively read it as a
                // drag and put the keyboard away at once. .immediately waits for
                // the reader's own drag.
                .scrollDismissesKeyboard(.immediately)
                .background(GeometryReader { Color.clear.preference(key: AnswerRoomViewportKey.self, value: $0.size.height) })
                .onPreferenceChange(AnswerRoomViewportKey.self) { answerViewport = $0 }
                .onPreferenceChange(AnswerRoomTurnHeightKey.self) { answerTurnHeight = $0 }
                .onChange(of: viewModel.isStreaming) { was, now in
                    // A turn started: anchor the sent message at the top, one scroll.
                    guard !isTerminal,
                          let id = AnswerRoom.anchorId(wasStreaming: was, isStreaming: now, messages: viewModel.messages) else { return }
                    answerAnchorId = id
                    tail.sent()
                    DispatchQueue.main.async {
                        if reducedMotion {
                            scrollProxy.scrollTo(id, anchor: .top)
                        } else {
                            withAnimation(.easeInOut(duration: 0.35)) { scrollProxy.scrollTo(id, anchor: .top) }
                        }
                    }
                }
                .onChange(of: viewModel.currentSessionId) { _, _ in
                    // Another chat: no anchor, no room.
                    answerAnchorId = nil
                    answerTurnHeight = 0
                }
                .modifier(JumpDistanceTracker(far: $jumpFar))
                .modifier(TailFollowTracker(tail: $tail))
                .overlay(alignment: .bottom) {
                    if showJumpButton {
                        jumpButton { scrollToBottom(scrollProxy) }
                            .padding(.bottom, 12)
                            .transition(reducedMotion ? .opacity : .opacity.combined(with: .scale(scale: 0.85)))
                    }
                }
                .animation(Motion.pick(Motion.deck, reduced: reducedMotion), value: showJumpButton)
                .onChange(of: viewModel.messages.last) { _, _ in
                    // Fires on new messages AND on streamed content changes;
                    // the view model's ~50ms flush coalescing bounds the rate.
                    guard let lastId = viewModel.messages.last?.id else { return }
                    // An anchored turn keeps the sent message at the top while it answers.
                    guard tail.follows,
                          AnswerRoom.followsBottom(anchored: answerAnchorId != nil, streaming: viewModel.isStreaming) else {
                        tail.grew()
                        return
                    }
                    // Animated scroll lags behind rapid streaming deltas.
                    if viewModel.isStreaming {
                        scrollProxy.scrollTo(lastId, anchor: .bottom)
                    } else {
                        withAnimation { scrollProxy.scrollTo(lastId, anchor: .bottom) }
                    }
                }
            }

            if editingMessageId != nil {
                editingBanner
            }

            // Quick voice bar while a voice conversation runs. It keeps its
            // place (hidden) under full voice, where the orb travels to and from.
            if voiceHost.presentation != .none, voiceHost.presentation != .floating, let voiceModel = voiceHost.viewModel {
                VoiceQuickBar(
                    viewModel: voiceModel,
                    bot: chatBot,
                    host: voiceHost,
                    docked: voiceHost.presentation == .bar,
                    // No system slide: the orb travels up from the bar (VoiceModeView).
                    onExpand: { voiceHost.present(.full) },
                    onEnd: {
                        if let seconds = voiceHost.end() {
                            viewModel.appendVoiceSummary(durationSeconds: seconds)
                        }
                    }
                )
                .transition(.move(edge: .bottom).combined(with: .opacity))
            }

            // Pictures and clips being made: one chip each, tap for the full
            // view, press and hold to peek (the strip draws nothing when idle).
            ACILocalImageOutputs(sessionId: viewModel.currentSessionId)
            RunningGenerationsStrip()
                // A signed-out error card's "Connect ChatGPT" opens the sign-in here.
                .sheet(item: $connectSheet) { sheet in
                    ConnectSheetView(sheet: sheet, store: ConnectionsStore.shared)
                }

            GuidanceControl(viewModel: viewModel, store: viewModel.guidance, onNewChat: onNewChat)

            if isTerminal {
                codeComposer(terminal: true)
            } else if isCodeThread {
                // Code threads keep the Code prompt (the same one as the Code
                // home: `❯` line, dashed rules, the full status row).
                codeComposer(terminal: false)
            } else {
                // Every non-Code thread gets the Desktop deck (item 64).
                composer(deck: .compact)
                    .padding(.horizontal, 14)
                    .padding(.top, 6)
                    .padding(.bottom, 8)
                    .background(backdropUnderneath ? Color.clear : Color("BgPrimary"))
            }

            // Allternit Live: the deck sits under the composer during a call, so the
            // thread stays visible. Full voice (the cover) draws its own deck.
            if voiceHost.presentation == .bar || voiceHost.presentation == .floating,
               let voiceModel = voiceHost.viewModel {
                LiveRunDeck(viewModel: voiceModel)
                    .padding(.bottom, 6)
                    .background(backdropUnderneath ? Color.clear : Color("BgPrimary"))
            }
        }
        // A bot's chat wears its colour wash at the top (BotColorWash);
        // elsewhere this is the plain page.
        .background {
            if isTerminal { (backdropUnderneath ? Color.clear : TerminalPalette.background).ignoresSafeArea() } else { BotWashedBackground().ignoresSafeArea() }
        }
    }

    /// The Code prompt: the `❯` line and its status row, sending into this
    /// thread with any staged files; Stop while a turn runs. On the terminal
    /// view it is drawn on the dark surface.
    private func codeComposer(terminal: Bool) -> some View {
        VStack(spacing: 0) {
            if !attachmentStore.attachments.isEmpty {
                CodeStagedFiles(store: attachmentStore, terminal: terminal)
            }
            CodeLaunchComposer(
                text: $inputText,
                folder: codeFolder,
                terminal: terminal,
                isRunning: viewModel.isStreaming,
                onStop: { viewModel.stopStreaming() },
                onSend: { text in
                    viewModel.sendMessage(text, attachments: attachmentStore.attachments, runtimeModelId: modelForSend, effort: modelStore.effortForSend, personInitiated: true)
                    attachmentStore.clear()
                },
                onOpenTerminal: { terminal ? onLeaveTerminal?() : onEnterTerminal?() },
                onAttach: { isCodePlusSheetPresented = true },
                sessionId: viewModel.currentSessionId,
                lastRunUsage: viewModel.messages.last(where: { $0.runUsage != nil })?.runUsage,
                // A landed turn (count moves, streaming stops) refreshes the meter.
                contextRefresh: viewModel.messages.count * 2 + (viewModel.isStreaming ? 1 : 0)
            )
        }
        .padding(.bottom, 4)
        .background(backdropUnderneath ? Color.clear : (terminal ? TerminalPalette.background : Color("BgPrimary")))
        .sheet(isPresented: $isCodePlusSheetPresented) {
            ComposerPlusSheet(attachmentStore: attachmentStore, sessionId: viewModel.currentSessionId, showsPermission: false, onAllArtifacts: onAllArtifacts)
        }
    }

    /// The chat was ended: session `metadata.ended`, an end_conversation tool
    /// part in the feed, or a send that failed with "This chat has ended".
    private var chatEnded: Bool {
        if let id = viewModel.currentSessionId,
           sessions.sessions.first(where: { $0.id == id })?.ended != nil { return true }
        return viewModel.messages.contains { message in
            if let err = message.error, [err.title, err.detail, err.raw].contains(where: { $0.localizedCaseInsensitiveContains("This chat has ended") }) { return true }
            return message.toolCalls.contains { $0.toolName == GapToolMetadata.endConversation && $0.gap?.ok != false && $0.gap != nil }
        }
    }

    @ViewBuilder
    private func composer(deck: ComposerDeckVariant) -> some View {
        if chatEnded {
            VStack(spacing: 8) {
                Text("This chat has ended")
                    .font(.subheadline.weight(.semibold))
                    .foregroundColor(Color.lookSecondary)
                Button("Start a new chat") { if let onNewChat { onNewChat() } else { viewModel.startNewSession() } }
                    .buttonStyle(.borderedProminent)
            }
            .frame(maxWidth: .infinity)
            .padding(16)
            .accessibilityElement(children: .contain)
        } else {
            liveComposer(deck: deck)
        }
    }

    /// The artifact mode Send starts a session for (D5: also inside a chat that
    /// already has messages). Not inside an artifact session, nor in Code.
    private func pendingArtifactLaunch(deck: ComposerDeckVariant) -> (mode: ChatDeckMode, kind: ArtifactStudioKind)? {
        let surface = modeStore.mode
        guard deck != .none, artifactStudio == nil, surface != .code,
              agentModeStore.isAgentEnabled(for: surface),
              let mode = ChatDeckMode.pendingLaunch(tile: agentModeStore.selectedTile(for: surface), surface: surface, bot: chatBot != nil),
              let kind = DeckLaunch.kind(for: mode.entry) else { return nil }
        return (mode, kind)
    }

    private func startArtifactSession(_ launch: (mode: ChatDeckMode, kind: ArtifactStudioKind)) {
        let text = inputText
        let can = ItCanStore.shared.choices(for: launch.mode.entry)
        Task {
            do {
                startedStudio = try await ArtifactStudioLauncher.shared.launch(launch.kind, can: can, firstMessage: text, recordKind: launch.mode.entry.id == "app" ? "app" : nil)
                inputText = ""
            } catch is CancellationError {
                return
            } catch {
                // The text stays in the field so nothing typed is lost.
                artifactStartError = "Couldn't start a \(launch.kind.noun.lowercased()) session. \(FriendlyErrorMessage.from(error.localizedDescription))"
            }
        }
    }

    private func liveComposer(deck: ComposerDeckVariant) -> some View {
        ComposerView(
            inputText: $inputText,
            attachmentStore: attachmentStore,
            isStreaming: viewModel.isStreaming,
            isSendDisabled: viewModel.isCreatingSession,
            hasActiveSession: viewModel.currentSessionId != nil,
            sessionId: viewModel.currentSessionId,
            // Hard usage wall: at/above 100% the composer locks until the
            // window resets or the user adds credits / upgrades.
            // The person's own plans and Copilot don't use the Cloud allowance.
            isUsageLocked: usageStore.isAtLimit && !PersonModels.isPersonOnly(modelStore.selectedModelId),
            isVoiceModeEnabled: !viewModel.isStreaming && !usageStore.isAtLimit,
            deck: deck,
            // A plain chat with no model picked opens the picker instead of
            // sending (there is no default brain); a bot chat runs on the bot's.
            requiresModelPick: phoneRuns.armed == nil && sessionContext.agentId == nil && (modelStore.selectedModelId ?? "").isEmpty,
            onSend: { attachments in
                // Contract E: a "To: <runtime>" chip, or a bot thread on a non-Allternit
                // runtime (no @ needed), sends to the runtime session. The chip stays until cleared.
                if phoneRuns.armed == nil, editingMessageId == nil, attachments.isEmpty,
                   let runtimeId = RuntimeTargetStore.shared.target?.id ?? botRuntimeTargetId {
                    let text = inputText
                    inputText = ""
                    viewModel.sendToRuntime(text, runtimeId: runtimeId)
                    return
                }
                // A picked artifact mode: start its session, then send the text there.
                if phoneRuns.armed == nil, editingMessageId == nil, attachments.isEmpty,
                   let launch = pendingArtifactLaunch(deck: deck) {
                    startArtifactSession(launch)
                    return
                }
                if phoneRuns.armed != nil, editingMessageId == nil {
                    // Armed "On <phone>": the message is the phone task's goal.
                    let goal = inputText
                    inputText = ""
                    Task { await phoneRuns.start(goal: goal, sessionId: viewModel.currentSessionId, bot: chatBot) }
                    return
                }
                if let editingMessageId {
                    self.editingMessageId = nil
                    viewModel.resendEditedMessage(editingMessageId, newText: inputText, attachments: attachments, runtimeModelId: modelForSend, effort: modelStore.effortForSend)
                } else {
                    if isImageMode, attachments.isEmpty, modelStore.selectedModelId?.hasPrefix("chatgpt/") == true {
                        // Image mode with no runtime: the send starts the picture job on this phone.
                        viewModel.requestLocalBrowserImage(inputText)
                    } else {
                        viewModel.sendMessage(inputText, attachments: attachments, runtimeModelId: modelForSend, effort: modelStore.effortForSend, personInitiated: true, imageMode: isImageMode)
                    }
                }
                inputText = ""
            },
            onStop: {
                viewModel.stopStreaming()
            },
            onVoiceMode: {
                // Same as Desktop (Eoj 12-03): in Chat the dark call button starts the
                // full-screen call; a bot thread keeps its inline call, as Bot mode does there.
                voiceHost.start(chat: viewModel, runtimeModelId: modelStore.selectedModelId,
                                effort: modelStore.effortForSend, bot: chatBot,
                                presentation: chatBot == nil ? .full : .bar)
            },
            onAgentModeChanged: { isOn in
                if isOn, viewModel.currentSessionId == nil, viewModel.messages.isEmpty {
                    // A fresh session context so the first message creates a
                    // session under the picked mode.
                    viewModel.startNewSession()
                }
            },
            placeholderOverride: phoneRuns.armed.map { "Tell your bot what to do on \($0.name)…" } ?? composerPlaceholder,
            // A bot thread's composer (ThreadComposer) has no permission pill.
            showsPermission: chatBot == nil,
            topDeck: composerTopDeck,
            artifactKind: artifactStudio?.kind,
            onAllArtifacts: onAllArtifacts,
            allowsPhoneRun: artifactStudio == nil,
            chatMenuHoldsExtras: chatMenuHoldsExtras,
            armedPhoneName: phoneRuns.armed?.name,
            onClearPhone: { phoneRuns.armed = nil }
        )
    }

    /// One feed row — extracted from `body` so the view stays under the
    /// type-checker's expression budget.
    /// Which reply hosts which phone or computer run (pill + stream on the reply).
    private var phoneRunHosts: [String: PhoneTaskCardModel] {
        PhoneRunHosting.hosts(messages: viewModel.messages, cards: phoneRuns.cards(for: viewModel.currentSessionId))
    }

    /// The credits button shows only when a Cloud model is listed.
    private var errorActionKinds: Set<ChatErrorAction.Kind> {
        var kinds: Set<ChatErrorAction.Kind> = [.manageClaudeOrg, .linkAgain, .connectChatGPT, .openConnections]
        if modelStore.creditsFallbackModelId != nil { kinds.insert(.useCredits) }
        return kinds
    }

    private func messageRow(_ message: MessageRecord, hostedRun: PhoneTaskCardModel? = nil) -> some View {
        MessageRow(
            message: message,
            onArtifactTap: { artifact in
                activeArtifact = artifact
            },
            onChooseModel: {
                isModelPickerPresented = true
            },
            onRetry: { failedMessageId in
                viewModel.retryFailedMessage(failedMessageId, runtimeModelId: modelStore.selectedModelId, effort: modelStore.effortForSend)
            },
            onSignInToChatGPT: { viewModel.imageBrowserPresented = true },
            availableErrorActions: errorActionKinds,
            onErrorAction: { failedMessageId, action in
                switch action.kind {
                case .useCredits:
                    if let cloudId = modelStore.creditsFallbackModelId {
                        viewModel.resendOnCloudModel(failedMessageId, cloudModelId: cloudId)
                    }
                case .manageClaudeOrg, .linkAgain, .openConnections:
                    // Settings › Connections holds the Claude organization row.
                    DeepLinkRouter.shared.enqueue(.settings("subscriptions"))
                case .connectChatGPT:
                    // The same device sign-in Settings › Connections opens.
                    connectSheet = .chatgptDevice
                }
            },
            isLastAssistant: message.id == viewModel.lastAssistantMessageId,
            isLastUser: message.id == viewModel.lastUserMessageId,
            onRegenerate: {
                viewModel.regenerateLastResponse(runtimeModelId: modelStore.selectedModelId, effort: modelStore.effortForSend)
            },
            onShareLink: viewModel.currentSessionId == nil ? nil : { isShareLinkPresented = true },
            onEdit: {
                // "Edit" on the last user message: the composer loads the
                // text; sending truncates + re-sends (onSend above).
                editingMessageId = message.id
                inputText = message.content
            },
            editedVersions: viewModel.editedVersions[message.id] ?? [],
            sessionId: viewModel.currentSessionId,
            onSendPrompt: { prompt in
                viewModel.sendMessage(prompt, runtimeModelId: modelStore.selectedModelId, effort: modelStore.effortForSend)
            },
            hostedRun: hostedRun
        )
        .id(message.id)
    }

    /// Terminal-styled feed row for code threads — see TerminalMessageRow.
    private func terminalRow(_ message: MessageRecord) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            TerminalMessageRow(
                message: message,
                isStreamingTail: viewModel.isStreaming && message.id == viewModel.messages.last?.id
            )
            if message.role == "assistant" {
                TerminalQuestionCards(
                    message: message,
                    sessionId: viewModel.currentSessionId,
                    isLast: message.id == viewModel.messages.last(where: { $0.role == "assistant" })?.id
                )
            }
        }
        .id(message.id)
    }

    /// The "editing" strip above the composer: the last user message's
    /// "Edit" loaded its text — sending truncates the conversation after it
    /// and re-sends; X cancels back to a normal draft.
    private var editingBanner: some View {
        HStack(spacing: 8) {
            Image(systemName: "pencil")
                .font(.system(size: 13))
            Text("Editing message — sending replaces everything after it")
                .font(.system(size: 13))
                .lineLimit(1)
            Spacer()
            Button(action: {
                editingMessageId = nil
                inputText = ""
            }) {
                Image(systemName: "xmark")
                    .font(.system(size: 12, weight: .semibold))
                    .frame(width: 32, height: 32)
            }
            .accessibilityLabel("Cancel edit")
        }
        .foregroundColor(Color.lookSecondary)
        .padding(.leading, 16)
        .padding(.trailing, 8)
        .background(Color("BgPrimary"))
    }

    #if DEBUG
    /// `-stage-test-attachment`: programmatically generate a 400x300 image
    /// and stage it — no photo-library fixture needed.
    private func stageTestAttachment() {
        let size = CGSize(width: 400, height: 300)
        let image = UIGraphicsImageRenderer(size: size).image { context in
            UIColor(named: "AccentPrimary")?.setFill()
            context.fill(CGRect(origin: .zero, size: size))
            "TEST".draw(at: CGPoint(x: 170, y: 140), withAttributes: [
                .font: UIFont.boldSystemFont(ofSize: 28),
                .foregroundColor: UIColor(named: "OnAccent") ?? UIColor.white,
            ])
        }
        guard let data = image.pngData() else { return }
        attachmentStore.add(StagedAttachment(
            thumbnail: image,
            data: data,
            filename: "test-image.png",
            mediaType: "image/png"
        ))
    }
    #endif
}

// MARK: - Launch greeting

/// The launch greeting (web LaunchHeader on the phone): the A:// mark over
/// a serif title, centered. One greeting per app session, from the web's
/// chat pool (launchGreeting.ts), with the signed-in first name.
struct ChatLaunchGreeting: View {
    /// Home shows the A://TERNIT wordmark in its bar, so it drops the small
    /// mark here. A bot's face still shows.
    var showsMark = true
    /// In a bot's own chat the bot's face stands in for the mark (web
    /// ActiveAgentMascot on the launch header).
    @Environment(\.chatBot) private var bot
    /// The bot stands on its stage above this chat: no second face here.
    @Environment(\.chatBotOnStage) private var botOnStage
    /// The person's own greeting, while their Look is drawn.
    @Environment(\.activeLook) private var activeLook
    @State private var revealed = false
    /// First launch only: the A:// mark stands where the title will be, then
    /// blurs into it (the logo-to-greeting hand-off).
    @State private var handoffMark = false
    @ReducedMotion private var reduceMotion

    @MainActor private static var cachedTitle: String?
    /// The day + time-of-day bucket the cached title was made in; a new one rebuilds it.
    @MainActor private static var cachedBucket: String?
    @MainActor private static var didAnimate = false

    @MainActor
    private static func sessionTitle() -> String {
        let now = Date()
        let bucket = titleBucket(now)
        if let cachedTitle, cachedBucket == bucket { return cachedTitle }
        let name = AuthManager.shared.firstName
        let weekday = now.formatted(.dateTime.weekday(.wide))
        let hour = Calendar.current.component(.hour, from: now)
        let isNight = hour < 5 || hour >= 23
        let timeOfDay = isNight ? "Hello, night owl" : hour < 12 ? "Good morning" : hour < 18 ? "Good afternoon" : "Good evening"
        // The night line stands on its own; the others take the first name.
        func withName(_ base: String) -> String {
            if isNight, base == timeOfDay { return base }
            return name.map { "\(base), \($0)" } ?? base
        }
        let pool = [
            withName("Happy \(weekday)"),
            withName(timeOfDay),
            name.map { "What's on your mind, \($0)?" } ?? "What's on your mind?",
            name.map { "How can I help, \($0)?" } ?? "How can I help you today?",
            withName("Welcome back"),
            "What should we get done?",
            name.map { "What are we working on, \($0)?" } ?? "What are we working on?",
        ]
        let picked = pool.randomElement() ?? "How can I help you today?"
        cachedTitle = picked
        cachedBucket = bucket
        return picked
    }

    /// Date + time-of-day bucket (night / morning / afternoon / evening).
    static func titleBucket(_ date: Date, calendar: Calendar = .current) -> String {
        let hour = calendar.component(.hour, from: date)
        let part = (hour < 5 || hour >= 23) ? "night" : hour < 12 ? "morning" : hour < 18 ? "afternoon" : "evening"
        let day = calendar.dateComponents([.year, .month, .day], from: date)
        return "\(day.year ?? 0)-\(day.month ?? 0)-\(day.day ?? 0)-\(part)"
    }

    var body: some View {
        if botOnStage, let bot {
            // On the stage the bot is already big above: a quiet line only
            // (BotChatSessionView's empty state, onStage).
            VStack(spacing: 4) {
                Text("Chat with \(bot.botDisplayName)")
                    .font(.system(size: 14, weight: .semibold))
                    .foregroundColor(Color("TextPrimary"))
                Text("Ask anything, or hand it a file.")
                    .font(.system(size: 12))
                    .foregroundColor(Color.lookSecondary)
            }
            // No pull-up: the stage ends with its "Hand <bot> a file" chip
            // (or the "Before I start" card), and a -44 pt pull-up drew this
            // line on top of it.
            .frame(maxWidth: .infinity)
        } else {
            greeting
        }
    }

    private var titleText: String {
        if bot == nil, let own = activeLook?.look.greeting.trimmingCharacters(in: .whitespaces), !own.isEmpty { return own }
        return Self.sessionTitle()
    }

    private var greeting: some View {
        VStack(spacing: 10) {
            Group {
                if let bot {
                    BotAvatarView(bot: bot, size: 64, live: true)
                } else if showsMark {
                    // The A:// mark, not Gizzi, on the main chat (Eoj).
                    AProtocolMark(height: 22)
                        .foregroundColor(Color("TextPrimary"))
                }
            }
            .accessibilityHidden(true)
            ZStack {
                Text(titleText)
                    .font(.system(size: 33, design: .serif))
                    .tracking(-0.4)
                    .lineSpacing(2)
                    .foregroundColor(Color("TextPrimary"))
                    .multilineTextAlignment(.center)
                    // The person's own greeting runs long at large sizes: wrap, never cut.
                    .fixedSize(horizontal: false, vertical: true)
                    .opacity(revealed ? 1 : 0)
                    .offset(y: revealed ? 0 : 8)
                    .blur(radius: revealed ? 0 : 6)
                if handoffMark {
                    AProtocolMark(height: 30)
                        .foregroundColor(Color("TextPrimary"))
                        .opacity(revealed ? 0 : 1)
                        .scaleEffect(revealed ? 0.9 : 1)
                        .blur(radius: revealed ? 6 : 0)
                        .accessibilityHidden(true)
                }
            }
        }
        .frame(maxWidth: .infinity)
        // The web keeps the old tagline row's gap under the title.
        .padding(.bottom, 44)
        .onAppear {
            // The reveal plays only on the first launch-header mount.
            guard !revealed else { return }
            let firstMount = !ChatLaunchGreeting.didAnimate
            ChatLaunchGreeting.didAnimate = true
            if reduceMotion || !firstMount {
                revealed = true
            } else {
                handoffMark = (bot == nil)
                Task { @MainActor in
                    // Hold the mark a beat, then hand off to the greeting.
                    try? await Task.sleep(for: .milliseconds(450))
                    withAnimation(.timingCurve(0.2, 0.8, 0.2, 1, duration: 0.5)) { revealed = true }
                    try? await Task.sleep(for: .milliseconds(600))
                    handoffMark = false
                }
            }
        }
    }
}

private struct ChatBotKey: EnvironmentKey {
    static let defaultValue: AgentRecord? = nil
}

private struct ChatBotOnStageKey: EnvironmentKey {
    static let defaultValue = false
}

extension EnvironmentValues {
    /// The bot whose chat this is (nil outside Bots).
    var chatBot: AgentRecord? {
        get { self[ChatBotKey.self] }
        set { self[ChatBotKey.self] = newValue }
    }

    /// True while the bot stands on its live stage over its chat.
    var chatBotOnStage: Bool {
        get { self[ChatBotOnStageKey.self] }
        set { self[ChatBotOnStageKey.self] = newValue }
    }
}

/// Files staged for the next Code prompt: one line each, X to drop it.
struct CodeStagedFiles: View {
    @ObservedObject var store: AttachmentStore
    var terminal: Bool = false

    var body: some View {
        let ink = CodeInk(terminal: terminal)
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 8) {
                ForEach(store.attachments) { file in
                    HStack(spacing: 6) {
                        Image(systemName: file.thumbnail == nil ? "doc" : "photo").font(.system(size: 12))
                        Text(file.filename).lineLimit(1).frame(maxWidth: 160, alignment: .leading)
                        Button(action: { store.remove(id: file.id) }) {
                            Image(systemName: "xmark").font(.system(size: 10, weight: .bold))
                                .frame(width: 22, height: 22)
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel("Remove \(file.filename)")
                    }
                    .font(.system(size: 13, design: .monospaced))
                    .foregroundColor(ink.secondary)
                    .padding(.leading, 8)
                    .background(ink.fill, in: RoundedRectangle(cornerRadius: 6))
                }
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 6)
        }
    }
}

/// Dismissible one-line banner for transient load/send failures
/// (ChatViewModel.transientError), pinned to the top of the feed.
struct TransientErrorBanner: View {
    let message: String
    let onDismiss: () -> Void

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: "exclamationmark.triangle")
                .font(.system(size: 14))
                .foregroundColor(Theme.statusError)

            Text(message)
                .font(.system(size: 14))
                .foregroundColor(Color("TextPrimary"))
                .lineLimit(2)

            Spacer(minLength: 8)

            Button(action: onDismiss) {
                Image(systemName: "xmark")
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundColor(Color.lookSecondary)
                    .frame(width: 32, height: 32)
            }
            .accessibilityLabel("Dismiss")
        }
        .padding(.leading, 12)
        .padding(.trailing, 4)
        .padding(.vertical, 4)
        .background(Color("FillNeutral"), in: RoundedRectangle(cornerRadius: 12))
        .padding(.horizontal, 14)
        .padding(.top, 8)
    }
}

// MARK: - Terminal session (code threads)

/// Colours of the thread's terminal view: Terminal.app's dark profile (the
/// shell's palette) with the gizzi coral for prompts and live work.
@MainActor
private enum TerminalInk {
    static let text = TerminalPalette.foreground
    static let dim = TerminalPalette.secondary
    static let coral = GizziCodeWordmark.coral
    static let ok = Color(hex: "#7EC699")
    static let error = Color(hex: "#F2777A")
    static let font = Font.system(size: 15, design: .monospaced)
    static let small = Font.system(size: 13, design: .monospaced)
    /// 15pt text on an 18pt line (line height 1.2, like the shell).
    static let lineSpacing: CGFloat = 3
}

/// One turn of a code thread drawn the way gizzi code (and Claude Code)
/// prints it: `❯ prompt` for the user; for the agent a dim `✻ Thinking`
/// block, each tool call as `● Tool(arg)` with a `⎿` result line, the reply
/// text behind `●`, code fences indented and dimmed, errors in red, and a
/// `✻ Working… 12s` line while the turn runs.
private struct TerminalMessageRow: View {
    let message: MessageRecord
    let isStreamingTail: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if message.role == "user" {
                bullet("❯", color: TerminalInk.coral, weight: .bold) {
                    Text(message.content)
                        .foregroundColor(TerminalInk.text)
                }
            } else {
                if !message.reasoning.isEmpty {
                    bullet("✻", color: TerminalInk.dim) {
                        Text(message.reasoning.trimmingCharacters(in: .whitespacesAndNewlines))
                            .italic()
                            .foregroundColor(TerminalInk.dim)
                            .lineLimit(isStreamingTail && message.content.isEmpty ? nil : 4)
                    }
                }

                ForEach(message.toolCalls.filter { !$0.isTodo }) { call in
                    TerminalToolLines(call: call)
                }
                if message.toolCalls.isEmpty, let status = message.toolStatus {
                    TerminalToolLines(status: status)
                }

                if !message.content.isEmpty {
                    bullet("●", color: TerminalInk.text) {
                        TerminalReplyText(text: message.content)
                    }
                }

                if let error = message.error {
                    bullet("●", color: TerminalInk.error) {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(error.title)
                                .foregroundColor(TerminalInk.error)
                            if !error.detail.isEmpty {
                                Text("⎿  \(error.detail)")
                                    .font(TerminalInk.small)
                                    .foregroundColor(TerminalInk.dim)
                            }
                        }
                    }
                }

                if isStreamingTail {
                    TerminalWorkingLine(since: message.toolCalls.first?.startedAt)
                }
            }
        }
        .font(TerminalInk.font)
        .lineSpacing(TerminalInk.lineSpacing)
        .textSelection(.enabled)
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 14)
    }

    private func bullet<Content: View>(_ glyph: String, color: Color, weight: Font.Weight = .regular, @ViewBuilder content: () -> Content) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Text(glyph)
                .font(.system(size: 15, weight: weight, design: .monospaced))
                .foregroundColor(color)
                .accessibilityHidden(true)
            content()
                .frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}

/// `● Tool(arg)` and its `⎿` result line: coral dot while it runs, green
/// when done, red when it failed (with the error).
private struct TerminalToolLines: View {
    let name: String
    let arg: String
    let state: ToolCallRecord.State
    let result: String
    let startedAt: Date?

    init(call: ToolCallRecord) {
        let summary = call.summary
        name = Self.cliName(call)
        let detail = summary.detail.isEmpty ? summary.verb : summary.detail
        arg = detail
        state = call.state
        startedAt = call.startedAt
        switch call.state {
        case .failed:
            result = call.error.flatMap { $0.split(separator: "\n").first.map(String.init) } ?? "Failed"
        case .done:
            let elapsed = call.elapsed().map { " · \(Self.duration($0))" } ?? ""
            result = (summary.detail.isEmpty ? "Done" : summary.verb) + elapsed
        case .running:
            result = summary.verb
        }
    }

    init(status: MessageRecord.ToolStatus) {
        name = status.toolName.isEmpty ? "Tool" : status.toolName
        arg = status.text
        switch status.state {
        case .running: state = .running
        case .done: state = .done
        case .failed: state = .failed
        }
        result = status.state == .failed ? "Failed" : (status.elapsed.map { "Done · \(Self.duration($0))" } ?? (status.state == .running ? "Running" : "Done"))
        startedAt = status.startedAt
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Text("●")
                    .foregroundColor(dotColor)
                    .accessibilityHidden(true)
                (Text(name).bold().foregroundColor(TerminalInk.text)
                 + Text(arg.isEmpty ? "" : "(\(arg))").foregroundColor(TerminalInk.text.opacity(0.85)))
                    .lineLimit(3)
            }
            HStack(alignment: .firstTextBaseline, spacing: 0) {
                Text("  ⎿  ")
                    .foregroundColor(TerminalInk.dim)
                if state == .running {
                    TimelineView(.periodic(from: .now, by: 1)) { context in
                        Text(runningText(now: context.date))
                            .foregroundColor(TerminalInk.dim)
                    }
                } else {
                    Text(result)
                        .foregroundColor(state == .failed ? TerminalInk.error : TerminalInk.dim)
                        .lineLimit(2)
                }
            }
            .font(TerminalInk.small)
        }
        .accessibilityElement(children: .combine)
    }

    private var dotColor: Color {
        switch state {
        case .running: return TerminalInk.coral
        case .done: return TerminalInk.ok
        case .failed: return TerminalInk.error
        }
    }

    private func runningText(now: Date) -> String {
        guard let startedAt else { return "\(result)…" }
        return "\(result)… \(Self.duration(now.timeIntervalSince(startedAt)))"
    }

    /// The CLI's tool names (Bash, Read, Edit, …) from the runtime's name.
    static func cliName(_ call: ToolCallRecord) -> String {
        let name = ToolDescriber.normalized(call.toolName)
        if call.isAgentStep { return "Task" }
        if name.contains("bash") || name.contains("shell") || name.contains("exec") || name.contains("terminal") { return "Bash" }
        if name.contains("multiedit") || name.contains("strreplace") || name.contains("editfile") || name == "edit" || name == "patch" { return "Edit" }
        if name.contains("writefile") || name.contains("createfile") || name == "write" { return "Write" }
        if name.contains("readfile") || name == "read" || name == "view" { return "Read" }
        if name.contains("grep") || name.contains("searchcode") { return "Grep" }
        if name.contains("glob") || name.contains("findfiles") || name.contains("listfiles") || name == "ls" || name == "list" { return "Glob" }
        if name.contains("websearch") || name.contains("googlesearch") || name == "search" { return "WebSearch" }
        if name.contains("fetch") || name.contains("readurl") || name.contains("webpage") { return "WebFetch" }
        var raw = call.toolName
        if raw.lowercased().hasPrefix("tool-") { raw.removeFirst(5) }
        if let range = raw.range(of: "__", options: .backwards) { raw = String(raw[range.upperBound...]) }
        return raw.isEmpty ? "Tool" : raw
    }

    static func duration(_ seconds: TimeInterval) -> String {
        if seconds < 10 { return String(format: "%.1fs", seconds) }
        if seconds < 60 { return "\(Int(seconds))s" }
        return "\(Int(seconds) / 60)m \(Int(seconds) % 60)s"
    }
}

/// The reply as terminal output: prose with inline markdown (bold, `code`),
/// fenced code blocks indented and dimmed behind a rule.
private struct TerminalReplyText: View {
    let text: String

    private struct Block: Identifiable {
        let id: Int
        let code: Bool
        let text: String
    }

    private var blocks: [Block] {
        var result: [Block] = []
        var current: [Substring] = []
        var inCode = false
        func flush() {
            let joined = current.joined(separator: "\n").trimmingCharacters(in: .newlines)
            if !joined.isEmpty { result.append(Block(id: result.count, code: inCode, text: joined)) }
            current = []
        }
        for line in text.split(separator: "\n", omittingEmptySubsequences: false) {
            if line.trimmingCharacters(in: .whitespaces).hasPrefix("```") {
                flush()
                inCode.toggle()
            } else {
                current.append(line)
            }
        }
        flush()
        return result
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            ForEach(blocks) { block in
                if block.code {
                    Text(block.text)
                        .font(TerminalInk.small)
                        .foregroundColor(TerminalInk.dim)
                        .padding(.leading, 10)
                        .overlay(alignment: .leading) {
                            Rectangle().fill(TerminalPalette.line).frame(width: 2)
                        }
                } else {
                    Text(Self.inline(block.text))
                        .foregroundColor(TerminalInk.text)
                }
            }
        }
    }

    private static func inline(_ text: String) -> AttributedString {
        let options = AttributedString.MarkdownParsingOptions(interpretedSyntax: .inlineOnlyPreservingWhitespace)
        return (try? AttributedString(markdown: text, options: options)) ?? AttributedString(text)
    }
}

/// `✻ Working… 12s` while the turn runs, the star pulsing (still under
/// Reduce Motion).
private struct TerminalWorkingLine: View {
    let since: Date?
    @State private var start = Date()
    @State private var lit = true
    @ReducedMotion private var reduceMotion

    var body: some View {
        TimelineView(.periodic(from: .now, by: 1)) { context in
            HStack(spacing: 8) {
                Text("✻")
                    .foregroundColor(TerminalInk.coral)
                    .opacity(lit ? 1 : 0.35)
                Text("Working… \(TerminalToolLines.duration(context.date.timeIntervalSince(since ?? start)))")
                    .foregroundColor(TerminalInk.coral)
            }
        }
        .accessibilityLabel("Working")
        .onAppear {
            guard !reduceMotion else { return }
            withAnimation(.easeInOut(duration: 0.8).repeatForever(autoreverses: true)) { lit = false }
        }
    }
}

/// A code thread with no turns yet: the GIZZI CODE mark, the working folder
/// and branch, and a hint, like the gizzi TUI's boot screen. `terminal`
/// draws it on the dark terminal surface; off, it is the Code look's page.
private struct TerminalEmptyState: View {
    let folder: CodeFolderInfo?
    var terminal: Bool = true
    @AppStorage("allternit:code:show-usage") private var showUsage = false
    @State private var greeting = CodeModeView.greetings.randomElement() ?? "What's up next?"

    private var dim: Color { terminal ? TerminalInk.dim : Color.lookSecondary }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(greeting)
                .font(.system(size: 28, weight: .semibold, design: .serif))
                .tracking(-0.56)
                .foregroundColor(terminal ? TerminalInk.text : Color("TextPrimary"))
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityAddTraits(.isHeader)
            Text("Run a command or describe a task to start coding.")
                .font(.system(size: 14))
                .lineSpacing(3)
                .foregroundColor(dim)
            if showUsage {
                CodeUsageDashboard(sessions: []) { showUsage = false }
                    .padding(.top, 8)
            } else {
                Button(action: { showUsage = true }) {
                    HStack(spacing: 6) {
                        Image(systemName: "chart.bar").font(.system(size: 13))
                        Text("Show usage").font(.system(size: 13, weight: .semibold))
                    }
                    .foregroundColor(terminal ? TerminalInk.text : Color("TextPrimary"))
                    .padding(.horizontal, 12)
                    .frame(height: 32)
                    .background(terminal ? Color.white.opacity(0.1) : Color("BgTertiary"))
                    .clipShape(RoundedRectangle(cornerRadius: 10))
                }
                .buttonStyle(.plain)
                .padding(.top, 8)
            }
            if let folder {
                Text(folder.branch.map { "\(folder.directory) · \($0)" } ?? folder.directory)
                    .foregroundColor(dim)
                    .lineLimit(2)
                    .truncationMode(.head)
            }
            Text("Describe a task or ask about the code. The agent works in this thread.")
                .foregroundColor(dim)
        }
        .font(TerminalInk.small)
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 14)
    }
}

/// Questions the agent asked in a code thread, answered in place under the
/// terminal row (the chat feed's MessageRow does the same): the reply's own
/// questions, plus on the latest reply any the session still lists.
private struct TerminalQuestionCards: View {
    let message: MessageRecord
    let sessionId: String?
    let isLast: Bool

    @ObservedObject private var asks = AgentAskStore.shared

    var body: some View {
        ForEach(questions) { request in
            QuestionCardView(request: request)
        }
        .task(id: "\(sessionId ?? "")|\(isLast)|\(message.isStreaming)") {
            guard isLast, !message.isStreaming, let sessionId, !ACILocalImageStore.isLocal(sessionId) else { return }
            await asks.refresh(sessionId: sessionId)
        }
    }

    private var questions: [AgentQuestionRequest] {
        var list = message.questions
        if isLast {
            for pending in asks.questions(for: sessionId) where !list.contains(where: { $0.id == pending.id }) {
                list.append(pending)
            }
        }
        return list.filter { !asks.isResolved($0.id) || message.questions.contains($0) }
    }
}

/// Reports whether the transcript's end is more than one screen below the
/// visible area (iOS 18 and later; iOS 17 uses the end marker in the stack).
private struct JumpDistanceTracker: ViewModifier {
    @Binding var far: Bool

    func body(content: Content) -> some View {
        if #available(iOS 18.0, *) {
            content.onScrollGeometryChange(for: Bool.self) { geometry in
                geometry.contentSize.height - geometry.contentOffset.y - geometry.containerSize.height > geometry.containerSize.height
            } action: { _, isFar in
                far = isFar
            }
        } else {
            content
        }
    }
}

/// Releases `TailFollow` only on the reader's own drag toward earlier messages,
/// and re-follows at the bottom. iOS 18 reads scroll phase and offset; iOS 17
/// reads a drag gesture, and the thread's end marker re-follows.
struct TailFollowTracker: ViewModifier {
    @Binding var tail: TailFollow

    func body(content: Content) -> some View {
        if #available(iOS 18.0, *) {
            content.modifier(TailFollowTracker18(tail: $tail))
        } else {
            content.simultaneousGesture(
                DragGesture(minimumDistance: 8).onChanged { value in
                    // Finger moving down: the content scrolls toward earlier messages.
                    if value.translation.height > 0, tail.follows { tail.userScrolledUp() }
                }
            )
        }
    }
}

@available(iOS 18.0, *)
private struct TailFollowTracker18: ViewModifier {
    @Binding var tail: TailFollow
    @State private var byReader = false

    func body(content: Content) -> some View {
        content
            .onScrollPhaseChange { _, phase in
                byReader = phase == .interacting || phase == .decelerating
            }
            .onScrollGeometryChange(for: CGFloat.self) { $0.contentOffset.y } action: { old, new in
                // Offset getting smaller while the reader drags or coasts: toward earlier messages.
                if byReader, new < old, tail.follows { tail.userScrolledUp() }
            }
            .onScrollGeometryChange(for: Bool.self) { geometry in
                geometry.contentSize.height - geometry.contentOffset.y - geometry.containerSize.height <= 4
            } action: { _, atBottom in
                if atBottom { tail.reachedBottom() }
            }
    }
}

/// Tap-off: a tap on empty page space puts the keyboard away. The layer
/// sits BEHIND the page's content, so buttons and text fields keep their own
/// taps and the field keeps focus when it is the one tapped.
struct KeyboardTapOffLayer: View {
    var body: some View {
        Color.clear
            .contentShape(Rectangle())
            .onTapGesture {
                UIApplication.shared.sendAction(#selector(UIResponder.resignFirstResponder), to: nil, from: nil, for: nil)
            }
            .accessibilityHidden(true)
    }
}

extension View {
    /// A scroll view's content with the tap-off layer behind it. A short page
    /// still reaches the bottom of the visible area, so the empty space under
    /// it takes the tap too (the content itself stays at the top).
    func keyboardTapOffPage() -> some View {
        ZStack(alignment: .top) {
            Color.clear.containerRelativeFrame(.vertical)
            self
        }
        .background { KeyboardTapOffLayer() }
    }
}

/// The scroll-to-bottom button: a 40 pt glass circle, or a "New text" capsule
/// when text arrived while the reader was away from the bottom.
struct TailJumpButton: View {
    let hasNew: Bool
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            if hasNew {
                HStack(spacing: 6) {
                    Image(systemName: "arrow.down")
                        .font(.system(size: 13, weight: .semibold))
                    Text("New text")
                        .font(.system(size: 14, weight: .medium))
                }
                .foregroundColor(Color("TextPrimary"))
                .padding(.horizontal, 14)
                .frame(height: 40)
                .glassSurface(cornerRadius: 20)
                .contentShape(Capsule())
            } else {
                Image(systemName: "arrow.down")
                    .font(.system(size: 15, weight: .semibold))
                    .foregroundColor(Color("TextPrimary"))
                    .frame(width: 40, height: 40)
                    .glassSurface(cornerRadius: 20)
                    .contentShape(Circle())
            }
        }
        .buttonStyle(.plain)
        .accessibilityLabel(hasNew ? "New text below, jump to latest" : "Scroll to latest message")
        .accessibilityIdentifier("chatJumpToBottom")
    }
}
