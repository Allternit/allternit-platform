import SwiftUI

/// The computer variant of the chat's subagent row (Agents wall pick P9):
/// "Ada · Reminders (computer)", a live status from the Agents store, and Open.
/// When the child finished it also offers "Message from Ada (computer) ›",
/// which expands to the report back. Ports `computerSubagentRow` (web model.ts).
struct ACIComputerSubagentLine: View {
    let call: ToolCallRecord
    let isStreaming: Bool

    @ObservedObject private var store = ComputerAgentsStore.shared
    @State private var messageOpen = false

    private var runId: String? { call.computerRunId }
    private var agent: ComputerAgent? { runId.flatMap { store.agent(runId: $0) } }
    private var subtask: ACISubtaskEvent? { runId.flatMap { store.subtasks[$0] } }

    private var bot: String {
        if let n = agent?.agentName, !n.isEmpty { return n }
        return call.input["agent_name"] ?? call.input["bot"] ?? ""
    }

    private var app: String {
        if let a = agent?.app, !a.isEmpty { return a }
        return call.input["app"] ?? ""
    }

    private var title: String {
        let who = [bot.isEmpty ? "Computer agent" : bot, app].filter { !$0.isEmpty }.joined(separator: " · ")
        return "\(who) (computer)"
    }

    private var status: ComputerAgentStatus {
        if let agent { return agent.status }
        let failed = call.state == .failed || call.computerOutputStatus == "failed"
        if let subtask { return subtask.phase == .finished ? (failed ? .failed : .done) : .working }
        switch call.state {
        case .running: return isStreaming ? .working : .stopped
        case .failed: return .failed
        case .done: return call.computerOutputStatus == "failed" ? .failed : (call.computerOutputStatus == "escalated" ? .needsYou : .done)
        }
    }

    private var statusWord: String {
        switch status {
        case .working: return "Working"
        case .needsYou: return "Needs you"
        case .paused: return "Paused"
        case .stopped: return "Stopped"
        case .done: return "Done"
        case .failed: return "Failed"
        case .unknown: return "Unknown"
        }
    }

    private var statusColor: Color {
        switch status {
        case .working: return Theme.statusSuccess
        case .needsYou, .paused: return Theme.statusWarning
        case .failed: return Theme.statusError
        default: return Color("TextTertiary")
        }
    }

    private var stepLine: String {
        if let agent {
            let n = agent.stepCount > 0 ? "Step \(agent.stepCount) · " : ""
            if status == .stopped { return n + (agent.stopReason == "idle" ? "Stopped after sitting idle" : "Stopped by you") }
            let fallback = status == .done ? "Finished" : status == .failed ? "Could not finish" : (agent.stepCount > 0 ? "Working" : "Starting")
            return n + ((agent.step?.isEmpty == false ? agent.step : nil) ?? fallback)
        }
        let goal = (subtask?.goal ?? call.input["goal"] ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        if !goal.isEmpty { return String(goal.prefix(90)) }
        return status == .working ? "Starting" : statusWord
    }

    private var message: String? {
        for m in [subtask?.message, call.computerOutputMessage] {
            if let t = m?.trimmingCharacters(in: .whitespacesAndNewlines), !t.isEmpty { return t }
        }
        return nil
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 8) {
                Text(String((bot.isEmpty ? "C" : bot).prefix(1)).uppercased())
                    .font(.system(size: 10, weight: .semibold))
                    .foregroundColor(.white)
                    .frame(width: 18, height: 18)
                    .background(Circle().fill(PolishTokens.ink))
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 1) {
                    Text(title)
                        .font(.caption.weight(.medium))
                        .foregroundColor(Color("TextPrimary"))
                        .lineLimit(1)
                    Text(stepLine)
                        .font(.caption)
                        .foregroundColor(Color("TextSecondary"))
                        .lineLimit(1)
                }
                Spacer(minLength: 4)
                HStack(spacing: 5) {
                    Circle().fill(statusColor).frame(width: 7, height: 7)
                    Text(statusWord).font(.caption2).foregroundColor(Color("TextSecondary")).fixedSize()
                }
                .accessibilityElement(children: .combine)
                if let runId {
                    Button {
                        Haptics.light()
                        ACINavStore.shared.focusAgent(runId: runId)
                    } label: {
                        Text("Open")
                            .font(.system(size: 13, weight: .medium))
                            .foregroundColor(Color("TextPrimary"))
                            .padding(.horizontal, 12)
                            .frame(minWidth: 44, minHeight: 32)
                            .background(Capsule().fill(Color("FillNeutral")))
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Open \(title)")
                }
            }
            .frame(minHeight: 36)
            if status == .done || status == .failed, let message {
                Button {
                    withAnimation(.easeInOut(duration: 0.15)) { messageOpen.toggle() }
                } label: {
                    HStack(spacing: 4) {
                        Text("Message from \(bot.isEmpty ? "the agent" : bot) (computer)")
                            .font(.caption)
                            .foregroundColor(Color("TextSecondary"))
                        Image(systemName: "chevron.right")
                            .font(.system(size: 10, weight: .semibold))
                            .foregroundColor(Color("TextTertiary"))
                            .rotationEffect(.degrees(messageOpen ? 90 : 0))
                    }
                    .frame(minHeight: 32)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityHint(messageOpen ? "Hides the message" : "Shows the message")
                if messageOpen {
                    Text(message)
                        .font(.footnote)
                        .foregroundColor(Color("TextPrimary"))
                        .fixedSize(horizontal: false, vertical: true)
                        .padding(.horizontal, 12).padding(.vertical, 8)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(PolishTokens.neutralFill))
                }
            }
        }
        .padding(.leading, 6)
        .onAppear {
            store.retain()
            #if DEBUG
            if launchArgumentEnabled("AgentsWallChatOpen") { messageOpen = true }
            #endif
        }
        .onDisappear { store.release() }
    }
}
