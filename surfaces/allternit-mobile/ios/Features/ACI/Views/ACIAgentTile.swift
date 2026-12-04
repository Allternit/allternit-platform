import SwiftUI
import UIKit

/// One agent on the Agents wall (PLAN pick P3): a header with the avatar, bot,
/// "app · computer", a status dot and word, and Stop; the last screen with one
/// cursor marker; the step line below. A finished tile keeps its last frame and
/// offers Replay.
struct ACIAgentTile: View {
    let agent: ComputerAgent
    var cursor: ComputerAgentCursor? = nil
    var isStopping = false
    var onStop: () -> Void = {}
    var onReplay: () -> Void = {}
    /// "Take over" on the needs-you banner (the existing take-control call).
    var onTakeOver: () -> Void = {}
    var isTakingOver = false
    /// Loads the frame; the default asks the registry (auth needed, so never AsyncImage).
    var loadFrame: (ComputerAgent) async -> Data? = { agent in
        try? await ComputerAgentsClient.shared.frame(runId: agent.runId, width: 480)
    }

    @State private var image: UIImage? = nil
    @State private var frameLoaded = false

    var body: some View {
        VStack(spacing: 0) {
            header
            if agent.status == .needsYou { needsYouBanner }
            frame
            Text(stepLine)
                .font(.system(size: 13))
                .foregroundColor(Color("TextSecondary"))
                .lineLimit(1)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 12)
                .frame(height: 36)
        }
        .background(Color.white.opacity(0.001))
        .background(Color("BgPanel"))
        .clipShape(RoundedRectangle(cornerRadius: 14))
        .overlay(RoundedRectangle(cornerRadius: 14).stroke(Color("BorderSubtle"), lineWidth: 1))
        .accessibilityElement(children: .contain)
        // A new frameStepId means a new screen.
        .task(id: agent.frameStepId) { await reloadFrame() }
    }

    // MARK: Header

    private var header: some View {
        HStack(spacing: 8) {
            Text(String(agent.displayName.prefix(1)).uppercased())
                .font(.system(size: 12, weight: .semibold))
                .foregroundColor(.white)
                .frame(width: 24, height: 24)
                .background(Circle().fill(avatarColor))
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 1) {
                Text(agent.displayName)
                    .font(.system(size: 14, weight: .semibold))
                    .foregroundColor(Color("TextPrimary"))
                    .lineLimit(1)
                Text(whereLine)
                    .font(.system(size: 12))
                    .foregroundColor(Color("TextSecondary"))
                    .lineLimit(1)
            }
            Spacer(minLength: 4)
            HStack(spacing: 5) {
                Circle().fill(statusColor).frame(width: 8, height: 8)
                Text(statusWord)
                    .font(.system(size: 12))
                    .foregroundColor(Color("TextSecondary"))
                    .lineLimit(1)
                    .fixedSize()
            }
            .accessibilityElement(children: .combine)
            if agent.status.isActive {
                Button {
                    Haptics.medium()
                    onStop()
                } label: {
                    Text(isStopping ? "Stopping" : "Stop")
                        .font(.system(size: 13, weight: .medium))
                        .foregroundColor(Color("TextPrimary"))
                        .padding(.horizontal, 12)
                        .frame(minWidth: 44, minHeight: 32)
                        .background(Capsule().fill(Color("FillNeutral")))
                }
                .buttonStyle(.plain)
                .disabled(isStopping)
                .accessibilityLabel("Stop \(agent.displayName)")
            }
        }
        .padding(.horizontal, 12)
        .frame(minHeight: 48)
    }

    /// "Scout needs you · reason" with one Take over button (web tile, mockup b6_phone).
    private var needsYouBanner: some View {
        HStack(spacing: 8) {
            Text("\(agent.displayName) needs you" + (reasonText.map { " · \($0)" } ?? ""))
                .font(.system(size: 13, weight: .medium))
                .foregroundColor(Color("TextPrimary"))
                .lineLimit(2)
                .frame(maxWidth: .infinity, alignment: .leading)
            Button {
                Haptics.medium()
                onTakeOver()
            } label: {
                Text(isTakingOver ? "Taking over" : "Take over")
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundColor(.white)
                    .padding(.horizontal, 14)
                    .frame(minWidth: 44, minHeight: 36)
                    .background(Capsule().fill(PolishTokens.ink))
            }
            .buttonStyle(.plain)
            .disabled(isTakingOver)
            .accessibilityLabel("Take over from \(agent.displayName)")
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .background(Color("FillNeutral"))
    }

    private var reasonText: String? {
        guard let step = agent.step?.trimmingCharacters(in: .whitespacesAndNewlines), !step.isEmpty else { return nil }
        return step
    }

    // MARK: Frame

    private var frame: some View {
        ZStack {
            Color("FillNeutral")
            if let image {
                GeometryReader { geo in
                    ZStack(alignment: .topLeading) {
                        Image(uiImage: image)
                            .resizable()
                            .scaledToFill()
                            .frame(width: geo.size.width, height: geo.size.height)
                            .clipped()
                        if let cursor {
                            Image(systemName: "cursorarrow")
                                .font(.system(size: 18, weight: .bold))
                                .foregroundColor(Color("TextPrimary"))
                                .shadow(color: .white, radius: 1)
                                .position(x: geo.size.width * cursor.x + 6, y: geo.size.height * cursor.y + 8)
                                .accessibilityHidden(true)
                        }
                    }
                }
            } else {
                Text(frameLoaded ? "No screen yet" : "Waiting for the first screen")
                    .font(.system(size: 13))
                    .foregroundColor(Color("TextSecondary"))
            }
            if !agent.status.isActive, image != nil {
                VStack {
                    Spacer()
                    HStack(spacing: 8) {
                        Spacer()
                        Text("Last frame")
                            .font(.system(size: 11))
                            .foregroundColor(Color("TextSecondary"))
                            .padding(.horizontal, 8).frame(height: 24)
                            .background(Capsule().fill(Color("BgPanel")))
                        Button {
                            Haptics.light()
                            onReplay()
                        } label: {
                            Text("Replay")
                                .font(.system(size: 13, weight: .medium))
                                .foregroundColor(Color("TextPrimary"))
                                .padding(.horizontal, 12)
                                .frame(minWidth: 44, minHeight: 32)
                                .background(Capsule().fill(Color("BgPanel")))
                                .overlay(Capsule().stroke(Color("BorderSubtle"), lineWidth: 1))
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel("Replay \(agent.displayName)")
                    }
                    .padding(8)
                }
            }
        }
        .aspectRatio(16.0 / 10.0, contentMode: .fit)
        .clipped()
        .overlay(Rectangle().fill(Color("BorderSubtle")).frame(height: 1), alignment: .top)
        .overlay(Rectangle().fill(Color("BorderSubtle")).frame(height: 1), alignment: .bottom)
    }

    // MARK: Text

    private var whereLine: String {
        [agent.app, agent.computerName].compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: " · ")
    }

    private var stepLine: String {
        guard let step = agent.step, !step.isEmpty else { return "Starting" }
        return agent.stepCount > 0 ? "Step \(agent.stepCount) · \(step)" : step
    }

    private var statusWord: String {
        switch agent.status {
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
        switch agent.status {
        case .working: return Theme.statusSuccess
        case .needsYou, .paused: return Theme.statusWarning
        case .failed: return Theme.statusError
        case .stopped, .done, .unknown: return Color("TextTertiary")
        }
    }

    private var avatarColor: Color {
        let palette: [Color] = [Color(hex: "#D97706"), Color(hex: "#6D5BD0"), Color(hex: "#0E7490"), Color(hex: "#BE185D")]
        return palette[abs(agent.displayName.hashValue) % palette.count]
    }

    private func reloadFrame() async {
        let data = await loadFrame(agent)
        if let data, let img = UIImage(data: data) { image = img }
        frameLoaded = true
    }
}
