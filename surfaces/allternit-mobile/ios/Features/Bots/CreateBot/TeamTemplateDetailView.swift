import SwiftUI

/// Starts a team template (project, bots, plan threads, paused routines).
/// The implementation lands with the "start a team" step; the detail view only
/// shows its button when a starter is passed in, so nothing unfinished ships.
protocol TeamTemplateStarter: Sendable {
    func start(_ template: MeetTeamTemplate, brief: String) async throws
}

/// One team template: what it is, its bots, the plan in order, routines in
/// plain words, and the budget.
struct TeamTemplateDetailView: View {
    let template: MeetTeamTemplate
    var starter: TeamTemplateStarter? = nil

    @Environment(\.dismiss) private var dismiss
    @State private var starting = false
    @State private var startError: String?
    @State private var brief = ""
    private var briefReady: Bool { !brief.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }

    private var botNames: [String] {
        let templates = MeetBotCatalog.shared.templates
        return template.bots.map { id in templates.first(where: { $0.id == id })?.name ?? id }
    }

    private func botName(_ id: String) -> String {
        MeetBotCatalog.shared.templates.first(where: { $0.id == id })?.name ?? id
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 22) {
                VStack(alignment: .leading, spacing: 6) {
                    Text(template.title)
                        .font(.system(size: 22, weight: .semibold))
                        .foregroundColor(Color("TextPrimary"))
                    Text(template.description)
                        .font(.system(size: 14))
                        .foregroundColor(Color("TextSecondary"))
                }

                section("Bots") {
                    ForEach(botNames, id: \.self) { name in
                        row(name)
                    }
                }

                section("Plan") {
                    ForEach(Array(template.plan.enumerated()), id: \.element.id) { index, step in
                        VStack(alignment: .leading, spacing: 3) {
                            Text("\(index + 1). \(step.title)")
                                .font(.system(size: 14, weight: .medium))
                                .foregroundColor(Color("TextPrimary"))
                            Text(botName(step.bot) + (step.approvalGate ? " · you approve before it continues" : ""))
                                .font(.system(size: 12))
                                .foregroundColor(Color("TextSecondary"))
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(12)
                        .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Color("FillNeutral")))
                        .accessibilityElement(children: .combine)
                    }
                }

                if !template.routines.isEmpty {
                    section("Routines") {
                        ForEach(template.routines) { routine in
                            VStack(alignment: .leading, spacing: 3) {
                                Text(routine.label)
                                    .font(.system(size: 14, weight: .medium))
                                    .foregroundColor(Color("TextPrimary"))
                                Text(when(routine))
                                    .font(.system(size: 12))
                                    .foregroundColor(Color("TextSecondary"))
                            }
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding(12)
                            .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Color("FillNeutral")))
                            .accessibilityElement(children: .combine)
                        }
                        Text("Routines are installed paused. You turn them on.")
                            .font(.system(size: 12))
                            .foregroundColor(Color("TextTertiary"))
                    }
                }

                if let budget = template.budgetUsd {
                    section("Budget") {
                        row(String(format: "Up to $%.2f per run", budget))
                    }
                }

                if let startError {
                    Text(startError)
                        .font(.system(size: 13))
                        .foregroundColor(.red)
                }

                if starter != nil {
                    section("What should this team work on?") {
                        ZStack(alignment: .topLeading) {
                            if brief.isEmpty {
                                Text(template.exampleGoal)
                                    .font(.system(size: 14))
                                    .foregroundColor(Color("TextTertiary"))
                                    .padding(.horizontal, 17).padding(.vertical, 20)
                                    .allowsHitTesting(false)
                                    .accessibilityHidden(true)
                            }
                            TextEditor(text: $brief)
                                .font(.system(size: 14))
                                .foregroundColor(Color("TextPrimary"))
                                .scrollContentBackground(.hidden)
                                .padding(8)
                                .frame(minHeight: 96)
                                .accessibilityLabel("What should this team work on?")
                        }
                        .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Color("FillNeutral")))
                    }
                }

                if let starter {
                    Button {
                        starting = true
                        startError = nil
                        Task {
                            do {
                                try await starter.start(template, brief: brief)
                                starting = false
                                dismiss()
                            } catch {
                                starting = false
                                startError = error.localizedDescription
                            }
                        }
                    } label: {
                        HStack(spacing: 6) {
                            if starting { ProgressView().controlSize(.small) }
                            Text(starting ? "Starting…" : "Start this team")
                                .font(.system(size: 15, weight: .semibold))
                        }
                        .foregroundColor(Color("BgPrimary"))
                        .frame(maxWidth: .infinity, minHeight: 48)
                        .background(Capsule().fill(Color("TextPrimary")))
                    }
                    .buttonStyle(.plain)
                    .disabled(starting || !briefReady)
                    .opacity(briefReady ? 1 : 0.5)
                }
            }
            .padding(20)
        }
        .background(Color("BgPrimary").edgesIgnoringSafeArea(.all))
        .navigationBarTitleDisplayMode(.inline)
    }

    private func when(_ routine: MeetTeamRoutine) -> String {
        if let cron = routine.cron, !cron.isEmpty {
            return CronWords.describe(type: "cron", expression: cron)
        }
        if let event = routine.event { return EventRoutine.label(event) }
        return "Manual"
    }

    private func row(_ text: String) -> some View {
        Text(text)
            .font(.system(size: 14))
            .foregroundColor(Color("TextPrimary"))
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(12)
            .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Color("FillNeutral")))
    }

    private func section<Content: View>(_ title: String, @ViewBuilder _ content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(title)
                .font(.system(size: 12, weight: .semibold))
                .foregroundColor(Color("TextSecondary"))
            content()
        }
    }
}
