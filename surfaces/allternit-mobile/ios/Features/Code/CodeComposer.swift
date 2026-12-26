import SwiftUI
import UIKit

// MARK: - Launch composer

/// The Code prompt on the phone (ChatComposer's Code terminal line): one line
/// between two dashed rules, open at the ends — `+`, the coral `❯` on the
/// text's first line, voice and the coral run key. At rest that is all: the
/// top rule carries the context meter (left) and this computer + the model
/// (right). Folder · branch · worktree and the last run's usage show under the
/// prompt only while it has focus. Permission mode lives in the + sheet and the
/// Code/Terminal switch in the header. The context bar can sit above the frame
/// (`CodeContextBarPosition`). Sending starts a code thread.
struct CodeLaunchComposer: View {
    @Binding var text: String
    let folder: CodeFolderInfo?
    /// The thread's terminal view: drawn on the dark terminal surface, and
    /// the status row's last item switches back to the chat view.
    var terminal: Bool = false
    /// A turn is running: the run key becomes a stop key.
    var isRunning: Bool = false
    var onStop: (() -> Void)? = nil
    let onSend: (String) -> Void
    let onOpenTerminal: () -> Void
    /// nil hides `+` (the terminal view takes text only).
    var onAttach: (() -> Void)? = nil
    /// The thread's backend session, for the context meter (nil on the
    /// launchpad: the meter then shows the plan window).
    var sessionId: String? = nil
    /// The newest run's reported usage, for the usage line and cache state.
    var lastRunUsage: CodeRunUsage? = nil
    /// Moves when a turn lands, so the context meter follows the thread.
    var contextRefresh: Int = 0

    @StateObject private var contextState = CodeContextState()
    @AppStorage(CodeContextBarPosition.storageKey) private var contextBarRaw = CodeContextBarPosition.bottom.rawValue
    @Environment(\.horizontalSizeClass) private var sizeClass
    @StateObject private var dictation = DictationController()
    @State private var dictationOriginal = ""
    @State private var dictationBase = ""
    @State private var showsPairing = false
    @FocusState private var isFocused: Bool
    /// Code mode's `/` menu: Gizzi Code's own commands (R50).
    @ObservedObject private var gizziCommands = GizziCommandMenuState.shared
    @State private var isRunningCommand = false

    private var trimmed: String { text.trimmingCharacters(in: .whitespacesAndNewlines) }

    /// phone.css: prompt 15px and text 16px, both on a 22px line.
    private static let line: CGFloat = 22
    private static let textFont = UIFont.monospacedSystemFont(ofSize: 16, weight: .regular)

    var body: some View {
        VStack(spacing: 0) {
            DraftAudioRecovery(dictation: dictation, inputText: text, dictationBase: dictationBase, dictationOriginal: dictationOriginal)
            ComposerOrbRow(hasActiveSession: sessionId != nil)
                .padding(.bottom, 6)
            if contextBarRaw == CodeContextBarPosition.above.rawValue {
                CodeContextBar(state: contextState, terminal: terminal)
            }
            let slashMatches = SlashMenuItem.matching(gizziCommands.items, query: text)
            if !slashMatches.isEmpty {
                SlashCommandMenu(title: "Gizzi Code", items: slashMatches, terminal: terminal) { command in
                    text = command + " "
                    isFocused = true
                }
            }
            CodePromptEdge(strong: isFocused, terminal: terminal, isRunning: isRunning, usage: lastRunUsage,
                           context: contextState,
                           showsMeter: contextBarRaw != CodeContextBarPosition.above.rawValue,
                           sessionId: sessionId,
                           onPair: { showsPairing = true })
                .zIndex(1)
            HStack(alignment: .bottom, spacing: 4) {
                if let onAttach {
                    Button(action: onAttach) {
                        Image(systemName: "plus")
                            .font(.system(size: 18, weight: .semibold))
                            .foregroundColor(ink.secondary)
                            .frame(width: 40, height: 40)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .padding(.vertical, 6)
                    .accessibilityLabel("Attach")
                }

                HStack(alignment: .top, spacing: 8) {
                    Text("❯")
                        .font(.system(size: 15, weight: .bold, design: .monospaced))
                        .foregroundColor(GizziCodeWordmark.coral)
                        .frame(height: Self.line)
                        .accessibilityHidden(true)
                    TextField("Describe a task...", text: $text, prompt: Text("Describe a task...").foregroundColor(ink.tertiary), axis: .vertical)
                        .font(Font(Self.textFont))
                        .foregroundColor(ink.primary)
                        .tint(GizziCodeWordmark.coral)
                        .lineSpacing(Self.line - Self.textFont.lineHeight)
                        .padding(.vertical, (Self.line - Self.textFont.lineHeight) / 2)
                        .lineLimit(1...6)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                        .submitLabel(.send)
                        .focused($isFocused)
                        .onSubmit(send)
                }
                .padding(.top, 9)
                .padding(.bottom, 9)
                .padding(.leading, onAttach == nil ? 8 : 12)
                .padding(.trailing, 4)
                .frame(maxWidth: .infinity, alignment: .leading)

                HStack(spacing: 4) {
                    // The Code home's + opens a thread, not the + sheet, so the icon stays there.
                    GuidanceTag(always: sessionId == nil, short: true, tint: ink.secondary)
                    Button(action: toggleDictation) {
                        Image(systemName: dictation.isRecording ? "waveform.circle.fill" : "waveform")
                            .font(.system(size: 15, weight: .bold))
                            .foregroundColor(ink.secondary)
                            .frame(width: 40, height: 40)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel(dictation.isRecording ? "Stop voice input" : "Start voice mode")
                    // Play shows before typing starts and while a turn runs, never over a draft.
                    // Play lives in the + sheet now; the button stays mounted, hidden.
                    WaitingGamesPlayButton(busy: isRunning, anytime: true, hidden: !trimmed.isEmpty)
                        .opacity(0)
                        .frame(width: 0, height: 0)
                        .allowsHitTesting(false)
                        .accessibilityHidden(true)
                    if isRunning, trimmed.isEmpty, let onStop {
                        Button(action: onStop) {
                            Image(systemName: "stop.fill")
                                .font(.system(size: 12, weight: .bold))
                                .foregroundColor(.white)
                                .frame(width: 40, height: 40)
                                .background(GizziCodeWordmark.coral, in: RoundedRectangle(cornerRadius: 6, style: .continuous))
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel("Stop")
                    } else if !trimmed.isEmpty {
                        // A terminal runs on Enter: the run key is the Return key (web title "Run (Enter)").
                        Button(action: send) {
                            Image(systemName: "return")
                                .font(.system(size: 15, weight: .bold))
                                .foregroundColor(.white)
                                .frame(width: 40, height: 40)
                                .background(GizziCodeWordmark.coral, in: RoundedRectangle(cornerRadius: 6, style: .continuous))
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel("Send")
                        .accessibilityHint("Run (Enter)")
                    }
                }
                .padding(.vertical, 6)
            }
            .padding(.top, 14)
            .padding(.horizontal, 6)
            .overlay(alignment: .bottom) {
                DashedHairline(strong: isFocused, terminal: terminal)
            }
            if isFocused {
                CodeDeckRow(folder: folder, terminal: terminal)
                if let line = lastRunUsage?.line(narrow: sizeClass != .regular) {
                    Text(line)
                        .font(.system(size: 11, design: .monospaced))
                        .foregroundColor(ink.tertiary)
                        .lineLimit(1)
                        .truncationMode(.tail)
                        .frame(maxWidth: .infinity, alignment: .trailing)
                        .padding(.horizontal, 8)
                        .padding(.bottom, 10)
                }
            }
        }
        // The same gutter as the status row under the rules.
        .padding(.horizontal, 10)
        .task(id: "\(sessionId ?? "")-\(contextRefresh)") {
            await contextState.load(sessionId: sessionId)
        }
        .sheet(isPresented: $showsPairing) { RuntimePairingView() }
        .onChange(of: text) { _, value in
            if value.hasPrefix("/") { gizziCommands.loadIfNeeded() }
        }
        .alert("Couldn't run the command", isPresented: Binding(get: { gizziCommands.runError != nil },
                                                               set: { if !$0 { gizziCommands.runError = nil } })) {
            Button("OK", role: .cancel) {}
        } message: {
            Text(gizziCommands.runError ?? "")
        }
        .sheet(isPresented: $contextState.showsUsage) {
            NavigationStack {
                List {
                    if let context = contextState.breakdown { CodeContextRows(breakdown: context) }
                    UsageHybridSheetContent()
                        .listRowInsets(EdgeInsets(top: 4, leading: 16, bottom: 4, trailing: 16))
                        .listRowBackground(Color.clear)
                }
                .navigationTitle(contextState.breakdown == nil ? "Usage" : "Context and usage")
                .navigationBarTitleDisplayMode(.inline)
            }
            .presentationDetents([.medium, .large])
            .presentationDragIndicator(.visible)
        }
        .onDisappear { dictation.stop() }
        .onChange(of: dictation.transcript) { _, transcript in
            guard dictation.isRecording || !transcript.isEmpty else { return }
            text = dictationBase + transcript
        }
    }

    private var ink: CodeInk { CodeInk(terminal: terminal) }

    private func send() {
        let value = trimmed
        guard !value.isEmpty, !isRunning, !isRunningCommand else { return }
        dictation.stop()
        // "/init", "/review src/" …: a listed Gizzi Code command runs through
        // the runtime's command route in this session's Gizzi session; a
        // session with none (or any other text) sends as a normal message.
        if let slash = gizziCommands.parse(value), let sessionId {
            text = ""
            isRunningCommand = true
            let model = ModelStore.shared.selectedModelId.flatMap { $0.contains("/") ? $0 : nil }
            Task { @MainActor in
                defer { isRunningCommand = false }
                do {
                    let ran = try await gizziCommands.source.run(appSessionId: sessionId, command: slash.command,
                                                                 arguments: slash.arguments, model: model)
                    if ran { Haptics.light() } else { onSend(value) }
                } catch {
                    text = value
                    gizziCommands.runError = FriendlyErrorMessage.from(error.localizedDescription)
                }
            }
            return
        }
        text = ""
        onSend(value)
    }

    private func toggleDictation() {
        if dictation.isRecording {
            dictation.stop()
        } else {
            dictationOriginal = text
            dictationBase = text.isEmpty || text.hasSuffix(" ") ? text : text + " "
            Task { await dictation.start(keepForRetry: true) }
        }
    }
}

/// The dashed top/bottom edge of the terminal prompt.
struct DashedHairline: View {
    /// The rules step up while the prompt has focus.
    var strong: Bool = false
    var terminal: Bool = false

    var body: some View {
        GeometryReader { geo in
            Path { path in
                path.move(to: CGPoint(x: 0, y: 0.5))
                path.addLine(to: CGPoint(x: geo.size.width, y: 0.5))
            }
            .stroke(strong ? CodeInk(terminal: terminal).borderStrong : CodeInk(terminal: terminal).border, style: StrokeStyle(lineWidth: 1, dash: [3, 3]))
        }
        .frame(height: 1)
        .accessibilityHidden(true)
    }
}

// MARK: - Prompt rules

/// The prompt's top rule, drawn in segments so a background shows through: the
/// prompt cache's state on the left, the model and the run dot on the right.
private struct CodePromptEdge: View {
    var strong: Bool
    var terminal: Bool
    var isRunning: Bool
    var usage: CodeRunUsage?
    @ObservedObject var context: CodeContextState
    /// False while the context bar sits above the prompt.
    var showsMeter: Bool = true
    /// The thread's session: its runtime picks the chip's name and logo.
    var sessionId: String? = nil
    var onPair: () -> Void = {}

    @StateObject private var modelStore = ModelStore.shared
    @StateObject private var environmentStore = EnvironmentStore.shared
    @ObservedObject private var relay = RuntimeRelayStore.shared
    @ObservedObject private var registry = RuntimeRegistryStore.shared
    @ObservedObject private var sessionsStore = ShellSessionsStore.shared
    @ObservedObject private var terminalModel = TerminalModelStore.shared
    @Environment(\.scenePhase) private var scenePhase
    @State private var showsRuntimeBrain = false
    @State private var showsComputer = false

    /// Cloud shows the runtime it runs on; local is "This computer". Long
    /// names are shortened ("Mac", "Cloud", "Mac 2") so the brain never clips.
    private var computerName: String {
        if environmentStore.environment == .cloud {
            guard let device = relay.activeDevice else { return "Cloud" }
            return CodeComputerName.short(device, among: CodeComputers.list(relay.devices))
        }
        return "This computer"
    }

    /// The session's runtime (FIX-1201 85): its registry entry, else Gizzi
    /// (a terminal session, or one with no recorded runtime).
    private var sessionRuntime: (id: String, name: String) {
        let harness = sessionsStore.session(id: sessionId)?.sourceHarness
        if let harness, harness != "gizzi-tui" {
            let entry = registry.runtimes.first { $0.legacy?.harness == harness } ?? registry.runtime(harness)
            if let entry { return (entry.id, entry.name) }
            return (harness, harness)
        }
        return ("gizzi", "gizzi")
    }

    /// This computer, on the top rule's right beside the model; opens the
    /// environment sheet. It gives up room first (priority below the chip).
    private var computerButton: some View {
        Button { showsComputer = true } label: {
            HStack(spacing: 3) {
                Image(systemName: environmentStore.environment == .cloud ? "cloud" : "desktopcomputer")
                    .font(.system(size: 12))
                Text(computerName)
                    .font(.system(size: 11, design: .monospaced))
                    .lineLimit(1)
                    .truncationMode(.tail)
                    .frame(maxWidth: 64, alignment: .leading)
            }
            .foregroundColor(ink.secondary)
            .frame(minHeight: 36)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .layoutPriority(-1)
        .accessibilityLabel("Computer: \(computerName)")
    }

    /// Amber when Code is set to a cloud computer that is not paired.
    private var chipState: RuntimeBrainChipState {
        if isRunning { return .running }
        if environmentStore.environment == .cloud && relay.activeDevice == nil { return .needsStep }
        return .ready
    }

    private var ink: CodeInk { CodeInk(terminal: terminal) }

    /// ChatComposer `modelPillLabel`: "Allternit Cloud · Kimi K3".
    private var modelLabel: String {
        if terminalModel.isTerminal, terminalModel.sessionID == sessionId {
            if terminalModel.switching { return "Switching…" }
            if let current = terminalModel.current { return current.label }
        }
        // A session on a harness (Claude Code, Codex...) shows the pick only if that runtime can run it.
        let harness = sessionRuntime.id
        if harness != "gizzi", RuntimeChatBrain.modelId(runtimeId: harness, pick: modelStore.selectedModelId, in: registry.runtimes) == nil {
            return "Runtime default"
        }
        let name = ComposerModelLabel.label(modelStore)
        guard let provider = modelStore.selectedModel?.provider, !provider.isEmpty else { return name }
        let providerName = CodeProviderName.name(provider)
        return name.lowercased().hasPrefix(providerName.lowercased()) ? name : "\(providerName) · \(name)"
    }

    var body: some View {
        HStack(spacing: 6) {
            DashedHairline(strong: strong, terminal: terminal).frame(width: 10)
            if showsMeter {
                CodeContextMeter(context: context, terminal: terminal)
            }
            if usage?.hasCacheEstimate == true {
                TimelineView(.periodic(from: .now, by: 30)) { timeline in
                    if let state = usage?.cacheState(now: timeline.date) {
                        Text("cache \(state)")
                            .font(.system(size: 11, design: .monospaced))
                            .foregroundColor(ink.tertiary)
                            .fixedSize()
                    }
                }
            }
            DashedHairline(strong: strong, terminal: terminal).frame(minWidth: 8)
            computerButton
            RuntimeBrainChip(
                runtimeId: sessionRuntime.id,
                runtimeName: sessionRuntime.name,
                brainName: modelLabel,
                state: chipState,
                warning: chipState == .needsStep ? "Pair a computer" : nil,
                action: { showsRuntimeBrain = true }
            )
            .layoutPriority(1)
            DashedHairline(strong: strong, terminal: terminal).frame(width: 10)
        }
        .frame(height: 36)
        .padding(.bottom, -18)
        .task { modelStore.fetchModelsIfNeeded() }
        .task(id: sessionId) { await terminalModel.load(sessionID: sessionId) }
        .onChange(of: scenePhase) { _, phase in
            if phase == .active { Task { await terminalModel.load(sessionID: sessionId) } }
        }
        .sheet(isPresented: $showsRuntimeBrain) {
            // The same Runtime and Brain sheet the main composer chip opens.
            RuntimeSheetView(botName: nil, onSetUp: { showsRuntimeBrain = false; onPair() }, terminalSessionId: sessionId)
                .presentationDetents([.medium, .large])
                .presentationDragIndicator(.hidden)
                .presentationBackground(Color("BgPrimary"))
        }
        .sheet(isPresented: $showsComputer) {
            CodeEnvironmentSheet(onPair: onPair)
                .presentationDetents([.medium, .large])
                .presentationDragIndicator(.visible)
        }
    }
}

// MARK: - Run usage

/// `usage` on the chat stream's finish frame (ChatFinishUsage). Absent is not
/// zero: a provider that reports nothing shows nothing.
struct CodeRunUsage: Decodable, Equatable, Sendable {
    var inputTokens: Double?
    var outputTokens: Double?
    var cacheReadTokens: Double?
    var cacheWriteTokens: Double?
    var cacheTtlSeconds: Double?
    /// Estimated expiry in epoch milliseconds.
    var cacheExpiresAt: Double?
    var cost: Double?
    var estimated: Bool?

    /// `52.8k in · 152 out · 88% cached · $0.03`; nil when nothing was
    /// reported (code-composer-status.tsx `codeRunUsageLine`).
    func line(narrow: Bool) -> String? {
        let approx = estimated == true ? "~" : ""
        let input = inputTokens ?? 0
        let output = outputTokens ?? 0
        let total = input + (cacheReadTokens ?? 0) + (cacheWriteTokens ?? 0)
        var parts: [String] = []
        if input + output > 0 {
            parts.append("\(approx)\(Self.compact(input)) in")
            if !narrow { parts.append("\(approx)\(Self.compact(output)) out") }
        }
        if let read = cacheReadTokens, total > 0 {
            parts.append("\(Int((read / total * 100).rounded()))% cached")
        }
        if let cost, cost > 0 {
            parts.append(cost < 0.01 ? String(format: "$%.4f", cost) : String(format: "$%.2f", cost))
        }
        return parts.isEmpty ? nil : parts.joined(separator: " · ")
    }

    var hasCacheEstimate: Bool { (cacheTtlSeconds ?? 0) > 0 && cacheExpiresAt != nil }

    /// `warm`, `expiring` or `cold` (cache-countdown.ts); nil with no estimate.
    func cacheState(now: Date) -> String? {
        guard let ttl = cacheTtlSeconds, ttl > 0, let expiresAt = cacheExpiresAt else { return nil }
        let left = max(0, min(ttl, expiresAt / 1000 - now.timeIntervalSince1970))
        if left == 0 { return "cold" }
        return left / ttl < 0.2 ? "expiring" : "warm"
    }

    /// RunTelemetry.tsx `compact`.
    private static func compact(_ n: Double) -> String {
        if n >= 1_000_000 { return String(format: n >= 10_000_000 ? "%.0fM" : "%.1fM", n / 1_000_000) }
        if n >= 1_000 { return String(format: n >= 10_000 ? "%.0fk" : "%.1fk", n / 1_000) }
        return String(Int(n))
    }
}

// MARK: - Context

/// Where the context bar sits; the usage sheet sets it.
enum CodeContextBarPosition: String {
    case bottom, above
    static let storageKey = "allternit-code-composer-context-bar"
}

/// The session's context window (gizzi `/session/:id/context`), shared by the
/// meter and the bar, and whether the usage sheet is open.
@MainActor
final class CodeContextState: ObservableObject {
    @Published var breakdown: SessionContextBreakdown? = nil
    @Published var showsUsage = false
    private var loadedSessionId: String? = nil

    /// A failed read keeps the last figure for the same session.
    func load(sessionId: String?) async {
        guard let sessionId, !sessionId.hasPrefix("temp-") else {
            breakdown = nil
            loadedSessionId = nil
            return
        }
        if loadedSessionId != sessionId { breakdown = nil }
        if let next = try? await AgentChatClient().sessionContext(sessionId: sessionId) {
            breakdown = next
            loadedSessionId = sessionId
        }
    }
}

/// ComposerContextBar: a thin bar on its own line above the prompt. With no
/// session yet it shows the plan window, like the meter. A tap opens the usage
/// sheet, which also moves it back.
private struct CodeContextBar: View {
    @ObservedObject var state: CodeContextState
    var terminal: Bool
    @ObservedObject private var usage = UsageStore.shared

    private var ink: CodeInk { CodeInk(terminal: terminal) }
    private var fraction: Double { min(max(state.breakdown?.utilization ?? (usage.percentUsed ?? 0) / 100, 0), 1) }
    private var tint: Color {
        switch state.breakdown?.level {
        case .approaching: return Theme.statusWarning
        case .reached: return Theme.statusError
        default: return GizziCodeWordmark.coral
        }
    }

    var body: some View {
        Button(action: { state.showsUsage = true }) {
            HStack(spacing: 8) {
                GeometryReader { geo in
                    ZStack(alignment: .leading) {
                        Capsule().fill(ink.border)
                        Capsule().fill(tint).frame(width: geo.size.width * fraction)
                    }
                }
                .frame(height: 2)
                if let breakdown = state.breakdown {
                    Text("\(breakdown.basis == "estimated" ? "~" : "")\(Int((breakdown.utilization * 100).rounded()))%")
                        .font(.system(size: 11, design: .monospaced))
                        .foregroundColor(ink.tertiary)
                }
            }
            .frame(minHeight: 32)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(state.breakdown.map { "Context: \(Int(($0.utilization * 100).rounded()))% used (\(SessionContextBreakdown.format($0.usedTokens)) of \(SessionContextBreakdown.format($0.contextWindow))). Open details." } ?? "Context and usage. Open details.")
    }
}

// MARK: - Ink

/// The Code prompt's colours: the app's tokens, or the terminal palette on
/// the thread's terminal view (dark whatever the appearance).
struct CodeInk {
    let terminal: Bool

    var primary: Color { terminal ? TerminalPalette.foreground : Color("TextPrimary") }
    var secondary: Color { terminal ? TerminalPalette.secondary : Color("TextSecondary") }
    var tertiary: Color { terminal ? TerminalPalette.secondary.opacity(0.7) : Color("TextTertiary") }
    var accent: Color { terminal ? GizziCodeWordmark.coral : Color("AccentPrimary") }
    var fill: Color { terminal ? TerminalPalette.key : Color("FillNeutral") }
    var border: Color { terminal ? TerminalPalette.keyBorder : Color("BorderSubtle") }
    var borderStrong: Color { terminal ? TerminalPalette.pressedBorder : Color("BorderStrong") }
}

// MARK: - Deck row

/// The Code prompt's details, under the prompt only while it has focus:
/// working folder, branch, worktree isolation. Icons only; each keeps its
/// words as its accessibility label. The computer and the context meter sit
/// on the top rule, the permission mode in the + sheet, the Code/Terminal
/// switch in the header.
struct CodeDeckRow: View {
    let folder: CodeFolderInfo?
    var terminal: Bool = false

    @AppStorage(CodeWorktree.storageKey) private var worktree = false
    @State private var showsFolder = false

    private var ink: CodeInk { CodeInk(terminal: terminal) }

    /// The worktree pill only shows on the default branch (isDefaultCodeBranch).
    private var worktreeVisible: Bool {
        guard let branch = folder?.branch?.lowercased() else { return false }
        return branch == "main" || branch == "master"
    }

    var body: some View {
        HStack(spacing: 2) {
            icon("folder", label: "Working folder: \(folder?.name ?? "Select folder")") { showsFolder = true }
            if let branch = folder?.branch, !branch.isEmpty {
                Image(systemName: "arrow.triangle.branch")
                    .font(.system(size: 15))
                    .foregroundColor(ink.primary)
                    .frame(width: 36, height: 40)
                    .accessibilityElement()
                    .accessibilityLabel("Branch \(branch)")
            }
            if worktreeVisible {
                icon(worktree ? "square.split.diagonal.2x2.fill" : "square.split.diagonal.2x2",
                     label: "Worktree isolation", tint: worktree ? ink.accent : ink.primary) { worktree.toggle() }
                    .accessibilityValue(worktree ? "On" : "Off")
            }
            Spacer(minLength: 4)
        }
        .padding(.top, 4)
        .padding(.bottom, 4)
        .padding(.horizontal, 6)
        .frame(maxWidth: .infinity)
        .sheet(isPresented: $showsFolder) {
            CodeFolderSheet(folder: folder)
                .presentationDetents([.height(220), .medium])
                .presentationDragIndicator(.visible)
        }
    }

    private func icon(_ systemName: String, label: String, tint: Color? = nil, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: systemName)
                .font(.system(size: 15))
                .foregroundColor(tint ?? ink.primary)
                .frame(width: 36, height: 40)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
    }
}

/// ComposerUsageMeter: the session's context fill as HUD blocks and a
/// percent; with no session yet, the plan window's blocks; before either
/// has a figure, empty blocks (a tap still opens the usage sheet). Sits on
/// the prompt's top rule, left.
struct CodeContextMeter: View {
    @ObservedObject var context: CodeContextState
    var terminal: Bool = false
    @ObservedObject private var usage = UsageStore.shared

    private var ink: CodeInk { CodeInk(terminal: terminal) }

    var body: some View {
        Group {
            if let breakdown = context.breakdown {
                Button(action: { context.showsUsage = true }) {
                    HStack(spacing: 4) {
                        CodeUsageBlocks(fraction: breakdown.utilization, tone: tone(breakdown.level), terminal: terminal)
                        Text("\(breakdown.basis == "estimated" ? "~" : "")\(Int((breakdown.utilization * 100).rounded()))%")
                            .font(.system(size: 11, weight: .semibold, design: .monospaced))
                            .foregroundColor(breakdown.level == .ok ? ink.secondary : tone(breakdown.level))
                    }
                    .frame(minHeight: 36)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Context: \(Int((breakdown.utilization * 100).rounded()))% used (\(SessionContextBreakdown.format(breakdown.usedTokens)) of \(SessionContextBreakdown.format(breakdown.contextWindow))). Open details.")
            } else {
                Button(action: { context.showsUsage = true }) {
                    CodeUsageBlocks(fraction: (usage.percentUsed ?? 0) / 100, terminal: terminal)
                        .frame(minHeight: 36)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(usage.percentText.map { "Usage: \($0) used. Open details." } ?? "Usage. Open details.")
            }
        }
        .task { usage.fetchUsageIfNeeded() }
    }

    private func tone(_ level: SessionContextBreakdown.Level) -> Color {
        switch level {
        case .ok: return ink.secondary
        case .approaching: return Theme.statusWarning
        case .reached: return Theme.statusError
        }
    }
}

/// The composer usage meter's five HUD blocks (ComposerUsageMeter
/// `HudBlocks count=5`): filled by the plan window used, amber from 80%,
/// red at the limit.
struct CodeUsageBlocks: View {
    let fraction: Double
    /// The context meter passes its own level colour.
    var tone: Color? = nil
    /// Drawn on the terminal surface (dark empty blocks).
    var terminal: Bool = false

    private var fill: Color {
        if let tone { return tone }
        if fraction >= 1 { return Theme.statusError }
        if fraction >= 0.8 { return Theme.statusWarning }
        return terminal ? TerminalPalette.secondary : Color("TextSecondary")
    }

    var body: some View {
        let filled = Int((min(max(fraction, 0), 1) * 5).rounded(.up))
        HStack(spacing: 2) {
            ForEach(0..<5, id: \.self) { index in
                RoundedRectangle(cornerRadius: 1)
                    .fill(index < filled ? fill : (terminal ? TerminalPalette.keyBorder : Color("BorderStrong")))
                    .frame(width: 5, height: 10)
            }
        }
        .accessibilityHidden(true)
    }
}

/// The context panel's section (ContextUsagePanel): the window's fill, then
/// what fills it, row by row, and who measured it.
struct CodeContextRows: View {
    let breakdown: SessionContextBreakdown

    var body: some View {
        Section {
            HStack {
                Text("\(SessionContextBreakdown.format(breakdown.usedTokens)) of \(SessionContextBreakdown.format(breakdown.contextWindow))")
                    .font(.system(size: 14, weight: .semibold))
                Spacer()
                Text("\(breakdown.basis == "estimated" ? "~" : "")\(Int((breakdown.utilization * 100).rounded()))%")
                    .font(.system(size: 13, design: .monospaced))
                    .foregroundColor(Color("TextSecondary"))
            }
            ForEach(breakdown.categories.filter { $0.deferred != true }, id: \.id) { row in
                HStack {
                    Text(row.name).font(.system(size: 13))
                    Spacer()
                    Text(SessionContextBreakdown.format(row.tokens))
                        .font(.system(size: 12, design: .monospaced))
                        .foregroundColor(Color("TextSecondary"))
                }
            }
        } header: {
            Text("Context window")
        } footer: {
            Text(measuredBy)
        }
    }

    /// ContextUsage.tsx `measuredLabel`, short form.
    private var measuredBy: String {
        if breakdown.source == "brain" { return "Reported by \(breakdown.brainName ?? "the brain")" }
        return breakdown.basis == "estimated" ? "Estimated" : "Measured by the provider"
    }
}

/// Provider display names (provider-registry.ts `name`).
enum CodeProviderName {
    static func name(_ provider: String) -> String {
        switch provider.lowercased() {
        case "allternit": return "Allternit Cloud"
        case "anthropic": return "Anthropic"
        case "claude": return "Claude"
        case "openai": return "OpenAI"
        case "codex": return "Codex"
        case "google": return "Google Gemini"
        case "gemini": return "Gemini"
        case "kimi": return "Kimi"
        case "xai": return "xAI"
        case "grok": return "Grok"
        case "deepseek": return "DeepSeek"
        case "mistral": return "Mistral"
        case "openrouter": return "OpenRouter"
        case "ollama": return "Ollama"
        case "qwen": return "Qwen"
        default: return provider.prefix(1).uppercased() + provider.dropFirst()
        }
    }
}

/// Worktree isolation for the next code thread (CodeCanvas pendingWorktree):
/// a new thread is stamped `metadata.isolation = "worktree"`.
enum CodeWorktree {
    static let storageKey = "allternit-code-pending-worktree"
}

// MARK: - Deck sheets

/// The environment picker (CodeWorkspaceBar's Environment dropdown, a
/// bottom sheet on the phone): This computer, the cloud runtimes it can run
/// on, and "Pair or configure runtime…".
/// Also opened from the session title menu's "Edit environment".
struct CodeEnvironmentSheet: View {
    let onPair: () -> Void
    @StateObject private var environmentStore = EnvironmentStore.shared
    @ObservedObject private var relay = RuntimeRelayStore.shared
    @ObservedObject private var startStore = SessionStartStore.shared
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 4) {
                section("This computer")
                row(
                    icon: "desktopcomputer",
                    title: "This computer",
                    subtitle: "Runs in the folder you pick, on this computer",
                    selected: environmentStore.environment == .local
                ) {
                    environmentStore.environment = .local
                    dismiss()
                }

                section("Runs on").padding(.top, 12)
                if relay.isLoading && relay.devices.isEmpty {
                    row(icon: "arrow.clockwise", title: "Loading runtimes…", subtitle: nil, selected: false, action: nil)
                } else {
                    // The shared device list's rows (Start anywhere D1): same icon and
                    // "Online now" / "Asleep · last seen …" / "Wakes when you send" words.
                    ForEach(CodeComputers.list(relay.devices)) { device in
                        let shared = StartDeviceRows.row(for: device, presence: startStore.presence[device.id])
                        row(
                            icon: shared.icon,
                            title: device.name.isEmpty ? "Allternit runtime" : device.name,
                            subtitle: device.isPreferred && shared.state == .online ? "\(shared.sub) · Default" : shared.sub,
                            selected: environmentStore.environment == .cloud && relay.activeRuntimeId == device.id
                        ) {
                            relay.select(device.id)
                            environmentStore.environment = .cloud
                            dismiss()
                        }
                        // The shell lives here: only a connected computer has one.
                        if device.isOnline {
                            Button {
                                relay.select(device.id)
                                dismiss()
                                NotificationCenter.default.post(name: .codeOpenShell, object: nil)
                            } label: {
                                Label("Open shell", systemImage: "apple.terminal")
                                    .font(.system(size: 13, weight: .medium))
                                    .foregroundColor(Color("BrandAccent"))
                                    .padding(.leading, 36)
                                    .padding(.bottom, 6)
                                    .frame(minHeight: 36, alignment: .leading)
                            }
                            .buttonStyle(.plain)
                            .accessibilityLabel("Open shell on \(device.name.isEmpty ? "Allternit runtime" : device.name)")
                        }
                    }
                }
                Divider().padding(.vertical, 6)
                row(
                    icon: "plus",
                    title: "Pair or configure runtime…",
                    subtitle: CodeComputers.list(relay.devices).isEmpty ? (relay.lastError ?? "Cloud environments need a cloud computer or a paired runtime") : nil,
                    selected: false
                ) {
                    dismiss()
                    onPair()
                }
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 20)
        }
        .background(Color("BgPanel"))
        .task { await startStore.refresh() }
    }

    private func section(_ title: String) -> some View {
        Text(title.uppercased())
            .font(.system(size: 11, weight: .semibold))
            .tracking(0.6)
            .foregroundColor(Color("BrandAccent"))
            .padding(.horizontal, 8)
            .padding(.bottom, 4)
    }

    private func row(icon: String, title: String, subtitle: String?, selected: Bool, action: (() -> Void)?) -> some View {
        Button(action: { action?() }) {
            HStack(alignment: .top, spacing: 10) {
                Image(systemName: icon)
                    .font(.system(size: 13))
                    .foregroundColor(Color("TextSecondary"))
                    .frame(width: 18)
                    .padding(.top, 2)
                VStack(alignment: .leading, spacing: 2) {
                    Text(title)
                        .font(.system(size: 14, weight: .medium))
                        .foregroundColor(Color("TextPrimary"))
                    if let subtitle {
                        Text(subtitle)
                            .font(.system(size: 12))
                            .foregroundColor(Color("TextSecondary"))
                    }
                }
                Spacer()
                if selected {
                    Image(systemName: "checkmark")
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundColor(Color("TextSecondary"))
                }
            }
            .padding(.horizontal, 8)
            .padding(.vertical, 8)
            .frame(minHeight: 44)
            .background(selected ? Color("FillNeutral") : .clear)
            .clipShape(RoundedRectangle(cornerRadius: 10))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(action == nil)
    }
}

/// The working-folder sheet: the folder the computer's gizzi-code runs in
/// (the web's "Recent" list). Folders are added on the computer itself.
private struct CodeFolderSheet: View {
    let folder: CodeFolderInfo?

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text("RECENT")
                .font(.system(size: 11, weight: .semibold))
                .tracking(0.6)
                .foregroundColor(Color("BrandAccent"))
                .padding(.horizontal, 8)
                .padding(.bottom, 4)
            if let folder {
                HStack(spacing: 10) {
                    Image(systemName: "folder")
                        .font(.system(size: 13))
                        .foregroundColor(Color("TextSecondary"))
                    VStack(alignment: .leading, spacing: 2) {
                        Text(folder.name)
                            .font(.system(size: 14, weight: .medium))
                            .foregroundColor(Color("TextPrimary"))
                        Text(folder.directory)
                            .font(.system(size: 12))
                            .foregroundColor(Color("TextSecondary"))
                            .lineLimit(1)
                            .truncationMode(.middle)
                    }
                    Spacer()
                    Image(systemName: "checkmark")
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundColor(Color("TextSecondary"))
                }
                .padding(.horizontal, 8)
                .frame(minHeight: 44)
                .background(Color("FillNeutral"))
                .clipShape(RoundedRectangle(cornerRadius: 10))
            } else {
                Text("Connect a computer or Allternit Cloud to pick a folder.")
                    .font(.system(size: 13))
                    .foregroundColor(Color("TextSecondary"))
                    .padding(.horizontal, 8)
                    .frame(minHeight: 44)
            }
            Spacer()
        }
        .padding(.horizontal, 14)
        .padding(.top, 24)
        .background(Color("BgPanel"))
    }
}

/// The permission-mode overlay (CodeBottomStatusBar `ModeSelector`): four
/// modes with descriptions, a check on the active one.
private struct CodePermissionSheet: View {
    @Binding var selection: String
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        VStack(alignment: .leading, spacing: 1) {
            ForEach(CodePermissionMode.allCases) { mode in
                let active = mode.rawValue == selection
                Button(action: {
                    selection = mode.rawValue
                    dismiss()
                }) {
                    HStack(alignment: .top, spacing: 10) {
                        Image(systemName: mode.icon)
                            .font(.system(size: 14))
                            .foregroundColor(Color("AccentPrimary"))
                            .frame(width: 30, height: 30)
                            .background(Color("AccentPrimary").opacity(0.1))
                            .clipShape(RoundedRectangle(cornerRadius: 8))
                        VStack(alignment: .leading, spacing: 2) {
                            Text(mode.label)
                                .font(.system(size: 13, weight: active ? .bold : .semibold))
                                .foregroundColor(Color("TextPrimary"))
                            Text(mode.description)
                                .font(.system(size: 11.5))
                                .foregroundColor(Color("TextSecondary"))
                        }
                        Spacer()
                        if active {
                            Image(systemName: "checkmark")
                                .font(.system(size: 13, weight: .bold))
                                .foregroundColor(Color("AccentPrimary"))
                                .padding(.top, 2)
                        }
                    }
                    .padding(10)
                    .background(active ? Color("AccentPrimary").opacity(0.1) : .clear)
                    .clipShape(RoundedRectangle(cornerRadius: 10))
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
            Spacer()
        }
        .padding(.horizontal, 10)
        .padding(.top, 24)
        .background(Color("BgPanel"))
    }
}

/// A short computer name for tight lines: "Mac", "iPhone", "PC", "Cloud",
/// else the first word; a number follows when two computers share the short
/// name ("Mac 2"). The full name stays in the accessibility label and sheets.
enum CodeComputerName {
    static func short(_ device: RelayRuntimeDevice, among devices: [RelayRuntimeDevice]) -> String {
        let base = baseName(device)
        let same = devices.filter { baseName($0) == base }
        guard same.count > 1, let index = same.firstIndex(where: { $0.id == device.id }) else { return base }
        return "\(base) \(index + 1)"
    }

    private static func baseName(_ device: RelayRuntimeDevice) -> String {
        let full = device.displayName
        let label = "\(full) \(device.platform ?? "") \(device.runtimeType)".lowercased()
        if label.contains("cloud") { return "Cloud" }
        if label.contains("iphone") { return "iPhone" }
        if label.contains("ipad") { return "iPad" }
        if label.contains("mac") || label.contains("darwin") { return "Mac" }
        if label.contains("windows") || label.contains("win32") { return "PC" }
        if label.contains("linux") { return "Linux" }
        let first = full.split(separator: " ").first.map(String.init) ?? full
        return String(first.prefix(10))
    }
}

// MARK: - Column

/// The Code composer's column (web `COMPOSER_WIDTH`, R48): the terminal
/// screen and its agent composer sit centred in it, on the same gutter.
enum CodeColumn {
    static let maxWidth: CGFloat = 600
    static let gutter: CGFloat = 10
}

// MARK: - Slash commands (R50)

/// One `/` menu row: what picking it types, and what it does.
struct SlashMenuItem: Identifiable, Equatable, Sendable {
    let command: String
    let label: String
    var id: String { command }

    /// Rows whose command starts with `query` while the text is still one
    /// `/word` (no space yet); nothing otherwise.
    static func matching(_ items: [SlashMenuItem], query: String) -> [SlashMenuItem] {
        guard query.hasPrefix("/"), !query.contains(where: \.isWhitespace) else { return [] }
        let q = query.lowercased()
        return items.filter { $0.command.lowercased().hasPrefix(q) }
    }
}

/// The `/` commands of the coding CLI running in a Code terminal, keyed by
/// the agent name AgentFrameParser reads off the screen
/// (allternit-ai `lib/terminal/agent-slash-commands.ts`). A plain shell or a
/// CLI with no list gets none, so paths like `/usr/bin` type freely.
enum AgentSlashCommands {
    private static func c(_ command: String, _ label: String) -> SlashMenuItem {
        SlashMenuItem(command: "/\(command)", label: label)
    }

    static let claudeCode: [SlashMenuItem] = [
        c("clear", "Clear the conversation"), c("compact", "Compact the conversation"),
        c("context", "Show context usage"), c("model", "Pick the model"),
        c("resume", "Resume a conversation"), c("rewind", "Rewind to an earlier point"),
        c("review", "Review a pull request"), c("init", "Write a CLAUDE.md for this project"),
        c("memory", "Edit memory files"), c("agents", "Manage subagents"),
        c("mcp", "Manage MCP servers"), c("hooks", "Manage hooks"),
        c("permissions", "Allow and deny tools"), c("add-dir", "Add a working folder"),
        c("config", "Open settings"), c("status", "Version, model, account"),
        c("cost", "Token cost of this session"), c("usage", "Plan usage"),
        c("export", "Export the conversation"), c("doctor", "Check the install"),
        c("help", "Help"), c("login", "Sign in"), c("logout", "Sign out"), c("exit", "Quit"),
    ]

    static let codex: [SlashMenuItem] = [
        c("model", "Pick the model and effort"), c("approvals", "What Codex may do without asking"),
        c("new", "Start a new chat"), c("compact", "Summarize the chat"),
        c("review", "Review the current changes"), c("diff", "Show the git diff"),
        c("mention", "Mention a file"), c("init", "Write an AGENTS.md"),
        c("status", "Session settings and usage"), c("mcp", "List MCP tools"),
        c("logout", "Sign out"), c("quit", "Quit"),
    ]

    /// Gizzi Code's TUI commands, the ones people reach for first.
    static let gizziCode: [SlashMenuItem] = [
        c("clear", "Clear the conversation"), c("compact", "Compact the conversation"),
        c("context", "Show context usage"), c("model", "Pick the model"),
        c("effort", "Thinking effort"), c("fast", "Fast mode"), c("plan", "Plan mode"),
        c("resume", "Resume a session"), c("sessions", "Sessions"), c("fork", "Fork this session"),
        c("rename", "Rename this session"), c("rewind", "Rewind to an earlier point"),
        c("review", "Review recent changes"), c("init", "Initialize this project"),
        c("diff", "Show the diff"), c("commit", "Commit"), c("memory", "Memory"),
        c("agents", "Agents"), c("bots", "Bots"), c("mcp", "MCP servers"), c("skills", "Skills"),
        c("hooks", "Hooks"), c("permissions", "Permissions"), c("add-dir", "Add a working folder"),
        c("share", "Share this session"), c("remote", "Remote control"), c("config", "Settings"),
        c("theme", "Theme"), c("status", "Status"), c("cost", "Cost"), c("usage", "Usage"),
        c("export", "Export"), c("doctor", "Check the install"), c("help", "Help"),
        c("login", "Sign in"), c("logout", "Sign out"), c("exit", "Quit"),
    ]

    /// The running CLI's commands; empty for a plain shell or an unknown CLI.
    static func list(for agent: String?) -> [SlashMenuItem] {
        switch agent {
        case "Claude Code": return claudeCode
        case "Codex": return codex
        case "Gizzi": return gizziCode
        default: return []
        }
    }
}

/// Gizzi Code's own `/` commands for Code (non-terminal) mode, behind a
/// small protocol so the composer does not care where they come from.
protocol GizziCommandSource: Sendable {
    /// The runtime's commands (`GET /v1/command/list`, `[{name, description}]`).
    func list() async throws -> [SlashMenuItem]
    /// Runs `/command arguments` in the app session's Gizzi session. Returns
    /// false when this session has no Gizzi session to run it in (the caller
    /// then sends the text as a normal message).
    func run(appSessionId: String, command: String, arguments: String, model: String?) async throws -> Bool
}

/// The paired computer's Gizzi runtime, reached the same way as the
/// permission queue and the session diff (`InstanceConnection`: explicit
/// URL → mesh → the relay). The Gizzi session id comes from the app
/// session's `metadata.gizziSessionId` (allternit-api agent-sessions).
struct GizziRuntimeCommands: GizziCommandSource {
    private struct Row: Decodable { let name: String; let description: String? }
    private struct Body: Encodable { let command: String; let arguments: String; let model: String? }
    private struct SessionList: Decodable {
        struct Item: Decodable {
            struct Meta: Decodable { let gizziSessionId: String? }
            let id: String
            let metadata: Meta?
        }
        let sessions: [Item]
    }

    func list() async throws -> [SlashMenuItem] {
        let client = try await InstanceConnection.gizziClient(for: AppConfig.gizziCodeBaseURL)
        let rows: [Row] = try await client.get(path: "v1/command/list")
        return rows.map { SlashMenuItem(command: "/\($0.name)", label: $0.description ?? "") }
    }

    func run(appSessionId: String, command: String, arguments: String, model: String?) async throws -> Bool {
        let list: SessionList = try await APIClient.shared.get(path: "agent-sessions")
        guard let gizziId = list.sessions.first(where: { $0.id == appSessionId })?.metadata?.gizziSessionId,
              !gizziId.isEmpty else { return false }
        let escaped = gizziId.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? gizziId
        let client = try await InstanceConnection.gizziClient(for: AppConfig.gizziCodeBaseURL)
        try await client.post(path: "v1/session/\(escaped)/command",
                              body: Body(command: command, arguments: arguments, model: model))
        return true
    }
}

/// Code mode's "Gizzi Code" group: read once per launch and kept; a runtime
/// that can't be reached gives none (no group rather than dead commands).
@MainActor
final class GizziCommandMenuState: ObservableObject {
    static let shared = GizziCommandMenuState()
    @Published private(set) var items: [SlashMenuItem] = []
    @Published var runError: String? = nil
    let source: GizziCommandSource
    private var loaded = false

    init(source: GizziCommandSource = GizziRuntimeCommands()) { self.source = source }

    func loadIfNeeded() {
        guard !loaded else { return }
        loaded = true
        Task {
            if let list = try? await source.list() { items = list } else { loaded = false }
        }
    }

    /// `"/name args"` when `name` is a listed command.
    func parse(_ text: String) -> (command: String, arguments: String)? {
        let value = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard value.hasPrefix("/") else { return nil }
        let body = value.dropFirst()
        let name = String(body.prefix { !$0.isWhitespace })
        guard !name.isEmpty, items.contains(where: { $0.command == "/\(name)" }) else { return nil }
        let args = body.dropFirst(name.count).trimmingCharacters(in: .whitespacesAndNewlines)
        return (name, args)
    }
}

/// The `/` list over a Code prompt: a titled group of `/command — what it
/// does` rows; picking one types it.
struct SlashCommandMenu: View {
    let title: String
    let items: [SlashMenuItem]
    var terminal: Bool = false
    let onPick: (String) -> Void

    private static let rowHeight: CGFloat = 44

    var body: some View {
        let ink = CodeInk(terminal: terminal)
        VStack(alignment: .leading, spacing: 0) {
            Text(title)
                .font(.system(size: 11, weight: .semibold))
                .foregroundColor(ink.tertiary)
                .padding(.horizontal, 12)
                .padding(.top, 8)
                .padding(.bottom, 2)
                .accessibilityAddTraits(.isHeader)
            ScrollView {
                LazyVStack(spacing: 0) {
                    ForEach(items) { item in
                        Button { Haptics.selection(); onPick(item.command) } label: {
                            HStack(spacing: 10) {
                                Text(item.command)
                                    .font(.system(size: 14, weight: .semibold, design: .monospaced))
                                    .foregroundColor(ink.primary)
                                    .lineLimit(1)
                                Text(item.label)
                                    .font(.system(size: 13))
                                    .foregroundColor(ink.secondary)
                                    .lineLimit(1)
                                    .truncationMode(.tail)
                                Spacer(minLength: 0)
                            }
                            .padding(.horizontal, 12)
                            .frame(minHeight: Self.rowHeight)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel(item.label.isEmpty ? item.command : "\(item.command), \(item.label)")
                        .accessibilityHint("Types the command")
                    }
                }
            }
            .frame(height: min(CGFloat(items.count) * Self.rowHeight, Self.rowHeight * 5))
        }
        .background(terminal ? TerminalPalette.strip : Color("BgPrimary"),
                    in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).stroke(ink.border, lineWidth: 1))
        .padding(.bottom, 6)
        .accessibilityElement(children: .contain)
        .accessibilityLabel("\(title) commands")
    }
}
