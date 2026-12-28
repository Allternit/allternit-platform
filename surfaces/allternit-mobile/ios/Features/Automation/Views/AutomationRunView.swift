import SwiftUI

// A task or workflow, its runs, and one run step by step.

/// What the list opened: a task, and the run to go straight to.
struct AutomationFlowPick: Identifiable {
    let flowId: String
    var runId: String? = nil
    var id: String { flowId }
}

private enum FlowRoute: Hashable {
    case run(String)
    case review(AutomationReviewRequest)
}

private struct RoundIcon: View {
    let name: String
    let label: String
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Image(systemName: name)
                .font(.system(size: 15, weight: .medium))
                .foregroundColor(Color("TextPrimary"))
                .frame(width: 36, height: 36)
                .contentShape(Rectangle().inset(by: -4))
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
    }
}

/// The wide button at the foot of a task and a run.
struct FlowFootButton: View {
    let title: String
    let icon: String?
    var strong = true
    var busy = false
    let action: () -> Void

    var body: some View {
        Button {
            Haptics.light()
            action()
        } label: {
            HStack(spacing: 8) {
                if busy { ProgressView().controlSize(.small).tint(Color(strong ? "BgPrimary" : "TextPrimary")) } else if let icon { Image(systemName: icon) }
                Text(title)
            }
            .font(.system(.callout, weight: .semibold))
            .foregroundColor(Color(strong ? "BgPrimary" : "TextPrimary"))
            .padding(.vertical, 10)
            .frame(maxWidth: .infinity, minHeight: 48)
            .background(Capsule().fill(Color(strong ? "TextPrimary" : "FillNeutral")))
            .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .disabled(busy)
    }
}

private struct FlowNotice: View {
    @ObservedObject var store: AutomationItemsStore

    var body: some View {
        if let notice = store.notice {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Image(systemName: "exclamationmark.circle")
                Text(notice).fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 0)
                Button("Dismiss") { store.notice = nil }.fontWeight(.medium)
            }
            .font(.system(.footnote))
            .foregroundColor(Color("TextPrimary"))
            .padding(12)
            .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Color("FillNeutral")))
        }
    }
}

// MARK: - A task

struct AutomationFlowSheet: View {
    @ObservedObject var store: AutomationItemsStore
    let entry: AutomationEntry?
    let computer: String?

    @Environment(\.dismiss) private var dismiss
    @State private var path: [FlowRoute]
    /// The task while the list is read again without it.
    @State private var last: AutomationEntry?
    @State private var editing: FlowDefinition?

    init(store: AutomationItemsStore, pick: AutomationFlowPick, entry: AutomationEntry?, computer: String?) {
        self.store = store
        self.entry = entry
        self.computer = computer
        _path = State(initialValue: pick.runId.map { [.run($0)] } ?? [])
        _last = State(initialValue: entry)
    }

    var body: some View {
        NavigationStack(path: $path) {
            Group {
                if let shown = entry ?? last { details(shown) } else {
                    FriendlyStateView(icon: "calendar", title: "That task isn't there", message: "It may have been deleted on another device.")
                }
            }
            .background(Color("BgPrimary"))
            .toolbar {
                if let flow = (entry ?? last)?.refId, let definition = store.definitions[flow] {
                    ToolbarItem(placement: .topBarLeading) { Button("Edit") { editing = definition } }
                }
                ToolbarItem(placement: .topBarTrailing) { RoundIcon(name: "xmark", label: "Close") { dismiss() } }
            }
            .navigationDestination(for: FlowRoute.self) { route in
                switch route {
                case .run(let id):
                    AutomationRunView(store: store, runId: id, openReview: { path.append(.review($0)) }, runAgain: { flowId in
                        Task { if let run = await store.run(flowId) { path = [.run(run.id)] } }
                    }, connectBrain: {
                        dismiss()
                        Task {
                            // Settings opens once this sheet has gone.
                            try? await Task.sleep(for: .milliseconds(450))
                            DeepLinkRouter.shared.enqueue(.settings("subscriptions"))
                        }
                    })
                case .review(let request):
                    AutomationReviewScreen(store: store, request: request) {
                        if path.last == .review(request) { path.removeLast() }
                        Task { _ = await store.loadRun(request.runId) }
                    }
                }
            }
        }
        .sheet(item: $editing, onDismiss: {
            // Deleted in the editor: there is nothing left to show here.
            if let flow = last?.refId, store.phase == .ready, store.definitions[flow] == nil { dismiss() }
        }) { AutomationEditSheet(store: store, definition: $0) }
        .presentationDragIndicator(.visible)
        .presentationBackground(Color("BgPrimary"))
        .onChange(of: entry) { _, next in if let next { last = next } }
    }

    private func details(_ entry: AutomationEntry) -> some View {
        let runs = store.runs(of: entry.refId)
        return ScrollView {
            VStack(alignment: .leading, spacing: 20) {
                VStack(alignment: .leading, spacing: 4) {
                    Text(entry.name).font(.system(.title2, weight: .semibold)).foregroundColor(Color("TextPrimary"))
                    Text("\(entry.kindWord) · \(entry.statusWords)").font(.system(.subheadline)).foregroundColor(Color("TextSecondary"))
                }
                FlowNotice(store: store)
                VStack(spacing: 0) {
                    HStack {
                        fact("On", entry.enabled ? "It starts by itself" : "It only runs when you press Run now")
                        AutomationToggleSwitch(
                            isOn: Binding(get: { entry.enabled }, set: { on in Task { await store.setEnabled(entry.refId, on) } }),
                            label: "On or off"
                        )
                        .disabled(store.busy.contains(entry.refId))
                    }
                    Divider().background(Color("BorderSubtle"))
                    fact("Starts", entry.startWords)
                    Divider().background(Color("BorderSubtle"))
                    fact("Brain", AutomationWords.brain(entry.brain))
                    Divider().background(Color("BorderSubtle"))
                    fact("Runs on", computer ?? "Your computer")
                }
                .padding(.horizontal, 14)
                .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous).stroke(Color("BorderStrong"), lineWidth: 1))

                section("Steps")
                VStack(spacing: 0) {
                    ForEach(Array(entry.steps.enumerated()), id: \.element.id) { index, step in
                        if index > 0 { AutomationStepLine() }
                        AutomationStepCard(step: step, state: nil, hold: nil)
                    }
                }

                section("Last runs")
                if runs.isEmpty {
                    Text("No runs yet.").font(.system(.footnote)).foregroundColor(Color("TextTertiary"))
                }
                VStack(spacing: 0) {
                    ForEach(Array(runs.prefix(20).enumerated()), id: \.element.id) { index, run in
                        if index > 0 { Divider().background(Color("BorderSubtle")) }
                        runRow(run)
                    }
                }
            }
            .padding(16)
        }
        .safeAreaInset(edge: .bottom) {
            FlowFootButton(title: "Run now", icon: "play.fill", busy: store.busy.contains(entry.refId)) {
                Task { if let run = await store.run(entry.refId) { path.append(.run(run.id)) } }
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 8)
            .background(Color("BgPrimary"))
        }
        .task { await store.loadRuns(of: entry.refId) }
    }

    private func section(_ title: String) -> some View {
        Text(title).font(.system(.footnote, weight: .medium)).foregroundColor(Color("TextSecondary"))
            .padding(.bottom, -10).accessibilityAddTraits(.isHeader)
    }

    private func fact(_ title: String, _ value: String) -> some View {
        VStack(alignment: .leading, spacing: 1) {
            Text(title).font(.system(.caption)).foregroundColor(Color("TextTertiary"))
            Text(value).font(.system(.subheadline)).foregroundColor(Color("TextPrimary"))
        }
        .frame(maxWidth: .infinity, minHeight: 52, alignment: .leading)
        .accessibilityElement(children: .combine)
    }

    private func runRow(_ run: FlowRun) -> some View {
        let when = libraryParseDate(run.startedAt ?? run.createdAt).map(AutomationScheduleLogic.when) ?? ""
        return Button { path.append(.run(run.id)) } label: {
            HStack(spacing: 12) {
                AutomationStateIcon(state: run.state)
                VStack(alignment: .leading, spacing: 1) {
                    Text(AutomationWords.runState(run.state)).font(.system(.subheadline, weight: .medium)).foregroundColor(Color("TextPrimary"))
                    Text(run.test == true ? "\(when) · Test run" : when).font(.system(.footnote)).foregroundColor(Color("TextSecondary"))
                }
                Spacer(minLength: 0)
                Image(systemName: "chevron.right").font(.system(size: 13, weight: .medium)).foregroundColor(Color("TextTertiary"))
            }
            .frame(minHeight: 54)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .combine)
    }
}

// MARK: - A run

struct AutomationRunView: View {
    @ObservedObject var store: AutomationItemsStore
    let runId: String
    let openReview: (AutomationReviewRequest) -> Void
    let runAgain: (String) -> Void
    let connectBrain: () -> Void

    @State private var problem: String? = nil
    @State private var confirmStop = false

    private var run: FlowRun? { store.runs[runId] }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                if let run {
                    FlowNotice(store: store)
                    summary(run)
                    if let problem { failed(problem) }
                    steps(run)
                } else if let problem {
                    failed(problem)
                } else {
                    HStack(spacing: 8) {
                        ProgressView().controlSize(.small)
                        Text("Loading this run…")
                    }
                    .font(.system(.footnote))
                    .foregroundColor(Color("TextTertiary"))
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 60)
                }
            }
            .padding(16)
        }
        .background(Color("BgPrimary"))
        .navigationTitle(run?.automationName ?? "Run")
        .navigationBarTitleDisplayMode(.inline)
        .safeAreaInset(edge: .bottom) { foot }
        .task(id: runId) {
            store.watch(runId, true)
            await load()
        }
        .onDisappear { store.watch(runId, false) }
        .refreshable { await load() }
        .confirmationDialog("Stop this run?", isPresented: $confirmStop, titleVisibility: .visible) {
            Button("Stop run", role: .destructive) { Task { await store.stop(runId) } }
            Button("Keep going", role: .cancel) {}
        } message: {
            Text("Anything not sent yet is cancelled. What already went out stays sent.")
        }
    }

    private func load() async { problem = await store.loadRun(runId) }

    private func failed(_ message: String) -> some View {
        FriendlyStateView(style: .error, icon: "exclamationmark.triangle", title: "Couldn't load this run",
                          message: message, actionTitle: "Try again", action: { Task { await load() } })
    }

    // MARK: Top

    @ViewBuilder
    private func summary(_ run: FlowRun) -> some View {
        let started = libraryParseDate(run.startedAt ?? run.createdAt)
        VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 12) {
                AutomationStateIcon(state: run.state)
                VStack(alignment: .leading, spacing: 1) {
                    Text(AutomationWords.runState(run.state)).font(.system(.headline)).foregroundColor(Color("TextPrimary"))
                    Text([run.test == true ? "Test run, nothing goes out" : nil, started.map { "Started \(AutomationWords.when($0))" }]
                        .compactMap { $0 }.joined(separator: " · "))
                        .font(.system(.footnote)).foregroundColor(Color("TextSecondary"))
                }
            }
            .accessibilityElement(children: .combine)
            if let words = outcome(run) {
                Text(words)
                    .font(.system(.subheadline))
                    .foregroundColor(Color("TextPrimary"))
                    .fixedSize(horizontal: false, vertical: true)
                    .textSelection(.enabled)
            }
            if let request = review(run) {
                FlowFootButton(title: "Review", icon: "hand.raised") { openReview(request) }
            } else if run.state == "needs_you", run.needsYou?.reason == "brain" {
                FlowFootButton(title: "Connect a brain", icon: "sparkles", action: connectBrain)
            }
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: 16, style: .continuous).fill(Color("FillNeutral")))
    }

    /// Why it waits, what it needs, what went wrong, or what came out.
    private func outcome(_ run: FlowRun) -> String? {
        switch run.state {
        case "needs_you":
            return run.needsYou?.message ?? "Open it on your computer to see what it needs."
        case "waiting":
            let words = run.waiting?.message ?? "Waiting."
            guard let until = libraryParseDate(run.waiting?.until) else { return words }
            return "\(words) It waits until \(AutomationWords.when(until))."
        case "failed", "out_of_tries":
            return run.error?.message ?? run.steps?.first { $0.state == "failed" }?.error?.message
        case "done":
            let done = Dictionary((run.steps ?? []).map { ($0.stepId, $0) }, uniquingKeysWith: { $1 })
            return (run.definition?.steps ?? []).reversed().lazy
                .compactMap { done[$0.id] }.first { $0.state == "done" && $0.result != nil }
                .flatMap { AutomationStepWords.result($0.result) }
        default:
            return FlowRun.finalStates.contains(run.state) || ["queued", "running"].contains(run.state) ? nil : run.needsYou?.message ?? run.waiting?.message
        }
    }

    private func review(_ run: FlowRun) -> AutomationReviewRequest? {
        guard run.state == "needs_you", let need = run.needsYou, let reason = need.reason,
              ["approval", "question", "result_unknown"].contains(reason) else { return nil }
        return AutomationReviewRequest(runId: run.id, stepId: need.stepId ?? "", reason: reason,
                                       approvalId: need.approvalId, message: need.message ?? "This needs your answer.")
    }

    // MARK: Steps

    @ViewBuilder
    private func steps(_ run: FlowRun) -> some View {
        let list = run.definition?.steps ?? store.definitions[run.automationId]?.steps ?? []
        let states = Dictionary((run.steps ?? []).map { ($0.stepId, $0) }, uniquingKeysWith: { $1 })
        if run.steps == nil, store.place == .account {
            NeedsComputerLine(text: "Each step shows when your computer is connected.", style: .line)
        }
        VStack(spacing: 0) {
            ForEach(Array(list.enumerated()), id: \.element.id) { index, step in
                if index > 0 { AutomationStepLine() }
                let state = states[step.id]
                AutomationStepCard(
                    step: step, state: state,
                    hold: run.needsYou?.stepId == step.id ? run.needsYou : (run.waiting?.stepId == step.id ? run.waiting : nil),
                    retry: canRetry(run, step, state) ? { Task { await store.retry(run.id, step: step.id) } } : nil,
                    busy: store.busy.contains(run.id)
                )
            }
        }
    }

    /// A finished run can't be retried, and a send we lost track of is never sent again.
    private func canRetry(_ run: FlowRun, _ step: FlowStep, _ state: FlowRun.StepState?) -> Bool {
        guard !run.isFinal, let state, store.place != .account else { return false }
        if state.state == "failed" { return true }
        guard state.state == "needs_you", run.needsYou?.stepId == step.id, let reason = run.needsYou?.reason else { return false }
        return ["interrupted", "brain", "sign_in", "shortcut_missing", "open_desktop"].contains(reason)
    }

    @ViewBuilder
    private var foot: some View {
        if let run {
            Group {
                if run.isFinal {
                    FlowFootButton(title: "Run again", icon: "play.fill", busy: store.busy.contains(run.automationId)) { runAgain(run.automationId) }
                } else if store.place != .account {
                    FlowFootButton(title: "Stop", icon: "stop.fill", strong: false, busy: store.busy.contains(run.id)) { confirmStop = true }
                }
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 8)
            .background(Color("BgPrimary"))
        }
    }
}

// MARK: - Steps

private struct AutomationStepLine: View {
    var body: some View {
        Rectangle().fill(Color("BorderStrong")).frame(width: 2, height: 14)
            .frame(maxWidth: .infinity, alignment: .leading).padding(.leading, 33).accessibilityHidden(true)
    }
}

private struct AutomationStepCard: View {
    let step: FlowStep
    /// Nil in the task's own page, where nothing is running.
    let state: FlowRun.StepState?
    let hold: FlowRun.Hold?
    var retry: (() -> Void)? = nil
    var busy = false
    @ObservedObject private var bots = BotModeStore.shared

    private var bot: AgentRecord? {
        ["bot", "code", "call", "text"].contains(step.kind) ? step.botId.flatMap { bots.bot($0) } : nil
    }

    private var said: String? {
        if let message = hold?.message { return message }
        guard let state else { return nil }
        if let error = state.error { return error.message ?? "This step didn't work." }
        return state.state == "done" ? AutomationStepWords.result(state.result) : nil
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 12) {
                if let bot, step.kind == "bot" || step.kind == "code" { BotAvatarView(bot: bot, size: 40) } else { AutomationMarkView(mark: .step(step)) }
                VStack(alignment: .leading, spacing: 2) {
                    Text(step.title).font(.system(.callout, weight: .semibold)).foregroundColor(Color("TextPrimary"))
                    Text(subtitle).font(.system(.footnote)).foregroundColor(Color("TextSecondary"))
                }
                Spacer(minLength: 0)
                if let state { AutomationStateIcon(state: state.state) }
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel([step.title, subtitle].joined(separator: ", "))
            if let said {
                Text(said)
                    .font(.system(.footnote))
                    .foregroundColor(Color("TextPrimary"))
                    .lineLimit(8)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(10)
                    .background(RoundedRectangle(cornerRadius: 10, style: .continuous).fill(Color("FillNeutral")))
                    .textSelection(.enabled)
            }
            if ["bot", "code", "plan"].contains(step.kind), let off = state?.offLine {
                Text(off).font(.system(.footnote)).foregroundColor(Color("TextSecondary"))
            }
            if let retry {
                Button {
                    Haptics.light()
                    retry()
                } label: {
                    Label("Try this step again", systemImage: "arrow.clockwise")
                        .font(.system(.footnote, weight: .semibold))
                        .foregroundColor(Color("TextPrimary"))
                        .frame(minHeight: 44)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .disabled(busy)
            }
        }
        .padding(12)
        .opacity(state?.state == "skipped" ? 0.55 : 1)
        .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous).stroke(Color("BorderStrong"), lineWidth: 1))
    }

    private var subtitle: String {
        var parts = [AutomationStepWords.kind(step, bot: bot?.botDisplayName)]
        if let state {
            parts.append(AutomationStepWords.state(state.state))
            if let tries = state.tries, tries > 1 { parts.append("\(tries) tries") }
        }
        return parts.joined(separator: " · ")
    }
}

/// One small icon per state; a state this build doesn't know is a plain circle.
struct AutomationStateIcon: View {
    let state: String
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        Group {
            switch state {
            case "running", "queued":
                if reduceMotion { icon("circle.dotted", Color("TextPrimary")) } else { ProgressView().controlSize(.small) }
            case "done": icon("checkmark.circle.fill", Color(hex: "#059669"))
            case "waiting": icon("clock", Color("TextSecondary"))
            case "needs_you": icon("hand.raised.fill", AutomationNeedsTag.ink)
            case "result_unknown": icon("questionmark.circle.fill", AutomationNeedsTag.ink)
            case "failed", "out_of_tries": icon("xmark.circle.fill", Theme.statusError)
            case "stopped": icon("stop.circle", Color("TextSecondary"))
            case "skipped": icon("minus.circle", Color("TextTertiary"))
            default: icon("circle", Color("TextTertiary"))
            }
        }
        .frame(width: 24, height: 24)
        .accessibilityHidden(true)
    }

    private func icon(_ name: String, _ color: Color) -> some View {
        Image(systemName: name).font(.system(size: 18)).foregroundColor(color)
    }
}

enum AutomationStepWords {
    static func kind(_ step: FlowStep, bot: String?) -> String {
        switch step.kind {
        case "bot": return bot ?? "A bot"
        case "code": return "Gizzi Code"
        case "app": return AutomationWords.appName(step.connectorId)
        case "command": return "A command"
        case "if": return "If or else"
        case "all": return step.fields["pass"]?.text == "any" ? "One must pass" : "All must pass"
        case "wait": return "A wait"
        case "ask": return "Nothing leaves before this"
        case "text":
            switch step.fields["from"]?.text {
            case "my_iphone": return "Text from your iPhone"
            case "my_android": return "Text from your Android phone"
            default: return "Text from \(bot.map { "\($0)'s" } ?? "your bot's") number"
            }
        case "draft": return "A draft, never sent"
        case "call": return "Call from \(bot ?? "your bot")"
        case "iphone": return "On your iPhone"
        case "replay": return "Recorded steps"
        case "plan": return "Gizzi plans this part"
        default: return "Update Allternit to see this"
        }
    }

    static func state(_ state: String) -> String {
        switch state {
        case "pending": return "Not started"
        case "skipped": return "Skipped"
        case "result_unknown": return "Can't tell if it happened"
        default: return AutomationWords.runState(state)
        }
    }

    /// The part of a step's result worth reading, as plain words.
    static func result(_ value: JSONValue?) -> String? {
        guard let fields = value?.fields else { return value?.text.flatMap(clean) }
        if let items = fields["items"]?.list {
            let sent = items.filter { $0.fields?["status"]?.text == "sent" }.count
            guard !items.isEmpty else { return nil }
            if sent > 0 { return sent == 1 ? "1 sent" : "\(sent) sent" }
            return items.count == 1 ? "1 item" : "\(items.count) items"
        }
        if let answer = fields["answer"]?.text {
            return ["yes": "Yes", "no": "No", "approved": "You said yes"][answer] ?? answer
        }
        for key in ["text", "summary", "result", "stdout"] {
            if let words = fields[key]?.text.flatMap(clean) { return words }
        }
        if let status = fields["status"]?.text { return status == "sent" ? "Sent" : status.replacingOccurrences(of: "_", with: " ").capitalized }
        if case .bool(true)? = fields["timedOut"] { return "No reply in time" }
        // Ids and digests are for the computer, not for reading.
        let words = fields.keys.sorted().filter { !$0.hasSuffix("Id") && $0 != "reads" }.compactMap { fields[$0]?.text.flatMap(clean) }
            .filter { !$0.hasPrefix("sha256:") }
        return words.isEmpty ? nil : words.prefix(3).joined(separator: "\n")
    }

    private static func clean(_ text: String) -> String? {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? nil : trimmed
    }
}
