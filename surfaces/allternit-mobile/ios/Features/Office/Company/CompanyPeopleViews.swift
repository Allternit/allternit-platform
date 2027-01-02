import SwiftUI

// MARK: - People

struct CompanyPeopleView: View {
    @ObservedObject private var store = CompanyStore.shared
    @State private var query = ""

    var body: some View {
        let rows = CompanyChart.rows(store.seats).filter { row in
            query.isEmpty || "\(row.seat.title) \(row.seat.who) \(row.seat.holder?.name ?? "")".localizedCaseInsensitiveContains(query)
        }
        List {
            Section {
                CompanyLink(to: .company(.now), title: "Right now", detail: "What every team is doing") { CompanyIcon(name: "waveform.path.ecg") }
                CompanyLink(to: .company(.teams), title: "Teams", detail: "\(store.joined.count) in your company") { CompanyIcon(name: "person.3") }
                CompanyLink(to: .company(.whoSaysYes), title: "Who says yes", detail: "Which questions come to whom") { CompanyIcon(name: "checklist") }
                CompanyLink(to: .company(.titles), title: "Titles", detail: "Every title a person or a bot can hold") { CompanyIcon(name: "person.text.rectangle") }
            }
            CompanyAddPerson()
            Section("Your people") {
                ForEach(rows, id: \.seat.id) { CompanySeatRow(seat: $0.seat, depth: query.isEmpty ? $0.depth : 0) }
                if rows.isEmpty { CompanyNote("Nobody by that name.").companyRow() }
            }
        }
        .companyList("People and teams")
        .searchable(text: $query, prompt: "Search people and bots")
    }
}

struct CompanySeatRow: View {
    let seat: CompanySeat
    var depth = 0

    var body: some View {
        CompanyLink(to: .company(.seat(seat.id)), title: seat.who, detail: seat.holder?.isBot == true ? "\(seat.title), bot" : seat.title) {
            CompanyFace(holder: seat.holder).padding(.leading, CGFloat(min(depth, 4)) * 16)
        }
    }
}

/// "Right now" in People and teams: every team, its bots and what each one does. 3D knows it as `map`.
struct CompanyNowView: View {
    @ObservedObject private var store = CompanyStore.shared
    @ObservedObject private var bots = BotModeStore.shared
    @State private var query = ""

    var body: some View {
        let teams = store.joined.compactMap({ store.team($0) }).filter { !store.bots(of: $0.id).isEmpty }
        let others = shown(bots.bots.filter { store.team(ofBot: $0.id) == nil })
        List {
            if teams.isEmpty {
                CompanyEmpty(art: .people, title: "No teams yet", message: "Your teams and their bots show up here.")
            }
            ForEach(teams) { team in
                let crew = store.bots(of: team.id)
                Section {
                    CompanyLink(to: .company(.team(team.id)), title: store.teamName(team),
                                detail: companyLeads(store.leadName(team), CompanyTeamView.helpers(team, crew))) { CompanyArt(art: team.art) }
                    ForEach(shown(crew)) { CompanyBotRow(bot: $0) }
                }
            }
            if !others.isEmpty {
                Section("Your other bots") { ForEach(others) { CompanyBotRow(bot: $0) } }
            }
        }
        .companyList("Right now")
        .searchable(text: $query, prompt: "Search bots")
        .refreshable { await CompanyTodayView.refresh() }
        .task {
            // Kept fresh while it is open, like Today.
            while !Task.isCancelled {
                await CompanyTodayView.refresh()
                try? await Task.sleep(for: .seconds(15))
            }
        }
    }

    private func shown(_ list: [AgentRecord]) -> [AgentRecord] {
        let q = query.trimmingCharacters(in: .whitespaces)
        return q.isEmpty ? list : list.filter { $0.botDisplayName.localizedCaseInsensitiveContains(q) }
    }
}

/// A bot and what it does now; opens its detail.
struct CompanyBotRow: View {
    let bot: AgentRecord
    @ObservedObject private var store = BotModeStore.shared

    var body: some View {
        CompanyLink(to: .company(.bot(bot.id)), title: bot.botDisplayName, detail: Self.doing(store.threads(for: bot.id))) {
            BotAvatarView(bot: bot, size: 32).accessibilityHidden(true)
        }
    }

    static func doing(_ threads: [BotThread]) -> String {
        let open = threads.filter { $0.archived != true }
        if open.contains(where: { $0.group == "waiting" }) { return "Waiting for your yes" }
        guard let work = open.first(where: { $0.group == "working" }) else { return "Asleep until its next job" }
        return work.statusLine.flatMap { $0.isEmpty ? nil : $0 } ?? work.displayTitle
    }
}

/// One bot, also one without a seat or a team: what it does now, its computer, and its access and rules.
struct CompanyBotView: View {
    let id: String
    @ObservedObject private var bots = BotModeStore.shared
    @ObservedObject private var store = CompanyStore.shared

    var body: some View {
        if let bot = bots.bot(id) {
            List {
                Section {
                    HStack(spacing: 12) {
                        BotAvatarView(bot: bot, size: 44).accessibilityHidden(true)
                        CompanyText(title: bot.botDisplayName, detail: CompanyBotRow.doing(bots.threads(for: id)))
                    }
                    .companyRow()
                }
                Section {
                    CompanyLink(to: .botComputer(id), title: "Open its computer") { CompanyIcon(name: "desktopcomputer") }
                    if TeamMapFlag.isOn { CompanyAccessRow(botId: id) }
                }
                if let place = store.place(ofBot: id) { CompanyJobSections(team: place.team, key: place.key, bot: bot) }
            }
            .companyList(bot.botDisplayName)
            .refreshable { await CompanyTodayView.refresh() }
            .task { await CompanyTodayView.refresh() }
        } else {
            FriendlyStateView(style: .empty, icon: "cpu", title: "This bot is not here any more")
        }
    }
}

/// Opens "Access and rules" on one bot. Shown only while the `team.map` flag is on.
struct CompanyAccessRow: View {
    let botId: String
    @State private var isOpen = false

    var body: some View {
        Button { isOpen = true } label: {
            HStack(spacing: 12) {
                CompanyIcon(name: "checkmark.shield")
                CompanyText(title: "Access and rules", detail: "Its apps, and who approves what")
            }
            .frame(maxWidth: .infinity, minHeight: 36, alignment: .leading)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .companyRow()
        .sheet(isPresented: $isOpen) {
            TeamMapSheet(focus: "b:\(botId)")
                .presentationDetents([.large])
                .presentationDragIndicator(.visible)
        }
    }
}

/// "Priya Shah, CTO" adds a person. It says where they will go before you press Add.
struct CompanyAddPerson: View {
    @ObservedObject private var store = CompanyStore.shared
    @State private var line = ""

    var body: some View {
        let got = CompanyChart.readLine(line)
        Section {
            HStack(spacing: 10) {
                TextField("Priya Shah, CTO", text: $line)
                    .textInputAutocapitalization(.words)
                    .autocorrectionDisabled()
                    .accessibilityLabel("Name and title")
                    .onSubmit { add(got) }
                Button("Add") { add(got) }.disabled(got?.title.isEmpty ?? true).buttonStyle(.borderless).font(.body.weight(.semibold))
            }
            .frame(minHeight: 36)
            .companyRow()
        } header: { Text("Add someone") } footer: { Text(hint(got)) }
    }

    private func hint(_ got: (name: String, title: String)?) -> String {
        guard let got else { return "Write a name and a title. It works out the rest." }
        if got.title.isEmpty { return "\(got.name) and what do they do? Add a comma, then a title." }
        if store.seats.contains(where: { $0.holder == nil && $0.title.lowercased() == got.title.lowercased() }) { return "\(got.name) takes the empty \(got.title) seat." }
        return "\(got.name) goes under \(CompanyChart.levelName(got.title)) as \(got.title)."
    }

    private func add(_ got: (name: String, title: String)?) {
        guard let got, !got.title.isEmpty else { return }
        Haptics.light()
        store.add(person: got.name, title: got.title)
        line = ""
    }
}

struct CompanySeatView: View {
    let id: String
    @ObservedObject private var store = CompanyStore.shared
    @ObservedObject private var bots = BotModeStore.shared
    @Environment(\.dismiss) private var dismiss
    @State private var newPerson = ""
    @State private var isNaming = false

    var body: some View {
        if let seat = store.seats.first(where: { $0.id == id }) {
            List { fields(seat) }
                .companyList(seat.title)
                .alert("Who holds it?", isPresented: $isNaming) {
                    TextField("Name", text: $newPerson)
                    Button("Save") {
                        let name = newPerson.trimmingCharacters(in: .whitespacesAndNewlines)
                        if !name.isEmpty { store.fill(id, person: name) }
                        newPerson = ""
                    }
                    Button("Cancel", role: .cancel) { newPerson = "" }
                }
        } else {
            FriendlyStateView(style: .empty, icon: "person", title: "This seat is not here any more")
        }
    }

    @ViewBuilder private func fields(_ seat: CompanySeat) -> some View {
        let below = CompanyChart.under(seat.id, in: store.seats)
        Section {
            HStack(spacing: 12) {
                CompanyFace(holder: seat.holder, size: 44)
                CompanyText(title: seat.who, detail: "\(seat.title), \(CompanyChart.levelName(seat.title))")
            }
            .companyRow()
            CompanyMenuRow(label: "Held by", value: seat.who) {
                Section("People") {
                    ForEach(people, id: \.self) { name in Button(name) { store.fill(seat.id, person: name) } }
                    Button("Someone new") { isNaming = true }
                }
                Section("Bots") { ForEach(bots.bots) { bot in Button(bot.botDisplayName) { store.fill(seat.id, bot: bot) } } }
                if !seat.isYou { Button("Nobody yet") { store.empty(seat.id) } }
            }
        }
        Section {
            if let holder = seat.holder {
                CompanyField(label: holder.isBot ? "Bot’s name here" : "Name", value: holder.name, isBot: holder.isBot) { store.rename(holder, to: $0) }
            }
            CompanyField(label: "Title", value: seat.title) { store.setTitle(seat.id, $0); return true }
            let boss = store.seats.first { $0.id == seat.boss }
            CompanyMenuRow(label: "Reports to", value: boss?.title ?? "Nobody") {
                Picker("Reports to", selection: Binding(get: { boss?.id ?? "" }, set: { store.setBoss(seat.id, $0.isEmpty ? nil : $0) })) {
                    Text("Nobody").tag("")
                    ForEach(store.seats.filter { $0.id != seat.id && !below.contains($0.id) }) { Text("\($0.title), \($0.who)").tag($0.id) }
                }
            }
        }
        if seat.holder?.isBot == true {
            Section { CompanyRuleFields(seat: seat) } header: { Text("What it decides") } footer: { Text(CompanyCapWords.cover(seat.rule, store.caps?.moneyApps)) }
        }
        if TeamMapFlag.isOn, let bot = seat.holder?.botId ?? store.bot(named: seat.holder)?.id, bots.bot(bot) != nil {
            Section { CompanyAccessRow(botId: bot) }
        }
        let teams = store.joined.compactMap({ store.team($0) }).filter { store.overseer($0)?.id == seat.id }
        if !teams.isEmpty {
            Section("Teams it oversees") {
                ForEach(teams) { team in
                    CompanyLink(to: .company(.team(team.id)), title: store.teamName(team), detail: team.line) { CompanyArt(art: team.art) }
                }
            }
        }
        if !seat.isYou {
            Section {
                Button("Remove this seat", role: .destructive) {
                    dismiss()
                    store.removeSeat(seat.id)
                }
                .companyRow()
            } footer: {
                let team = store.seats.filter { $0.boss == seat.id }.count
                if team > 0 { Text("\(team == 1 ? "The one under it moves" : "The \(team) under it move") to the seat above.") }
            }
        }
    }

    private var people: [String] {
        var seen = Set<String>()
        return store.seats.compactMap { $0.holder }.filter { !$0.isBot && seen.insert($0.name).inserted }.map(\.name)
    }
}

/// On its own, up to a limit, or ask first, with what the computer says about it.
struct CompanyRuleFields: View {
    let seat: CompanySeat
    @ObservedObject private var store = CompanyStore.shared

    var body: some View {
        Picker("Decides", selection: Binding(get: { seat.rule }, set: { if let rule = $0 { Haptics.selection(); store.setRule(seat.id, rule) } })) {
            if seat.rule == nil { Text("No rule yet").tag(CompanySeat.Rule?.none) }
            ForEach(CompanySeat.Rule.allCases) { Text($0.name).tag(Optional($0)) }
        }
        .companyRow()
        if seat.rule == .limit {
            amount("Each time, in dollars", seat.limit ?? 0) { store.setLimit(seat.id, $0) }
            Toggle("Daily limit", isOn: Binding(get: { seat.limitDay != nil }, set: { on in
                Haptics.selection()
                store.setLimitDay(seat.id, on ? seat.limit ?? 0 : nil)
            }))
            .companyRow()
            if let day = seat.limitDay { amount("Each day, in dollars", day) { store.setLimitDay(seat.id, $0) } }
        }
        CompanyCapRow(seat: seat)
    }

    /// Anything that is not an amount counts as nothing allowed.
    private func amount(_ label: String, _ value: Double, _ save: @escaping (Double) -> Void) -> some View {
        CompanyField(label: label, value: value.formatted(.number.precision(.fractionLength(0...2))), placeholder: "0", allowsEmpty: true) { typed in
            save((try? Double(typed.filter { $0 != "$" && $0 != " " }, format: .number)) ?? 0)
            return true
        }
        .keyboardType(.numbersAndPunctuation)
    }
}

/// What the rules cover, said the same way everywhere. "Enforced" is only said by `CompanyCapRow`, once the computer confirmed it.
enum CompanyCapWords {
    static let ask = "Asking first covers messages, calls, email, connected apps, and commands and file edits in bot chats."
    static let notCovered = "Browser payments and workflow steps are not covered."

    static func limit(_ apps: [String]?) -> String {
        guard let apps else { return "A limit works only in apps whose amounts your computer can read. Everything else asks you first." }
        if apps.isEmpty { return "Your computer can’t read the amounts of any app yet, so with a limit everything asks you first." }
        let names = apps.map { $0.prefix(1).uppercased() + $0.dropFirst() }.formatted(.list(type: .and).locale(Locale(identifier: "en_US")))
        return "A limit works only in \(names). Everything else asks you first."
    }

    static func cover(_ rule: CompanySeat.Rule?, _ apps: [String]?) -> String {
        switch rule {
        case nil: return "The bot follows its own settings until you pick a rule."
        case .same: return CompanySeat.Rule.same.text
        case .person: return "\(CompanySeat.Rule.person.text) \(ask) \(notCovered)"
        case .limit: return "\(limit(apps)) \(ask) \(notCovered)"
        }
    }
}

/// Whether the computer holds the bot to this seat's rule, and what to do when it doesn't.
struct CompanyCapRow: View {
    let seat: CompanySeat
    @ObservedObject private var store = CompanyStore.shared
    @ObservedObject private var bots = BotModeStore.shared

    var body: some View {
        let bot = seat.holder?.botId, name = seat.holder?.name ?? "This bot"
        VStack(alignment: .leading, spacing: 4) {
            switch store.capState(bot) {
            case .unlinked:
                line("exclamationmark.circle", "\(name) is not tied to a bot in your account here, so nothing enforces this.")
                if let real = store.bot(named: seat.holder) {
                    button("Use the bot \(real.botDisplayName)") { store.link(seat.id, to: real) }
                } else {
                    CompanyNote("Choose the bot under Held by in its seat.")
                }
            case .checking:
                progress("Asking your computer")
            case .saving:
                progress("Saving to your computer")
            case .applied(let row):
                applied(row, name)
            case .tighter(let cap):
                line("lock", "Your computer has a tighter rule for \(name) and keeps it: \(cap.words).")
                button("Loosen it to this seat’s rule") { store.useSeatRule(bot ?? "") }
            case .missing:
                line("exclamationmark.circle", "Your computer does not enforce this yet.")
                button("Turn it on") { store.retryCap(bot ?? "") }
            case .trouble(let trouble):
                line("exclamationmark.circle", trouble == .changed ? "\(trouble.text) It is now: \(store.caps?.rows[bot ?? ""]?.cap.words ?? CompanyCap.open.words)." : trouble.text)
                switch trouble {
                case .changed: button("Use this seat’s rule instead") { store.useSeatRule(bot ?? "") }
                case .signin:
                    HStack(spacing: 20) {
                        button("Sign in") { AuthManager.shared.isPresentingAuth = true }
                        button("Try again") { store.retryCap(bot ?? "") }
                    }
                default: button("Try again") { store.retryCap(bot ?? "") }
                }
            }
            if seat.rule == .limit, CompanyCap(seat).item == 0 {
                CompanyNote("The limit is $0, so it asks for everything. Write an amount to let it spend.")
            }
            if let bot, store.wantedCap(bot) != CompanyCap(seat) {
                CompanyNote("\(name) holds more than one seat. The tightest rule counts.")
            }
        }
        .companyRow()
    }

    @ViewBuilder private func applied(_ row: CompanyCapsAPI.Row?, _ name: String) -> some View {
        if let row, row.cap != .open {
            line("checkmark.circle", "Enforced by your computer: \(row.cap.words).")
            if row.cap.mode == .limit { CompanyNote("Spent today: \(CompanyRenewal.money(Double(row.spentToday) / 100))") }
        } else {
            line("circle", "\(seat.rule == nil ? "No rule yet." : "No limit from this seat.") \(name) follows its own settings.")
        }
    }

    private func line(_ icon: String, _ text: String) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Image(systemName: icon).accessibilityHidden(true)
            Text(text).fixedSize(horizontal: false, vertical: true)
        }
        .font(.footnote)
        .foregroundStyle(Color("TextPrimary"))
    }

    private func progress(_ text: String) -> some View {
        HStack(spacing: 8) { ProgressView().controlSize(.small); Text(text) }.font(.footnote).foregroundStyle(Color("TextSecondary"))
    }

    private func button(_ title: String, _ run: @escaping () -> Void) -> some View {
        Button(title) { Haptics.light(); run() }.buttonStyle(.borderless).font(.footnote.weight(.semibold)).frame(minHeight: 44)
    }
}

/// Rules on the computer for bots without a seat. Only the person lifts them.
private struct CompanyLeftoverCaps: View {
    @ObservedObject private var store = CompanyStore.shared
    @ObservedObject private var bots = BotModeStore.shared

    var body: some View {
        let left = store.leftoverCaps
        if !left.isEmpty {
            Section {
                ForEach(left, id: \.bot) { item in
                    HStack {
                        CompanyText(title: bots.bot(item.bot)?.botDisplayName ?? "A bot that is not here any more",
                                    detail: store.capTroubles[item.bot]?.text ?? "Enforced by your computer: \(item.cap.words)")
                        Spacer(minLength: 8)
                        if store.capSaving.contains(item.bot) {
                            ProgressView()
                        } else {
                            Button("Remove") { Haptics.light(); store.useSeatRule(item.bot) }.buttonStyle(.borderless)
                                .accessibilityLabel("Remove the rule for \(bots.bot(item.bot)?.botDisplayName ?? "this bot")")
                        }
                    }
                    .companyRow()
                }
            } header: { Text("Bots with a rule but no seat") } footer: { Text("A bot that leaves its seat keeps its rule. A bot made by another bot starts with that bot’s rule. Both stay until you remove them.") }
        }
    }
}

struct CompanyWhoSaysYesView: View {
    @ObservedObject private var store = CompanyStore.shared
    var body: some View {
        let seats = store.seats
        List {
            Section { CompanyNote("This is your plan for who answers what. When a bot’s rule holds something back, it comes to you. \(CompanyCapWords.notCovered)").companyRow() }
            ForEach(CompanyChart.questions) { question in
                let steps = CompanyChart.answers(seats, question)
                Section(question.label) {
                    ForEach(steps, id: \.seat.id) { step in
                        CompanyLink(to: .company(.seat(step.seat.id)), title: "\(step.seat.who), \(step.seat.title)",
                                    detail: steps.count > 1 ? step.limit.map { "Up to \(CompanyRenewal.money($0))" } ?? "Anything above" : nil) { CompanyFace(holder: step.seat.holder) }
                    }
                }
            }
            CompanyLeftoverCaps()
        }
        .companyList("Who says yes")
    }
}

struct CompanyTitlesView: View {
    @ObservedObject private var store = CompanyStore.shared
    @State private var query = ""

    var body: some View {
        let held = Dictionary(grouping: store.seats, by: \.title)
        List {
            ForEach(CompanyChart.levels, id: \.id) { level in
                let titles = store.catalog.titles.filter { $0.lv == level.id && (query.isEmpty || "\($0.n) \($0.l)".localizedCaseInsensitiveContains(query)) }
                if !titles.isEmpty {
                    Section(level.name) {
                        ForEach(titles, id: \.self) { title in
                            if let seat = held[title.n]?.first {
                                CompanyLink(to: .company(.seat(seat.id)), title: title.n, detail: seat.who) { CompanyFace(holder: seat.holder) }
                            } else {
                                HStack {
                                    CompanyText(title: title.n, detail: [title.l, title.d].filter { !$0.isEmpty }.joined(separator: ". "))
                                    Spacer(minLength: 8)
                                    Button("Add") { Haptics.light(); store.addSeat(title: title.n, person: nil) }
                                        .buttonStyle(.borderless)
                                        .accessibilityLabel("Add an empty \(title.n) seat")
                                }
                                .companyRow()
                            }
                        }
                    }
                }
            }
        }
        .companyList("Titles")
        .searchable(text: $query, prompt: "Search titles")
    }
}

// MARK: - Teams

struct CompanyTeamsView: View {
    @ObservedObject private var store = CompanyStore.shared
    @State private var query = ""
    @State private var isMaking = false

    var body: some View {
        let joined = Set(store.joined)
        let teams = store.teams.filter { query.isEmpty || "\(store.teamName($0)) \($0.line)".localizedCaseInsensitiveContains(query) }
        List {
            if query.isEmpty {
                Section { CompanyLink(to: .company(.handovers), title: "How work moves between teams", detail: "From a lead to a customer, and more") { CompanyIcon(name: "arrow.triangle.swap") } }
                Section {
                    Button { isMaking = true } label: { Label("Make your own team", systemImage: "plus") }.companyRow()
                } footer: { Text("Add a built-in team below, or make one with your own bots.") }
            }
            section("In your company", teams.filter { joined.contains($0.id) })
            section("Not added yet", teams.filter { !joined.contains($0.id) })
        }
        .companyList("Teams")
        .searchable(text: $query, prompt: "Search teams")
        .sheet(isPresented: $isMaking) { CompanyOwnTeamView() }
    }

    @ViewBuilder private func section(_ title: String, _ teams: [CompanyCatalog.Team]) -> some View {
        if !teams.isEmpty {
            Section(title) {
                ForEach(teams) { team in
                    CompanyLink(to: .company(.team(team.id)), title: store.teamName(team), detail: team.line.isEmpty ? team.goal : team.line) { CompanyArt(art: team.art, size: 36) }
                }
            }
        }
    }
}

struct CompanyHandoversView: View {
    @ObservedObject private var store = CompanyStore.shared
    var body: some View {
        List {
            ForEach(store.catalog.flows) { flow in
                Section {
                    ForEach(Array(flow.steps.enumerated()), id: \.offset) { _, step in
                        if let team = store.catalog.team(step.team) {
                            CompanyLink(to: .company(.team(team.id)), title: store.teamName(team), detail: step.asks ? "\(step.does). Asks you first" : step.does) { CompanyArt(art: team.art) }
                        }
                    }
                } header: { Text(flow.name) } footer: { Text(flow.line) }
            }
        }
        .companyList("Between teams")
    }
}

/// One team in full: its work, rules and bots, and the job form.
struct CompanyTeamView: View {
    let id: String
    @ObservedObject private var store = CompanyStore.shared
    @ObservedObject private var bots = BotModeStore.shared
    @ObservedObject private var asks = AgentAskStore.shared
    @Environment(\.dismiss) private var dismiss
    @State private var isGivingJob = CompanyDebug.opens("job")
    @State private var isEditing = CompanyDebug.opens("edit")
    @State private var isMaking = CompanyDebug.opens("make")
    /// One layout for every team page: the work by stage ("list") or by bot ("bots").
    @AppStorage("allternit.view-layout.office.team") private var layout = "list"
    private var byBot: Bool { layout == "bots" }

    var body: some View {
        if let team = store.team(id) {
            page(team)
        } else {
            FriendlyStateView(style: .empty, icon: "person.3", title: "This team is not here any more")
        }
    }

    /// Its bots besides the lead.
    static func helpers(_ team: CompanyCatalog.Team, _ crew: [AgentRecord]) -> Int {
        let lead = CompanyStore.shared.lead(team)?.id
        return crew.filter { $0.id != lead }.count
    }

    private func page(_ team: CompanyCatalog.Team) -> some View {
        let joined = store.joined.contains(id), crew = joined ? store.bots(of: id) : [], left = joined ? store.missing(id) : []
        return List {
            header(team, joined: joined, crew: crew)
            if !crew.isEmpty { board(team, crew) }
            rules(team)
            if crew.isEmpty {
                Section("Working here") {
                    ForEach(team.places(store.nameOf).filter { !$0.isLead || team.own != nil }) { place in
                        planned(team, place, joined ? "Still to be made" : place.isLead ? "Leads the team" : "Ready to start")
                    }
                }
            } else {
                if !byBot { Section("Working here") { ForEach(crew) { CompanyBotRow(bot: $0) } } }
                if !left.isEmpty {
                    Section("Still to be made") {
                        ForEach(left) { planned(team, $0, $0.isLead ? "Leads the team" : nil) }
                        if store.making.contains(id) {
                            HStack(spacing: 10) { ProgressView(); Text("Making") }.companyRow()
                        } else {
                            Button(left.count == 1 ? "Make this bot" : "Make these \(left.count) bots") { isMaking = true }.fontWeight(.semibold).companyRow()
                        }
                    }
                }
            }
            names(team, joined: joined, crew: crew)
            texts(team.own == nil ? "Jobs it can do" : "First jobs", team.jobs.map(\.name))
            texts("Does without asking", team.alone)
            texts(team.own == nil ? "Goes to whoever holds the title" : "Asks you first", team.you)
            if joined {
                Section {
                    Button("Remove from company", role: .destructive) { Haptics.light(); store.toggleTeam(id) }.companyRow()
                } footer: { if !crew.isEmpty { Text("Its bots stay in your account.") } }
            }
        }
        .companyList(store.teamName(team))
        .toolbar { if !crew.isEmpty { ToolbarItem(placement: .topBarTrailing) { layoutButton } } }
        .sheet(isPresented: $isGivingJob) { CompanyJobSheet(team: team, crew: crew) }
        .sheet(isPresented: $isEditing) { CompanyOwnTeamView(id: id, onRemove: { dismiss() }, openBot: CompanyDebug.bot) }
        .sheet(isPresented: $isMaking) { CompanyConfirmView(target: .team(id)) }
        .refreshable { await CompanyTodayView.refresh() }
        .task { await CompanyTodayView.refresh() }
    }

    /// Like every overview's: it shows the layout in use, and a tap goes to the other one.
    private var layoutButton: some View {
        Button {
            Haptics.light()
            withAnimation(.easeOut(duration: 0.16)) { layout = byBot ? "list" : "bots" }
        } label: {
            Image(systemName: byBot ? "person.2" : "list.bullet")
        }
        .accessibilityLabel(byBot ? "Show as list" : "Show by bot")
        .accessibilityValue(byBot ? "By bot" : "List")
    }

    private func planned(_ team: CompanyCatalog.Team, _ place: CompanyPlace, _ detail: String?) -> some View {
        let use = team.own?.bots.first { $0.id == place.key }?.use
        return HStack(spacing: 12) {
            CompanyPlaceFace(use: use, art: place.art, size: 32)
            CompanyText(title: place.name, detail: use == nil ? detail : "Your bot, as it is")
        }
        .companyRow()
    }

    @ViewBuilder private func texts(_ title: String, _ list: [String]) -> some View {
        if !list.isEmpty { Section(title) { ForEach(list, id: \.self) { Text($0).companyRow() } } }
    }

    private func header(_ team: CompanyCatalog.Team, joined: Bool, crew: [AgentRecord]) -> some View {
        Section {
            HStack(spacing: 14) {
                CompanyArt(art: team.art, size: 56)
                CompanyText(title: companyLeads(store.leadName(team), crew.isEmpty ? team.bots.count : Self.helpers(team, crew)), detail: team.goal.isEmpty ? team.line : team.goal)
            }
            .companyRow()
            Group {
                if store.making.contains(id), crew.isEmpty {
                    HStack(spacing: 10) { ProgressView(); Text("Making its bots") }
                } else if !crew.isEmpty {
                    Button("Give it a job") { isGivingJob = true }.fontWeight(.semibold)
                } else if joined {
                    Button("Make its bots") { Haptics.light(); isMaking = true }.fontWeight(.semibold)
                } else {
                    Button("Add to company") { Haptics.light(); store.toggleTeam(id) }.fontWeight(.semibold)
                }
            }
            .companyRow()
            if team.own != nil { Button("Edit team") { isEditing = true }.companyRow() }
        } footer: { if team.own != nil, team.leadKey == nil { Text("Nobody leads it, so you pick the bot for each job.") } }
    }

    @ViewBuilder private func board(_ team: CompanyCatalog.Team, _ crew: [AgentRecord]) -> some View {
        let ids = Set(crew.map(\.id))
        let work = bots.threads.filter { ids.contains($0.botId) && $0.kind == "task" && !$0.incognito && $0.archived != true }
            .sorted { $0.lastActivityAt > $1.lastActivityAt }
        // Work that waits for your answer is under Needs you, whatever its thread last said.
        let asked = Set(crew.flatMap { OfficeNeeds.all(for: $0.id) }.compactMap(\.sessionId))
        let stage = { (thread: BotThread) -> String in
            thread.group == "waiting" || (thread.currentSessionId.map(asked.contains) ?? false) ? "waiting" : thread.group == "idle" ? "queued" : thread.group
        }
        let groups = Dictionary(grouping: work, by: stage)
        if work.isEmpty {
            let lead = store.leadName(team)
            Section("Work") { CompanyNote("No work yet. Give \(lead.isEmpty ? "one of its bots" : lead) a job and it shows up here.").companyRow() }
        }
        if byBot {
            let order = ["waiting", "working", "queued", "resolved"]
            ForEach(crew) { bot in
                Section {
                    CompanyBotRow(bot: bot)
                    ForEach(order.flatMap { group in (groups[group] ?? []).filter { $0.botId == bot.id }.prefix(group == "resolved" ? 3 : 20) }) { thread in
                        CompanyLink(to: thread.currentSessionId == nil ? .projectThread(thread) : .chat(botId: thread.botId, sessionId: thread.currentSessionId),
                                    title: thread.displayTitle, detail: Self.stages[stage(thread)] ?? "Done") { EmptyView() }
                    }
                }
            }
        }
        ForEach(byBot ? [] : ["waiting", "working", "queued", "resolved"], id: \.self) { group in
            let list = groups[group] ?? []
            if !list.isEmpty {
                Section(Self.stages[group] ?? "Done") {
                    ForEach(list.prefix(group == "resolved" ? 10 : 50)) { thread in
                        CompanyLink(to: thread.currentSessionId == nil ? .projectThread(thread) : .chat(botId: thread.botId, sessionId: thread.currentSessionId),
                                    title: thread.displayTitle, detail: line(thread, group)) {
                            if let bot = bots.bot(thread.botId) { BotAvatarView(bot: bot, size: 28).accessibilityHidden(true) }
                        }
                    }
                }
            }
        }
    }

    private static let stages = ["waiting": "Needs you", "working": "Working", "queued": "To do"]

    private func line(_ thread: BotThread, _ group: String) -> String {
        let said = [thread.statusLine, group == "resolved" ? thread.summary : nil].compactMap { $0 }.first { !$0.isEmpty }
        let now = said ?? (group == "resolved" ? "Finished" : group == "working" ? "Working on it" : group == "waiting" ? "Waiting for you" : "Not started")
        return "\(bots.bot(thread.botId)?.botDisplayName ?? "A bot"). \(now)"
    }

    private func rules(_ team: CompanyCatalog.Team) -> some View {
        let rules = store.rules(team)
        return Section {
            ForEach(Array(rules.enumerated()), id: \.offset) { index, rule in
                CompanyField(label: "Rule", value: rule) { next in
                    var all = store.rules(team)
                    guard all.indices.contains(index) else { return true }
                    all[index] = next
                    store.setRules(team, all)
                    return true
                }
            }
            .onDelete { offsets in
                var all = rules
                all.remove(atOffsets: offsets)
                store.setRules(team, all)
            }
            CompanyAddLine(label: "Add a rule", placeholder: "Add something to remember") { store.setRules(team, store.rules(team) + [$0]) }
        } header: { Text("What this team remembers") } footer: { Text("Every bot in the team follows these. Swipe one to forget it.") }
    }

    /// A team of your own has its names in its editor.
    @ViewBuilder private func names(_ team: CompanyCatalog.Team, joined: Bool, crew: [AgentRecord]) -> some View {
        if team.own == nil || joined {
            Section {
                if team.own == nil {
                    CompanyField(label: "Team name", value: store.teamName(team)) { store.setName("team:\(id)", $0); return true }
                    CompanyField(label: "Lead’s name", value: store.leadName(team), isBot: true) { name in
                        if let lead = store.lead(team), crew.contains(where: { $0.id == lead.id }) {
                            guard !CompanyWords.cantReach(name), !bots.bots.contains(where: { $0.id != lead.id && $0.botDisplayName.lowercased() == name.lowercased() }) else { return false }
                            Task { await store.renameBot(lead, to: name) }
                            return true
                        }
                        return store.rename(.init(isBot: true, name: team.leadName(store.nameOf), isYou: false, art: nil), to: name)
                    }
                }
                if joined {
                    let over = store.overseer(team)
                    CompanyMenuRow(label: "Who oversees it", value: over?.title ?? "Nobody") {
                        Picker("Who oversees it", selection: Binding(get: { over?.id ?? "" }, set: { store.setOverseer(id, seat: $0) })) {
                            ForEach(store.seats) { Text("\($0.title), \($0.who)").tag($0.id) }
                        }
                    }
                }
            } header: { if team.own == nil { Text("Names") } }
        }
    }
}

/// The words stay in the box until the job has started.
private struct CompanyJobSheet: View {
    let team: CompanyCatalog.Team
    let crew: [AgentRecord]
    @ObservedObject private var store = CompanyStore.shared
    @Environment(\.dismiss) private var dismiss
    @State private var botId = ""
    @State private var text = ""
    @State private var busy = false
    @State private var bad: String?
    @FocusState private var focused: Bool

    private var typed: String { text.trimmingCharacters(in: .whitespacesAndNewlines) }

    var body: some View {
        NavigationStack {
            List {
                Section {
                    Picker("Who does it", selection: $botId) {
                        if botId.isEmpty { Text("Pick a bot").tag("") }
                        ForEach(crew) { Text($0.id == store.lead(team)?.id ? "\($0.botDisplayName), leads the team" : $0.botDisplayName).tag($0.id) }
                    }
                    .companyRow()
                    TextField(team.jobs.first?.name ?? "What needs doing", text: $text, axis: .vertical)
                        .lineLimit(3...10)
                        .focused($focused)
                        .accessibilityLabel("The job")
                        .companyRow()
                } footer: {
                    if let bad { Text(bad).foregroundStyle(Theme.statusError) }
                }
            }
            .companyList("Give it a job")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button(busy ? "Starting" : "Start", action: start).disabled(busy || typed.isEmpty || botId.isEmpty)
                }
            }
        }
        .presentationDetents([.medium, .large])
        .interactiveDismissDisabled(busy)
        .onAppear {
            // Nobody leads it: you say which bot does the job.
            let lead = store.lead(team)?.id
            botId = crew.first { $0.id == lead }?.id ?? (team.own == nil ? crew.first?.id : nil) ?? ""
            focused = true
        }
    }

    private func start() {
        guard let bot = crew.first(where: { $0.id == botId }) else { return }
        (busy, bad) = (true, nil)
        Task {
            defer { busy = false }
            do {
                try await store.giveJob(typed, to: bot)
                Haptics.success()
                dismiss()
            } catch {
                Haptics.error()
                bad = CompanyProblem.text(error)
            }
        }
    }
}
