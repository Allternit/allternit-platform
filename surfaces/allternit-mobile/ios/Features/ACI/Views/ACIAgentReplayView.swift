import SwiftUI
import UIKit

/// Replay sheet: scrub the steps of one run with a slider or Previous / Next.
/// Thumbnails come with the step list (no auth call per step).
struct ACIAgentReplayView: View {
    let agent: ComputerAgent
    /// Loads the steps; the default asks the registry.
    var loadSteps: (ComputerAgent) async throws -> [ComputerHistoryStep] = { agent in
        try await ComputerAgentsClient.shared.steps(runId: agent.runId).steps
    }

    @Environment(\.dismiss) private var dismiss
    @State private var steps: [ComputerHistoryStep] = []
    @State private var index = 0
    @State private var phase: Phase = .loading
    private enum Phase { case loading, ready, failed }

    private var current: ComputerHistoryStep? { steps.indices.contains(index) ? steps[index] : nil }

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Replay").font(.system(size: 17, weight: .semibold)).foregroundColor(Color("TextPrimary"))
                    Text([agent.displayName, agent.app].compactMap { $0 }.joined(separator: " · "))
                        .font(.system(size: 13)).foregroundColor(Color("TextSecondary")).lineLimit(1)
                }
                Spacer()
                Button { dismiss() } label: {
                    Image(systemName: "xmark").font(.system(size: 14, weight: .medium))
                        .foregroundColor(Color("TextPrimary"))
                        .frame(width: 44, height: 44)
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Close")
            }
            .padding(.horizontal, 16).padding(.top, 12)

            switch phase {
            case .loading:
                note("Loading steps…")
            case .failed:
                VStack(spacing: 8) {
                    note("Couldn't load the steps.")
                    ACIPillButton(title: "Try again") { Task { await load() } }
                }
            case .ready where steps.isEmpty:
                note("This run has no recorded steps.")
            case .ready:
                content
            }
            Spacer(minLength: 0)
        }
        .background(Color("BgPrimary").ignoresSafeArea())
        .task { await load() }
    }

    private var content: some View {
        VStack(alignment: .leading, spacing: 14) {
            ZStack {
                Color("FillNeutral")
                if let data = current?.thumbnailData, let img = UIImage(data: data) {
                    Image(uiImage: img).resizable().scaledToFit()
                } else {
                    Text("No screen for this step").font(.system(size: 13)).foregroundColor(Color("TextSecondary"))
                }
            }
            .aspectRatio(16.0 / 10.0, contentMode: .fit)
            .clipShape(RoundedRectangle(cornerRadius: 12))
            .overlay(RoundedRectangle(cornerRadius: 12).stroke(Color("BorderSubtle"), lineWidth: 1))

            Text("Step \(index + 1) of \(steps.count) · \(current?.label ?? "")")
                .font(.system(size: 14))
                .foregroundColor(Color("TextPrimary"))
                .lineLimit(2)
                .frame(maxWidth: .infinity, alignment: .leading)

            HStack(spacing: 12) {
                stepButton("chevron.left", label: "Previous step", enabled: index > 0) { index -= 1 }
                Slider(value: Binding(get: { Double(index) }, set: { let v = Int($0.rounded()); if v != index { Haptics.selection(); index = v } }),
                       in: 0...Double(max(steps.count - 1, 1)), step: 1)
                    .tint(Color("TextPrimary"))
                    .disabled(steps.count < 2)
                    .accessibilityLabel("Step")
                    .accessibilityValue("\(index + 1) of \(steps.count)")
                stepButton("chevron.right", label: "Next step", enabled: index < steps.count - 1) { index += 1 }
            }
        }
        .padding(16)
    }

    private func stepButton(_ icon: String, label: String, enabled: Bool, _ action: @escaping () -> Void) -> some View {
        Button {
            Haptics.light()
            action()
        } label: {
            Image(systemName: icon).font(.system(size: 14, weight: .semibold))
                .foregroundColor(Color("TextPrimary"))
                .frame(width: 44, height: 44)
                .background(Circle().fill(Color("FillNeutral")))
        }
        .buttonStyle(.plain)
        .disabled(!enabled)
        .opacity(enabled ? 1 : 0.4)
        .accessibilityLabel(label)
    }

    private func note(_ text: String) -> some View {
        Text(text).font(.system(size: 14)).foregroundColor(Color("TextSecondary"))
            .multilineTextAlignment(.center).frame(maxWidth: .infinity).padding(.vertical, 40)
    }

    private func load() async {
        phase = .loading
        do {
            steps = try await loadSteps(agent)
            index = max(steps.count - 1, 0)
            phase = .ready
        } catch {
            phase = .failed
        }
    }
}
