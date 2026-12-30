import SwiftUI

/// Every team and bot that is about to be made, by name, before any of them is.
/// Create in Set up, beside 3D and on a team's page all end here (web CreateConfirm.tsx).
struct CompanyConfirmView: View {
    enum Target: Hashable { case company, team(String) }
    let target: Target
    @ObservedObject private var store = CompanyStore.shared
    @ObservedObject private var bots = BotModeStore.shared
    @Environment(\.dismiss) private var dismiss
    /// The bots of the account, asked when this opens. Nothing can be made until they are known.
    @State private var account: [CompanyAccountBot]?
    @State private var bad: String?
    @State private var round = 0
    /// Counted once: it packs the whole record.
    @State private var fits = true

    private var plan: [CompanyPlan] {
        if case .team(let id) = target { return store.plan(for: id).map { [$0] } ?? [] }
        return store.plan
    }

    var body: some View {
        let plan = plan, rows = CompanyFilled.all(plan, crew: store.crews, account: account ?? [], answers: store.draft.same)
        let count = CompanyFilled.count(rows)
        NavigationStack {
            List {
                Section {
                    Text(summary(plan.count, count)).foregroundStyle(Color("TextPrimary")).companyRow()
                    if !leaves.isEmpty {
                        CompanyNote("\(leaves.joined(separator: ", ")) \(leaves.count == 1 ? "leaves" : "leave") your company. The bots stay in your account.").companyRow()
                    }
                    if plan.isEmpty { CompanyNote("No team is on, so no bot is made. You can add teams later in People and teams.").companyRow() }
                    if account != nil, count.open == 0, count.all > 0, count.fresh == 0 {
                        Label("All of these bots are there already. Nothing new is made.", systemImage: "checkmark").font(.subheadline).companyRow()
                    }
                }
                ForEach(plan) { team in
                    Section {
                        ForEach(rows.filter { $0.team == team.id }) { row($0) }
                    } header: {
                        HStack {
                            Text(team.name)
                            Spacer()
                            Text(companyCount(team.places.count, "bot"))
                        }
                    }
                }
            }
            .companyList(title(plan))
            .navigationBarTitleDisplayMode(.inline)
            .safeAreaInset(edge: .bottom, spacing: 0) { foot(count) }
        }
        .presentationDetents([.large])
        .presentationDragIndicator(.visible)
        .task(id: round) {
            bad = nil
            do { account = try await store.accountBots() } catch is CancellationError {} catch { bad = CompanyProblem.text(error) }
        }
        .task(id: plan.map { "\($0.id):\($0.places.count)" }) { fits = store.fits(plan) }
    }

    private func title(_ plan: [CompanyPlan]) -> String {
        guard case .company = target else { return "Make \(plan.first?.name ?? "its bots")?" }
        let name = store.draft.name
        return "\(store.isMade ? "Update" : "Create") \(name.isEmpty ? "your company" : name)?"
    }

    private func summary(_ teams: Int, _ n: CompanyFilled.Count) -> String {
        let all = "\(companyCount(teams, "team")), \(companyCount(n.all, "bot"))."
        return account == nil ? all : "\(all) \(n.fresh) new, \(n.reused) you already have\(n.open > 0 ? ", \(n.open) to choose" : "")."
    }

    /// Teams that are in the company now and would not be any more.
    private var leaves: [String] {
        guard case .company = target, store.isMade else { return [] }
        let stay = Set(plan.map(\.id))
        return store.joined.filter { !stay.contains($0) }.compactMap({ store.team($0) }).map(store.teamName)
    }

    private func row(_ p: CompanyFilled) -> some View {
        HStack(alignment: .top, spacing: 12) {
            if let id = p.bot?.id, let bot = bots.bot(id) {
                BotAvatarView(bot: bot, size: 32).accessibilityHidden(true)
            } else {
                CompanyArt(art: p.place.art)
            }
            VStack(alignment: .leading, spacing: 8) {
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    CompanyText(title: p.place.name, detail: [p.place.isLead ? "Leads" : nil, account == nil ? nil : about(p)].compactMap { $0 }.joined(separator: ". "))
                    Spacer(minLength: 8)
                    if account != nil, p.fill == .new || p.fill == .use, store.draft.same[p.id] != nil {
                        Button("Change") { say(p, nil) }.buttonStyle(.borderless).accessibilityLabel("Change what you chose for \(p.place.name)")
                    }
                }
                if account != nil, p.fill == .clash || p.fill == .gone { choices(p) }
            }
        }
        .frame(minHeight: 36)
        .companyRow()
    }

    private func about(_ p: CompanyFilled) -> String {
        switch p.fill {
        case .new: return "New"
        case .kept: return "Already made"
        case .use: return p.bot.map { $0.name == p.place.name ? "Your bot, as it is" : "Your bot \($0.name), as it is" } ?? "Your bot, as it is"
        case .clash: return p.isTwinBusy ? "You already have a bot called \(p.place.name), and it has another place." : "You already have a bot called \(p.place.name)."
        case .gone: return "The bot you picked for this is not in your account any more."
        }
    }

    private func choices(_ p: CompanyFilled) -> some View {
        // Under each other when large text leaves no room for one row.
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 10) { buttons(p) }
            VStack(alignment: .leading, spacing: 8) { buttons(p) }
        }
        .buttonStyle(.bordered)
        .padding(.bottom, 4)
    }

    @ViewBuilder private func buttons(_ p: CompanyFilled) -> some View {
        if p.fill == .clash, !p.isTwinBusy, let twin = p.twin {
            Button("Use it") { say(p, twin.id) }.accessibilityLabel("Use your bot \(p.place.name)")
        }
        Button("Make a new one") { say(p, "new") }.accessibilityLabel("Make a new bot for \(p.place.name)")
    }

    private func say(_ p: CompanyFilled, _ what: String?) {
        Haptics.selection()
        store.change { $0.answer(p.id, what) }
    }

    private func foot(_ n: CompanyFilled.Count) -> some View {
        VStack(spacing: 10) {
            Group {
                if let bad {
                    Text(bad).foregroundStyle(Theme.statusError)
                } else if account == nil {
                    HStack(spacing: 8) { ProgressView(); Text("Looking through the bots you have") }
                } else if !fits {
                    Text("This is more than your account can keep. Turn a team off, or remove a document you don’t need.").foregroundStyle(Theme.statusError)
                } else {
                    Text(n.open == 0 ? "Nothing starts until you give it work." : n.open == 1 ? "Choose what to do with one bot first." : "Choose what to do with \(n.open) bots first.")
                }
            }
            .font(.footnote)
            .foregroundStyle(Color("TextSecondary"))
            .multilineTextAlignment(.center)
            .fixedSize(horizontal: false, vertical: true)
            HStack(spacing: 12) {
                Button { dismiss() } label: { Text("Not yet").frame(maxWidth: .infinity) }.buttonStyle(.bordered)
                if bad != nil {
                    Button { round += 1 } label: { Text("Try again").foregroundStyle(Color("BgPrimary")).frame(maxWidth: .infinity) }.buttonStyle(.borderedProminent)
                } else {
                    let isReady = account != nil && n.open == 0 && fits
                    Button(action: go) { Text(verb(n)).foregroundStyle(isReady ? Color("BgPrimary") : Color("TextSecondary")).frame(maxWidth: .infinity) }
                        .buttonStyle(.borderedProminent).disabled(!isReady)
                }
            }
            .controlSize(.large)
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
        .frame(maxWidth: .infinity)
        .background(Color("BgPrimary"))
        .overlay(alignment: .top) { Divider() }
    }

    private func verb(_ n: CompanyFilled.Count) -> String {
        if case .team(let id) = target { return store.missing(id).count == 1 ? "Make it" : "Make them" }
        return store.isMade ? "Update" : "Create"
    }

    private func go() {
        Haptics.medium()
        dismiss()
        switch target {
        case .company: store.build()
        case .team(let id): if let plan = store.plan(for: id) { Task { await store.makeTeam(plan) } }
        }
    }
}
