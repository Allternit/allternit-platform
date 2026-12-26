import ActivityKit
import WidgetKit
import SwiftUI

/// Lock Screen banner + Dynamic Island presentation, driven by
/// `BotLiveActivityManager` in the main app target and by cloud-api pushes.
/// Option A, bot first: the focus bot (name, step, progress, "+N others");
/// when it needs the owner, the question, with Approve / Deny only for an
/// inline question and Open otherwise. Final layout comes with plan I10.
struct BotLiveActivityWidget: Widget {
    var body: some WidgetConfiguration {
        ActivityConfiguration(for: BotActivityAttributes.self) { context in
            LockScreenView(context: context)
                .activityBackgroundTint(Color("BgPanel"))
                .activitySystemActionForegroundColor(Color("TextPrimary"))
        } dynamicIsland: { context in
            DynamicIsland {
                DynamicIslandExpandedRegion(.leading) {
                    statusIcon(context: context, size: 34)
                }
                DynamicIslandExpandedRegion(.trailing) {
                    Text(countText(context: context))
                        .font(.caption)
                        .foregroundColor(.white)
                }
                DynamicIslandExpandedRegion(.center) {
                    if context.state.isLiveRun {
                        Text(context.state.liveLabel)
                            .font(.subheadline.weight(.semibold))
                            .foregroundColor(.white)
                            .multilineTextAlignment(.center)
                            .lineLimit(2)
                    }
                }
                DynamicIslandExpandedRegion(.bottom) {
                    if context.state.isLiveRun {
                        LiveRunAsk(state: context.state, onDark: true)
                    } else if context.state.question?.isEmpty == false {
                        QuestionView(state: context.state, onDark: true)
                    } else if let displayName = context.state.displayName, !displayName.isEmpty {
                        Text(Self.botLine(context.state, name: displayName))
                            .font(.caption)
                            .foregroundColor(.white.opacity(0.8))
                            .lineLimit(1)
                    } else {
                        Text(detailText(context: context))
                            .font(.system(.caption, design: .monospaced))
                            .foregroundColor(.white.opacity(0.8))
                            .lineLimit(1)
                    }
                }
            } compactLeading: {
                statusIcon(context: context, size: 18)
            } compactTrailing: {
                Text(context.state.isLiveRun ? context.state.liveCompact : countText(context: context))
                    .font(.caption2)
                    .foregroundColor(.white)
                    .lineLimit(1)
                    .accessibilityLabel(context.state.appNeedsTitle ?? (context.state.isLiveRun ? context.state.liveCompact : countText(context: context)))
            } minimal: {
                statusIcon(context: context, size: 16)
            }
        }
        .smallActivityFamilyIfAvailable()
    }

    private func countText(context: ActivityViewContext<BotActivityAttributes>) -> String {
        if context.state.attentionBotsCount > 0 {
            return "\(context.state.attentionBotsCount)"
        }
        return "\(context.state.activeBotsCount)"
    }

    private func detailText(context: ActivityViewContext<BotActivityAttributes>) -> String {
        if let label = context.state.activityLabel, !label.isEmpty {
            return label
        }
        return Self.statusLabel(context.state.status)
    }

    @ViewBuilder
    private func statusIcon(context: ActivityViewContext<BotActivityAttributes>, size: CGFloat) -> some View {
        let status = Self.effectiveStatus(context.state)
        let color = Self.statusColor(status)
        Image(systemName: Self.statusIconName(status))
            .font(.system(size: size * 0.55, weight: .semibold))
            .foregroundColor(color)
            .frame(width: size, height: size)
            .background(color.opacity(0.15))
            .clipShape(Circle())
            .accessibilityLabel(context.state.appNeedsTitle ?? Self.statusLabel(status))
    }

    /// A Live run maps onto the bot status vocabulary so icons and colours stay shared.
    fileprivate static func effectiveStatus(_ state: BotActivityAttributes.ContentState) -> String {
        guard state.isLiveRun else { return state.status }
        if state.appNeedsTitle != nil { return "waiting_approval" }
        switch state.liveState ?? "" {
        case "needs_you": return "waiting_approval"
        case "done": return "completed"
        case "error": return "failed"
        case "stopped": return "idle"
        case "listening": return "waiting_input"
        default: return "working"
        }
    }

    /// "Raven · Drafting the reply · +2 others"
    fileprivate static func botLine(_ state: BotActivityAttributes.ContentState, name: String) -> String {
        var parts = [name]
        if let step = state.step, !step.isEmpty { parts.append(step) }
        if let others = othersText(state) { parts.append(others) }
        return parts.joined(separator: " · ")
    }

    fileprivate static func othersText(_ state: BotActivityAttributes.ContentState) -> String? {
        guard let others = state.othersCount, others > 0 else { return nil }
        return others == 1 ? "+1 other" : "+\(others) others"
    }

    // MARK: - Status mapping (mirrors BotOperationalStatus in the app target)

    fileprivate static func statusLabel(_ status: String) -> String {
        switch status {
        case "idle": return "Idle"
        case "working": return "Working"
        case "waiting_input", "needs_input": return "Needs input"
        case "waiting_approval": return "Needs approval"
        case "blocked": return "Blocked"
        case "offline": return "Offline"
        case "degraded": return "Degraded"
        case "failed": return "Failed"
        case "completed": return "Completed"
        default: return status.capitalized
        }
    }

    fileprivate static func statusColor(_ status: String) -> Color {
        switch status {
        case "working": return .blue
        case "completed", "idle": return .green
        case "waiting_input", "needs_input", "waiting_approval", "blocked", "degraded": return .orange
        case "failed": return .red
        case "offline": return .gray
        default: return .gray
        }
    }

    fileprivate static func statusIconName(_ status: String) -> String {
        switch status {
        case "working": return "cpu"
        case "waiting_input", "needs_input": return "text.bubble"
        case "waiting_approval": return "hand.raised"
        case "blocked": return "exclamationmark.triangle"
        case "failed": return "xmark.octagon"
        case "completed": return "checkmark.circle"
        case "degraded": return "exclamationmark.triangle"
        case "offline": return "wifi.slash"
        default: return "cpu"
        }
    }
}

private struct LockScreenView: View {
    let context: ActivityViewContext<BotActivityAttributes>

    var body: some View {
        HStack(spacing: 12) {
            let status = BotLiveActivityWidget.effectiveStatus(context.state)
            let color = BotLiveActivityWidget.statusColor(status)
            Image(systemName: BotLiveActivityWidget.statusIconName(status))
                .font(.system(size: 22, weight: .semibold))
                .foregroundColor(color)
                .frame(width: 40, height: 40)
                .background(color.opacity(0.15))
                .clipShape(Circle())

            VStack(alignment: .leading, spacing: 2) {
                if context.state.isLiveRun {
                    Text(context.state.liveLabel)
                        .font(.system(.subheadline, design: .monospaced))
                        .foregroundColor(Color("TextPrimary"))
                        .lineLimit(2)
                    LiveRunAsk(state: context.state, onDark: false)
                } else if context.state.question?.isEmpty == false {
                    if let displayName = context.state.displayName, !displayName.isEmpty {
                        Text(displayName)
                            .font(.system(.subheadline, design: .monospaced))
                            .foregroundColor(Color("TextPrimary"))
                            .lineLimit(1)
                    }
                    QuestionView(state: context.state, onDark: false)
                } else if let displayName = context.state.displayName, !displayName.isEmpty {
                    Text(displayName)
                        .font(.system(.subheadline, design: .monospaced))
                        .foregroundColor(Color("TextPrimary"))
                        .lineLimit(1)
                    Text(focusSubtitle)
                        .font(.caption)
                        .foregroundColor(Color("TextSecondary"))
                        .lineLimit(1)
                    if let progress = context.state.progress {
                        LiveMarkerLine(progress: progress, start: "Start", end: "Done",
                                       tint: BotLiveActivityWidget.statusColor(context.state.status))
                    }
                } else {
                    Text(BotLiveActivityWidget.statusLabel(context.state.status))
                        .font(.system(.subheadline, design: .monospaced))
                        .foregroundColor(Color("TextPrimary"))
                        .lineLimit(1)

                    let subtitle = subtitleText
                    Text(subtitle)
                        .font(.caption)
                        .foregroundColor(Color("TextSecondary"))
                        .lineLimit(1)
                }
            }

            Spacer(minLength: 0)
        }
        .padding(16)
    }

    /// Focus bot: its step (or status) and "+N others".
    private var focusSubtitle: String {
        var parts: [String] = []
        if let step = context.state.step, !step.isEmpty {
            parts.append(step)
        } else {
            parts.append(BotLiveActivityWidget.statusLabel(context.state.status))
        }
        if let others = BotLiveActivityWidget.othersText(context.state) { parts.append(others) }
        return parts.joined(separator: " · ")
    }

    private var subtitleText: String {
        var parts: [String] = []
        if context.state.activeBotsCount == 1 {
            parts.append("1 bot active")
        } else {
            parts.append("\(context.state.activeBotsCount) bots active")
        }
        if context.state.pendingApprovalsCount > 0 {
            parts.append("\(context.state.pendingApprovalsCount) pending approval")
        }
        if let label = context.state.activityLabel, !label.isEmpty {
            parts.append(label)
        }
        return parts.joined(separator: " · ")
    }
}

/// The focus bot needs the owner. Approve / Deny run in the app process as
/// `LiveActivityIntent`s (they ask for unlock first); without an inline
/// question the generic line and Open (`allternit://inbox/<id>`) show.
private struct QuestionView: View {
    let state: BotActivityAttributes.ContentState
    let onDark: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(state.question ?? "")
                .font(.caption)
                .foregroundColor(onDark ? .white.opacity(0.9) : Color("TextPrimary"))
                .lineLimit(3)
            HStack(spacing: 8) {
                if state.showsInlineDecision, let inboxId = state.inboxId {
                    Button(intent: ApproveFromLiveActivityIntent(
                        inboxId: inboxId, runtimeId: state.runtimeId, contentHash: state.contentHash
                    )) {
                        Text("Approve").font(.caption.weight(.semibold))
                    }
                    .tint(.green)
                    Button(intent: DenyFromLiveActivityIntent(
                        inboxId: inboxId, runtimeId: state.runtimeId, contentHash: state.contentHash
                    )) {
                        Text("Deny").font(.caption.weight(.semibold))
                    }
                    .tint(.red)
                } else if let url = state.inboxURL {
                    Link(destination: url) {
                        Text("Open").font(.caption.weight(.semibold))
                    }
                }
            }
            .buttonStyle(.bordered)
        }
    }
}

/// Allternit Live: the open ask with Send / Edit. The buttons are App
/// Intents; Send answers the oldest open item through the `answer` command
/// (the server still gates send, delete and pay). Only the relay fields are
/// read: the first needs-you title and the counts.
private struct LiveRunAsk: View {
    let state: BotActivityAttributes.ContentState
    let onDark: Bool

    var body: some View {
        VStack(spacing: 6) {
            if state.liveNeedsYou, let title = state.needsYouTitle, !title.isEmpty {
                Text(title)
                    .font(.caption)
                    .foregroundColor(onDark ? .white.opacity(0.9) : Color("TextPrimary"))
                    .multilineTextAlignment(.center)
                    .lineLimit(3)
                    .frame(maxWidth: .infinity)
                if let runId = state.liveRunId {
                    HStack(spacing: 8) {
                        Button(intent: SendNeedsYouIntent(runId: runId, expectedTitle: title)) {
                            Text("Send").font(.caption.weight(.semibold))
                        }
                        .tint(.green)
                        Button(intent: EditNeedsYouIntent(runId: runId)) {
                            Text("Edit").font(.caption.weight(.semibold))
                        }
                    }
                    .buttonStyle(.bordered)
                }
            } else if state.appNeedsTitle == nil, state.liveState == "working" || state.liveState == "away" {
                Text(state.liveLabel)
                    .font(.caption)
                    .foregroundColor(onDark ? .white.opacity(0.8) : Color("TextSecondary"))
            }
        }
        .frame(maxWidth: .infinity)
    }
}

extension WidgetConfiguration {
    /// Apple Watch Smart Stack / CarPlay (`.small`) on iOS 18 and later.
    /// SE-0360 lets the two branches return different opaque types.
    func smallActivityFamilyIfAvailable() -> some WidgetConfiguration {
        if #available(iOS 18.0, *) {
            return self.supplementalActivityFamilies([.small])
        } else {
            return self
        }
    }
}


/// Start label, a line, a marker at the progress, end label. The marker moves with each content-state
/// update. No time left: the activity carries no estimate, so none is shown.
struct LiveMarkerLine: View {
    let progress: Double
    let start: String
    let end: String
    let tint: Color

    var body: some View {
        let p = min(max(progress, 0), 1)
        VStack(spacing: 2) {
            GeometryReader { geo in
                ZStack(alignment: .leading) {
                    Capsule().fill(tint.opacity(0.25)).frame(height: 3)
                    Capsule().fill(tint).frame(width: geo.size.width * p, height: 3)
                    Circle().fill(tint)
                        .frame(width: 9, height: 9)
                        .offset(x: max(0, geo.size.width - 9) * p)
                }
                .frame(maxHeight: .infinity)
            }
            .frame(height: 10)
            HStack {
                Text(start)
                Spacer(minLength: 4)
                Text(end)
            }
            .font(.system(size: 10))
            .foregroundColor(Color("TextSecondary"))
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Progress \(Int((p * 100).rounded())) percent")
    }
}
