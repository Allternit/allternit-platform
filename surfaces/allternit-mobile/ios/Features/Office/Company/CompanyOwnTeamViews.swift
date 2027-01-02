import SwiftUI

/// A team of the owner's own: its name, what it is for, who leads it, and its bots.
/// The same before and after the company is made (web OwnTeamEditor.tsx).
struct CompanyOwnTeamView: View {
    /// What is typed. Lists are one item on a line.
    struct Draft: Equatable {
        struct Row: Identifiable, Equatable {
            var bot: CompanyOwnBot
            var ask: String, owns: String
            var id: String { bot.id }
            init(_ bot: CompanyOwnBot) { (self.bot, ask, owns) = (bot, bot.ask.joined(separator: "\n"), bot.owns.joined(separator: "\n")) }
        }
        /// Keeps the saved fields this app does not know.
        var team: CompanyOwnTeam
        var rows: [Row]

        init(_ team: CompanyOwnTeam) { (self.team, rows) = (team, team.bots.map(Row.init)) }

        static func blankBot(_ n: Int) -> Row { Row(CompanyOwnBot(id: CompanyOwnTeam.newId("b"), art: CompanyOwnTeam.cast[n % CompanyOwnTeam.cast.count])) }
        var result: CompanyOwnTeam {
            var out = team
            out.bots = rows.map { row in
                var bot = row.bot
                bot.ask = row.ask.components(separatedBy: "\n")
                bot.owns = row.owns.components(separatedBy: "\n")
                return bot
            }
            return out
        }
    }

    /// An own team's id, or nothing for a new one.
    let id: String?
    var onRemove: () -> Void = {}
    @ObservedObject private var store = CompanyStore.shared
    @Environment(\.dismiss) private var dismiss
    @State private var draft: Draft
    @State private var start: Draft
    @State private var path: [String]
    @State private var wrong: [CompanyOwnTeam.Wrong] = []
    @State private var bad: String?
    @State private var isSaving = false
    @State private var isRemoving = false
    @State private var isLeaving = false

    init(id: String? = nil, onRemove: @escaping () -> Void = {}, openBot: String? = nil) {
        (self.id, self.onRemove) = (id, onRemove)
        let saved = id.flatMap { id in CompanyStore.shared.own.first { $0.id == id } }
        let first = Draft(saved ?? CompanyOwnTeam(id: CompanyOwnTeam.newId("own"), bots: [Draft.blankBot(0).bot]))
        _draft = State(initialValue: first)
        _start = State(initialValue: first)
        _path = State(initialValue: openBot.map { [$0] } ?? [])
    }

    private var isNew: Bool { id == nil }
    private var isDirty: Bool { draft != start }
    private func why(_ at: String, _ field: CompanyOwnTeam.Wrong.Field) -> String? { wrong.first { $0.at == at && $0.field == field }?.why }

    var body: some View {
        NavigationStack(path: $path) {
            List {
                if let bad { Section { Text(bad).font(.subheadline).foregroundStyle(Theme.statusError).companyRow() } }
                about
                bots
                if store.catalog.teams.contains(where: { CompanyWords.same($0.name, draft.team.name) }) {
                    Section { CompanyNote("There is a built-in team with this name too. Both can be in your company.").companyRow() }
                }
                if !isNew {
                    Section { Button("Remove team", role: .destructive) { isRemoving = true }.disabled(isSaving).companyRow() }
                }
            }
            .companyList(isNew ? "Make your own team" : "Edit \(start.team.name)")
            .navigationBarTitleDisplayMode(.inline)
            .scrollDismissesKeyboard(.interactively)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { if isDirty { isLeaving = true } else { dismiss() } }.disabled(isSaving) }
                ToolbarItem(placement: .confirmationAction) { Button(isSaving ? "Saving" : "Save team", action: save).disabled(isSaving) }
            }
            .navigationDestination(for: String.self) { bot in
                if let index = draft.rows.firstIndex(where: { $0.id == bot }) {
                    CompanyOwnBotView(row: row(bot, index), n: index + 1, isLead: draft.team.lead == bot, choices: choices(for: bot),
                                      why: { why(bot, $0) }, onDrop: { drop(bot) })
                }
            }
        }
        .interactiveDismissDisabled(isDirty || isSaving)
        .alert("Remove \(start.team.name)?", isPresented: $isRemoving) {
            Button("Keep it", role: .cancel) {}
            Button("Remove team", role: .destructive) {
                store.removeTeam(draft.team.id)
                dismiss()
                onRemove()
            }
        } message: { Text(stays) }
        .alert("Your changes are not saved.", isPresented: $isLeaving) {
            Button("Keep editing", role: .cancel) {}
            Button("Leave without saving", role: .destructive) { dismiss() }
        }
        .onChange(of: draft) { _, _ in bad = nil }
    }

    private var stays: String {
        let made = Set(store.crew(draft.team.id).values).count
        return made == 0 ? "None of its bots are made yet." : "\(made == 1 ? "Its bot stays" : "Its \(made) bots stay") in your account, under Your other bots."
    }

    private var about: some View {
        Section {
            CompanyTextBox(label: "Team name", text: $draft.team.name, placeholder: "Morning bake", most: CompanyOwnTeam.Most.name, wrong: why("team", .name))
                .onChange(of: draft.team.name) { _, _ in wrong.removeAll { $0.at == "team" } }
            CompanyTextBox(label: "What it does", text: $draft.team.line, placeholder: "Plans and checks each day’s baking", most: CompanyOwnTeam.Most.line)
            CompanyTextBox(label: "Goal", text: $draft.team.goal, placeholder: "Fresh bread by seven, little left over", most: CompanyOwnTeam.Most.goal)
            let named = draft.rows.filter { !CompanyWords.trim($0.bot.name).isEmpty }
            CompanyMenuRow(label: "Who leads it", value: named.first { $0.id == draft.team.lead }?.bot.name ?? "Nobody") {
                Picker("Who leads it", selection: Binding(get: { draft.team.lead ?? "" }, set: { draft.team.lead = $0.isEmpty ? nil : $0 })) {
                    Text("Nobody").tag("")
                    ForEach(named) { Text($0.bot.name).tag($0.id) }
                }
            }
        } header: {
            Text("Say what the team is for, then give each bot one clear job.").textCase(nil)
        } footer: {
            Text(draft.team.lead == nil ? "You pick the bot each time you give a job." : "The lead splits a job, hands out the parts and checks what comes back.")
        }
    }

    private var bots: some View {
        Section {
            ForEach(Array(draft.rows.enumerated()), id: \.element.id) { index, row in
                NavigationLink(value: row.id) {
                    HStack(spacing: 12) {
                        CompanyPlaceFace(use: row.bot.use, art: row.bot.art, size: 36)
                        VStack(alignment: .leading, spacing: 2) {
                            CompanyText(title: Self.name(row.bot, index + 1), detail: Self.about(row.bot, isLead: draft.team.lead == row.id))
                            if let why = wrong.first(where: { $0.at == row.id })?.why { Text(why).font(.footnote).foregroundStyle(Theme.statusError) }
                        }
                    }
                    .frame(minHeight: 36)
                }
                .companyRow()
            }
            if draft.rows.count < CompanyOwnTeam.Most.bots {
                Button { add() } label: { Label("Add a bot", systemImage: "plus") }.companyRow()
            }
        } header: {
            Text("Bots, \(draft.rows.count) of up to \(CompanyOwnTeam.Most.bots)")
        } footer: {
            if let why = why("team", .bots) { Text(why).foregroundStyle(Theme.statusError) }
        }
    }

    static func name(_ bot: CompanyOwnBot, _ n: Int) -> String {
        let name = CompanyWords.trim(bot.name)
        return name.isEmpty ? "Bot \(n)" : name
    }
    private static func about(_ bot: CompanyOwnBot, isLead: Bool) -> String {
        let job = CompanyWords.trim(bot.job)
        return "\(job.isEmpty ? "No job yet" : job)\(isLead ? ". Leads the team" : "")"
    }

    /// A row can go while its page is still closing, so it is found by id each time.
    private func row(_ id: String, _ index: Int) -> Binding<Draft.Row> {
        let last = draft.rows[index]
        return Binding(get: { draft.rows.first { $0.id == id } ?? last }, set: { next in
            guard let index = draft.rows.firstIndex(where: { $0.id == id }), draft.rows[index] != next else { return }
            draft.rows[index] = next
            wrong.removeAll { $0.at == id }
        })
    }

    private func add() {
        Haptics.selection()
        let row = Draft.blankBot(draft.rows.count)
        draft.rows.append(row)
        path = [row.id]
    }

    private func drop(_ id: String) {
        path = []
        draft.rows.removeAll { $0.id == id }
        if draft.team.lead == id { draft.team.lead = nil }
        wrong = []
    }

    /// Bots of the account that are free for this place. One that is only on a device can't get work from the others.
    private func choices(for id: String) -> [AgentRecord] {
        let team = draft.team.id, mine = draft.rows.first { $0.id == id }?.bot.use, inTeam = Set(store.crew(team).values)
        let taken = Set(store.crews.filter { $0.key != team }.flatMap(\.value.values) + store.own.filter { $0.id != team }.flatMap(\.bots).compactMap(\.use))
        let used = Set(draft.rows.compactMap(\.bot.use))
        return BotModeStore.shared.bots.filter { bot in
            !bot.id.hasPrefix("local-agent-") && !taken.contains(bot.id) && (bot.id == mine || (!inTeam.contains(bot.id) && !used.contains(bot.id)))
        }
    }

    private func save() {
        let next = draft.result
        wrong = next.wrong(among: store.own)
        guard wrong.isEmpty else {
            Haptics.error()
            // Changing the draft clears this, so it is set after the fields are marked.
            bad = wrong.count == 1 ? wrong[0].why : "Some things need a change before this can be saved."
            if !wrong.contains(where: { $0.at == "team" }), let bot = wrong.first { path = [bot.at] }
            return
        }
        (isSaving, bad) = (true, nil)
        Task {
            defer { isSaving = false }
            do {
                try await store.saveTeam(next)
                Haptics.success()
                dismiss()
            } catch {
                Haptics.error()
                bad = CompanyProblem.text(error)
            }
        }
    }
}

/// One bot of a team of your own: its look, its name and its job.
private struct CompanyOwnBotView: View {
    @Binding var row: CompanyOwnTeamView.Draft.Row
    let n: Int
    let isLead: Bool
    let choices: [AgentRecord]
    let why: (CompanyOwnTeam.Wrong.Field) -> String?
    let onDrop: () -> Void
    private typealias Most = CompanyOwnTeam.Most
    @State private var isPicking = CompanyDebug.value("office-open-picture") != nil

    var body: some View {
        let use = row.bot.use, name = CompanyOwnTeamView.name(row.bot, n)
        List {
            if !choices.isEmpty || use != nil {
                Section {
                    CompanyMenuRow(label: "Which bot", value: use == nil ? "Make a new bot" : name) {
                        Picker("Which bot", selection: Binding(get: { use ?? "" }, set: pick)) {
                            Text("Make a new bot").tag("")
                            if let use, !choices.contains(where: { $0.id == use }) { Text(name).tag(use) }
                            ForEach(choices) { Text($0.botDisplayName).tag($0.id) }
                        }
                    }
                } footer: {
                    if let why = why(.use) ?? (use == nil ? nil : why(.name)) {
                        Text(why).foregroundStyle(Theme.statusError)
                    } else if use != nil {
                        Text("It joins the team as it is. Its picture, instructions and settings stay yours.")
                    }
                }
            }
            Section {
                if use == nil {
                    Button { isPicking = true } label: {
                        HStack(spacing: 12) {
                            CompanyArt(art: row.bot.art, size: 48)
                            Text("Change picture")
                        }
                    }
                    .companyRow()
                    CompanyTextBox(label: "Name", text: $row.bot.name, placeholder: "Mila", most: Most.name, wrong: why(.name))
                }
                CompanyTextBox(label: "Its job", text: $row.bot.job, placeholder: "Plans what to bake tomorrow from orders and what sold last week", most: Most.job, wrong: why(.job), lines: 2...8)
            }
            Section {
                CompanyTextBox(label: "Work it takes from other bots", text: $row.owns, placeholder: "Baking plan\nIngredient list", lines: 2...8)
            } footer: { Text("One on a line, up to \(Most.owns). Your other bots see this and hand it that work. Empty uses its job.") }
            Section {
                CompanyTextBox(label: "Always ask me before", text: $row.ask, placeholder: "Ordering from a supplier", lines: 2...8)
            } footer: { Text("One on a line, up to \(Most.ask).") }
            Section {
                CompanyTextBox(label: "First job, if you like", text: $row.bot.first, placeholder: "Make a baking plan for this Saturday", most: Most.first, lines: 1...4)
            } footer: { Text("Offered in its chat. It never starts by itself.") }
            if !isLead {
                Section {
                    Toggle("Hands out work", isOn: $row.bot.splits).companyRow()
                } footer: { Text("It splits big jobs, gives the parts to other bots and checks them.") }
            }
            Section { Button("Take \(name) out of the team", role: .destructive, action: onDrop).companyRow() }
        }
        .companyList(name)
        .navigationBarTitleDisplayMode(.inline)
        .navigationDestination(isPresented: $isPicking) { CompanyCharacterView(art: $row.bot.art) }
        .scrollDismissesKeyboard(.interactively)
    }

    private func pick(_ id: String) {
        var next = row
        if let bot = choices.first(where: { $0.id == id }) {
            next.bot.use = id
            next.bot.name = CompanyWords.first(bot.botDisplayName, Most.name)
            if CompanyWords.trim(next.bot.job).isEmpty { next.bot.job = CompanyWords.first(bot.botTagline, Most.job) }
        } else if id.isEmpty {
            next.bot.use = nil
        }
        row = next
    }
}

/// The characters a new bot can look like.
private struct CompanyCharacterView: View {
    @Binding var art: String
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        let picked = art.split(separator: "#").first.map(String.init) ?? art
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 24) {
                ForEach(CompanyCharacterPack.all) { pack in
                    VStack(alignment: .leading, spacing: 10) {
                        Text(pack.name).font(.headline).foregroundStyle(Color("TextPrimary")).accessibilityAddTraits(.isHeader)
                        LazyVGrid(columns: [GridItem(.adaptive(minimum: 72), spacing: 10)], spacing: 10) {
                            ForEach(pack.characters) { one in
                                let isOn = one.id == picked
                                Button {
                                    Haptics.selection()
                                    art = one.id
                                    dismiss()
                                } label: {
                                    CompanyArt(art: one.id, size: 52)
                                        .frame(maxWidth: .infinity, minHeight: 68)
                                        .background(RoundedRectangle(cornerRadius: 12).fill(Color("FillNeutral")))
                                        .overlay(RoundedRectangle(cornerRadius: 12).stroke(Color("TextPrimary"), lineWidth: isOn ? 2 : 0))
                                        .contentShape(Rectangle())
                                }
                                .buttonStyle(.plain)
                                .accessibilityLabel(one.name)
                                .accessibilityAddTraits(isOn ? .isSelected : [])
                            }
                        }
                    }
                }
            }
            .padding(16)
        }
        .background(Color("BgPrimary").ignoresSafeArea())
        .navigationTitle("Change picture")
        .navigationBarTitleDisplayMode(.inline)
    }
}

/// A bot of the account by its own picture, or the look a new one gets.
struct CompanyPlaceFace: View {
    let use: String?
    let art: String
    var size: CGFloat = 28
    @ObservedObject private var bots = BotModeStore.shared
    var body: some View {
        if let bot = use.flatMap(bots.bot) { BotAvatarView(bot: bot, size: size).accessibilityHidden(true) } else { CompanyArt(art: art, size: size) }
    }
}

/// A labelled box that is part of a form: it keeps what is typed as it is typed, up to its limit.
struct CompanyTextBox: View {
    let label: String
    @Binding var text: String
    var placeholder = ""
    var most: Int?
    var wrong: String?
    var lines: ClosedRange<Int>?

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(label).font(.caption).foregroundStyle(Color("TextSecondary")).accessibilityHidden(true)
            Group {
                if let lines {
                    TextField(placeholder, text: $text, axis: .vertical).lineLimit(lines)
                } else {
                    TextField(placeholder, text: $text)
                }
            }
            .accessibilityLabel(label)
            .accessibilityHint(wrong ?? "")
            .frame(minHeight: 28)
            if let wrong { Text(wrong).font(.footnote).foregroundStyle(Theme.statusError).accessibilityHidden(true) }
        }
        .onChange(of: text) { _, next in
            if let most, next.utf16.count > most { text = CompanyWords.first(next, most) }
        }
        .companyRow()
    }
}

/// What the owner wrote for one place. A bot that was not made for it only gets this when the owner says so.
struct CompanyJobSections: View {
    let team: CompanyCatalog.Team
    let key: String
    let bot: AgentRecord
    @ObservedObject private var store = CompanyStore.shared
    @State private var isAdding = false

    var body: some View {
        let mine = team.own?.bots.first { $0.id == key }
        let isMadeForIt = bot.config?["officeTeam"]?.jString == team.id && bot.config?["officeRole"]?.jString == key
        if let record = store.record(team, key, name: bot.botDisplayName), mine != nil || !isMadeForIt {
            Section {
                Text(record.job).companyRow()
                if !isMadeForIt { add(record) }
            } header: { Text("Its job") } footer: { Text(place(record)) }
            if !record.owns.isEmpty, mine.map({ !$0.owns.isEmpty }) ?? true {
                Section("Takes this work from other bots") { ForEach(record.owns, id: \.self) { Text($0).companyRow() } }
            }
            if let ask = mine?.ask, !ask.isEmpty {
                Section("Asks first") { ForEach(ask, id: \.self) { Text($0).companyRow() } }
            }
        }
    }

    private func place(_ record: CompanyBotRecord) -> String { team.leadKey == key ? "Leads \(store.teamName(team))" : "Works for \(store.teamName(team))" }

    @ViewBuilder private func add(_ record: CompanyBotRecord) -> some View {
        let prompt = bot.systemPrompt ?? "", owns = Set(bot.owns ?? [])
        let hasIt = CompanyBotRecord.block(in: prompt).map { String(prompt[$0]) } == record.systemPrompt && record.owns.allSatisfy(owns.contains)
        if hasIt {
            Label("This job is in its instructions.", systemImage: "checkmark").font(.subheadline).companyRow()
        } else {
            CompanyNote("This was your bot before, so nothing about it was changed. It does not know this job yet.").companyRow()
            Button(isAdding ? "Adding" : "Add this job to its instructions") {
                Haptics.light()
                isAdding = true
                Task {
                    await store.addJob(record, to: bot.id)
                    isAdding = false
                }
            }
            .fontWeight(.semibold)
            .disabled(isAdding)
            .companyRow()
        }
    }
}
