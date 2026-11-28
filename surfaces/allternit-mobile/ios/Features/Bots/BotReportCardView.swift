import SwiftUI

/// "Report card · last 30 days" on a bot's page (web: BotReportCard.tsx).
/// Counts come from `GET /api/v1/bots/:id/report-card`. It shows time to
/// decision and review rounds only, never "time spent reviewing" (D2).
/// A 404 means the route is not deployed yet, so nothing renders.

struct BotReportCardData: Decodable, Sendable, Equatable {
    struct PRs: Decodable, Sendable, Equatable {
        let opened: Int
        let merged: Int
        let closedUnmerged: Int
        let open: Int
    }
    struct Runs: Decodable, Sendable, Equatable {
        let completed: Int
        let failed: Int
    }
    struct Item: Decodable, Sendable, Equatable, Identifiable {
        let repo: String
        let number: Int
        let url: String
        let state: String
        let openedAt: String?
        let decidedAt: String?
        var id: String { "\(repo)#\(number)" }
    }

    let windowDays: Int
    let prs: PRs
    let medianHoursToDecision: Double?
    let reviewRounds: Double?
    let runs: Runs
    let items: [Item]
}

enum BotReportCardRules {
    /// True when the bot has a GitHub connector or a GitHub capability.
    static func canOpenPrs(_ bot: AgentRecord) -> Bool {
        bot.connectorBindings.contains { $0.provider.localizedCaseInsensitiveContains("github") }
    }

    /// Show only if the bot can open PRs or already opened one.
    static func isVisible(canOpenPrs: Bool, prsOpened: Int) -> Bool {
        canOpenPrs || prsOpened > 0
    }

    static func decisionTime(hours: Double?) -> String {
        guard let hours, hours.isFinite else { return "No decisions yet" }
        if hours < 1 { return "under an hour" }
        if hours < 48 { return "about \(Int(hours.rounded())) h" }
        return "about \(Int((hours / 24).rounded())) days"
    }

    static func reviewRounds(_ rounds: Double?) -> String {
        guard let rounds else { return "None yet" }
        return "\((rounds * 10).rounded() / 10) on average"
    }

    static func stateLabel(_ state: String) -> String {
        switch state {
        case "merged": return "Merged"
        case "closed": return "Closed"
        default: return "Open"
        }
    }
}

@MainActor
final class BotReportCardModel: ObservableObject {
    enum Phase { case loading, hidden, failed, ready(BotReportCardData) }
    @Published private(set) var phase: Phase = .loading

    func load(botId: String, days: Int = 30) async {
        phase = .loading
        do {
            if let data = try await BotEventsClient.shared.fetchReportCard(botId: botId, days: days) {
                phase = .ready(data)
            } else {
                phase = .hidden
            }
        } catch is CancellationError {
        } catch {
            phase = .failed
        }
    }
}

struct BotReportCardSection: View {
    let bot: AgentRecord
    @StateObject private var model = BotReportCardModel()
    @Environment(\.openURL) private var openURL

    private let days = 30

    var body: some View {
        content
            .task { await model.load(botId: bot.id, days: days) }
    }

    @ViewBuilder
    private var content: some View {
        switch model.phase {
        case .hidden:
            EmptyView()
        case .ready(let data) where !BotReportCardRules.isVisible(canOpenPrs: BotReportCardRules.canOpenPrs(bot), prsOpened: data.prs.opened):
            EmptyView()
        default:
            VStack(alignment: .leading, spacing: 6) {
                Text("Report card · last \(days) days")
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundColor(Color("TextSecondary"))
                    .padding(.horizontal, 14)
                VStack(alignment: .leading, spacing: 0) { card }
                    .padding(14)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(RoundedRectangle(cornerRadius: 16).fill(Color("BgPanel")))
                    .overlay(RoundedRectangle(cornerRadius: 16).stroke(Color("BorderSubtle")))
                    .padding(.horizontal, 14)
            }
        }
    }

    @ViewBuilder
    private var card: some View {
        switch model.phase {
        case .loading:
            statGrid([("PRs opened", "00"), ("Merged", "00"), ("Closed without merge", "00"), ("Still open", "00")])
                .redacted(reason: .placeholder)
                .accessibilityLabel("Loading report card")
        case .failed:
            HStack {
                Text("Could not load the report card.")
                    .font(.system(size: 13))
                    .foregroundColor(Color("TextSecondary"))
                Spacer(minLength: 8)
                Button("Retry") { Task { await model.load(botId: bot.id, days: days) } }
                    .font(.system(size: 13, weight: .medium))
                    .foregroundColor(Color("TextPrimary"))
                    .frame(minHeight: 44)
            }
        case .ready(let data) where data.prs.opened == 0:
            Text("No pull requests yet. Bots that open PRs show their numbers here.")
                .font(.system(size: 13))
                .foregroundColor(Color("TextSecondary"))
        case .ready(let data):
            statGrid([
                ("PRs opened", String(data.prs.opened)),
                ("Merged", String(data.prs.merged)),
                ("Closed without merge", String(data.prs.closedUnmerged)),
                ("Still open", String(data.prs.open)),
                ("Time to decision", BotReportCardRules.decisionTime(hours: data.medianHoursToDecision)),
                ("Review rounds", BotReportCardRules.reviewRounds(data.reviewRounds)),
                ("Routine runs", "\(data.runs.completed) completed, \(data.runs.failed) failed"),
            ])
            ForEach(data.items.prefix(5)) { pr in
                Divider().padding(.top, 8)
                Button {
                    if let url = URL(string: pr.url) { openURL(url) }
                } label: {
                    HStack(spacing: 8) {
                        Text("\(pr.repo) #\(pr.number)")
                            .font(.system(size: 14))
                            .foregroundColor(Color("TextPrimary"))
                            .lineLimit(1)
                        Spacer(minLength: 8)
                        Text(BotReportCardRules.stateLabel(pr.state))
                            .font(.system(size: 11.5, weight: .medium))
                            .foregroundColor(Color("TextSecondary"))
                            .padding(.horizontal, 8)
                            .padding(.vertical, 2)
                            .background(Capsule().fill(Color("BgPanel")))
                            .overlay(Capsule().stroke(Color("BorderSubtle")))
                    }
                    .frame(minHeight: 44)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("\(pr.repo) number \(pr.number), \(BotReportCardRules.stateLabel(pr.state))")
            }
        case .hidden:
            EmptyView()
        }
    }

    private func statGrid(_ stats: [(String, String)]) -> some View {
        LazyVGrid(columns: [GridItem(.flexible(), spacing: 8), GridItem(.flexible(), spacing: 8)], spacing: 8) {
            ForEach(Array(stats.enumerated()), id: \.offset) { _, stat in
                VStack(alignment: .leading, spacing: 2) {
                    Text(stat.0.uppercased())
                        .font(.system(size: 10.5, weight: .semibold))
                        .foregroundColor(Color("TextTertiary"))
                    Text(stat.1)
                        .font(.system(size: 15, weight: .medium))
                        .monospacedDigit()
                        .foregroundColor(Color("TextPrimary"))
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(RoundedRectangle(cornerRadius: 12).fill(Color("TextPrimary").opacity(0.05)))
            }
        }
    }
}
