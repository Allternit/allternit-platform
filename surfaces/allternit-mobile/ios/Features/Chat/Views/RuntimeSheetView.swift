import SwiftUI

// -----------------------------------------------------------------------------
// The hybrid Runtime · Brain · Bot sheet (desktop BRIEF "Runtime·Brain·Bot
// selector = HYBRID", m/selH.jsx): one narrow sheet.
//
//   Bot row
//   Runtime   4-column grid of `RuntimeRegistryStore.choices` (real logos, a
//             kind badge Cloud / Plan / CLI), a "Set up" tile, and
//             "All runtimes ›" that steps into the full list. A `cli` choice
//             is never ready on the phone: it says "Needs a computer".
//   Brain     only the picked runtime's models; the picked brain expands its
//             thinking levels (`ThinkingSliderView`, levels from
//             `RuntimeRegistryStore.thinking(for:)`).
//   Footer    one summary line + Done.
//
// `.chat` (the composer chip) reads and writes the same stores the chip uses:
// `ChatRuntimeStore.runtimeId`, `ModelStore.selectedModelId` and
// `selectedEffort`. `.agent(bot)` (Bot Home, a bot chat's chip) reads and
// writes the bot's `config.botBrain` (runtime, modelRef, effort) and saves it
// with `AgentHubStore.updateAgent`, the path the old layered picker used.
// -----------------------------------------------------------------------------

struct RuntimeSheetView: View {
    enum Target {
        case chat
        case agent(AgentRecord)
    }

    var target: Target = .chat
    /// The bot row: its name and a one-line description. Nil name hides the row.
    var botName: String? = "Gizzi"
    var botDetail: String? = nil
    /// Picking another bot from the Bot row's list (agent target).
    var onPickBot: (@MainActor (AgentRecord) -> Void)? = nil
    /// A Connected bot runs on its vendor: Runtime and Brain are replaced by one line.
    var lockedVendor: String? = nil
    /// The "Set up" tile and a not-ready plan or cloud tile.
    var onSetUp: (() -> Void)? = nil
    var onDone: (() -> Void)? = nil
    /// A Code session running Gizzi in a terminal: a brain pick switches the
    /// terminal's model (platform #3470) when the pane allows it.
    var terminalSessionId: String? = nil

    @ObservedObject private var registry = RuntimeRegistryStore.shared
    @ObservedObject private var chatRuntime = ChatRuntimeStore.shared
    @ObservedObject private var modelStore = ModelStore.shared
    @ObservedObject private var connections = ConnectionsStore.shared
    @ObservedObject private var auth = AuthManager.shared
    @ObservedObject private var hubStore = AgentHubStore.shared
    @ObservedObject private var terminal = TerminalModelStore.shared
    @EnvironmentObject private var agentModeStore: AgentModeStore
    @Environment(\.dismiss) private var dismiss

    @State private var showAll = false
    @State private var showBots = false
    /// Agent target: the bot's `config.botBrain`, whole (keys we don't model stay).
    @State private var agentBrain: [String: JSONValue] = [:]
    @State private var agentLoaded = false
    @State private var dirty = false
    @State private var saveError: String?
    @State private var pickedChoiceId: String? = nil

    private static let coral = Color(red: 0.851, green: 0.467, blue: 0.341)

    // MARK: State

    private var choices: [RuntimeChoice] { registry.choices }

    /// The runtime id a choice starts: cloud is Allternit, a plan or CLI
    /// choice names its runtime (plans without one run on Allternit).
    private func runtimeId(of choice: RuntimeChoice) -> String {
        if choice.kind == .cloud { return "allternit" }
        return choice.runtime ?? "allternit"
    }

    private var agent: AgentRecord? { if case .agent(let a) = target { return a } else { return nil } }

    /// The bot's stored brain. Older bots carry the brain only in the
    /// top-level model/provider, so that becomes its modelRef.
    private static func startBrain(_ agent: AgentRecord) -> [String: JSONValue] {
        var initial = agent.config?["botBrain"]?.jObject ?? [:]
        if initial["modelRef"] == nil, !agent.model.isEmpty, !agent.provider.isEmpty {
            initial["modelRef"] = .object(["providerID": .string(agent.provider), "modelID": .string(agent.model)])
        }
        return initial
    }

    private var resolvedBrain: [String: JSONValue] { RuntimeRegistry.resolveRuntime(agentBrain, in: registry.runtimes) }

    /// The runtime the sheet shows as picked.
    private var currentRuntimeId: String {
        agent == nil ? chatRuntime.runtimeId : (resolvedBrain["runtime"]?.jString ?? "allternit")
    }

    /// The picked brain's full catalog id (`provider/model`).
    /// Terminal session whose brain rows can't switch (Claude Code, Codex, or not attached).
    private var terminalMode: Bool { terminalSessionId != nil && terminal.sessionID == terminalSessionId && terminal.isTerminal }
    private var terminalReadOnly: Bool { terminalMode && !terminal.canSwitch }

    private var currentModelId: String? {
        if terminalMode, let ref = terminal.current {
            return brains.first { $0.provider == ref.providerID && ($0.shortName == ref.modelID || $0.id == ref.modelID) }?.id
        }
        guard agent != nil else { return modelStore.selectedModelId }
        guard let ref = agentBrain["modelRef"]?.jObject,
              let p = ref["providerID"]?.jString, let m = ref["modelID"]?.jString, !p.isEmpty, !m.isEmpty else { return nil }
        return brains.first { $0.provider == p && ($0.shortName == m || $0.id == "\(p)/\(m)") }?.id ?? "\(p)/\(m)"
    }

    private var currentEffort: String {
        agent == nil ? modelStore.selectedEffort : (agentBrain["effort"]?.jString ?? modelStore.selectedEffort)
    }

    private func setBrain(_ model: RuntimeModel) {
        if terminalMode {
            guard terminal.canSwitch, !terminal.switching, model.id != currentModelId else { return }
            Task { await terminal.pick(providerID: model.provider, modelID: model.shortName) }
            return
        }
        if agent == nil { modelStore.selectedModelId = model.id; return }
        agentBrain.removeValue(forKey: "autoSwitchedFrom")
        agentBrain["modelRef"] = .object(["providerID": .string(model.provider), "modelID": .string(model.shortName)])
        agentBrain["access"] = .string(RuntimeRegistry.accessOf(providerId: model.provider).rawValue)
        agentBrain = RuntimeRegistry.resolveRuntime(agentBrain, in: registry.runtimes)
        dirty = true
    }

    private func setEffort(_ level: String) {
        if agent == nil { modelStore.selectedEffort = level; return }
        agentBrain["effort"] = .string(level)
        dirty = true
    }

    private func save(then done: (() -> Void)? = nil) {
        guard let agent, dirty else { done?(); return }
        dirty = false
        let final = RuntimeRegistry.resolveRuntime(agentBrain, in: registry.runtimes)
        var config = agent.config ?? [:]
        config["botBrain"] = .object(final)
        if config["agentView"] == nil {
            let runtime = RuntimeRegistry.get(final["runtime"]?.jString ?? "allternit", in: registry.runtimes)
            config["agentView"] = .object(["view": .string("allternit"), "look": .string(runtime?.defaultLook ?? "terminal")])
        }
        let ref = final["modelRef"]?.jObject
        Task {
            do {
                try await hubStore.updateAgent(id: agent.id, model: ref?["modelID"]?.jString,
                                               provider: ref?["providerID"]?.jString, config: config)
                agentModeStore.fetchAgentsIfNeeded(force: true)
                done?()
            } catch {
                dirty = true
                saveError = "Couldn't save. \(FriendlyErrorMessage.from(error.localizedDescription))"
            }
        }
    }

    private var pickedChoice: RuntimeChoice? {
        if let id = pickedChoiceId, let hit = choices.first(where: { $0.id == id }) { return hit }
        let current = currentRuntimeId
        return choices.first { runtimeId(of: $0) == current && registry.readiness(of: $0).isReady }
            ?? choices.first { runtimeId(of: $0) == current }
    }

    private var runtimeEntry: RuntimeEntry? {
        RuntimeRegistry.get(currentRuntimeId, in: registry.runtimes)
    }

    /// Only the picked runtime's models (same `fits` rule as the layered picker).
    private var brains: [RuntimeModel] {
        let entry = runtimeEntry
        let planFilter: String? = pickedChoice?.kind == .plan ? pickedChoice?.plan : nil
        let source = agent == nil ? modelStore.chatModels
            : modelStore.automationModels.filter { !$0.provider.hasPrefix("openrouter") }
        return source.filter { model in
            guard !model.isHidden else { return false }
            if let entry, !RuntimeRegistry.fits(entry, providerId: model.provider) { return false }
            if let planFilter, !(model.provider.contains(planFilter) || model.id.lowercased().contains(planFilter)) { return false }
            return true
        }
    }

    private var pickedBrain: RuntimeModel? {
        guard let id = currentModelId else { return nil }
        return brains.first { $0.id == id }
    }

    /// Levels for the picked brain: the shared table first, then the catalog row's own.
    private func thinking(for model: RuntimeModel) -> ModelThinking? {
        if let t = registry.thinking(for: model.id), !t.levels.isEmpty {
            let levels = t.levels.map { ModelThinking.Level(id: $0, label: t.label($0)) }
            return ModelThinking(vendor: t.vendor ?? "", vendorName: nil, term: t.term ?? "Thinking", note: nil,
                                 toggle: t.toggle, levels: levels, default: t.defaultLevel ?? t.levels[0],
                                 fast: model.effectiveThinking?.fast ?? false)
        }
        return model.effectiveThinking
    }

    // MARK: Body

    var body: some View {
        VStack(spacing: 0) {
            Capsule()
                .fill(Color("BorderStrong"))
                .frame(width: 36, height: 5)
                .padding(.top, 8)
                .padding(.bottom, 6)
            if showBots {
                botsList
            } else if showAll {
                allRuntimes
            } else {
                ScrollView {
                    VStack(alignment: .leading, spacing: 18) {
                        if let botName { botRow(botName) }
                        if let lockedVendor {
                            Text("\(botName ?? "This bot") is run by \(lockedVendor). Allternit shows its work and keeps the record.")
                                .font(.system(size: 14))
                                .foregroundColor(Color("TextPrimary"))
                                .fixedSize(horizontal: false, vertical: true)
                        } else {
                            runtimeSection
                            brainSection
                        }
                        if let saveError {
                            Text(saveError).font(.system(size: 12.5)).foregroundColor(Theme.statusWarning)
                        }
                    }
                    .padding(.horizontal, 16)
                    .padding(.top, 6)
                    .padding(.bottom, 12)
                }
                footer
            }
        }
        .background(Color("BgPrimary"))
        .task(id: terminalSessionId) {
            if let terminalSessionId { await terminal.load(sessionID: terminalSessionId) }
        }
        .onAppear {
            registry.refreshThinking()
            if let agent, !agentLoaded {
                agentLoaded = true
                agentBrain = Self.startBrain(agent)
                modelStore.fetchModelsIfNeeded()
                if hubStore.agents.isEmpty { hubStore.fetchAgentsIfNeeded() }
            }
        }
        // A swipe-down keeps the picks: they save when the sheet goes away.
        .onDisappear { save() }
    }

    /// Agent target: the other bots, to open one's chat.
    private var botsList: some View {
        let bots = hubStore.agents.filter { $0.isBot && $0.id != agent?.id }
        return VStack(spacing: 0) {
            HStack {
                Button { showBots = false } label: {
                    HStack(spacing: 3) {
                        Image(systemName: "chevron.left").font(.system(size: 14, weight: .semibold))
                        Text("Back")
                    }
                    .font(.system(size: 15))
                    .foregroundColor(Color("TextPrimary"))
                }
                .buttonStyle(.plain)
                Spacer()
                Text("Bots").font(.system(size: 15, weight: .semibold)).foregroundColor(Color("TextPrimary"))
                Spacer()
                Color.clear.frame(width: 50, height: 1)
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 8)
            ScrollView {
                if bots.isEmpty {
                    Text("No other bots yet.")
                        .font(.system(size: 13))
                        .foregroundColor(Color("TextSecondary"))
                        .padding(16)
                } else {
                    VStack(spacing: 0) {
                        ForEach(bots) { bot in
                            Button {
                                Haptics.light()
                                save {
                                    dismiss()
                                    onPickBot?(bot)
                                }
                            } label: {
                                HStack(spacing: 10) {
                                    BotAvatarView(bot: bot, size: 28).accessibilityHidden(true)
                                    Text(bot.botDisplayName).font(.system(size: 14, weight: .semibold)).foregroundColor(Color("TextPrimary"))
                                    Spacer()
                                }
                                .padding(.horizontal, 12)
                                .padding(.vertical, 9)
                                .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                            if bot.id != bots.last?.id { Divider().padding(.leading, 50) }
                        }
                    }
                    .background(Color("FillNeutral"), in: RoundedRectangle(cornerRadius: 14, style: .continuous))
                    .padding(.horizontal, 16)
                }
            }
        }
    }

    // MARK: Bot

    private func botRow(_ name: String) -> some View {
        Button { showBots = true } label: {
            HStack(spacing: 10) {
                Text(String(name.prefix(1)).uppercased())
                    .font(.system(size: 14, weight: .bold))
                    .foregroundColor(.white)
                    .frame(width: 32, height: 32)
                    .background(Self.coral, in: Circle())
                VStack(alignment: .leading, spacing: 1) {
                    Text("Bot").font(.system(size: 11)).foregroundColor(Color("TextTertiary"))
                    Text(name).font(.system(size: 15, weight: .semibold)).foregroundColor(Color("TextPrimary"))
                    if let botDetail {
                        Text(botDetail).font(.system(size: 12)).foregroundColor(Color("TextSecondary")).lineLimit(1)
                    }
                }
                Spacer()
                if onPickBot != nil {
                    Image(systemName: "chevron.right").font(.system(size: 12, weight: .semibold)).foregroundColor(Color("TextTertiary"))
                }
            }
            .padding(10)
            .background(Color("FillNeutral"), in: RoundedRectangle(cornerRadius: 14, style: .continuous))
        }
        .buttonStyle(.plain)
        .disabled(onPickBot == nil)
        .accessibilityLabel("Bot: \(name)")
    }

    // MARK: Runtime

    private var runtimeSection: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                sectionTitle("Runtime")
                Spacer()
                Button { showAll = true } label: {
                    HStack(spacing: 3) {
                        Text("All runtimes")
                        Image(systemName: "chevron.right").font(.system(size: 10, weight: .semibold))
                    }
                    .font(.system(size: 12.5))
                    .foregroundColor(Color("TextSecondary"))
                }
                .buttonStyle(.plain)
            }
            let columns = Array(repeating: GridItem(.flexible(), spacing: 8, alignment: .top), count: 4)
            LazyVGrid(columns: columns, spacing: 8) {
                ForEach(choices) { choice in choiceTile(choice) }
                setUpTile
            }
            // N19: "needs a computer" is said once for the CLI group, not inside each tile.
            if choices.contains(where: { $0.kind == .cli && !registry.readiness(of: $0).isReady }) {
                HStack(spacing: 4) {
                    Text("CLI runtimes run on your computer ·")
                        .foregroundColor(Color("TextTertiary"))
                    Button { onSetUp?() } label: {
                        Text("Connect").foregroundColor(Color("TextSecondary")).underline()
                    }
                    .buttonStyle(.plain)
                }
                .font(.system(size: 11.5))
                .lineLimit(1)
                .minimumScaleFactor(0.85)
            }
        }
    }

    private func choiceTile(_ choice: RuntimeChoice) -> some View {
        let readiness = registry.readiness(of: choice)
        let selected = readiness.isReady && pickedChoice?.id == choice.id
        return Button {
            switch readiness {
            case .ready: pick(choice)
            case .needs:
                if choice.kind != .cli { onSetUp?() }
            }
        } label: {
            VStack(spacing: 4) {
                logo(for: choice)
                    .frame(width: 34, height: 34)
                Text(choice.name)
                    .font(.system(size: 11, weight: .semibold))
                    .foregroundColor(Color("TextPrimary"))
                    .lineLimit(1)
                    .minimumScaleFactor(0.8)
                kindBadge(choice.kind)
                // A plan tile that is not connected reads as tappable: one word, and it opens Connect.
                if case .needs = readiness, choice.kind != .cli {
                    Text("Connect")
                        .font(.system(size: 9.5, weight: .medium))
                        .foregroundColor(Color("TextSecondary"))
                        .lineLimit(1)
                }
            }
            .frame(maxWidth: .infinity)
            .padding(.vertical, 8)
            .padding(.horizontal, 2)
            .background(Color("FillNeutral"), in: RoundedRectangle(cornerRadius: 14, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: 14, style: .continuous)
                    .stroke(selected ? Self.coral : Color.clear, lineWidth: 1.5)
            )
            .opacity(readiness.isReady || choice.kind != .cli ? 1 : 0.55)
        }
        .buttonStyle(.plain)
        .accessibilityLabel(accessibilityLabel(choice, readiness: readiness, selected: selected))
        .accessibilityAddTraits(selected ? .isSelected : [])
    }

    private func accessibilityLabel(_ choice: RuntimeChoice, readiness: RuntimeChoiceReadiness, selected: Bool) -> String {
        var text = "\(choice.name), \(Self.kindLabel(choice.kind))"
        if case .needs(let action) = readiness { text += ", \(action)" }
        return text
    }

    private var setUpTile: some View {
        Button { onSetUp?() } label: {
            VStack(spacing: 4) {
                Image(systemName: "plus")
                    .font(.system(size: 15, weight: .semibold))
                    .foregroundColor(Color("TextSecondary"))
                    .frame(width: 34, height: 34)
                Text("Set up")
                    .font(.system(size: 11, weight: .semibold))
                    .foregroundColor(Color("TextSecondary"))
            }
            .frame(maxWidth: .infinity)
            .padding(.vertical, 8)
            .overlay(
                RoundedRectangle(cornerRadius: 14, style: .continuous)
                    .strokeBorder(Color("BorderStrong"), style: StrokeStyle(lineWidth: 1, dash: [4, 3]))
            )
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Set up a runtime")
    }

    @ViewBuilder
    private func logo(for choice: RuntimeChoice) -> some View {
        let key = choice.kind == .cloud ? "allternit"
            : (choice.logo.flatMap { RuntimeLogo.asset(for: $0) != nil ? $0 : nil }
                ?? choice.runtime.flatMap { RuntimeLogo.asset(for: $0) != nil ? $0 : nil }
                ?? choice.plan.map { "plan:" + $0 }
                ?? choice.id)
        ModelProviderMark(providerId: key, size: 34)
    }

    private static func kindLabel(_ kind: RuntimeChoice.Kind) -> String {
        switch kind {
        case .cloud: return "Cloud"
        case .plan: return "Plan"
        case .cli: return "CLI"
        }
    }

    private func kindBadge(_ kind: RuntimeChoice.Kind) -> some View {
        Text(Self.kindLabel(kind).uppercased())
            .font(.system(size: 8.5, weight: .bold))
            .foregroundColor(Color("TextSecondary"))
            .padding(.horizontal, 5)
            .padding(.vertical, 1.5)
            .background(Color("BgPanel"), in: Capsule())
    }

    private func pick(_ choice: RuntimeChoice) {
        Haptics.light()
        pickedChoiceId = choice.id
        let id = runtimeId(of: choice)
        if agent == nil {
            chatRuntime.runtimeId = id
        } else {
            agentBrain["runtime"] = .string(id)
            agentBrain = RuntimeRegistry.resolveRuntime(agentBrain, in: registry.runtimes)
            dirty = true
        }
        // A brain that does not fit the new runtime moves to the first that does.
        if pickedBrain == nil, let first = brains.first { setBrain(first) }
    }

    // MARK: Brain

    private var brainSection: some View {
        VStack(alignment: .leading, spacing: 8) {
            sectionTitle("Brain")
            if terminalMode {
                if terminal.switching {
                    Text("Switching…").font(.system(size: 12.5)).foregroundColor(Color("TextSecondary"))
                } else if let error = terminal.error {
                    Text(error).font(.system(size: 12.5)).foregroundColor(Theme.statusWarning)
                } else if terminalReadOnly {
                    Text("Change the model with /model in the terminal.")
                        .font(.system(size: 12.5)).foregroundColor(Color("TextSecondary"))
                }
            }
            if brains.isEmpty {
                Text("No brains for this runtime yet.")
                    .font(.system(size: 13))
                    .foregroundColor(Color("TextSecondary"))
                    .padding(.vertical, 6)
            } else {
                VStack(spacing: 0) {
                    ForEach(brains) { model in
                        brainRow(model)
                        if model.id != brains.last?.id { Divider().padding(.leading, 12) }
                    }
                }
                .background(Color("FillNeutral"), in: RoundedRectangle(cornerRadius: 14, style: .continuous))
            }
        }
    }

    private func brainRow(_ model: RuntimeModel) -> some View {
        let selected = currentModelId == model.id
        return VStack(alignment: .leading, spacing: 8) {
            Button {
                Haptics.light()
                setBrain(model)
            } label: {
                HStack(spacing: 10) {
                    VStack(alignment: .leading, spacing: 1) {
                        Text(model.name).font(.system(size: 14, weight: .semibold)).foregroundColor(Color("TextPrimary"))
                        Text(ModelProviderNames.name(model.provider))
                            .font(.system(size: 11.5)).foregroundColor(Color("TextTertiary"))
                    }
                    Spacer()
                    if selected {
                        Image(systemName: "checkmark").font(.system(size: 13, weight: .semibold)).foregroundColor(Self.coral)
                    }
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .disabled(terminalReadOnly || terminal.switching && terminalMode)
            .accessibilityAddTraits(selected ? .isSelected : [])
            if selected, !terminalMode, let levels = thinking(for: model) {
                ThinkingSliderView(thinking: levels, value: levels.level(currentEffort), onChange: { level in
                    setEffort(level)
                }, costLine: model.effortCostLine)
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
    }

    // MARK: All runtimes

    private var allRuntimes: some View {
        let ready = choices.filter { registry.readiness(of: $0).isReady }
        let more = choices.filter { !registry.readiness(of: $0).isReady }
        return VStack(spacing: 0) {
            HStack {
                Button { showAll = false } label: {
                    HStack(spacing: 3) {
                        Image(systemName: "chevron.left").font(.system(size: 14, weight: .semibold))
                        Text("Back")
                    }
                    .font(.system(size: 15))
                    .foregroundColor(Color("TextPrimary"))
                }
                .buttonStyle(.plain)
                Spacer()
                Text("All runtimes").font(.system(size: 15, weight: .semibold)).foregroundColor(Color("TextPrimary"))
                Spacer()
                Color.clear.frame(width: 50, height: 1)
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 8)
            ScrollView {
                VStack(alignment: .leading, spacing: 16) {
                    if !ready.isEmpty {
                        sectionTitle("Ready")
                        listCard(ready, tail: { _ in AnyView(EmptyView()) })
                    }
                    if !more.isEmpty {
                        sectionTitle("Set up more")
                        listCard(more, tail: { choice in
                            if case .needs(let action) = registry.readiness(of: choice) {
                                return AnyView(Text(action).font(.system(size: 12)).foregroundColor(Color("TextTertiary")))
                            }
                            return AnyView(EmptyView())
                        })
                    }
                }
                .padding(.horizontal, 16)
                .padding(.bottom, 16)
            }
        }
    }

    private func listCard(_ items: [RuntimeChoice], tail: @escaping (RuntimeChoice) -> AnyView) -> some View {
        VStack(spacing: 0) {
            ForEach(items) { choice in
                Button {
                    if registry.readiness(of: choice).isReady {
                        pick(choice)
                        showAll = false
                    } else if choice.kind != .cli {
                        onSetUp?()
                    }
                } label: {
                    HStack(spacing: 10) {
                        logo(for: choice).frame(width: 28, height: 28)
                        VStack(alignment: .leading, spacing: 1) {
                            Text(choice.name).font(.system(size: 14, weight: .semibold)).foregroundColor(Color("TextPrimary"))
                            Text(Self.kindLabel(choice.kind)).font(.system(size: 11.5)).foregroundColor(Color("TextTertiary"))
                        }
                        Spacer()
                        tail(choice)
                    }
                    .padding(.horizontal, 12)
                    .padding(.vertical, 9)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                if choice.id != items.last?.id { Divider().padding(.leading, 50) }
            }
        }
        .background(Color("FillNeutral"), in: RoundedRectangle(cornerRadius: 14, style: .continuous))
    }

    // MARK: Footer

    private var summary: String {
        let runtime = pickedChoice?.name ?? runtimeEntry?.name ?? "Allternit"
        let brain = pickedBrain?.name ?? (agent == nil ? modelStore.selectedModel?.name : nil)
        var parts = [runtime]
        if let brain { parts.append(brain) }
        if let model = pickedBrain, let t = thinking(for: model) {
            parts.append(t.label(t.level(currentEffort)))
        }
        return parts.joined(separator: " · ")
    }

    private var footer: some View {
        HStack(spacing: 12) {
            Text(summary)
                .font(.system(size: 12.5))
                .foregroundColor(Color("TextSecondary"))
                .lineLimit(2)
            Spacer(minLength: 8)
            Button {
                save { if let onDone { onDone() } else { dismiss() } }
            } label: {
                Text("Done")
                    .font(.system(size: 14, weight: .semibold))
                    .foregroundColor(.white)
                    .padding(.horizontal, 20)
                    .frame(height: 38)
                    .background(Color("TextPrimary"), in: Capsule())
            }
            .buttonStyle(.plain)
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
        .overlay(alignment: .top) { Divider() }
    }

    private func sectionTitle(_ text: String) -> some View {
        Text(text.uppercased())
            .font(.system(size: 11, weight: .semibold))
            .tracking(0.6)
            .foregroundColor(Color("TextTertiary"))
    }
}
