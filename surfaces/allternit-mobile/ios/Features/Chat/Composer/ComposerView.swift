import SwiftUI
import Speech

import UIKit
// MARK: - Composer

/// Deck slide motion — matches the web's deck-rise / deck-fall keyframes:
/// 0.35s cubic-bezier(0.22, 1, 0.36, 1)
/// (surfaces/ai.allternit.com/tailwind.config.ts:89-116).
enum DeckMotion {
    static let animation = Animation.timingCurve(0.22, 1, 0.36, 1, duration: 0.35)
}

/// Which bottom deck rides under the composer card (web ComposerDeck):
/// `full` on the Home launch screen, `compact` in a chat session, `none` on
/// hosts with no deck (bots, browser, code).
enum ComposerDeckVariant: Equatable {
    case none, compact, full
}

/// The phone composer (web ChatComposer, phone branch): one quiet card — the
/// text line on top, then the controls row (+ · tools · voice/send) — with
/// the Desktop deck: "◆ Agent mode ⌃ · details | ⊞ Templates ⌃" in the tray
/// under the card and, in a bot session, the tabs tray above it (item 64).
struct ComposerView: View {
    @StateObject private var subscriptions = ThreadSubscriptions()
    @Environment(\.scenePhase) private var subscriptionPhase
    @Binding var inputText: String
    /// The text after a typed "@" (nil = no @ at the caret): drives the @ picker.
    @State private var mentionQuery: String? = nil
    /// Escape closed the picker for this "@".
    @State private var mentionDismissed = false
    /// The app whose Connect was tapped in the @ picker: its connect sheet is open.
    @State private var connectingApp: MentionPickerItem? = nil
    /// Staged attachments from the "+" sheet — rendered as the preview strip
    /// above the text, uploaded on send. Owned by ChatContentView (next to the
    /// view model that uploads them).
    @ObservedObject var attachmentStore: AttachmentStore
    let isStreaming: Bool
    /// True while the first message's session is being created — blocks
    /// double-sends into the same unbacked draft.
    let isSendDisabled: Bool
    let hasActiveSession: Bool
    /// The chat on screen (nil before the first send) — the permission pill
    /// acts on it, or on the pending choice for a new chat.
    var sessionId: String? = nil
    /// Hard usage wall: at/above 100% the composer locks — the field is not
    /// editable and send stays grayed.
    var isUsageLocked: Bool = false
    /// Voice is disabled while a stream is in flight or usage is locked.
    var isVoiceModeEnabled: Bool = true
    /// Bot composers: Play shows from the moment the session opens.
    var playGamesAnytime: Bool = false
    var deck: ComposerDeckVariant = .none
    /// No brain picked for this send: Send opens the model picker and keeps
    /// the draft instead of sending.
    var requiresModelPick: Bool = false
    /// Send tapped; carries the composer's staged attachments (empty when
    /// none) alongside the bound inputText.
    let onSend: ([StagedAttachment]) -> Void
    let onStop: () -> Void
    /// Waveform button: starts voice mode.
    let onVoiceMode: () -> Void
    /// Called whenever agent mode turns on or off (a deck mode picked or
    /// cleared) so the host can mount a fresh session context.
    var onAgentModeChanged: ((Bool) -> Void)? = nil
    /// A fixed hint in place of the rotating suggestions (Bots home: "Ask
    /// Goldie to…").
    var placeholderOverride: String? = nil
    /// The picked bot's colour on the card's border (Bots home To: chip).
    var accentBorder: Color? = nil
    /// Content on the mode orb's row, right of the orb (Bots home To: chip).
    var orbRowTrailing: AnyView? = nil
    /// The host's own "To:" row shows the runtime target (Bots home): no second chip here.
    var hidesRuntimeChip = false
    /// "Permission · Auto ›" in the + sheet (chat only; the Bots home and bot
    /// threads have none). The composer row has no permission pill (C2).
    var showsPermission: Bool = true
    /// The tray above the card (ThreadComposer `topDeck`): a bot thread's
    /// tabs — the open thread · Threads · Tasks · Bot.
    var topDeck: AnyView? = nil
    /// Voice mode in the send slot when there's no draft; off, the slot is
    /// always Send (group rooms).
    var showsVoice: Bool = true
    /// The + (files and photos); off where a send can't carry files.
    var showsAttach: Bool = true
    /// In an artifact session: always the chat composer, whichever section the
    /// app was on, with the session's own kind in the deck.
    var artifactKind: ArtifactStudioKind? = nil
    /// Artifacts ▾ → All artifacts, in an artifact session.
    var onAllArtifacts: (() -> Void)? = nil
    /// The deck's Templates ⌃ on a host with its own gallery (Bots home: the
    /// bot templates marketplace). Nil = the mode's templates in a sheet.
    var onTemplates: (() -> Void)? = nil
    /// "Run on my phone" (chat ⋯ menu, or the + sheet when the host has no
    /// ⋯ menu), and the "On <phone>" chip while armed.
    var allowsPhoneRun: Bool = false
    /// The host's chat ⋯ menu holds Run on my phone and Capture to brain, so
    /// the + sheet leaves them out (ChatView's Home chat).
    var chatMenuHoldsExtras: Bool = false
    var armedPhoneName: String? = nil
    @ObservedObject private var attachedStore = AttachedArtifactStore.shared
    /// The + sheet's Turn on toggles, shown as tokens at the start of the text.
    @ObservedObject private var toolOptions = ToolOptionsStore.shared
    @ObservedObject private var settings = SettingsStore.shared
    var onClearPhone: (() -> Void)? = nil
    /// The computer chip above the card (contract C4). On in every chat,
    /// Bots and bot thread composer.
    var showsComputerChip: Bool = true

    @EnvironmentObject private var modeStore: AppModeStore
    @EnvironmentObject private var agentModeStore: AgentModeStore
    /// A bot chat: the runtime, brain and bot chips take the model chip's place.
    @Environment(\.chatBot) private var chatBot
    @Environment(\.guidanceHost) private var guidanceHost
    @StateObject private var modelStore = ModelStore.shared
    @ObservedObject private var usageStore = UsageStore.shared
    @ObservedObject private var storefront = StorefrontGate.shared
    @State private var isPlusSheetPresented = false
    @State private var isModelPickerPresented = false
    /// App-owned mic priming sheet, shown before voice mode's first system
    /// prompt (once per install via AppPermission.microphone).
    @State private var isMicPrimingPresented = false
    @State private var isFocused = false
    @State private var keyboardFocused = false
    @State private var placeholderIndex = 0
    /// Plan Revise / Ask a question: the prompt the composer shows after it
    /// takes focus (web ChatComposer PLAN_NOTE). Cleared when focus leaves.
    @State private var planNotePlaceholder: String? = nil
    // Purchase pages go to the browser via the Open links in rule (step 30).
    @Environment(\.openURL) private var openURL
    /// The In-App Purchase sheet, where the App Store sells plans.
    @State private var isStoreSheetPresented = false
    /// The bottom deck is folded: fully gone, no handle (12-01). Remembered
    /// per host (a bot chat, a launch composer, a chat thread); unset means
    /// folded, so every view starts folded. v2 drops the v1 choices, which
    /// opened the deck at rest. @AppStorage (not @State + onAppear), so the
    /// stored choice is there on the first frame and nothing flashes open.
    /// The tools button beside + and a swipe up on the card open it.
    @AppStorage("allternit.composer.deckCollapsed.v2.bot") private var botDeckCollapsed = true
    @AppStorage("allternit.composer.deckCollapsed.v2.launch") private var launchDeckCollapsed = true
    @AppStorage("allternit.composer.deckCollapsed.v2.chat") private var chatDeckCollapsed = true
    /// The Runtime·Brain chip's width: the gap it leaves in the top border.
    @State private var chipWidth: CGFloat = 0
    /// One of the deck's sheets is up: keeps the band open under it.
    @State private var deckSheetActive = false
    /// Dictation (C3): the mic left of the voice button.
    @StateObject private var dictation = DictationController()
    @State private var dictationOriginal = ""
    @State private var dictationBase = ""
    /// The Undo dictation pill shows after dictation stops with words in.
    @State private var showsUndoDictation = false
    /// Keep mine ends dictation without offering the undo pill.
    @State private var suppressUndoPill = false
    @ObservedObject private var chipStore = ComputerChipStore.shared
    @ReducedMotion private var reduceMotion
    /// The + sheet grows from the + (iOS 18 zoom).
    @Namespace private var plusZoom

    private var mode: AppMode { artifactKind != nil ? .chat : modeStore.mode }
    private var agentOn: Bool { agentModeStore.isAgentEnabled(for: mode) }

    /// The artifact mode Send will start a session for: picked in the deck,
    /// with the deck showing and this not already an artifact session.
    private var launchMode: ChatDeckMode? {
        guard deck != .none, artifactKind == nil, !isTerminal, agentOn else { return nil }
        return ChatDeckMode.pendingLaunch(tile: agentModeStore.selectedTile(for: mode), surface: mode, bot: chatBot != nil)
    }

    /// Code mode keeps its terminal flavor: `❯` prompt, monospace text.
    private var isTerminal: Bool { mode == .code }

    private var hasDraft: Bool {
        !inputText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || !attachmentStore.attachments.isEmpty
    }

    /// The deck band shows on a host with a deck unless it is folded. Folded
    /// is the default; the tools button and a swipe up bring it back, so it
    /// is never unreachable.
    private var deckBandOpen: Bool {
        deck != .none && !deckCollapsed
    }

    /// Whose fold choice this composer reads: one per host.
    private enum DeckHost { case bot, launch, chat }

    /// A bot chat, or any composer carrying the bot thread's tabs tray (the
    /// Threads and Tasks tab composers), even if a host drops the chatBot
    /// environment.
    private var deckHost: DeckHost {
        chatBot != nil || topDeck != nil ? .bot : (deck == .full ? .launch : .chat)
    }

    /// This host's fold choice (unset = folded).
    private var deckCollapsed: Bool {
        switch deckHost {
        case .bot: return botDeckCollapsed
        case .launch: return launchDeckCollapsed
        case .chat: return chatDeckCollapsed
        }
    }

    private func setDeckCollapsed(_ collapsed: Bool) {
        Haptics.selection()
        withAnimation(reduceMotion ? nil : Motion.deck) {
            switch deckHost {
            case .bot: botDeckCollapsed = collapsed
            case .launch: launchDeckCollapsed = collapsed
            case .chat: chatDeckCollapsed = collapsed
            }
        }
    }

    private var forcedDeckOpen: Bool {
        #if DEBUG
        return launchArgumentEnabled("calm-deck-open")
        #else
        return false
        #endif
    }

    /// Dictation needs a speech recognizer for the current language.
    private var dictationAvailable: Bool {
        SFSpeechRecognizer()?.isAvailable ?? false
    }

    /// A runtime "To:" chip sends text only: files already staged block send (never dropped) until removed or the chip is cleared.
    private var runtimeFilesBlocked: Bool {
        runtimeTargetStore.target != nil && !isTerminal && !attachmentStore.attachments.isEmpty
    }

    private var canSend: Bool {
        hasDraft && !isSendDisabled && !isUsageLocked && !runtimeFilesBlocked
    }

    /// Launch screen: rotating suggestions (web useRotatingPlaceholder);
    /// a chat in session: "Reply…".
    private var placeholder: String {
        if isTerminal { return "describe the task…" }
        if let placeholderOverride { return placeholderOverride }
        if let planNotePlaceholder { return planNotePlaceholder }
        if !isExpanded { return "Type or hold to talk" }
        // A picked artifact mode says what it will make ("Describe the slides…").
        if let launchMode { return launchMode.placeholder }
        guard deck == .full else { return "Reply…" }
        let list = ComposerPlaceholders.list(agentMode: agentOn, tile: agentOn ? agentModeStore.selectedTile(for: mode) : nil)
        return list[placeholderIndex % list.count]
    }

    @ObservedObject private var serverSkills = ServerSkillsStore.shared
    @ObservedObject private var runtimeTargetStore = RuntimeTargetStore.shared

    /// Chat runs as the main bot, so another bot can't take a chat message:
    /// the @ list says so and opens that bot in Bot mode instead (web
    /// ChatComposer `chatBotGate`). Bot chats, the Bots home and artifact
    /// sessions pick any bot.
    private var chatBotGate: Bool {
        modeStore.shellMode == .home && mode == .chat && chatBot == nil && topDeck == nil && artifactKind == nil
    }

    /// The gate's switch: drops the typed "@query", opens the Bots rail and
    /// the picked bot there (nil = just the Bots home).
    private func openInBotMode(_ botId: String?) {
        ComposerEditorView.active?.dropMentionQuery()
        mentionQuery = nil
        Haptics.selection()
        modeStore.openBotsRail()
        if let botId { BotModeStore.shared.pendingOpenBotId = botId }
    }

    var body: some View {
        VStack(spacing: 0) {
            // Typing `@` opens the picker above the card (I18).
            if let mentionQuery, !mentionDismissed, !isTerminal {
                AtMentionPicker(
                    query: mentionQuery,
                    onPick: { item in
                        Haptics.light()
                        ComposerTokens.pick(item)
                    },
                    onOpenInBotMode: chatBotGate ? { botId in openInBotMode(botId) } : nil,
                    onConnect: { item in
                        Haptics.light()
                        connectingApp = item
                    }
                )
                .padding(.horizontal, 8)
                .padding(.bottom, 6)
                .transition(reduceMotion ? .opacity : .move(edge: .bottom).combined(with: .opacity))
            }

            // Typing `/` lists the enabled server skills; tap fills `/<id> `.
            SkillSlashList(text: inputText, skills: serverSkills.skills) { skill in
                inputText = "/\(skill.id) "
            }
            limitStrip
            if showSubscriptions {
                subscriptionNotice
                if isTerminal { subscriptionChip }
            }
            if let error = subscriptions.error, subscriptions.id == sessionId {
                Text(error).font(.caption).foregroundStyle(.red)
            }

            // Watching rows (live / webhook / poll) for this chat, when it has any.
            McpWatchStrip(sessionId: sessionId)
            if let link = linkedThread, link.owner == sessionId, mode == .chat, chatBot == nil {
                Button {
                    resumeCodeId = link.id
                    openCode(previous: ChatRuntimeStore.shared.runtimeId)
                } label: {
                    Label(link.title, systemImage: "terminal")
                        .font(.system(size: 13, design: .monospaced))
                        .lineLimit(1)
                        .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                        .padding(.horizontal, 12)
                        .background(.quaternary, in: RoundedRectangle(cornerRadius: 14))
                }
                .buttonStyle(.plain)
                .accessibilityHint("Resume the linked Gizzi Code session")
            }

            if let armedPhoneName {
                HStack {
                    PhoneArmedChip(name: armedPhoneName) { onClearPhone?() }
                    Spacer()
                }
                .padding(.horizontal, 16)
                .padding(.bottom, 6)
            }

            // Contract E: after @ a runtime, messages go to it until the chip is cleared.
            if let runtimeTarget = runtimeTargetStore.target, !isTerminal {
                if !hidesRuntimeChip {
                    HStack {
                        RuntimeTargetChip(name: runtimeTarget.name) { runtimeTargetStore.clear() }
                        Spacer()
                    }
                    .padding(.horizontal, 16)
                    .padding(.bottom, runtimeFilesBlocked ? 2 : 6)
                }
                if runtimeFilesBlocked {
                    Text(RuntimeTextOnly.hint)
                        .font(.system(size: 12))
                        .foregroundColor(Color.lookSecondary)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.horizontal, 16)
                        .padding(.bottom, 6)
                        .accessibilityIdentifier("composerRuntimeTextOnly")
                }
            }

            // The computer chip (C4): no computer, can't reach it, waking, or a
            // compute gate notice. ✕ folds it into the dot on +.
            if showsComputerChip {
                ComputerChipSlot(dismissible: showsAttach, foldsOnTapOff: showsAttach)
                    .zIndex(1)
            }

            // One calm line when dictation can't start.
            if let dictationError = dictation.errorMessage {
                Text(plainErrorText(message: dictationError))
                    .font(.system(size: 13))
                    .foregroundColor(Color.lookSecondary)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 16)
                    .padding(.bottom, 6)
                    .accessibilityAddTraits(.updatesFrequently)
                    .task(id: dictationError) {
                        try? await Task.sleep(for: .seconds(5))
                        if !Task.isCancelled { dictation.errorMessage = nil }
                    }
            }

            if !isTerminal {
                DraftAudioRecovery(dictation: dictation, inputText: inputText, dictationBase: dictationBase, dictationOriginal: dictationOriginal)
            }
            if dictation.isRecording, !isTerminal {
                DictationPanel(
                    onCancel: cancelDictation,
                    onStop: { Haptics.light(); dictation.stop() },
                    onKeep: { Haptics.light(); suppressUndoPill = true; dictation.stop() }
                )
                .transition(reduceMotion ? .opacity : .move(edge: .bottom).combined(with: .opacity))
            } else if showsUndoDictation, !isTerminal {
                UndoDictationPill(
                    onUndo: undoDictation,
                    onExpire: { withAnimation(reduceMotion ? nil : .easeOut(duration: 0.2)) { showsUndoDictation = false } }
                )
                .transition(.opacity)
            }

            modeOrbRow

            // One outer tray (Desktop screenshot 14): the top row, the card and
            // the bottom row share one shell drawn behind them, so the tray's
            // walls run straight past the card's corners and always meet it.
            VStack(spacing: 0) {
            // The tray above the card sits right on it, tucked under its top
            // edge past the corners (the bottom deck mirrored).
            if let topDeck {
                // A bot thread's tabs: they always fit, so no sideways scroll.
                topTray(scrolls: false) { topDeck }
            } else if let launchMode, launchModeTrayOpen {
                // The "It can" row: only the toggles this kind can honour.
                topTray(scrolls: true) { ItCanRow(entry: launchMode.entry) }
            }

            card
                .zIndex(1)
                .simultaneousGesture(
                    DragGesture(minimumDistance: 12)
                        .onEnded { value in
                            guard deck != .none, !isTerminal else { return }
                            let next = nextSwipedOpen(current: !deckCollapsed, startY: value.startLocation.y, endY: value.location.y)
                            // A swipe only opens the deck. A swipe down (often
                            // just dismissing the keyboard) never folds it: the
                            // rest pill has no tools button to bring it back.
                            // Folding is the tools button's job (item 64).
                            guard next, deckCollapsed else { return }
                            setDeckCollapsed(false)
                        }
                )

            if deck != .none, !isTerminal, deckBandOpen || forcedDeckOpen {
                ComposerDeckBand(
                    variant: deck, inputText: $inputText, sessionKind: artifactKind,
                    onAllArtifacts: onAllArtifacts, onSheetActive: { deckSheetActive = $0 },
                    onTemplates: onTemplates, border: trayBorder
                )
                    .zIndex(0)
                    .transition(reduceMotion ? .identity : .move(edge: .top).combined(with: .opacity))
            }
            }
            .background {
                if decked {
                    DeckShell(topInset: hasTopTray ? 0 : cardTopInset, border: trayBorder)
                }
            }
            .environment(\.deckShellDrawn, decked)
        }
        .animation(reduceMotion ? nil : Motion.deck, value: deckBandOpen || forcedDeckOpen)
        .animation(reduceMotion ? nil : Motion.deck, value: deckCollapsed)
        .animation(reduceMotion ? nil : DeckMotion.animation, value: deck)
        .animation(reduceMotion ? nil : .spring(response: 0.3, dampingFraction: 0.85), value: dictation.isRecording)
        .onDisappear { dictation.stop() }
        .onChange(of: sessionId) { _, _ in dictation.stop() }
        .onChange(of: dictation.isRecording) { _, recording in
            if recording {
                showsUndoDictation = false
            } else if suppressUndoPill {
                suppressUndoPill = false
            } else if !dictation.transcript.isEmpty {
                showsUndoDictation = true
            }
        }
        .background(ComposerFrameReporter())
        .animation(reduceMotion ? nil : .easeOut(duration: 0.18), value: mentionQuery != nil && !mentionDismissed)
        .onReceive(NotificationCenter.default.publisher(for: .composerMentionEscape)) { _ in
            if mentionQuery != nil { mentionDismissed = true }
        }
        .onChange(of: dictation.transcript) { _, transcript in
            guard dictation.isRecording || !transcript.isEmpty else { return }
            inputText = dictationBase + transcript
        }
        .sheet(isPresented: $isPlusSheetPresented) {
            ComposerPlusSheet(
                attachmentStore: attachmentStore,
                sessionId: sessionId,
                allowsPhoneRun: allowsPhoneRun,
                showsPermission: plusShowsPermission,
                chatMenuHoldsExtras: chatMenuHoldsExtras,
                fadesIn: reduceMotion,
                onAllArtifacts: onAllArtifacts
            )
            .composerPlusZoomDestination(plusZoom, enabled: !reduceMotion)
        }
        .sheet(isPresented: $isModelPickerPresented) {
            ModelPickerSheet(modelStore: modelStore)
        }
        // Connect from @: the draft and its "@query" stay in the editor, so the
        // picker is back, with the new state, when this closes.
        .sheet(item: $connectingApp, onDismiss: {
            Task { await MentionPickerSource.shared.reloadConnectors() }
            _ = ComposerEditorView.active?.becomeFirstResponder()
        }) { app in
            ConnectorsListView(initialConnectorId: app.key)
        }
        .task(id: "\(sessionId ?? "")|\(isStreaming)|\(subscriptionPhase)") {
            if subscriptionPhase == .active {
                await subscriptions.load(isStreaming ? nil : sessionId)
            }
        }
        .sheet(isPresented: $isMicPrimingPresented) {
            PermissionPrimingSheet(permission: .microphone) { onVoiceMode() }
        }
        .sheet(isPresented: $isStoreSheetPresented) {
            StorePurchaseSheet(focus: .plan)
        }
        .onReceive(NotificationCenter.default.publisher(for: .composerOpenSkills)) { _ in
            if inputText.isEmpty { inputText = "/" }
        }
        .onChange(of: inputText.hasPrefix("/")) { _, slash in
            if slash { serverSkills.loadIfNeeded() }
        }
        .onReceive(NotificationCenter.default.publisher(for: .composerFocusRequest)) { note in
            planNotePlaceholder = note.userInfo?["placeholder"] as? String
        }
        .onAppear {
            modelStore.fetchModelsIfNeeded()
            usageStore.fetchUsageIfNeeded()
            serverSkills.loadIfNeeded()
            #if DEBUG
            // `-open-plus-sheet` / `-open-model-picker` (DEBUG only): jump
            // straight to a composer sheet for screenshots (simctl has no
            // tap injection).
            if showsAttach,
               launchArgumentEnabled(LaunchArgument.openPlusSheet)
                || launchArgumentEnabled(LaunchArgument.openPlusPermission)
                || launchArgumentEnabled(LaunchArgument.openPlusComputer) {
                isPlusSheetPresented = true
            }
            if launchArgumentEnabled("open-model-picker") { isModelPickerPresented = true }
            if launchArgumentEnabled("open-mic-priming") { isMicPrimingPresented = true }
            // `-enable-agent-mode` (DEBUG only): arm the first deck mode.
            if launchArgumentEnabled("enable-agent-mode"), !agentOn {
                agentModeStore.setAgentEnabled(true, for: mode)
            }
            #endif
        }
        .onChange(of: agentOn) { _, on in
            if on { agentModeStore.fetchAgentsIfNeeded() }
            placeholderIndex = 0
            onAgentModeChanged?(on)
        }
        .task(id: "\(deck == .full)|\(isFocused)|\(inputText.isEmpty)|\(agentOn)") {
            // Rotate every 7s on the launch screen; paused while focused or
            // typing, so it never changes under the user.
            guard deck == .full, !isFocused, inputText.isEmpty else { return }
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(7))
                if Task.isCancelled { return }
                withAnimation(.easeInOut(duration: 0.25)) { placeholderIndex += 1 }
            }
        }
    }

    // MARK: Card

    /// Rest = one pill; focused, drafting, attached or recording = the open
    /// card (chips line, text, then the controls row).
    private var isExpanded: Bool {
        // The deck (open at rest on every composer) sits under the rest pill,
        // so the calm pill stays until focus or a draft opens the card.
        isFocused || hasDraft || attachedStore.attached != nil || dictation.isRecording || isStreaming || dictation.errorMessage != nil
    }

    /// Tokens that sit at the start of the text (I17): the Turn on toggles
    /// that are on (open card only, so the rest pill keeps its look) and the
    /// attached artifact. They send as before: the toggles as ToolOptionsStore
    /// flags, the artifact as AttachedArtifactStore's line.
    private var pinnedTokens: [ComposerToken] {
        var tokens: [ComposerToken] = []
        if showsAttach, !isTerminal, isExpanded {
            if toolOptions.webSearch { tokens.append(.toggle(.webSearch)) }
            if toolOptions.research { tokens.append(.toggle(.research)) }
            if settings.generateMemoryFromHistory { tokens.append(.toggle(.memory)) }
        }
        if let attached = attachedStore.attached { tokens.append(.artifact(attached)) }
        return tokens
    }

    /// A token's ✕ or a backspace into it: a toggle turns off, the artifact
    /// detaches. A mention is only text, so the editor already dropped it.
    private func removeToken(_ token: ComposerToken) {
        Haptics.light()
        switch token {
        case .toggle(.webSearch): toolOptions.webSearch = false
        case .toggle(.research): toolOptions.research = false
        case .toggle(.memory): settings.generateMemoryFromHistory = false
        case .artifact: attachedStore.detach()
        case .mention: break
        }
    }

    @State private var linkedThread: (id: String, title: String, owner: String?)?
    @State private var resumeCodeId: String?
    @State private var codePresented = false
    @State private var priorChatRuntime: String?

    private func openCode(previous: String) {
        priorChatRuntime = previous
        keyboardFocused = false
        codePresented = true
    }


    /// Code opens from Chat only in the Chats tab, in chat mode.
    private var canOpenCode: Bool { modeStore.activeTab == .chats && mode == .chat }

    private var codePick: ((String) -> Void)? {
        guard canOpenCode else { return nil }
        return { previous in openCode(previous: previous) }
    }

    private func linkCodeThread(id: String, title: String) {
        linkedThread = (id: id, title: title, owner: sessionId)
    }

    private var openCodeButton: some View {
        Button {
            openCode(previous: ChatRuntimeStore.shared.runtimeId)
        } label: {
            Image(systemName: "terminal").frame(width: 32, height: 44)
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Open Gizzi Code")
        .accessibilityIdentifier("chat.openCode")
        .fullScreenCover(isPresented: $codePresented, onDismiss: {
            if let priorChatRuntime { ChatRuntimeStore.shared.runtimeId = priorChatRuntime }
            resumeCodeId = nil
            priorChatRuntime = nil
        }) {
            ChatCodeCover(resumeId: resumeCodeId, link: linkCodeThread(id:title:))
        }
    }

    private var chipsGroup: some View {
        Group {
            if let chatBot {
                ComposerAgentChips(bot: chatBot, iconOnly: !isExpanded)
            } else {
                // Harness & Bots 2.0: Runtime + Brain in every chat.
                HStack(spacing: 4) {
                    if canOpenCode { openCodeButton }
                    ComposerChatChips(
                        iconOnly: !isExpanded,
                        hasActiveSession: hasActiveSession,
                        onCodePick: codePick,
                        onBrain: { isModelPickerPresented = true }
                    )
                }
            }
        }
    }

    private var card: some View {
        VStack(alignment: .leading, spacing: 0) {
            // Phone: attachment previews above the text (no room for a card row).
            if !attachmentStore.attachments.isEmpty {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 8) {
                        ForEach(attachmentStore.attachments) { attachment in
                            attachmentThumb(attachment)
                        }
                    }
                    .padding(.horizontal, 16)
                }
                .padding(.top, 12)
            }

            // Focused: the usage meter, top right, below the chip on the border.
            if isExpanded {
                HStack(spacing: 8) {
                    Spacer(minLength: 0)
                    ComposerUsageMeter(sessionId: sessionId, refreshKey: isStreaming ? "streaming" : "idle")
                }
                .padding(.horizontal, 12)
                .padding(.top, 16)
            }

            HStack(alignment: .center, spacing: 6) {
                if !isExpanded, showsAttach { plusButton(size: 36) }
                if isTerminal {
                    Text("❯")
                        .font(.system(size: 15, weight: .semibold, design: .monospaced))
                        .foregroundColor(Theme.accentCode)
                        .padding(.top, 1)
                }
                ComposerTextView(
                    text: $inputText,
                    placeholder: placeholder,
                    isEnabled: !isUsageLocked,
                    terminal: isTerminal,
                    onFocusChange: { isFocused = $0; if !$0 { keyboardFocused = false; planNotePlaceholder = nil } },
                    onKeyboardFocusChange: { keyboardFocused = $0 },
                    singleLineRest: !isExpanded,
                    pinnedTokens: pinnedTokens,
                    onRemoveToken: removeToken,
                    onMentionQuery: { query in
                        // Backspacing past the @ (query nil) closes it and re-arms it.
                        if query == nil { mentionDismissed = false }
                        mentionQuery = query
                    }
                )
                .accessibilityIdentifier("composerInput")
                if !isExpanded {
                    // Rest: + | text | mic | voice. Games stays mounted, hidden,
                    // and takes no width, so the text runs up to the mic
                    // (item 57: it held ~44 pt and cut the placeholder short).
                    // The Code composer keeps its row as it was.
                    gamesButton
                        .opacity(0)
                        .frame(width: isTerminal ? nil : 0, height: isTerminal ? nil : 0)
                        .allowsHitTesting(false)
                        .accessibilityHidden(true)
                    sendSlot
                }
            }
            .padding(.horizontal, isExpanded ? 16 : 8)
            .padding(.top, isExpanded ? 6 : 8)
            .padding(.bottom, isExpanded ? 4 : 8)

            if isExpanded {
                controlsRow
                    .padding(.vertical, 8)
                    .padding(.horizontal, 8)
            }
        }
        // Fill, corners, a full border (touch keeps the quiet border,
        // hardware focus gets a visible cue) and shadow. With a deck showing
        // the card keeps its whole border and drops the shadow (item 64).
        .modifier(ComposerCardChrome(
            radius: cardRadius, decked: decked,
            border: keyboardFocused ? Color("TextPrimary") : trayBorder,
            lineWidth: keyboardFocused ? 2 : 1, dash: isTerminal ? [4, 4] : [],
            gapWidth: isTerminal ? 0 : chipWidth, gapTrailingInset: chipInset
        ))
        // The chip sits on the top border, centred on the line, drawn after
        // the clip so it is not cut. No box behind it: the border leaves a gap
        // the chip's width (ComposerCardChrome), like a fieldset legend and like
        // Code's prompt rule, so it reads the same over any page or backdrop.
        // The alignment guide sits outside the `if`: an overlay ignores a
        // guide set inside a conditional, which hung the chip's 44pt frame
        // down into the card (build 52).
        .overlay(alignment: .topTrailing) {
            Group {
                if !isTerminal {
                    HStack(spacing: 4) {
                        chipsGroup
                        if showSubscriptions { subscriptionChip }
                    }
                        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { chipWidth = $0 }
                }
            }
            .alignmentGuide(VerticalAlignment.top) { d in d[VerticalAlignment.center] }
            .padding(.trailing, chipInset)
        }
        // Room above the card so the chip clears the orb row.
        .padding(.top, cardTopInset)
        .animation(reduceMotion ? nil : .easeOut(duration: 0.18), value: isExpanded)
    }

    /// The chip's distance from the card's right edge.
    private let chipInset: CGFloat = 18
    /// How far the chip (drawn 24pt tall, centred on the top border) rises
    /// above the card. A tray joined above keeps its row clear of it: of the
    /// tray's 40 visible points, the bottom 12 are the chip's.
    private let chipRise: CGFloat = 12

    /// The Tools tray is open under the card.
    private var trayOpen: Bool {
        deck != .none && !isTerminal && (deckBandOpen || forcedDeckOpen)
    }

    /// The card's corner radius: 18 wherever a deck shows (Desktop
    /// --composer-card-radius, item 64), else open 22 / rest pill 26; square
    /// on the terminal.
    private var cardRadius: CGFloat {
        if isTerminal { return 0 }
        if decked { return DeckGeometry.radius }
        return isExpanded ? 22 : 26
    }

    /// Room in the card's frame above its drawn top edge, for the chip.
    private var cardTopInset: CGFloat { isTerminal ? 0 : 10 }

    /// The card's border colour at rest; the trays' walls use it too.
    private var trayBorder: Color { accentBorder ?? Color("BorderSubtle") }

    /// A picked artifact mode's "It can" row shows above the card.
    private var launchModeTrayOpen: Bool {
        guard let launchMode, DeckLaunch.kind(for: launchMode.entry) != nil else { return false }
        return deckBandOpen || forcedDeckOpen
    }

    /// A tray shows above the card (bot session top row or the "It can" row).
    private var hasTopTray: Bool {
        !isTerminal && (topDeck != nil || launchModeTrayOpen)
    }

    /// A tray shows above or below the card right now.
    private var decked: Bool {
        !isTerminal && (topDeck != nil || launchModeTrayOpen || trayOpen)
    }

    /// The tray above the card, tucked behind its top edge. `scrolls`: the
    /// row may scroll sideways (the "It can" row); off, it fits the card.
    private func topTray<Content: View>(scrolls: Bool, @ViewBuilder _ content: @escaping () -> Content) -> some View {
        ComposerTopDeckTray(cardInset: cardTopInset,
                            chipClearance: isTerminal ? 0 : chipRise,
                            scrolls: scrolls,
                            border: trayBorder, content: content)
            .zIndex(0)
    }

    /// The bare filled "+" (Add to chat).
    private func plusButton(size: CGFloat) -> some View {
        Button(action: openPlusSheet) {
            Image(systemName: "plus")
                .font(.system(size: size > 40 ? 20 : 17, weight: .medium))
                .foregroundColor(Color.lookSecondary)
                // The plus turns into an x while its sheet is open (the
                // sheet zooms out of this same button).
                .rotationEffect(.degrees(isPlusSheetPresented ? 45 : 0))
                .animation(reduceMotion ? nil : .spring(response: 0.3, dampingFraction: 0.75), value: isPlusSheetPresented)
                .frame(width: size, height: size)
                .background(Color("FillNeutral"), in: Circle())
                // The folded computer chip. Shown on every +, also where the
                // chip sits outside this composer (the Bots launchpad), since a
                // tap off folds it into this dot there too (item 57).
                .overlay(alignment: .topTrailing) {
                    ComputerChipDot().offset(x: -3, y: 3)
                }
                .frame(minWidth: 44, minHeight: 44)
                .contentShape(Rectangle())
                .composerPlusZoomSource(plusZoom, enabled: !reduceMotion)
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Add to chat")
    }

    private var modeOrbRow: some View {
        ComposerOrbRow(hasActiveSession: hasActiveSession,
                       toolsOpen: deck != .none && (deckBandOpen || forcedDeckOpen),
                       trailing: orbRowTrailing)
            .padding(.horizontal, 16)
            .padding(.bottom, 6)
            .zIndex(2)
    }

    /// The + sheet shows "Permission · Auto ›" where the pill used to show.
    private var plusShowsPermission: Bool {
        showsPermission && (mode == .chat || mode == .cowork)
    }

    /// + opens "Add to chat": it grows from the + (iOS 18+); under reduced
    /// motion it appears without the slide and fades in.
    private func openPlusSheet() {
        Haptics.light()
        if reduceMotion {
            var transaction = Transaction()
            transaction.disablesAnimations = true
            withTransaction(transaction) { isPlusSheetPresented = true }
        } else {
            isPlusSheetPresented = true
        }
    }

    private var controlsRow: some View {
        HStack(spacing: 6) {
            if showsAttach { plusButton(size: 44) }
            // Permission (Auto · Ask · Read-only) lives in the + sheet (C2).
            if deck != .none, !isTerminal {
                toolsButton
            }
            // Guidance lives in the + sheet; the tag shows only when it isn't Full.
            if guidanceHost != nil, !isTerminal { GuidanceTag() }
            // Play lives in the + sheet now; the button stays mounted, hidden.
            gamesButton
                .opacity(0)
                .frame(width: 0, height: 0)
                .allowsHitTesting(false)
                .accessibilityHidden(true)

            Spacer(minLength: 0)

            sendSlot
        }
    }

    /// Folds or opens the bottom deck. Folded, the deck is fully gone (no
    /// handle); this button and a swipe up on the card bring it back.
    private var toolsButton: some View {
        Button { setDeckCollapsed(!deckCollapsed) } label: {
            Image(systemName: "slider.horizontal.3")
                .font(.system(size: 17, weight: .medium))
                .foregroundColor(Color.lookSecondary)
                .frame(width: 44, height: 44)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(deckCollapsed ? "Tools" : "Hide tools")
    }

    /// Play (the waiting games): beside Tools when expanded, hidden at rest.
    private var gamesButton: some View {
        WaitingGamesPlayButton(busy: isStreaming, anytime: playGamesAnytime, hidden: hasDraft)
    }

    /// Phone: voice and send share one slot (ChatComposer phoneSendSlotTaken).
    /// Play (the waiting games) sits beside Stop; it stays mounted so it can
    /// tell an open game the reply is ready.
    private var sendSlot: some View {
        HStack(spacing: 8) {
            // Dictation fills the draft, which swaps voice for Send: keep the
            // mic here while recording so it can be stopped.
            if dictation.isRecording, hasDraft, !isStreaming, !isTerminal { micButton }
            sendButton
        }
    }

    @ViewBuilder
    private var sendButton: some View {
        if isStreaming {
            HStack(spacing: 8) {
                StreamingBars()
                Button(action: onStop) {
                    Image(systemName: "square.fill")
                        .font(.system(size: 12))
                        .foregroundColor(Color("TextPrimary"))
                        .frame(width: 44, height: 44)
                        .background(Color("FillNeutral"), in: Circle())
                        .overlay(Circle().stroke(Color("BorderSubtle"), lineWidth: 1))
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Stop")
            }
        } else if hasDraft || !showsVoice {
            Button(action: sendTapped) {
                Group {
                    if isTerminal {
                        Image(systemName: "return")
                            .font(.system(size: 16, weight: .bold))
                    } else {
                        Image(systemName: "arrow.up")
                            .font(.system(size: 18, weight: .semibold))
                    }
                }
                .foregroundColor(Color("OnAccent"))
                .frame(width: 44, height: 44)
                .background(Color("AccentPrimary"), in: Circle())
                .opacity(canSend ? 1 : 0.7)
            }
            .buttonStyle(.plain)
            .disabled(!canSend)
            .accessibilityLabel("Send message")
        } else {
            HStack(spacing: 0) {
                if showsMic { micButton }
                voiceButton
            }
        }
    }

    /// The mic shows beside voice mode (no draft) and while recording, so it
    /// can always be stopped. Hidden where dictation isn't available.
    private var showsMic: Bool {
        showsVoice && !isTerminal && (dictationAvailable || dictation.isRecording)
    }

    private var micButton: some View {
        Button(action: toggleDictation) {
            Image(systemName: dictation.isRecording ? "mic.fill" : "mic")
                .font(.system(size: 17, weight: .semibold))
                .foregroundColor(dictation.isRecording ? Color("AccentPrimary") : Color.lookSecondary)
                .frame(width: 44, height: 44)
                .contentShape(Circle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Dictate")
        .accessibilityValue(dictation.isRecording ? "Recording" : "")
    }

    private var voiceButton: some View {
        Group {
            // One end slot, as on Desktop: the dark round call button while
            // the box is empty; the send arrow takes its place once there's text.
            // Voice is the entry point; choosing Interpret never starts the
            // normal chat microphone or changes the chat/model underneath.
            Menu {
                Button(SpeechCatalog.modes["conversation"] ?? "Conversation", systemImage: "waveform", action: voiceModeTapped)
                    .disabled(!isVoiceModeEnabled)
                Button(SpeechCatalog.modes["translation"] ?? "Translation", systemImage: "globe") { InterpretStore.shared.open() }
            } label: {
                Image(systemName: "waveform")
                    .font(.system(size: 15, weight: .bold))
                    .foregroundColor(Color("BgPrimary"))
                    .frame(width: 34, height: 34)
                    .background(Color("TextPrimary").opacity(isVoiceModeEnabled ? 1 : 0.35), in: Circle())
                    .frame(width: 44, height: 44)
                    .contentShape(Circle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(SpeechCatalog.name)
        }
    }

    // MARK: Usage-limit strip

    /// The composer's usage-limit strip (web ComposerLimitBar) for the
    /// account's allowance: approaching, then reached.
    @ViewBuilder
    private var limitStrip: some View {
        if usageStore.isAtLimit || usageStore.shouldShowBanner {
            HStack(spacing: 8) {
                Image(systemName: usageStore.isAtLimit ? "exclamationmark.triangle" : "circle.lefthalf.filled")
                    .font(.system(size: 13))
                    .foregroundColor(usageStore.isAtLimit ? Theme.statusWarning : Color.lookSecondary)
                Text(limitText)
                    .font(.system(size: 13))
                    .foregroundColor(Color("TextPrimary"))
                    .lineLimit(2)
                Spacer(minLength: 4)
                // The App Store sheet where it sells plans (it carries the web
                // link on the US storefront), else the web on the US storefront.
                if storefront.canBuy(.plan) {
                    Button("Upgrade") {
                        if storefront.showsStoreButtons(for: .plan) {
                            isStoreSheetPresented = true
                        } else {
                            openURL(AccountPlanStore.shared.upgradeURL)
                        }
                    }
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundColor(Color("TextPrimary"))
                }
                if !usageStore.isAtLimit {
                    Button(action: { usageStore.dismissBannerForToday() }) {
                        Image(systemName: "xmark")
                            .font(.system(size: 11, weight: .semibold))
                            .foregroundColor(Color.lookSecondary)
                            .frame(width: 28, height: 28)
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Dismiss")
                }
            }
            .padding(.leading, 12)
            .padding(.trailing, 6)
            .padding(.vertical, 6)
            .background(Color("FillNeutral"), in: RoundedRectangle(cornerRadius: 12))
            .padding(.bottom, 6)
        }
    }

    private var limitText: String {
        let resets = usageStore.resetsLabel.map { " · Resets \($0)" } ?? ""
        return (usageStore.isAtLimit ? "Usage limit reached" : "Approaching usage limit") + resets
    }

    // MARK: Actions

    private func voiceModeTapped() {
        guard isVoiceModeEnabled else { return }
        Haptics.light()
        if DictationController.systemPromptsPending(), !AppPermission.microphone.hasPrimed {
            // App-owned explainer before the system prompts, once per install.
            isMicPrimingPresented = true
        } else {
            onVoiceMode()
        }
    }

    private func sendTapped() {
        guard canSend else { return }
        if requiresModelPick {
            isModelPickerPresented = true
            return
        }
        suppressUndoPill = dictation.isRecording
        showsUndoDictation = false
        dictation.stop()
        inputText = attachedStore.consume(typed: inputText)
        onSend(attachmentStore.attachments)
        attachmentStore.clear()
    }

    /// Cancel: stop listening and put the field back as it was.
    private func cancelDictation() {
        Haptics.light()
        suppressUndoPill = true
        dictation.stop()
        inputText = dictationBase
    }

    /// Undo dictation: the field goes back to what it held before the mic.
    private func undoDictation() {
        Haptics.light()
        inputText = dictationBase.trimmingCharacters(in: .whitespaces).isEmpty ? "" : dictationBase
        showsUndoDictation = false
    }

    private func toggleDictation() {
        Haptics.light()
        if dictation.isRecording {
            dictation.stop()
        } else {
            dictationOriginal = inputText
            dictationBase = inputText.isEmpty || inputText.hasSuffix(" ") ? inputText : inputText + " "
            Task { await dictation.start(keepForRetry: true) }
        }
    }

    /// One staged attachment: image thumbnail or a file chip, X to unstage.
    /// Uploads show as a dot field that wipes to the picture when saved;
    /// a failed upload dims the picture and the whole tile retries.
    private func attachmentThumb(_ attachment: StagedAttachment) -> some View {
        let failure: String? = { if case .failed(let message) = attachment.uploadState { return message }; return nil }()
        return ZStack(alignment: .topTrailing) {
            Group {
                if let thumbnail = attachment.thumbnail {
                    imageTile(thumbnail, attachment: attachment, failed: failure != nil)
                } else {
                    fileChip(attachment, failed: failure != nil)
                }
            }
            .frame(width: 56, height: 56)
            .background(Color("FillNeutral"))
            .clipShape(RoundedRectangle(cornerRadius: 8))
            .overlay(RoundedRectangle(cornerRadius: 8).stroke(Color("BorderSubtle"), lineWidth: 1))
            .contentShape(Rectangle())
            .padding(2)
            .frame(minWidth: 44, minHeight: 44)
            .onTapGesture {
                guard failure != nil else { return }
                Haptics.light()
                attachmentStore.retry(id: attachment.id)
            }
            .accessibilityElement(children: .combine)
            .accessibilityLabel(failure != nil ? "Upload failed, \(attachment.filename). Double-tap to retry." : attachment.filename)
            .accessibilityHint(failure ?? "")
            .accessibilityAddTraits(failure != nil ? .isButton : [])

            Button(action: {
                Haptics.light()
                attachmentStore.remove(id: attachment.id)
            }) {
                Image(systemName: "xmark")
                    .font(.system(size: 8, weight: .bold))
                    .foregroundColor(.white)
                    .frame(width: 18, height: 18)
                    .background(Color.black.opacity(0.7))
                    .clipShape(Circle())
            }
            .offset(x: 4, y: -4)
            .accessibilityLabel("Remove \(attachment.filename)")
        }
        .padding(.top, 4)
        .padding(.trailing, 4)
    }

    @ViewBuilder
    private func imageTile(_ thumbnail: UIImage, attachment: StagedAttachment, failed: Bool) -> some View {
        let plain = Image(uiImage: thumbnail).resizable().scaledToFill()
        switch attachment.uploadState {
        case .uploading, .uploaded:
            // One view across both states, so uploaded wipes to the picture.
            let saved: Bool = { if case .uploaded = attachment.uploadState { return true }; return false }()
            DotFieldView(mode: .halftone(thumbnail, fraction: nil, stage: saved ? .saving : nil), pitch: 4)
        case .failed:
            ZStack {
                plain.opacity(0.45)
                retryCircle(size: 28)
            }
        case .pending:
            plain
        }
    }

    @ViewBuilder
    private func fileChip(_ attachment: StagedAttachment, failed: Bool) -> some View {
        ZStack(alignment: .bottomTrailing) {
            VStack(spacing: 2) {
                Image(systemName: attachment.fileIcon)
                    .font(.system(size: 16, weight: .medium))
                Text(attachment.filename)
                    .font(.system(size: 8))
                    .lineLimit(1)
                    .truncationMode(.middle)
            }
            .foregroundColor(Color.lookSecondary)
            .padding(6)
            .frame(width: 56, height: 56)

            switch attachment.uploadState {
            case .uploading:
                ProgressView().controlSize(.mini).padding(4)
            case .failed:
                retryCircle(size: 18).padding(3)
            default:
                EmptyView()
            }
        }
    }

    private func retryCircle(size: CGFloat) -> some View {
        Image(systemName: "arrow.clockwise")
            .font(.system(size: size * 0.46, weight: .bold))
            .foregroundColor(.white)
            .frame(width: size, height: size)
            .background(Color.black.opacity(0.7))
            .clipShape(Circle())
    }
}

/// The composer model chip's text: the selected model's display name with
/// any trailing "(…)" dropped (the phone has no room for it), else its id.
enum ComposerModelLabel {
    @MainActor
    static func label(_ store: ModelStore) -> String {
        guard let id = store.selectedModelId, !id.isEmpty else { return "Pick a brain" }
        if let name = store.selectedModel?.name, !name.isEmpty {
            let trimmed = name.replacingOccurrences(of: #"\s*\([^)]*\)\s*$"#, with: "", options: .regularExpression)
            return trimmed.isEmpty ? name : trimmed
        }
        return id.split(separator: "/", maxSplits: 1).last.map(String.init) ?? id
    }
}

/// Launch-state placeholder suggestions (web useRotatingPlaceholder.ts):
/// plain, concrete prompts that follow the selected mode.
enum ComposerPlaceholders {
    static let chat = [
        "Ask anything, or paste something to work through",
        "Draft the email you’ve been putting off",
        "Explain this contract clause in plain terms",
        "Turn these notes into a clear plan",
        "Compare two options and tell me which fits",
        "Summarize a long article or PDF",
        "Think a decision through out loud with me",
    ]

    static let agentNoMode = [
        "Pick a mode below, or describe the outcome you want",
        "Type / for plugins and skills, @ for bots and files",
    ]

    static func byMode(_ tile: AgentModeTile) -> [String] {
        switch tile {
        case .research: return ["Ask for an in-depth, cited research report", "Compare five competitors with sources", "What does the latest data say about…"]
        case .slides: return ["Describe the deck. Audience, length, tone", "Turn a brief into a 10-slide pitch", "Make a workshop deck with exercises"]
        case .website: return ["Describe the site you want built", "Landing page for a bakery in Austin", "Rebuild a site from its URL, cleaner"]
        case .docs: return ["Describe the document you need", "Write a one-page proposal from these notes"]
        case .data: return ["Paste data or describe the sheet you need", "Chart monthly revenue from this CSV"]
        case .swarms: return ["Describe the outcome. A team of agents will split it up"]
        case .image: return ["Describe the image. Subject, style, format"]
        case .video: return ["Describe the clip. Length, shots, mood"]
        // No placeholders of its own on the web: the no-mode hints.
        case .artifact: return agentNoMode
        case .code: return ["Describe what to build or fix", "Paste the error and the code around it"]
        }
    }

    static func list(agentMode: Bool, tile: AgentModeTile?) -> [String] {
        guard agentMode else { return chat }
        if let tile { return byMode(tile) }
        return agentNoMode
    }
}

/// Three small bars beside Stop while a turn runs (web allternit-waveform-bar).
private struct StreamingBars: View {
    @State private var phase = false
    @ReducedMotion private var reduceMotion

    var body: some View {
        HStack(alignment: .bottom, spacing: 2) {
            ForEach(0..<3, id: \.self) { index in
                Capsule()
                    .fill(Color("TextPrimary"))
                    .frame(width: 2, height: phase ? 16 : 6)
                    .animation(
                        reduceMotion ? nil : .easeInOut(duration: 0.5).repeatForever().delay(Double(index) * 0.18),
                        value: phase
                    )
            }
        }
        .frame(height: 16)
        .onAppear { phase = true }
        .accessibilityHidden(true)
    }
}

/// UITextView-backed composer editor: grows to six lines, then scrolls; the
/// placeholder is a label laid over the text and wraps like the web's
/// textarea placeholder. Tokens (toggles, @ mentions, the attached artifact)
/// sit inside the text as pills (I17); the `text` binding stays the plain
/// string the composer always sent, with each mention as "@Name".
struct ComposerTextView: UIViewRepresentable {
    @Binding var text: String
    var placeholder: String
    var isEnabled: Bool
    /// Code mode: monospace font on the terminal palette.
    var terminal: Bool = false
    var onFocusChange: ((Bool) -> Void)? = nil
    var onKeyboardFocusChange: ((Bool) -> Void)? = nil
    var singleLineRest = false
    /// Tokens kept at the start of the text, in this order (toggles that are
    /// on, the attached artifact). The editor adds and drops pills to match.
    var pinnedTokens: [ComposerToken] = []
    /// A pinned token left the text (its ✕, a backspace, a cut).
    var onRemoveToken: ((ComposerToken) -> Void)? = nil
    /// The "@query" typed just before the caret, without the @ (nil when
    /// there is none). For the @ picker (I18).
    var onMentionQuery: ((String?) -> Void)? = nil

    /// 16pt: iOS zooms fields under 16px, so the phone keeps every field there
    /// (phone.css), with the web's 24pt line.
    fileprivate var uiFont: UIFont {
        terminal
            ? UIFont.monospacedSystemFont(ofSize: 15, weight: .regular)
            : UIFont.systemFont(ofSize: 16)
    }

    private var uiTextColor: UIColor {
        terminal ? UIColor(TerminalTheme.text) : (UIColor(named: "TextPrimary") ?? .label)
    }

    private var paragraph: NSParagraphStyle {
        let style = NSMutableParagraphStyle()
        style.minimumLineHeight = 24
        style.maximumLineHeight = 24
        return style
    }

    fileprivate var baseAttributes: [NSAttributedString.Key: Any] {
        [.font: uiFont, .foregroundColor: uiTextColor, .paragraphStyle: paragraph]
    }

    func makeCoordinator() -> Coordinator { Coordinator(self) }

    func makeUIView(context: Context) -> UITextView {
        // TextKit 1: token hit tests read the layout manager's glyph rects.
        let textView = ComposerEditorView(usingTextLayoutManager: false)
        textView.onKeyboardFocusChange = { focused in
            context.coordinator.parent.onKeyboardFocusChange?(focused)
        }
        textView.delegate = context.coordinator
        let coordinator = context.coordinator
        textView.setUpTokens(
            onRemove: { [weak coordinator] editor, range in coordinator?.removeToken(at: range, in: editor) },
            onInsertMention: { [weak coordinator] editor, mention in coordinator?.insertMention(mention, in: editor) },
            onTraitsChange: { [weak coordinator] editor in coordinator?.rerenderTokens(in: editor) }
        )
        textView.onDropMentionQuery = { [weak coordinator] editor in coordinator?.dropMentionQuery(in: editor) }
        ComposerEditorView.active = textView
        // Plan Revise / Ask a question (QuestionCardView) focus the composer.
        context.coordinator.focusObserver = NotificationCenter.default.addObserver(
            forName: .composerFocusRequest, object: nil, queue: .main
        ) { [weak textView] _ in
            guard let textView, textView.window != nil, textView.isEditable else { return }
            textView.becomeFirstResponder()
        }
        textView.font = uiFont
        textView.textColor = uiTextColor
        textView.typingAttributes = baseAttributes
        textView.backgroundColor = .clear
        textView.textContainerInset = .zero
        textView.textContainer.lineFragmentPadding = 0
        textView.autocapitalizationType = terminal ? .none : .sentences
        textView.autocorrectionType = terminal ? .no : .default
        textView.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)

        let placeholderLabel = context.coordinator.placeholderLabel
        placeholderLabel.font = uiFont
        placeholderLabel.textColor = terminal ? UIColor(TerminalTheme.dim) : UIColor.lookTertiary
        placeholderLabel.numberOfLines = 0
        placeholderLabel.translatesAutoresizingMaskIntoConstraints = false
        textView.addSubview(placeholderLabel)
        let leading = placeholderLabel.leadingAnchor.constraint(equalTo: textView.leadingAnchor)
        let width = placeholderLabel.widthAnchor.constraint(equalTo: textView.frameLayoutGuide.widthAnchor)
        context.coordinator.placeholderLeading = leading
        context.coordinator.placeholderWidth = width
        NSLayoutConstraint.activate([leading, placeholderLabel.topAnchor.constraint(equalTo: textView.topAnchor), width])

        textView.attributedText = context.coordinator.attributed(text, in: textView)
        context.coordinator.reconcilePinned(pinnedTokens, in: textView)
        context.coordinator.updatePlaceholder(textView)
        return textView
    }

    func updateUIView(_ textView: UITextView, context: Context) {
        context.coordinator.parent = self
        context.coordinator.placeholderLabel.numberOfLines = singleLineRest ? 1 : 0
        textView.isEditable = isEnabled
        // The rest pill is one line: the placeholder ends in "…" before the
        // mic instead of being cut mid-word (an attributed paragraph style
        // overrides the label's own lineBreakMode, so it is set here), and
        // typed text truncates the same way until the card opens (item 57).
        let placeholderStyle = (paragraph.mutableCopy() as? NSMutableParagraphStyle) ?? NSMutableParagraphStyle()
        let truncates = singleLineRest && !terminal   // the Code composer is unchanged
        placeholderStyle.lineBreakMode = truncates ? .byTruncatingTail : .byWordWrapping
        context.coordinator.placeholderLabel.attributedText = NSAttributedString(string: placeholder, attributes: [
            .font: uiFont,
            .foregroundColor: terminal ? UIColor(TerminalTheme.dim) : (UIColor.lookTertiary),
            .paragraphStyle: placeholderStyle,
        ])
        textView.textContainer.maximumNumberOfLines = truncates ? 1 : 0
        textView.textContainer.lineBreakMode = truncates ? .byTruncatingTail : .byWordWrapping
        // Rebuild only for external fills (templates, edit-resend, voice) —
        // never mid-keystroke, so the cursor stays put. Mentions the editor
        // knows come back as pills.
        if textView.attributedText.composerPlainText != text {
            textView.attributedText = context.coordinator.attributed(text, in: textView)
            textView.selectedRange = NSRange(location: textView.textStorage.length, length: 0)
            textView.typingAttributes = baseAttributes
        }
        context.coordinator.reconcilePinned(pinnedTokens, in: textView)
        context.coordinator.updatePlaceholder(textView)
        #if DEBUG
        // `-focus-composer` (DEBUG only): focus the editor once when it
        // appears. Once only: refocusing on every update kept the keyboard up
        // after a tap off, so the screen looked stuck.
        if launchArgumentEnabled("focus-composer"), !context.coordinator.focusedForLaunch {
            context.coordinator.focusedForLaunch = true
            DispatchQueue.main.async { textView.becomeFirstResponder() }
        }
        #endif
    }

    func sizeThatFits(_ proposal: ProposedViewSize, uiView: UITextView, context: Context) -> CGSize? {
        let width = proposal.width ?? UIScreen.main.bounds.width
        var fit = uiView.sizeThatFits(CGSize(width: width, height: .greatestFiniteMagnitude))
        let label = context.coordinator.placeholderLabel
        if !label.isHidden {
            // An empty field is as tall as its wrapped placeholder.
            let room = max(1, width - (context.coordinator.placeholderLeading?.constant ?? 0))
            fit.height = max(fit.height, label.sizeThatFits(CGSize(width: room, height: .greatestFiniteMagnitude)).height)
        }
        if singleLineRest {
            uiView.isScrollEnabled = false
            return CGSize(width: width, height: 24)
        }
        let maxHeight: CGFloat = 24 * 6
        uiView.isScrollEnabled = fit.height > maxHeight + 1
        return CGSize(width: width, height: max(24, min(fit.height, maxHeight)))
    }

    final class Coordinator: NSObject, UITextViewDelegate, UIGestureRecognizerDelegate {
        var parent: ComposerTextView
        /// `-focus-composer` already focused this editor (DEBUG only).
        var focusedForLaunch = false
        let placeholderLabel = UILabel()
        var placeholderLeading: NSLayoutConstraint?
        var placeholderWidth: NSLayoutConstraint?
        nonisolated(unsafe) var focusObserver: NSObjectProtocol?
        /// The pinned tokens in the text after the last change, to tell when
        /// one was deleted.
        private var pinnedInText: [ComposerToken] = []
        /// Mentions picked in this editor, by name, so an external fill that
        /// carries "@Name" (dictation, a failed send) shows the pill again.
        private var knownMentions: [String: ComposerMention] = [:]
        private var lastMentionQuery: String?

        init(_ parent: ComposerTextView) { self.parent = parent }

        deinit {
            // Set once on the main actor in makeUIView; deinit only removes it.
            if let focusObserver { NotificationCenter.default.removeObserver(focusObserver) }
        }

        // MARK: Tokens

        private func pill(_ token: ComposerToken, in textView: UITextView) -> NSAttributedString {
            let attachment = ComposerTokenAttachment(token: token, font: parent.uiFont, traits: textView.traitCollection)
            let piece = NSMutableAttributedString(attributedString: NSAttributedString(attachment: attachment))
            piece.addAttributes(parent.baseAttributes, range: NSRange(location: 0, length: piece.length))
            return piece
        }

        /// Plain text as editor content: every "@Name" of a known mention
        /// (followed by a non-name character) becomes its pill.
        func attributed(_ string: String, in textView: UITextView) -> NSAttributedString {
            let out = NSMutableAttributedString(string: string, attributes: parent.baseAttributes)
            for mention in knownMentions.values.sorted(by: { $0.name.count > $1.name.count }) {
                let needle = mention.wireText
                var from = 0
                while from < out.length {
                    let haystack = out.string as NSString
                    let found = haystack.range(of: needle, range: NSRange(location: from, length: out.length - from))
                    guard found.location != NSNotFound else { break }
                    let end = NSMaxRange(found)
                    let endsName = end >= out.length
                        || haystack.substring(with: NSRange(location: end, length: 1)).rangeOfCharacter(from: .alphanumerics) == nil
                    if endsName {
                        out.replaceCharacters(in: found, with: pill(.mention(mention), in: textView))
                        from = found.location + 1
                    } else {
                        from = end
                    }
                }
            }
            return out
        }

        /// Makes the pinned pills at the start of the text match `desired`.
        func reconcilePinned(_ desired: [ComposerToken], in textView: UITextView) {
            // Never while the keyboard is composing; the next update catches up.
            guard textView.markedTextRange == nil else { return }
            let current = textView.attributedText.composerTokens.filter { !$0.attachment.token.isMention }
            guard current.map({ $0.attachment.token }) != desired else {
                pinnedInText = desired
                return
            }
            let storage = textView.textStorage
            var selection = textView.selectedRange
            storage.beginEditing()
            for item in current.reversed() {
                storage.replaceCharacters(in: item.range, with: "")
                if item.range.location < selection.location {
                    selection.location -= 1
                } else if item.range.location < NSMaxRange(selection) {
                    selection.length = max(0, selection.length - 1)
                }
            }
            let prefix = NSMutableAttributedString()
            for token in desired { prefix.append(pill(token, in: textView)) }
            storage.insert(prefix, at: 0)
            storage.endEditing()
            selection.location = min(selection.location + prefix.length, storage.length)
            selection.length = min(selection.length, storage.length - selection.location)
            textView.selectedRange = selection
            textView.typingAttributes = parent.baseAttributes
            pinnedInText = desired
            refreshAccessibilityActions(textView)
        }

        /// The range of an "@query" typed right before the caret: an @ at the
        /// start, or after a space or a pill, then no spaces up to the caret.
        private func mentionQueryRange(_ textView: UITextView) -> NSRange? {
            let selection = textView.selectedRange
            guard selection.length == 0, selection.location <= textView.textStorage.length else { return nil }
            let string = textView.textStorage.string as NSString
            var index = selection.location
            while index > 0 {
                let char = string.character(at: index - 1)
                if char == 0x40 /* @ */ {
                    let before: unichar? = index - 1 > 0 ? string.character(at: index - 2) : nil
                    guard before.map(Self.isBreak) ?? true else { return nil }
                    return NSRange(location: index - 1, length: selection.location - index + 1)
                }
                if Self.isBreak(char) { return nil }
                index -= 1
            }
            return nil
        }

        private static func isBreak(_ char: unichar) -> Bool {
            char == 0xFFFC || (UnicodeScalar(char).map { CharacterSet.whitespacesAndNewlines.contains($0) } ?? false)
        }

        /// A mention pill at the caret (replacing a typed "@query"), then a
        /// space so typing goes on.
        func insertMention(_ mention: ComposerMention, in textView: UITextView) {
            knownMentions[mention.name] = mention
            let storage = textView.textStorage
            var range = textView.selectedRange
            range.location = min(range.location, storage.length)
            range.length = min(range.length, storage.length - range.location)
            if let query = mentionQueryRange(textView) { range = query }
            let piece = NSMutableAttributedString()
            if range.location > 0, !Self.isBreak((storage.string as NSString).character(at: range.location - 1)) {
                piece.append(NSAttributedString(string: " ", attributes: parent.baseAttributes))
            }
            piece.append(pill(.mention(mention), in: textView))
            piece.append(NSAttributedString(string: " ", attributes: parent.baseAttributes))
            storage.replaceCharacters(in: range, with: piece)
            textView.selectedRange = NSRange(location: range.location + piece.length, length: 0)
            textView.typingAttributes = parent.baseAttributes
            textViewDidChange(textView)
        }

        /// Deletes the typed "@query" at the caret.
        func dropMentionQuery(in textView: UITextView) {
            guard let range = mentionQueryRange(textView) else { return }
            textView.textStorage.replaceCharacters(in: range, with: "")
            textView.selectedRange = NSRange(location: range.location, length: 0)
            textView.typingAttributes = parent.baseAttributes
            textViewDidChange(textView)
        }

        /// The ✕ on a pill: drop it (a mention takes its trailing space too).
        func removeToken(at range: NSRange, in textView: UITextView) {
            let storage = textView.textStorage
            guard NSMaxRange(range) <= storage.length,
                  let attachment = storage.attribute(.attachment, at: range.location, effectiveRange: nil) as? ComposerTokenAttachment
            else { return }
            var drop = range
            if attachment.token.isMention, NSMaxRange(drop) < storage.length,
               (storage.string as NSString).character(at: NSMaxRange(drop)) == 0x20 {
                drop.length += 1
            }
            storage.replaceCharacters(in: drop, with: "")
            textView.selectedRange = NSRange(location: drop.location, length: 0)
            textView.typingAttributes = parent.baseAttributes
            textViewDidChange(textView)
        }

        /// Light/dark changed: redraw every pill in the new colours.
        func rerenderTokens(in textView: UITextView) {
            let tokens = textView.attributedText.composerTokens
            guard !tokens.isEmpty else { return }
            for item in tokens { item.attachment.render(font: parent.uiFont, traits: textView.traitCollection) }
            textView.layoutManager.invalidateDisplay(forCharacterRange: NSRange(location: 0, length: textView.textStorage.length))
        }

        /// VoiceOver: one "Remove <token>" action per pill.
        private func refreshAccessibilityActions(_ textView: UITextView) {
            textView.accessibilityCustomActions = textView.attributedText.composerTokens.map { item in
                let attachment = item.attachment
                return UIAccessibilityCustomAction(name: "Remove \(attachment.token.label)") { [weak self, weak textView, weak attachment] _ in
                    guard let self, let textView, let attachment,
                          let range = textView.attributedText.composerTokens.first(where: { $0.attachment === attachment })?.range
                    else { return false }
                    self.removeToken(at: range, in: textView)
                    return true
                }
            }
        }

        private func reportMentionQuery(_ textView: UITextView) {
            let query = mentionQueryRange(textView).map { range in
                (textView.textStorage.string as NSString).substring(with: NSRange(location: range.location + 1, length: range.length - 1))
            }
            guard query != lastMentionQuery else { return }
            lastMentionQuery = query
            parent.onMentionQuery?(query)
        }

        // MARK: Placeholder

        /// Shown while the text holds nothing but pinned pills, starting after
        /// them; hidden if the pills wrap past the first line.
        func updatePlaceholder(_ textView: UITextView) {
            let content = textView.attributedText ?? NSAttributedString()
            let tokens = content.composerTokens
            guard content.composerPlainText.isEmpty, !tokens.contains(where: { $0.attachment.token.isMention }) else {
                placeholderLabel.isHidden = true
                return
            }
            var offset: CGFloat = 0
            if let last = tokens.last {
                let layout = textView.layoutManager
                layout.ensureLayout(for: textView.textContainer)
                let glyphs = layout.glyphRange(forCharacterRange: last.range, actualCharacterRange: nil)
                let rect = layout.boundingRect(forGlyphRange: glyphs, in: textView.textContainer)
                guard rect.minY < 12 else {
                    placeholderLabel.isHidden = true
                    return
                }
                offset = rect.maxX
            }
            placeholderLeading?.constant = offset
            placeholderWidth?.constant = -offset
            placeholderLabel.isHidden = false
        }

        // MARK: UITextViewDelegate

        func textViewDidChange(_ textView: UITextView) {
            parent.text = textView.attributedText.composerPlainText
            let pinnedNow = textView.attributedText.composerTokens.map { $0.attachment.token }.filter { !$0.isMention }
            let removed = pinnedInText.filter { !pinnedNow.contains($0) }
            pinnedInText = pinnedNow
            for token in removed { parent.onRemoveToken?(token) }
            updatePlaceholder(textView)
            refreshAccessibilityActions(textView)
            reportMentionQuery(textView)
        }

        func textViewDidChangeSelection(_ textView: UITextView) {
            // Text typed next to a pill is plain text, never part of it.
            // Left alone while the keyboard is composing (marked text).
            if textView.markedTextRange == nil { textView.typingAttributes = parent.baseAttributes }
            reportMentionQuery(textView)
        }

        // Tap outside the composer: resigns focus, so the keyboard goes away
        // and (with an empty draft) the deck folds. The recognizer sits on the
        // window, never cancels touches, and skips controls, text inputs and
        // anything inside a composer, so links, buttons and messages work as
        // before.
        private var outsideTap: UITapGestureRecognizer?
        private weak var editingView: UITextView?

        private func installOutsideTap(for textView: UITextView) {
            guard outsideTap == nil, let window = textView.window else { return }
            let tap = UITapGestureRecognizer(target: self, action: #selector(handleOutsideTap))
            tap.cancelsTouchesInView = false
            tap.delegate = self
            window.addGestureRecognizer(tap)
            outsideTap = tap
            editingView = textView
        }

        private func removeOutsideTap() {
            if let tap = outsideTap { tap.view?.removeGestureRecognizer(tap) }
            outsideTap = nil
            editingView = nil
        }

        @objc private func handleOutsideTap() {
            editingView?.resignFirstResponder()
        }

        func gestureRecognizer(_ gestureRecognizer: UIGestureRecognizer, shouldReceive touch: UITouch) -> Bool {
            guard let view = touch.view, let window = view.window else { return false }
            var v: UIView? = view
            while let cur = v {
                if cur is UIControl || cur is UITextView || cur is UITextField { return false }
                v = cur.superview
            }
            return !ComposerHitRegion.contains(touch.location(in: window))
        }

        func gestureRecognizer(
            _ gestureRecognizer: UIGestureRecognizer,
            shouldRecognizeSimultaneouslyWith other: UIGestureRecognizer
        ) -> Bool { true }

        func textViewDidBeginEditing(_ textView: UITextView) {
            if let editor = textView as? ComposerEditorView { ComposerEditorView.active = editor }
            parent.onFocusChange?(true)
            installOutsideTap(for: textView)
        }

        func textViewDidEndEditing(_ textView: UITextView) {
            parent.onFocusChange?(false)
            removeOutsideTap()
        }
    }
}

// MARK: - Inline tokens (I17)

/// A + sheet Turn on toggle, shown as a pill at the start of the text.
enum ComposerToggle: String, CaseIterable, Sendable {
    case webSearch, research, memory

    var label: String {
        switch self {
        case .webSearch: return "Web search"
        case .research: return "Research"
        case .memory: return "Memory"
        }
    }

    /// The + sheet row's icon.
    var symbol: String {
        switch self {
        case .webSearch: return "globe"
        case .research: return "magnifyingglass"
        case .memory: return "brain"
        }
    }
}

/// An @ mention picked from + Use or the @ picker. On send it is the same
/// "@Name" text the backend already reads.
struct ComposerMention: Hashable, Sendable {
    enum Kind: String, Sendable { case connector, skill, plugin, bot, runtime }
    let kind: Kind
    let id: String
    let name: String
    /// An asset-catalog mark (a connector logo); nil uses the kind's symbol.
    var imageName: String? = nil

    var symbol: String {
        switch kind {
        case .connector: return "bolt"
        case .skill: return "graduationcap"
        case .plugin: return "puzzlepiece"
        case .bot: return "person.crop.circle"
        case .runtime: return "terminal"
        }
    }

    var wireText: String { "@\(name)" }
}

/// One pill inside the composer text.
enum ComposerToken: Equatable, Sendable {
    case toggle(ComposerToggle)
    case mention(ComposerMention)
    case artifact(AttachedArtifact)

    var label: String {
        switch self {
        case .toggle(let toggle): return toggle.label
        case .mention(let mention): return mention.name
        case .artifact(let artifact): return artifact.title
        }
    }

    var isMention: Bool {
        if case .mention = self { return true }
        return false
    }

    /// What the pill adds to the sent text. Toggles and the artifact travel
    /// as they always did (ToolOptionsStore flags, AttachedArtifactStore's
    /// line), so they add nothing here.
    var wireText: String {
        if case .mention(let mention) = self { return mention.wireText }
        return ""
    }
}

/// Composer-facing entry points for pickers (I18's @ picker, + Use).
@MainActor
enum ComposerTokens {
    /// Puts a mention pill at the caret of the composer focused last,
    /// replacing an "@query" typed just before the caret.
    static func insertMention(_ mention: ComposerMention) {
        ComposerEditorView.active?.insertMention(mention)
    }

    /// An @ picker or + Use pick: a mention pill, or the artifact pill.
    static func pick(_ item: MentionPickerItem) {
        switch item.payload {
        case .mention(let mention) where mention.kind == .runtime:
            // A runtime is not a pill in the text: it becomes the sticky "To:" target.
            ComposerEditorView.active?.dropMentionQuery()
            RuntimeTargetStore.shared.set(RuntimeTarget(id: mention.id, name: mention.name))
        case .mention(let mention):
            insertMention(mention)
        case .artifact(let artifact):
            ComposerEditorView.active?.dropMentionQuery()
            AttachedArtifactStore.shared.attach(artifact)
        }
    }
}

/// A pill drawn as an image: neutral fill, hairline border, icon, 12.5pt
/// semibold label and a ✕ (mentions lead with "@", 4pt before the mark).
final class ComposerTokenAttachment: NSTextAttachment {
    let token: ComposerToken
    /// The ✕ end of the pill (plus the gap after it): taps here remove it.
    static let removeHitWidth: CGFloat = 28

    @MainActor
    init(token: ComposerToken, font: UIFont, traits: UITraitCollection) {
        self.token = token
        super.init(data: nil, ofType: nil)
        render(font: font, traits: traits)
    }

    required init?(coder: NSCoder) { return nil }

    @MainActor
    func render(font: UIFont, traits: UITraitCollection) {
        let height: CGFloat = 22
        let padLeading: CGFloat = 8
        let gap: CGFloat = 4
        let iconSide: CGFloat = 13
        let closeBox: CGFloat = 16
        let padTrailing: CGFloat = 4
        let after: CGFloat = 4 // clear space after the pill, before the next one or the text

        func color(_ name: String, _ fallback: UIColor) -> UIColor {
            UIColor(named: name, in: nil, compatibleWith: traits) ?? fallback
        }
        let textColor = color("TextPrimary", .label)
        let secondary = UIColor.lookSecondary.resolvedColor(with: traits)
        let fill = color("FillNeutral", .secondarySystemFill)
        let border = color("BorderSubtle", .separator)

        let attrs: [NSAttributedString.Key: Any] = [
            .font: UIFont.systemFont(ofSize: 12.5, weight: .semibold),
            .foregroundColor: textColor,
        ]
        // A name starting "A://" (the main bot) leads with the pixel mark,
        // never the typed letters (web ComposerAgentChip / BotName).
        let markHeight: CGFloat = 9
        let mark: UIImage? = token.label.hasPrefix("A://") ? AProtocolMark.image(height: markHeight, ink: textColor) : nil
        let markWidth: CGFloat = mark.map { $0.size.width + 2 } ?? 0
        let label = (mark != nil ? String(token.label.dropFirst(4)) : token.label) as NSString
        let labelSize = label.size(withAttributes: attrs)
        let labelWidth = min(ceil(labelSize.width), 160) + markWidth
        let at: NSString? = token.isMention ? "@" : nil
        let atWidth = at.map { ceil($0.size(withAttributes: attrs).width) } ?? 0
        let icon = iconImage(side: iconSide, tint: textColor, traits: traits)

        var pillWidth = padLeading
        if at != nil { pillWidth += atWidth + gap }
        pillWidth += iconSide + gap + labelWidth + gap + closeBox + padTrailing
        let size = CGSize(width: ceil(pillWidth + after), height: height)

        let format = UIGraphicsImageRendererFormat(for: traits)
        image = UIGraphicsImageRenderer(size: size, format: format).image { _ in
            let pillRect = CGRect(x: 0.5, y: 0.5, width: ceil(pillWidth) - 1, height: height - 1)
            let path = UIBezierPath(roundedRect: pillRect, cornerRadius: pillRect.height / 2)
            fill.setFill()
            path.fill()
            border.setStroke()
            path.lineWidth = 1
            path.stroke()

            var x = padLeading
            if let at {
                at.draw(at: CGPoint(x: x, y: (height - labelSize.height) / 2), withAttributes: attrs)
                x += atWidth + gap
            }
            if let icon {
                let scale = min(iconSide / max(icon.size.width, 1), iconSide / max(icon.size.height, 1))
                let drawn = CGSize(width: icon.size.width * scale, height: icon.size.height * scale)
                icon.draw(in: CGRect(x: x + (iconSide - drawn.width) / 2, y: (height - drawn.height) / 2,
                                     width: drawn.width, height: drawn.height))
            }
            x += iconSide + gap
            if let mark {
                mark.draw(at: CGPoint(x: x, y: (height - mark.size.height) / 2))
            }
            label.draw(with: CGRect(x: x + markWidth, y: (height - labelSize.height) / 2, width: labelWidth - markWidth, height: labelSize.height),
                       options: [.usesLineFragmentOrigin, .truncatesLastVisibleLine], attributes: attrs, context: nil)
            x += labelWidth + gap
            if let close = UIImage(systemName: "xmark", withConfiguration: UIImage.SymbolConfiguration(pointSize: 9, weight: .bold))?
                .withTintColor(secondary, renderingMode: .alwaysOriginal) {
                close.draw(at: CGPoint(x: x + (closeBox - close.size.width) / 2, y: (height - close.size.height) / 2))
            }
        }
        // Centred on the text's cap height, inside the 24pt line.
        bounds = CGRect(x: 0, y: (font.capHeight - height) / 2, width: size.width, height: height)
    }

    @MainActor
    private func iconImage(side: CGFloat, tint: UIColor, traits: UITraitCollection) -> UIImage? {
        let symbolConfig = UIImage.SymbolConfiguration(pointSize: 11, weight: .semibold)
        switch token {
        case .toggle(let toggle):
            return UIImage(systemName: toggle.symbol, withConfiguration: symbolConfig)?.withTintColor(tint, renderingMode: .alwaysOriginal)
        case .mention(let mention):
            if let name = mention.imageName, let image = UIImage(named: name, in: nil, compatibleWith: traits) { return image }
            return UIImage(systemName: mention.symbol, withConfiguration: symbolConfig)?.withTintColor(tint, renderingMode: .alwaysOriginal)
        case .artifact(let artifact):
            return UIImage(named: ArtifactV2Kind.iconAsset(for: artifact.kind ?? "doc"), in: nil, compatibleWith: traits)
        }
    }
}

extension NSAttributedString {
    /// Every composer pill, in order, with its one-character range.
    var composerTokens: [(range: NSRange, attachment: ComposerTokenAttachment)] {
        var found: [(range: NSRange, attachment: ComposerTokenAttachment)] = []
        enumerateAttribute(.attachment, in: NSRange(location: 0, length: length)) { value, range, _ in
            guard let attachment = value as? ComposerTokenAttachment else { return }
            // Neighbouring pills can share one attribute run; one per character.
            for offset in 0..<range.length {
                found.append((NSRange(location: range.location + offset, length: 1), attachment))
            }
        }
        return found
    }

    /// The text the composer sends: mentions as "@Name", other pills dropped
    /// (they travel as flags and the artifact line), no stray U+FFFC.
    var composerPlainText: String {
        var out = ""
        let string = self.string as NSString
        enumerateAttribute(.attachment, in: NSRange(location: 0, length: length)) { value, range, _ in
            if let attachment = value as? ComposerTokenAttachment {
                out += String(repeating: attachment.token.wireText, count: range.length)
            } else {
                out += string.substring(with: range).replacingOccurrences(of: "\u{FFFC}", with: "")
            }
        }
        return out
    }
}

/// Window-space frames of every on-screen composer (deck, chips and all), so a
/// tap inside one never counts as "outside".
enum ComposerHitRegion {
    nonisolated(unsafe) private static var frames: [UUID: CGRect] = [:]
    static func set(_ id: UUID, _ frame: CGRect?) { frames[id] = frame }
    static func contains(_ point: CGPoint) -> Bool { frames.values.contains { $0.contains(point) } }
}

private struct ComposerFrameReporter: View {
    @State private var id = UUID()
    var body: some View {
        GeometryReader { proxy in
            Color.clear
                .onAppear { ComposerHitRegion.set(id, proxy.frame(in: .global)) }
                .onChange(of: proxy.frame(in: .global)) { _, f in ComposerHitRegion.set(id, f) }
                .onDisappear { ComposerHitRegion.set(id, nil) }
        }
        .allowsHitTesting(false)
    }
}

/// UIKit focus navigation and physical key presses identify keyboard input.
/// Touch clears the cue before the editor becomes first responder. It also
/// hit-tests the pills: a tap on a pill's ✕ removes it.
final class ComposerEditorView: UITextView {
    var onKeyboardFocusChange: ((Bool) -> Void)?
    /// The composer focused (or made) last: where a picked mention goes.
    static weak var active: ComposerEditorView?

    private var onRemoveToken: ((ComposerEditorView, NSRange) -> Void)?
    private var onInsertMention: ((ComposerEditorView, ComposerMention) -> Void)?
    private var onTraitsChange: ((ComposerEditorView) -> Void)?
    private var tokenTap: UITapGestureRecognizer?

    func setUpTokens(
        onRemove: @escaping (ComposerEditorView, NSRange) -> Void,
        onInsertMention: @escaping (ComposerEditorView, ComposerMention) -> Void,
        onTraitsChange: @escaping (ComposerEditorView) -> Void
    ) {
        onRemoveToken = onRemove
        self.onInsertMention = onInsertMention
        self.onTraitsChange = onTraitsChange
        let tap = UITapGestureRecognizer(target: self, action: #selector(handleTokenTap(_:)))
        addGestureRecognizer(tap)
        tokenTap = tap
        _ = registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (editor: ComposerEditorView, _: UITraitCollection) in
            editor.onTraitsChange?(editor)
        }
    }

    func insertMention(_ mention: ComposerMention) {
        onInsertMention?(self, mention)
    }

    var onDropMentionQuery: ((ComposerEditorView) -> Void)?

    /// Removes a typed "@query" (an artifact pick has no mention pill).
    func dropMentionQuery() {
        onDropMentionQuery?(self)
    }

    /// The pill under `point` (view coordinates), and whether it is on the ✕.
    private func tokenHit(at point: CGPoint) -> (range: NSRange, onRemove: Bool)? {
        guard textStorage.length > 0 else { return nil }
        let inContainer = CGPoint(x: point.x - textContainerInset.left, y: point.y - textContainerInset.top)
        let glyph = layoutManager.glyphIndex(for: inContainer, in: textContainer)
        let index = layoutManager.characterIndexForGlyph(at: glyph)
        guard index < textStorage.length,
              textStorage.attribute(.attachment, at: index, effectiveRange: nil) is ComposerTokenAttachment
        else { return nil }
        let rect = layoutManager.boundingRect(forGlyphRange: NSRange(location: glyph, length: 1), in: textContainer)
        guard rect.insetBy(dx: 0, dy: -6).contains(inContainer) else { return nil }
        return (NSRange(location: index, length: 1), inContainer.x >= rect.maxX - ComposerTokenAttachment.removeHitWidth)
    }

    @objc private func handleTokenTap(_ gesture: UITapGestureRecognizer) {
        guard let hit = tokenHit(at: gesture.location(in: self)), hit.onRemove else { return }
        onRemoveToken?(self, hit.range)
    }

    override func gestureRecognizerShouldBegin(_ gestureRecognizer: UIGestureRecognizer) -> Bool {
        let onRemove = tokenHit(at: gestureRecognizer.location(in: self))?.onRemove == true
        if gestureRecognizer === tokenTap { return onRemove }
        // The ✕ belongs to the pill: no caret move or selection under it.
        if onRemove, gestureRecognizer is UITapGestureRecognizer || gestureRecognizer is UILongPressGestureRecognizer {
            return false
        }
        return super.gestureRecognizerShouldBegin(gestureRecognizer)
    }

    /// A selection with pills copies as the text it sends ("@Name"), not
    /// as attachment characters.
    private var selectedComposerText: String? {
        let range = selectedRange
        guard range.length > 0, NSMaxRange(range) <= textStorage.length else { return nil }
        let part = textStorage.attributedSubstring(from: range)
        guard !part.composerTokens.isEmpty else { return nil }
        return part.composerPlainText
    }

    override func copy(_ sender: Any?) {
        guard let plain = selectedComposerText else { return super.copy(sender) }
        UIPasteboard.general.string = plain
    }

    override func cut(_ sender: Any?) {
        guard let plain = selectedComposerText, let range = selectedTextRange else { return super.cut(sender) }
        UIPasteboard.general.string = plain
        replace(range, withText: "")
    }

    override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent?) {
        onKeyboardFocusChange?(false)
        super.touchesBegan(touches, with: event)
    }

    override func pressesBegan(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
        if presses.contains(where: { $0.key != nil }) { onKeyboardFocusChange?(true) }
        if presses.contains(where: { $0.key?.keyCode == .keyboardEscape }) {
            NotificationCenter.default.post(name: .composerMentionEscape, object: nil)
        }
        super.pressesBegan(presses, with: event)
    }

    override func didUpdateFocus(in context: UIFocusUpdateContext, with coordinator: UIFocusAnimationCoordinator) {
        super.didUpdateFocus(in: context, with: coordinator)
        if context.nextFocusedView === self, !context.focusHeading.isEmpty {
            onKeyboardFocusChange?(true)
        } else if context.previouslyFocusedView === self {
            onKeyboardFocusChange?(false)
        }
    }
}

extension Notification.Name {
    /// Focus the chat composer. userInfo["placeholder"]: optional prompt to show
    /// while it is empty (plan Revise / Ask a question).
    static let composerFocusRequest = Notification.Name("com.allternit.composerFocusRequest")
    /// Escape on a hardware keyboard: closes the @ picker.
    static let composerMentionEscape = Notification.Name("com.allternit.composerMentionEscape")
}


// MARK: - @ picker (I18)

enum MentionPickerTab: String, CaseIterable, Identifiable {
    case all = "All", connectors = "Connectors", skills = "Skills", plugins = "Plugins", artifacts = "Artifacts", bots = "Bots", runtimes = "Runtimes"
    var id: String { rawValue }

    /// Web `atItemPicture`: only skill and plugin rows whose name is one of the
    /// Make-something tiles get that tile picture; every other row keeps its icon.
    static func tileAsset(forName name: String) -> String? {
        switch name.trimmingCharacters(in: .whitespaces).lowercased() {
        case "image": return "deck-image"
        case "video": return "deck-video"
        case "slides": return "deck-slides"
        case "website": return "deck-page"
        case "research": return "deck-research"
        case "data": return "deck-sheets"
        default: return nil
        }
    }
}

struct MentionPickerItem: Identifiable {
    enum Payload { case mention(ComposerMention), artifact(AttachedArtifact) }
    let tab: MentionPickerTab
    let key: String
    let title: String
    let subtitle: String
    let payload: Payload
    /// Artifact kind (icon asset) when this is an artifact.
    var artifactKind: String? = nil
    var connectorURL: String? = nil
    /// An app that can be connected and isn't yet: its row gets a Connect button.
    var needsConnect = false
    var id: String { "\(tab.rawValue)|\(key)" }

    var symbol: String {
        switch payload {
        case .mention(let mention): return mention.symbol
        case .artifact: return "doc"
        }
    }
}

/// The lists the @ picker and the + sheet's Use pages read. Loads on demand
/// and keeps what it got (5 minutes), so the picker opens with rows.
@MainActor
final class MentionPickerSource: ObservableObject {
    static let shared = MentionPickerSource()

    @Published private(set) var connectors: [Connector] = []
    @Published private(set) var plugins: [InstalledCapability] = []
    @Published private(set) var installedSkills: [InstalledCapability] = []
    private var fetchedAt: Date?
    private var inflight = false

    func load() {
        ServerSkillsStore.shared.loadIfNeeded()
        RuntimeRegistryStore.shared.refreshIfNeeded()
        AgentHubStore.shared.fetchAgentsIfNeeded()
        if ArtifactLibraryStore.shared.phase == .idle { Task { await ArtifactLibraryStore.shared.reload() } }
        if let fetchedAt, Date().timeIntervalSince(fetchedAt) < 300 { return }
        guard !inflight else { return }
        inflight = true
        Task {
            async let connectorRows = try? ConnectorsClient().listConnectors()
            async let skillRows = try? CapabilitiesClient.shared.scanSkills()
            async let pluginRows = try? CapabilitiesClient.shared.scanPlugins()
            let (c, s, p) = await (connectorRows, skillRows, pluginRows)
            if let c { setConnectors(c) }
            if let s { installedSkills = s.filter(\.enabled) }
            if let p { plugins = p.filter(\.enabled) }
            fetchedAt = Date()
            inflight = false
        }
    }

    /// Reads the apps again now (a connect sheet just closed). A failed read keeps the rows.
    func reloadConnectors() async {
        if let rows = try? await ConnectorsClient().listConnectors() { setConnectors(rows) }
    }

    /// Connected apps first, then by name.
    private func setConnectors(_ rows: [Connector]) {
        connectors = rows.sorted { ($0.isConnected ? 0 : 1, $0.name) < ($1.isConnected ? 0 : 1, $1.name) }
    }

    func items(_ tab: MentionPickerTab) -> [MentionPickerItem] {
        switch tab {
        case .all: return []
        case .connectors:
            return connectors.map {
                MentionPickerItem(
                    tab: .connectors, key: $0.id, title: $0.name,
                    subtitle: $0.isConnected ? "Connected" : $0.connectable ? "Not connected" : ($0.description ?? ""),
                    payload: .mention(ComposerMention(kind: .connector, id: $0.id, name: $0.name)),
                    connectorURL: $0.baseURL,
                    needsConnect: !$0.isConnected && $0.connectable)
            }
        case .skills:
            var seen = Set<String>()
            var rows: [MentionPickerItem] = []
            let server = ServerSkillsStore.shared.enabledSkills.map { ($0.id, $0.name, $0.description) }
            let local = installedSkills.map { ($0.dirPath, $0.name, $0.description) }
            for (id, name, description) in server + local where seen.insert(name.lowercased()).inserted {
                rows.append(MentionPickerItem(
                    tab: .skills, key: id, title: name, subtitle: description,
                    payload: .mention(ComposerMention(kind: .skill, id: id, name: name))))
            }
            return rows
        case .plugins:
            return plugins.map {
                MentionPickerItem(
                    tab: .plugins, key: $0.dirPath, title: $0.name, subtitle: $0.description,
                    payload: .mention(ComposerMention(kind: .plugin, id: $0.dirPath, name: $0.name)))
            }
        case .artifacts:
            return ArtifactLibraryStore.shared.artifacts.compactMap { saved in
                guard let summary = saved.summary else { return nil }
                return MentionPickerItem(
                    tab: .artifacts, key: summary.id, title: summary.title, subtitle: summary.kind.capitalized,
                    payload: .artifact(AttachedArtifact(summary: summary)), artifactKind: summary.kind)
            }
        case .bots:
            return BotModeStore.shared.bots.map {
                MentionPickerItem(
                    tab: .bots, key: $0.id, title: $0.botDisplayName, subtitle: "Bot",
                    payload: .mention(ComposerMention(kind: .bot, id: $0.id, name: $0.botDisplayName)))
            }
        case .runtimes:
            // Contract E: runtimes installed on the computer first, then a "Set up" group.
            let store = RuntimeRegistryStore.shared
            let rows = store.runtimes.filter { $0.category != "native" }
            func isInstalled(_ entry: RuntimeEntry) -> Bool { store.installed?[entry.id]?.installed == true }
            return (rows.filter(isInstalled) + rows.filter { !isInstalled($0) }).map { entry in
                MentionPickerItem(
                    tab: .runtimes, key: entry.id, title: entry.name,
                    subtitle: isInstalled(entry) ? "Runtime" : "Set up",
                    payload: .mention(ComposerMention(kind: .runtime, id: entry.id, name: entry.name)))
            }
        }
    }

    /// Items for a tab filtered by `query`. All: a few of each kind at rest,
    /// every match once something is typed.
    func filtered(_ tab: MentionPickerTab, query: String) -> [MentionPickerItem] {
        let q = query.trimmingCharacters(in: .whitespaces).lowercased()
        func match(_ items: [MentionPickerItem]) -> [MentionPickerItem] {
            q.isEmpty ? items : items.filter { $0.title.lowercased().contains(q) }
        }
        if tab != .all { return match(items(tab)) }
        let kinds = MentionPickerTab.allCases.filter { $0 != .all }
        if q.isEmpty { return kinds.flatMap { Array(items($0).prefix(3)) } }
        return kinds.flatMap { match(items($0)) }
    }
}

/// One row: icon, title, one-line detail.
struct MentionPickerRow: View {
    let item: MentionPickerItem

    var body: some View {
        HStack(spacing: 10) {
            Group {
                if item.tab == .connectors {
                    AppLogoView(id: item.key, name: item.title, url: item.connectorURL, size: 28)
                } else if item.tab == .runtimes {
                    // The runtime's own logo (Claude Code = the Claude mark), like the To: row; none = the terminal glyph.
                    ModelProviderMark(providerId: item.key, size: 26)
                } else if let kind = item.artifactKind {
                    Image(ArtifactV2Kind.iconAsset(for: kind)).resizable().scaledToFit().frame(width: 22, height: 22)
                } else if item.tab == .skills || item.tab == .plugins, let asset = MentionPickerTab.tileAsset(forName: item.title) {
                    // Same tile pictures as the Artifacts view (DeckIcons).
                    Image(asset).resizable().scaledToFit().frame(width: 22, height: 22)
                } else {
                    Image(systemName: item.symbol).font(.system(size: 15))
                        .foregroundColor(Color.lookSecondary)
                }
            }
            .frame(width: 28, height: 28)
            VStack(alignment: .leading, spacing: 1) {
                Text(item.title).font(.system(size: 14, weight: .semibold)).foregroundColor(Color("TextPrimary")).lineLimit(1)
                if !item.subtitle.isEmpty {
                    Text(item.subtitle).font(.system(size: 12)).foregroundColor(Color.lookSecondary).lineLimit(1)
                }
            }
            Spacer(minLength: 0)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 7)
        .contentShape(Rectangle())
    }
}

/// Animated empty state: a magnifier that sweeps side to side (still under
/// Reduce Motion).
private struct MentionEmptyArt: View {
    let message: String
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var swing = false

    var body: some View {
        VStack(spacing: 10) {
            Image("ph-magnifying-glass").renderingMode(.template).resizable().scaledToFit()
                .frame(width: 34, height: 34)
                .foregroundColor(Color.lookTertiary)
                .rotationEffect(.degrees(swing ? 14 : -14), anchor: .bottomTrailing)
                .offset(x: swing ? 5 : -5)
            Text(message).font(.system(size: 13)).foregroundColor(Color.lookSecondary)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .accessibilityElement(children: .combine)
        .onAppear {
            guard !reduceMotion else { return }
            withAnimation(.easeInOut(duration: 1.1).repeatForever(autoreverses: true)) { swing = true }
        }
    }
}

/// The card above the composer while an "@" is typed. It grows up from the
/// composer and stops at 280pt (the list scrolls past that).
struct AtMentionPicker: View {
    let query: String
    let onPick: (MentionPickerItem) -> Void
    /// Set in plain chat (web `botGate`): bots other than the main bot are
    /// dimmed, a tap opens them in Bot mode, and a notice says why.
    var onOpenInBotMode: ((String?) -> Void)? = nil
    /// Opens the connect flow for an app that isn't connected (nil = no button).
    var onConnect: ((MentionPickerItem) -> Void)? = nil

    @ObservedObject private var source = MentionPickerSource.shared
    @ObservedObject private var skills = ServerSkillsStore.shared
    @ObservedObject private var artifacts = ArtifactLibraryStore.shared
    @ObservedObject private var bots = BotModeStore.shared
    @ObservedObject private var runtimes = RuntimeRegistryStore.shared
    @State private var tab: MentionPickerTab

    init(query: String, onPick: @escaping (MentionPickerItem) -> Void, onOpenInBotMode: ((String?) -> Void)? = nil, onConnect: ((MentionPickerItem) -> Void)? = nil, initialTab: MentionPickerTab = .all) {
        self.onConnect = onConnect
        self.query = query
        self.onPick = onPick
        self.onOpenInBotMode = onOpenInBotMode
        _tab = State(initialValue: initialTab)
    }

    private var tabs: [MentionPickerTab] { MentionPickerTab.allCases }
    /// Fixed list height: the card does not jump while the query filters.
    private static let listHeight: CGFloat = 220

    private var mainBotId: String? { bots.bots.first(where: \.isMainBot)?.id }

    /// A bot row the chat can't take (gate on, not the main bot).
    private func isGated(_ item: MentionPickerItem) -> Bool {
        guard onOpenInBotMode != nil, case .mention(let mention) = item.payload, mention.kind == .bot else { return false }
        return mention.id != mainBotId
    }

    var body: some View {
        let rows = source.filtered(tab, query: query)
        let showsBotNotice = onOpenInBotMode != nil && (tab == .bots || rows.contains(where: isGated))
        VStack(spacing: 0) {
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 6) {
                    ForEach(tabs) { t in
                        Button { tab = t } label: {
                            Text(t.rawValue)
                                .font(.system(size: 12.5, weight: .semibold))
                                .foregroundColor(Color("TextPrimary").opacity(tab == t ? 1 : 0.6))
                                .padding(.horizontal, 10).padding(.vertical, 5)
                                .background(tab == t ? Color("FillNeutral") : Color.clear, in: Capsule())
                        }
                        .buttonStyle(.plain)
                        .accessibilityAddTraits(tab == t ? .isSelected : [])
                    }
                }
                .padding(.horizontal, 10).padding(.vertical, 8)
            }
            Rectangle().fill(Color("BorderSubtle")).frame(height: 1)
            if showsBotNotice, let onOpenInBotMode {
                HStack(spacing: 8) {
                    Text("Chats run as your main bot. Other bots answer in Bot mode.")
                        .font(.system(size: 12))
                        .foregroundColor(Color.lookSecondary)
                        .fixedSize(horizontal: false, vertical: true)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    Button { onOpenInBotMode(nil) } label: {
                        Text("Switch to Bot mode")
                            .font(.system(size: 12, weight: .semibold))
                            .foregroundColor(Color("TextPrimary"))
                            .padding(.horizontal, 10).padding(.vertical, 5)
                            .background(Color("BgPanel"), in: Capsule())
                            .overlay(Capsule().stroke(Color("BorderSubtle")))
                    }
                    .buttonStyle(.plain)
                }
                .padding(.horizontal, 10).padding(.vertical, 7)
                .background(Color("FillNeutral"), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
                .padding(.horizontal, 8).padding(.top, 6)
            }
            if rows.isEmpty {
                MentionEmptyArt(message: query.isEmpty ? "Nothing here yet" : "No match for “\(query)”")
                    .frame(height: Self.listHeight)
            } else {
                ScrollView {
                    LazyVStack(spacing: 0) {
                        ForEach(rows) { item in
                            let gated = isGated(item)
                            HStack(spacing: 0) {
                                Button {
                                    if gated, case .mention(let mention) = item.payload {
                                        onOpenInBotMode?(mention.id)
                                    } else {
                                        onPick(item)
                                    }
                                } label: { MentionPickerRow(item: item).opacity(gated ? 0.55 : 1) }
                                    .buttonStyle(.plain)
                                    .accessibilityLabel("\(item.title), \(item.tab.rawValue.dropLast())")
                                    .accessibilityValue(item.tab == .connectors ? item.subtitle : "")
                                    .accessibilityHint(gated ? "Opens in Bot mode" : "")
                                // Its own button: the row still mentions the app.
                                if item.needsConnect, let onConnect {
                                    Button { onConnect(item) } label: {
                                        Text("Connect")
                                            .font(.system(size: 13, weight: .semibold))
                                            .foregroundColor(Color("TextPrimary"))
                                            .padding(.horizontal, 12).padding(.vertical, 6)
                                            .background(Color("FillNeutral"), in: Capsule())
                                            .overlay(Capsule().stroke(Color("BorderSubtle")))
                                            .frame(minWidth: 44, minHeight: 44)
                                            .contentShape(Rectangle())
                                    }
                                    .buttonStyle(.plain)
                                    .padding(.trailing, 12)
                                    .accessibilityLabel("Connect \(item.title)")
                                }
                            }
                        }
                    }
                }
                .frame(height: Self.listHeight)
            }
        }
        .background(Color("BgPanel"), in: RoundedRectangle(cornerRadius: 18, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 18, style: .continuous).stroke(Color("BorderSubtle")))
        .shadow(color: .black.opacity(0.06), radius: 8, y: 2)
        .onAppear { source.load() }
    }
}


// MARK: - Sticky "To:" runtime target (contract E)

/// Shown while a "To:" runtime chip is set and files are (or would be) attached. Same words as web and Android.
enum RuntimeTextOnly {
    static let hint = "Runtimes take text only. Clear To: to attach files"
}

struct RuntimeTarget: Equatable, Sendable {
    let id: String
    let name: String
}

/// The runtime the next messages go to. Sticky until cleared; ChatView clears
/// it when a chat opens or closes so it never leaks into another chat.
@MainActor
final class RuntimeTargetStore: ObservableObject {
    static let shared = RuntimeTargetStore()
    @Published private(set) var target: RuntimeTarget?

    func set(_ target: RuntimeTarget) { self.target = target }
    func clear() { if target != nil { target = nil } }
}

/// The "To: Claude Code ✕" chip above the composer text.
struct RuntimeTargetChip: View {
    let name: String
    let onClear: () -> Void

    var body: some View {
        HStack(spacing: 6) {
            Image(systemName: "terminal").font(.system(size: 11, weight: .semibold))
            Text("To: \(name)").font(.system(size: 12, weight: .semibold)).lineLimit(1)
            Button(action: onClear) {
                Image(systemName: "xmark").font(.system(size: 9, weight: .bold))
                    .frame(width: 18, height: 18)
                    .contentShape(Circle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Stop sending to \(name)")
        }
        .foregroundColor(Color("TextPrimary"))
        .padding(.leading, 10)
        .padding(.trailing, 4)
        .padding(.vertical, 4)
        .background(Color("FillNeutral"), in: Capsule())
        .overlay(Capsule().stroke(Color("BorderSubtle")))
        .accessibilityElement(children: .combine)
    }
}

@MainActor
private final class ThreadSubscriptions: ObservableObject {
    struct Choices: Decodable {
        let accounts: [String]
        let tool, current, revision: String?
        let paused, approaching: Bool?
        let resetAt: Double?
    }
    struct Pick: Encodable {
        let name: String
        let revision: String
        let shareRecentText = true
    }
    @Published var view: Choices?
    @Published var saving = false
    @Published var error: String?
    @Published var id: String?
    private var generation = 0
    var alternatives: [String] { view?.accounts.filter { $0 != view?.current } ?? [] }

    func load(_ target: String?) async {
        generation += 1
        let request = generation
        if id != target { error = nil; view = nil; id = target }
        guard let target, target.hasPrefix("ses_") else { return }
        let data: Choices? = try? await APIClient.shared.get(path: "agent-sessions/\(target)/subscriptions")
        if request == generation && !Task.isCancelled { view = data }
    }

    func choose(_ name: String) {
        guard !saving, let id, let revision = view?.revision, alternatives.contains(name) else { return }
        saving = true
        error = nil
        Task {
            defer { saving = false }
            do {
                try await APIClient.shared.post(path: "agent-sessions/\(id)/subscriptions", body: Pick(name: name, revision: revision))
            } catch {
                if id == self.id { self.error = "Could not switch. Check the login and try again." }
            }
            if id == self.id { await load(id) }
        }
    }
}

private extension ComposerView {
    var showSubscriptions: Bool {
        !isStreaming && subscriptions.id == sessionId && !subscriptions.alternatives.isEmpty
    }

    var subscriptionChip: some View {
        subscriptionMenu(label: subscriptions.view?.current ?? "Account")
    }

    func subscriptionMenu(label: String) -> some View {
        Menu {
            Section("This thread · Shares recent text and project access") {
                ForEach(subscriptions.view?.accounts ?? [], id: \.self) { name in
                    Button { subscriptions.choose(name) } label: {
                        if name == subscriptions.view?.current { Label(name, systemImage: "checkmark") }
                        else { Text(name) }
                    }.disabled(name == subscriptions.view?.current)
                }
            }
        } label: {
            HStack(spacing: 4) {
                Circle().fill(subscriptions.view?.paused == true || subscriptions.view?.approaching == true ? Theme.statusWarning : Color.green).frame(width: 6, height: 6)
                Text(subscriptions.saving ? "Switching…" : label).lineLimit(1).truncationMode(.middle)
                Image(systemName: "chevron.down").font(.system(size: 9))
            }
            .font(.system(size: 12, weight: .medium)).foregroundStyle(Color("TextPrimary"))
            .padding(.horizontal, 8).frame(height: 26).background(Color("FillNeutral"), in: Capsule())
            .frame(maxWidth: 124).fixedSize(horizontal: true, vertical: false).frame(minHeight: 44)
        }.disabled(subscriptions.saving)
    }

    @ViewBuilder var subscriptionNotice: some View {
        if let view = subscriptions.view, view.paused == true || view.approaching == true {
            HStack(spacing: 8) {
                Image(systemName: "hourglass").foregroundStyle(Theme.statusWarning)
                VStack(alignment: .leading) {
                    Text(view.paused == true ? "Usage limit reached" : "Nearing usage limit")
                    if let time = view.resetAt {
                        Text("Resets at \(Date(timeIntervalSince1970: time / 1000), style: .time)").foregroundStyle(.secondary)
                    }
                }.font(.caption)
                Spacer(minLength: 0)
                if view.paused == true, subscriptions.alternatives.count == 1, let name = subscriptions.alternatives.first {
                    Button("Continue with \(name)") { subscriptions.choose(name) }
                        .font(.caption.weight(.medium)).buttonStyle(.borderedProminent)
                        .tint(Color("TextPrimary")).foregroundStyle(Color(uiColor: .systemBackground))
                        .disabled(subscriptions.saving)
                } else { subscriptionMenu(label: "Switch account") }
            }
            .padding(.horizontal, 10).padding(.vertical, 5)
            .background(Color("FillNeutral"), in: RoundedRectangle(cornerRadius: 12))
        }
    }
}

/// Present over the current conversation so its draft and scroll position survive.
private struct ChatCodeCover: View {
    let resumeId: String?
    let link: (String, String) -> Void
    @Environment(\.dismiss) private var dismiss
    @StateObject private var codeMode = AppModeStore(embeddedMode: .code)
    @State private var sessionId: String?

    var body: some View {
        VStack(spacing: 0) {
            Button { dismiss() } label: {
                Label("Chat", systemImage: "chevron.left").frame(minHeight: 44)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal)
            CodeModeView(isSidebarOpen: Binding(get: { false }, set: { if $0 { dismiss() } }),
                         selectedSessionId: $sessionId, onChatLink: link)
                .environmentObject(codeMode)
                .onAppear { sessionId = resumeId }
        }
    }
}

struct DraftAudioRecovery: View {
    @ObservedObject var dictation: DictationController
    let inputText: String
    let dictationBase: String
    let dictationOriginal: String

    var body: some View {
        if dictation.canRetry {
            HStack {
                Button("Retry locally") { dictation.retry() }
                    .disabled(inputText != dictationBase + dictation.transcript &&
                              !(dictation.transcript.isEmpty && inputText == dictationOriginal))
                Button("Discard audio") { dictation.discardRetry() }
            }
            .task {
                try? await Task.sleep(for: .seconds(300))
                if !Task.isCancelled { dictation.discardRetry() }
            }
        }
    }
}
