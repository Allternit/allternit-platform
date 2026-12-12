import SwiftUI

/// The live agent run tree for one reply, as a sheet — port of
/// allternit-ai src/components/agent-run-tree/AgentRunTree.tsx in its
/// narrow (one indented list) layout. The root card is the agent that split
/// the work out; each card under it is a subagent: name, model, status,
/// task, spend (dollars, or tokens for $0 subscription brains) and time.
/// Anything a subagent spawned stacks under it on a rail. A failed card's
/// status opens the reason with Dismiss and Retry; Retry asks the parent
/// agent to run the task again, so it shows in the chat. A background
/// subagent's card shows its name path and, while it runs, Pause and Stop;
/// once paused (interrupted) it offers Resume, which continues the same child.
struct AgentRunTreeSheet: View {
    /// The reply's tool calls; agent steps become the tree's children.
    let steps: [ToolCallRecord]
    /// The chat's gizzi session, for the task tree (model, cost, nesting).
    let sessionId: String?
    let isStreaming: Bool
    var rootName: String = "Main agent"
    /// Sends a prompt to the parent agent (Retry). No Retry when nil.
    var onRetry: ((String) -> Void)? = nil

    @StateObject private var tasksStore: SessionTasksStore
    @Environment(\.dismiss) private var dismiss

    init(steps: [ToolCallRecord], sessionId: String?, isStreaming: Bool, rootName: String = "Main agent", onRetry: ((String) -> Void)? = nil) {
        self.steps = steps
        self.sessionId = sessionId
        self.isStreaming = isStreaming
        self.rootName = rootName
        self.onRetry = onRetry
        _tasksStore = StateObject(wrappedValue: SessionTasksStore(sessionId: sessionId))
    }

    private var root: RunNode {
        RunTreeBuilder.tree(rootName: rootName, steps: steps, tasks: tasksStore.tasks)
    }

    var body: some View {
        NavigationStack {
            let tree = root
            ScrollView {
                VStack(alignment: .leading, spacing: 12) {
                    totalsLine(tree)
                    let jobs = tasksStore.tasks.filter { $0.kind == "tool" }
                    if !jobs.isEmpty {
                        Text("Jobs").font(.headline)
                        ForEach(jobs) { job in
                            HStack {
                                Text(job.description).lineLimit(2)
                                Spacer()
                                if job.status == "running" {
                                    Button("Stop") { Task { await tasksStore.perform(.stop, taskId: job.id) } }
                                        .disabled(tasksStore.busyTaskIds.contains(job.id))
                                } else { Text(job.status).font(.caption) }
                            }
                        }
                    }
                    if tree.children.isEmpty {
                        emptyState
                    } else {
                        TimelineView(.periodic(from: .now, by: 1)) { context in
                            VStack(alignment: .leading, spacing: 10) {
                                RunNodeCard(node: tree, isRoot: true, now: context.date, onRetry: nil)
                                ForEach(tree.children) { child in
                                    RunBranch(node: child, now: context.date, onRetry: retryHandler,
                                              control: controlHandler, busyTaskIds: tasksStore.busyTaskIds)
                                }
                            }
                        }
                    }
                    if let note = tasksStore.actionError {
                        Text(note)
                            .font(.footnote)
                            .foregroundColor(.orange)
                            .fixedSize(horizontal: false, vertical: true)
                            .accessibilityAddTraits(.updatesFrequently)
                    }
                    if let note = tasksStore.loadError, tree.children.isEmpty {
                        Text(note)
                            .font(.caption)
                            .foregroundColor(Color("TextTertiary"))
                    }
                }
                .padding(16)
            }
            .background(Color("BgPrimary").ignoresSafeArea())
            .navigationTitle("Agents")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done") { dismiss() }
                }
            }
        }
        .onAppear { tasksStore.start() }
        .onDisappear { tasksStore.stop() }
    }

    private var retryHandler: ((RunNode) -> Void)? {
        guard let onRetry else { return nil }
        return { node in
            onRetry(RunTreeBuilder.retryPrompt(node))
            dismiss()
        }
    }

    private var controlHandler: ((SessionTaskAction, RunNode) -> Void)? {
        guard sessionId != nil else { return nil }
        let store = tasksStore
        return { action, node in
            guard let taskId = node.taskId else { return }
            Task { await store.perform(action, taskId: taskId) }
        }
    }

    private func totalsLine(_ tree: RunNode) -> some View {
        let totals = RunTotals(root: tree)
        var parts = ["\(totals.agents) \(totals.agents == 1 ? "agent" : "agents")"]
        if totals.running > 0 { parts.append("\(totals.running) running") }
        if totals.interrupted > 0 { parts.append("\(totals.interrupted) interrupted") }
        if totals.failed > 0 { parts.append("\(totals.failed) failed") }
        if let money = RunFormat.spend(cost: totals.cost, tokens: totals.tokens) { parts.append(money) }
        return Text(parts.joined(separator: " · "))
            .font(.footnote)
            .foregroundColor(Color("TextSecondary"))
    }

    @ViewBuilder
    private var emptyState: some View {
        VStack(spacing: 8) {
            if !tasksStore.hasLoaded {
                ProgressView()
                Text("Loading agents…")
            } else {
                Image(systemName: "point.3.connected.trianglepath.dotted")
                    .font(.title2)
                Text(isStreaming ? "No agents started yet." : "This reply didn't hand work to other agents.")
            }
        }
        .font(.subheadline)
        .foregroundColor(Color("TextSecondary"))
        .frame(maxWidth: .infinity)
        .padding(.vertical, 40)
    }
}

/// A card and, on a rail under it, everything it spawned.
private struct RunBranch: View {
    let node: RunNode
    let now: Date
    let onRetry: ((RunNode) -> Void)?
    var control: ((SessionTaskAction, RunNode) -> Void)? = nil
    var busyTaskIds: Set<String> = []
    @State private var isOpen = true

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            RunNodeCard(node: node, isRoot: false, now: now, onRetry: onRetry, isOpen: isOpen, onToggle: node.children.isEmpty ? nil : {
                withAnimation(.easeInOut(duration: 0.2)) { isOpen.toggle() }
            }, control: control, isBusy: node.taskId.map(busyTaskIds.contains) ?? false)
            if isOpen, !node.children.isEmpty {
                VStack(alignment: .leading, spacing: 8) {
                    ForEach(node.children) { child in
                        RunBranch(node: child, now: now, onRetry: onRetry, control: control, busyTaskIds: busyTaskIds)
                    }
                }
                .padding(.leading, 16)
                .overlay(alignment: .leading) {
                    Rectangle()
                        .fill(Color("BorderSubtle"))
                        .frame(width: 1.5)
                        .padding(.leading, 6)
                }
            }
        }
    }
}

private struct RunNodeCard: View {
    let node: RunNode
    let isRoot: Bool
    let now: Date
    let onRetry: ((RunNode) -> Void)?
    var isOpen = true
    var onToggle: (() -> Void)? = nil
    /// Stop / Pause / Resume for a background subagent. No buttons when nil.
    var control: ((SessionTaskAction, RunNode) -> Void)? = nil
    var isBusy = false

    @State private var showsFailure = false

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 8) {
                face
                Text(node.name)
                    .font(.subheadline.weight(.semibold))
                    .foregroundColor(Color("TextPrimary"))
                    .lineLimit(1)
                if let onToggle, node.descendantCount > 0 {
                    Button(action: onToggle) {
                        HStack(spacing: 2) {
                            Text("\(node.descendantCount)")
                            Image(systemName: "chevron.down")
                                .rotationEffect(.degrees(isOpen ? 0 : -90))
                        }
                        .font(.caption2.weight(.semibold))
                        .foregroundColor(Color("TextSecondary"))
                        .frame(minWidth: 32, minHeight: 32)
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("\(isOpen ? "Hide" : "Show") \(node.descendantCount) agents under \(node.name)")
                }
                Spacer(minLength: 4)
                statusPill
            }
            if let path = node.path {
                HStack(spacing: 6) {
                    Text(path)
                        .font(.caption.monospaced())
                        .foregroundColor(Color("TextSecondary"))
                        .lineLimit(1)
                        .truncationMode(.head)
                    if node.runs > 1 {
                        Text("\(node.runs) runs")
                            .font(.caption)
                            .foregroundColor(Color("TextTertiary"))
                    }
                }
                .accessibilityElement(children: .ignore)
                .accessibilityLabel("Name path \(Self.spokenPath(path))" + (node.runs > 1 ? ", \(node.runs) runs" : ""))
            }
            if let model = node.model {
                Text(model)
                    .font(.caption)
                    .foregroundColor(Color("TextTertiary"))
            }
            if !node.task.isEmpty {
                Text(node.task)
                    .font(.footnote)
                    .foregroundColor(Color("TextSecondary"))
                    .lineLimit(3)
                    .fixedSize(horizontal: false, vertical: true)
            }
            footer
            controls
            if showsFailure {
                failureBox
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(isRoot ? Color("BgPrimary") : Color("BgSecondary"))
        .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 14, style: .continuous)
                .stroke(node.status == .failed ? Color.orange.opacity(0.5) : Color("BorderSubtle"), lineWidth: 1)
        )
    }

    @ViewBuilder
    private var face: some View {
        if isRoot {
            ZStack {
                Circle().fill(Color("BgSecondary"))
                Image(systemName: "point.3.connected.trianglepath.dotted")
                    .font(.system(size: 11, weight: .bold))
                    .foregroundColor(Color("TextSecondary"))
            }
            .frame(width: 24, height: 24)
            .accessibilityHidden(true)
        } else {
            SubagentFaceView(subagent: node.slug ?? node.name, name: node.name, running: node.status == .running)
        }
    }

    @ViewBuilder
    private var statusPill: some View {
        let label = HStack(spacing: 4) {
            statusIcon
            Text(node.status.label)
            if node.status == .failed {
                Image(systemName: "chevron.down")
                    .font(.system(size: 8, weight: .bold))
                    .rotationEffect(.degrees(showsFailure ? 180 : 0))
            }
        }
        .font(.caption2.weight(.semibold))
        .foregroundColor(statusColor)
        .padding(.horizontal, 8)
        .padding(.vertical, 4)
        .background(Capsule().fill(statusColor.opacity(0.12)))

        if node.status == .failed {
            Button {
                withAnimation(.easeInOut(duration: 0.15)) { showsFailure.toggle() }
            } label: {
                label.frame(minHeight: 32)
            }
            .buttonStyle(.plain)
            .accessibilityLabel("\(node.name) failed. \(showsFailure ? "Hide" : "Show") the reason")
        } else {
            label
        }
    }

    @ViewBuilder
    private var statusIcon: some View {
        switch node.status {
        case .running: ProgressView().controlSize(.mini)
        case .queued: Image(systemName: "clock")
        case .done: Image(systemName: "checkmark.circle.fill")
        case .failed: Image(systemName: "exclamationmark.circle.fill")
        case .stopped: Image(systemName: "stop.circle")
        case .interrupted: Image(systemName: "pause.circle")
        }
    }

    private var statusColor: Color {
        switch node.status {
        case .running, .queued: return Color("AccentPrimary")
        case .done: return Color("TextSecondary")
        case .failed: return .orange
        case .stopped: return Color("TextTertiary")
        case .interrupted: return Color("TextSecondary")
        }
    }

    /// "/root/build/tests" → "root, build, tests" for VoiceOver.
    static func spokenPath(_ path: String) -> String {
        path.split(separator: "/").joined(separator: ", ")
    }

    /// Pause and Stop while a background subagent runs; Resume once it is
    /// paused. Shells, foreground children and older runtimes get none.
    @ViewBuilder
    private var controls: some View {
        if let control, node.isControllable, node.taskId != nil,
           node.status.isLive || node.status == .interrupted {
            HStack(spacing: 8) {
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 8) { controlButtons(control) }
                    VStack(alignment: .leading, spacing: 8) { controlButtons(control) }
                }
                .disabled(isBusy)
                if isBusy {
                    ProgressView()
                        .controlSize(.small)
                        .accessibilityLabel("Working on \(node.name)")
                }
            }
        }
    }

    @ViewBuilder
    private func controlButtons(_ control: @escaping (SessionTaskAction, RunNode) -> Void) -> some View {
        if node.status == .interrupted {
            Button { control(.resume, node) } label: {
                Label("Resume", systemImage: "play.fill")
            }
            .buttonStyle(QuestionCardButtonStyle(kind: .primary))
            .accessibilityLabel("Resume \(node.name)")
            .accessibilityHint("Continues the agent where it stopped.")
        } else {
            Button { control(.pause, node) } label: {
                Label("Pause", systemImage: "pause.fill")
            }
            .buttonStyle(QuestionCardButtonStyle(kind: .quiet))
            .accessibilityLabel("Pause \(node.name)")
            .accessibilityHint("Stops its current turn. You can resume it later.")
            Button { control(.stop, node) } label: {
                Label("Stop", systemImage: "stop.fill")
            }
            .buttonStyle(QuestionCardButtonStyle(kind: .destructive))
            .accessibilityLabel("Stop \(node.name)")
            .accessibilityHint("Ends the agent's run for good.")
        }
    }

    @ViewBuilder
    private var footer: some View {
        let subtree = node.subtreeSpend
        let spend: (Double?, Int) = isRoot ? (subtree.cost, subtree.tokens) : (node.cost, node.tokens)
        let money = RunFormat.spend(cost: spend.0, tokens: spend.1)
        let elapsed = node.elapsed(now: now).flatMap { $0 >= 1 ? RunFormat.elapsed($0) : nil }
        if money != nil || elapsed != nil {
            HStack(spacing: 10) {
                if let money { Text(money) }
                if let elapsed { Text(elapsed).monospacedDigit() }
            }
            .font(.caption)
            .foregroundColor(Color("TextTertiary"))
        }
    }

    private var failureBox: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(node.error ?? "It stopped with an error and gave no reason.")
                .font(.footnote)
                .foregroundColor(Color("TextPrimary"))
                .fixedSize(horizontal: false, vertical: true)
            HStack(spacing: 8) {
                Button("Dismiss") {
                    withAnimation(.easeInOut(duration: 0.15)) { showsFailure = false }
                }
                .buttonStyle(QuestionCardButtonStyle(kind: .quiet))
                if let onRetry {
                    Button("Retry") { onRetry(node) }
                        .buttonStyle(QuestionCardButtonStyle(kind: .primary))
                }
            }
        }
        .padding(10)
        .background(Color.orange.opacity(0.08))
        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
    }
}
