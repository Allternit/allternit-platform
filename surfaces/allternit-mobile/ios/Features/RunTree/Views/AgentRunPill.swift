import SwiftUI

/// The chat's agent pill (web components/agent-run-tree/AgentRunRow.tsx):
/// under a reply's steps when it handed work to two or more agents. Closed, it
/// is the faces of who is working. A tap opens it in place to the list of
/// agents, the newest line between them and the totals; a row opens to its
/// model, spend, failure reason, Retry and Resume. Details opens the full run
/// tree (`AgentRunTreeSheet`).
struct AgentRunPill: View {
    /// The reply's agent steps.
    let steps: [ToolCallRecord]
    /// The reply is still going: the pill starts open, and folds when it ends.
    let isStreaming: Bool
    var onOpenRunTree: () -> Void = {}
    /// Sends a prompt to the parent agent (Retry). No Retry when nil.
    var onSendPrompt: ((String) -> Void)? = nil

    @ObservedObject private var store: SessionTasksStore
    private let hasSession: Bool
    @Environment(\.chatBot) private var chatBot
    @ReducedMotion private var reduceMotion
    /// What the person chose; nil = open by itself while the reply runs.
    @State private var userOpen: Bool? = nil
    @State private var openRow: String? = nil
    @State private var isStopping = false
    @State private var stopError: String? = nil

    private static let listMax = 6

    init(steps: [ToolCallRecord], sessionId: String?, isStreaming: Bool,
         onOpenRunTree: @escaping () -> Void = {}, onSendPrompt: ((String) -> Void)? = nil,
         store: SessionTasksStore? = nil) {
        self.steps = steps
        self.isStreaming = isStreaming
        self.onOpenRunTree = onOpenRunTree
        self.onSendPrompt = onSendPrompt
        hasSession = sessionId != nil
        _store = ObservedObject(wrappedValue: store ?? .shared(sessionId: sessionId))
    }

    private var isOpen: Bool { userOpen ?? isStreaming }

    var body: some View {
        let root = RunTreeBuilder.tree(rootName: chatBot?.botDisplayName ?? "Main agent", steps: steps, tasks: store.tasks)
        let shape = RoundedRectangle(cornerRadius: isOpen ? 18 : 26, style: .continuous)
        Group {
            if isOpen {
                TimelineView(.periodic(from: .now, by: root.anyLive ? 1 : 3600)) { context in
                    card(root, now: context.date)
                }
                .transition(.opacity)
            } else {
                pill(root).transition(.opacity)
            }
        }
        .background(shape.fill(Color("BgPanel")))
        .clipShape(shape)
        .overlay(shape.stroke(Color("BorderSubtle"), lineWidth: 1))
        .shadow(color: .black.opacity(isOpen ? 0.10 : 0.05), radius: isOpen ? 12 : 4, y: isOpen ? 5 : 2)
        .frame(maxWidth: .infinity, alignment: .leading)
        .animation(reduceMotion ? nil : PolishTokens.base, value: isOpen)
        .animation(reduceMotion ? nil : PolishTokens.base, value: openRow)
        .padding(.vertical, 4)
        .onAppear { store.start() }
        .onDisappear { store.stop() }
    }

    // MARK: - Closed

    private func pill(_ root: RunNode) -> some View {
        let nodes = root.agents.map(\.node)
        // Four faces rather than three and a lonely "+1".
        let faces = Array(nodes.prefix(nodes.count == 4 ? 4 : 3))
        let summary = Self.summary(nodes)
        return Button { userOpen = true } label: {
            HStack(spacing: 6) {
                HStack(spacing: -7) {
                    ForEach(faces) { AgentPillFace(node: $0, size: 32) }
                }
                if nodes.count > faces.count {
                    Text("+\(nodes.count - faces.count)")
                        .font(.footnote.weight(.medium).monospacedDigit())
                }
                if !summary.status.isLive, summary.status != .done { AgentStatusMark(status: summary.status) }
                Image(systemName: "chevron.down").font(.caption2.weight(.semibold))
            }
            .foregroundColor(Color("TextSecondary"))
            .padding(.leading, 9)
            .padding(.trailing, 16)
            .frame(height: 52)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Show \(Self.count(nodes)), \(summary.label)")
    }

    // MARK: - Open

    private func card(_ root: RunNode, now: Date) -> some View {
        let agents = root.agents
        let nodes = agents.map(\.node)
        let summary = Self.summary(nodes)
        return VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 10) {
                rootFace
                VStack(alignment: .leading, spacing: 1) {
                    Text(root.name)
                        .font(.subheadline.weight(.semibold))
                        .foregroundColor(Color("TextPrimary"))
                        .lineLimit(1)
                    HStack(spacing: 6) {
                        Text("Leads \(Self.count(nodes))").foregroundColor(Color("TextSecondary"))
                        Text(summary.label)
                            .fontWeight(.medium)
                            .foregroundColor(Color("TextPrimary"))
                            .padding(.horizontal, 7)
                            .padding(.vertical, 1)
                            .background(Capsule().fill(AgentStatusMark.color(summary.status).opacity(0.18)))
                    }
                    .font(.caption)
                    .lineLimit(1)
                }
                Spacer(minLength: 0)
                Button { userOpen = false } label: {
                    Image(systemName: "xmark")
                        .font(.footnote.weight(.semibold))
                        .foregroundColor(Color("TextPrimary"))
                        .frame(width: 44, height: 44)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Collapse agents")
            }
            .padding(.leading, 14)
            .padding(.trailing, 4)

            let shown = Array(agents.prefix(agents.count == Self.listMax + 1 ? agents.count : Self.listMax))
            let depths = shown.map { min($0.depth, 4) }
            VStack(alignment: .leading, spacing: 0) {
                ForEach(Array(shown.enumerated()), id: \.element.node.id) { index, agent in
                    row(agent.node, lines: AgentRunLines(depths, at: index), now: now)
                }
                if agents.count > Self.listMax + 1 {
                    Button("Show all \(agents.count) agents", action: onOpenRunTree)
                        .buttonStyle(.plain)
                        .font(.footnote.weight(.medium))
                        .foregroundColor(Color("TextSecondary"))
                        .frame(minHeight: 44)
                        .padding(.leading, 32)
                }
            }
            .padding(.leading, 29)
            .padding(.trailing, 14)

            if let message = root.latestMessage {
                VStack(alignment: .leading, spacing: 1) {
                    Text("\(message.from) → \(message.to)")
                        .font(.caption)
                        .foregroundColor(Color("TextSecondary"))
                        .lineLimit(1)
                        .accessibilityLabel("\(message.from) to \(message.to)")
                    Text(message.text)
                        .font(.footnote)
                        .foregroundColor(Color("TextPrimary"))
                        .lineLimit(2)
                        .fixedSize(horizontal: false, vertical: true)
                }
                .padding(.horizontal, 10)
                .padding(.vertical, 8)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(RoundedRectangle(cornerRadius: 10, style: .continuous).fill(Color("FillNeutral")))
                .accessibilityElement(children: .combine)
                .padding(.horizontal, 14)
                .padding(.top, 6)
            }

            footer(root, nodes: nodes, now: now)
                .padding(.horizontal, 14)
                .padding(.top, 8)

            if let stopError {
                Text(stopError)
                    .font(.caption)
                    .foregroundColor(Theme.statusError)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.horizontal, 14)
                    .padding(.bottom, 8)
            }
        }
        .padding(.vertical, 8)
        .frame(maxWidth: 400, alignment: .leading)
    }

    @ViewBuilder
    private var rootFace: some View {
        if let chatBot {
            BotAvatarView(bot: chatBot, size: 32).accessibilityHidden(true)
        } else {
            Image(systemName: "point.3.connected.trianglepath.dotted")
                .font(.system(size: 13, weight: .semibold))
                .foregroundColor(Color("TextPrimary"))
                .frame(width: 32, height: 32)
                .background(Circle().fill(Color("FillNeutral")))
                .accessibilityHidden(true)
        }
    }

    /// One agent. A tap opens what it is running on, what it cost and why it failed.
    private func row(_ node: RunNode, lines: AgentRunLines, now: Date) -> some View {
        let isRowOpen = openRow == node.id
        return VStack(alignment: .leading, spacing: 0) {
            Button { openRow = isRowOpen ? nil : node.id } label: {
                HStack(spacing: 8) {
                    AgentPillFace(node: node, size: 24)
                    (Text(node.name).fontWeight(.semibold) + Text("  \(node.task)"))
                        .font(.footnote)
                        .foregroundColor(Color("TextPrimary"))
                        .lineLimit(1)
                    Spacer(minLength: 4)
                    AgentStatusMark(status: node.status)
                }
                .opacity(node.status == .queued || node.status == .stopped ? 0.55 : 1)
                .frame(minHeight: 44)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("\(node.name), \(node.task), \(Self.label(node.status))")
            .accessibilityHint(isRowOpen ? "Hides the details" : "Shows the details")
            if isRowOpen { rowDetails(node, now: now).padding(.leading, 32).padding(.bottom, 8) }
        }
        .padding(.leading, CGFloat(lines.depth - 1) * AgentRunLines.indent)
        .background(lines.stroke(Color("BorderStrong"), lineWidth: 1).accessibilityHidden(true))
    }

    private func rowDetails(_ node: RunNode, now: Date) -> some View {
        let elapsed = node.elapsed(now: now).flatMap { $0 >= 1 ? RunFormat.elapsed($0) : nil }
        let facts = [Self.label(node.status), node.model, RunFormat.spend(cost: node.cost, tokens: node.tokens), elapsed].compactMap { $0 }
        return VStack(alignment: .leading, spacing: 4) {
            if !node.task.isEmpty {
                Text(node.task).foregroundColor(Color("TextPrimary"))
            }
            Text(facts.joined(separator: " · ")).monospacedDigit().foregroundColor(Color("TextSecondary"))
            if node.status == .failed {
                Text(node.error ?? "It stopped with an error and gave no reason.").foregroundColor(Theme.statusError)
                // A new turn can't start while this reply is still going.
                if let onSendPrompt, !isStreaming {
                    pillButton("Retry") { onSendPrompt(RunTreeBuilder.retryPrompt(node)) }
                        .accessibilityLabel("Retry \(node.name)")
                }
            } else if node.status == .interrupted, let taskId = node.taskId, node.isControllable {
                pillButton(store.busyTaskIds.contains(taskId) ? "Resuming…" : "Resume") {
                    Task { await store.perform(.resume, taskId: taskId) }
                }
                .disabled(store.busyTaskIds.contains(taskId))
                .accessibilityLabel("Resume \(node.name)")
                if let error = store.actionError {
                    Text(error).foregroundColor(Theme.statusError)
                }
            }
        }
        .font(.caption)
        .fixedSize(horizontal: false, vertical: true)
    }

    private func footer(_ root: RunNode, nodes: [RunNode], now: Date) -> some View {
        let totals = RunTotals(root: root)
        let stoppable = hasSession ? root.stoppable.compactMap(\.taskId) : []
        let stats = HStack(spacing: 16) {
            if let elapsed = root.runElapsed(now: now) { stat("Time", RunFormat.elapsed(elapsed)) }
            stat("Finished", "\(nodes.filter { $0.status == .done }.count)/\(nodes.count)")
            if totals.tokens > 0 {
                stat("Tokens", RunFormat.tokens(totals.tokens).replacingOccurrences(of: " tok", with: "").uppercased())
            }
            if let cost = totals.cost, cost > 0 { stat("Cost", RunFormat.cost(cost)) }
        }
        .fixedSize()
        let buttons = HStack(spacing: 8) {
            pillButton("Details", action: onOpenRunTree)
                .accessibilityHint("Opens the full list with pause and stop for each agent")
            if !stoppable.isEmpty {
                pillButton(isStopping ? "Stopping…" : "Stop") { stop(stoppable) }.disabled(isStopping)
            }
        }
        .fixedSize()
        return ViewThatFits(in: .horizontal) {
            HStack(spacing: 12) { stats; Spacer(minLength: 0); buttons }
            VStack(alignment: .leading, spacing: 2) { stats; buttons }
        }
    }

    private func stat(_ label: String, _ value: String) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(label).font(.caption).foregroundColor(Color("TextSecondary"))
            Text(value).font(.footnote.weight(.semibold).monospacedDigit()).foregroundColor(Color("TextPrimary"))
        }
        .accessibilityElement(children: .combine)
    }

    private func pillButton(_ title: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(title)
                .font(.footnote.weight(.medium))
                .foregroundColor(Color("TextPrimary"))
                .padding(.horizontal, 12)
                .frame(height: 32)
                .overlay(RoundedRectangle(cornerRadius: 9, style: .continuous).stroke(Color("BorderStrong"), lineWidth: 1))
                .frame(minHeight: 44)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }

    private func stop(_ taskIds: [String]) {
        isStopping = true
        stopError = nil
        Task {
            do {
                try await store.stopAll(taskIds: taskIds)
            } catch {
                stopError = "Couldn't stop them. \(FriendlyErrorMessage.from(error.localizedDescription))"
            }
            isStopping = false
        }
    }

    // MARK: - Words

    private static func count(_ nodes: [RunNode]) -> String { nodes.count == 1 ? "1 agent" : "\(nodes.count) agents" }

    /// The buttons say Pause and Resume, so an interrupted run reads "Paused".
    private static func label(_ status: RunStatus) -> String { status == .interrupted ? "Paused" : status.label }

    /// What the chip beside "Leads N agents" says.
    private static func summary(_ nodes: [RunNode]) -> (label: String, status: RunStatus) {
        let live = nodes.filter(\.status.isLive).count
        if live > 0 { return ("\(live) at work", .running) }
        for status in [RunStatus.failed, .interrupted, .stopped] {
            let n = nodes.filter { $0.status == status }.count
            if n > 0 { return ("\(n) \(label(status).lowercased())", status) }
        }
        return ("Done", .done)
    }
}

/// The hand-off lines beside one row: across to this agent, and down past it to every later agent
/// under the same leads, so nested or opened rows leave no gap.
private struct AgentRunLines: Shape {
    static let indent: CGFloat = 16

    let depth: Int
    /// Under the card's header: the line comes down from the lead's face there.
    private let isFirst: Bool
    /// The depths whose line goes on below this row.
    private let passing: [Int]

    init(_ depths: [Int], at index: Int) {
        depth = depths[index]
        isFirst = index == 0
        let later = depths[(index + 1)...]
        passing = (1...(depths[index] + 1)).filter { level in later.first { $0 <= level } == level }
    }

    func path(in rect: CGRect) -> Path {
        func x(_ level: Int) -> CGFloat { CGFloat(level - 1) * Self.indent - 14 }
        // The middle of the row's first line, where the faces are.
        let middle: CGFloat = 22
        var path = Path()
        for level in passing {
            path.move(to: CGPoint(x: x(level), y: level < depth ? 0 : level == depth ? middle - 8 : middle))
            path.addLine(to: CGPoint(x: x(level), y: rect.maxY))
        }
        path.move(to: CGPoint(x: x(depth), y: isFirst ? -middle : 0))
        path.addLine(to: CGPoint(x: x(depth), y: middle - 8))
        path.addQuadCurve(to: CGPoint(x: x(depth) + 8, y: middle), control: CGPoint(x: x(depth), y: middle))
        path.addLine(to: CGPoint(x: x(depth) + 11, y: middle))
        return path
    }
}

/// The maker's logo when the model is known, else the agent's own face.
private struct AgentPillFace: View {
    let node: RunNode
    let size: CGFloat

    var body: some View {
        Group {
            if let logo = node.modelId.flatMap(RuntimeLogo.image(for:)) {
                logo.resizable().scaledToFit().frame(width: size * 0.54, height: size * 0.54)
            } else {
                SubagentFaceView(subagent: node.slug, name: node.name, running: node.status == .running, size: size - 2)
            }
        }
        .frame(width: size, height: size)
        .background(Circle().fill(Color.white))
        .overlay(Circle().stroke(Color("BorderStrong"), lineWidth: 1))
        .accessibilityHidden(true)
    }
}

private struct AgentStatusMark: View {
    let status: RunStatus

    var body: some View {
        Group {
            switch status {
            case .running: ProgressView().controlSize(.mini)
            case .queued: Image(systemName: "circle.dashed")
            case .done: Image(systemName: "checkmark.circle")
            case .failed: Image(systemName: "exclamationmark.circle.fill")
            case .stopped: Image(systemName: "stop.circle")
            case .interrupted: Image(systemName: "pause.circle")
            }
        }
        .font(.system(size: 14, weight: .medium))
        .foregroundColor(Self.color(status))
        .frame(width: 16, height: 16)
        .accessibilityHidden(true)
    }

    static func color(_ status: RunStatus) -> Color {
        switch status {
        case .running: return Theme.statusInfo
        case .done: return Color("TextPrimary")
        case .failed: return Theme.statusError
        case .interrupted: return Theme.statusWarning
        case .queued, .stopped: return Color("TextTertiary")
        }
    }
}
