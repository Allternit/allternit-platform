import SwiftUI

// MARK: - Your business

struct CompanyBusinessesView: View {
    @ObservedObject private var store = CompanyStore.shared
    @State private var query = ""

    var body: some View {
        List {
            if query.trimmingCharacters(in: .whitespaces).isEmpty {
                ForEach(Array(store.catalog.ind.enumerated()), id: \.offset) { index, industry in
                    Section(industry.n) { rows(store.catalog.biz.filter { $0.gi == index }) }
                }
            } else {
                let found = store.catalog.search(query)
                rows(found)
                if found.isEmpty { CompanyNote("Nothing by that name yet. Pick the closest one and change it later.").companyRow() }
            }
        }
        .companyList("Your business")
        .searchable(text: $query, prompt: "Say what you do")
    }

    private func rows(_ list: [CompanyCatalog.Business]) -> some View {
        ForEach(list) { business in
            CompanyLink(to: .company(.business(business.id)), title: business.n, detail: CompanyBusinessView.words(store.catalog.ontology(of: business)),
                        trailing: store.setup("biz")?.text == business.id ? "Chosen" : nil) { EmptyView() }
        }
    }
}

struct CompanyBusinessView: View {
    let id: String
    @ObservedObject private var store = CompanyStore.shared
    @EnvironmentObject private var navigator: BotNavigator

    static func words(_ onto: CompanyOntology) -> String { onto.types.map(\.name).filter { $0 != "Rule" }.prefix(3).joined(separator: ", ") }

    var body: some View {
        if let business = store.catalog.business(id) {
            let onto = store.catalog.ontology(of: business)
            List {
                Section {
                    Button("Use \(business.n)") {
                        Haptics.success()
                        store.change { $0.choose(business); $0.set("step", .int(0)) }
                        navigator.open(.company(.setup))
                    }
                    .fontWeight(.semibold)
                    .companyRow()
                } footer: { Text("It fills in Set up. Nothing is made until you say yes to the list of bots.") }
                Section("Types") { ForEach(onto.types) { CompanyText(title: $0.name, detail: $0.examples.joined(separator: ", ")).companyRow() } }
                Section("Relationships") { ForEach(Array(onto.links.enumerated()), id: \.offset) { Text("\($1.from) \($1.label) \($1.to)").companyRow() } }
                Section("Teams to start with") {
                    ForEach(store.catalog.teams(for: business)) { team in
                        HStack(spacing: 12) { CompanyArt(art: team.art); CompanyText(title: team.name, detail: team.line) }.companyRow()
                    }
                }
            }
            .companyList(business.n)
        }
    }
}

// MARK: - Set up

/// Eight steps. The answers are saved with the company, so the web and this phone open where you left it.
struct CompanySetupView: View {
    @ObservedObject private var store = CompanyStore.shared
    @EnvironmentObject private var navigator: BotNavigator
    @ReducedMotion private var reduceMotion
    @State private var isConfirming = CompanyDebug.opens("confirm")

    static let steps: [(name: String, text: String)] = [
        ("Your business", "Pick the closest one. It sets up your teams, ontology and company brain, and you can change all of it."),
        ("Company brain", "What your teams need to know to do good work. Add the first few now and the rest whenever you like."),
        ("Ontology", "The things your business deals with, and how they connect. Every bot uses these words."),
        ("How it reads", "It reads your files and saves what it learns to the company brain. These choices change how."),
        ("Your teams", "Turn on the teams you want, whatever your business is. Leave out any bot you don’t need, or make a team of your own."),
        ("Your people", "Titles decide who sees what, and which questions come to whom. A person or a bot can hold any of them."),
        ("Where it runs", "Teams and the company brain are saved in your Allternit account. The work needs a computer."),
        ("What bots decide", "Choose how far each bot can go before it asks someone."),
    ]

    private var step: Int { store.draft.step }

    var body: some View {
        page.sheet(isPresented: $isConfirming) { CompanyConfirmView(target: .company) }
    }

    @ViewBuilder private var page: some View {
        if store.building.isEmpty {
            List {
                Section {
                    VStack(alignment: .leading, spacing: 6) {
                        Text(Self.steps[step].name).font(.title2.weight(.semibold)).foregroundStyle(Color("TextPrimary")).accessibilityAddTraits(.isHeader)
                        CompanyNote(Self.steps[step].text)
                    }
                    .listRowBackground(Color.clear)
                    .listRowInsets(EdgeInsets(top: 8, leading: 20, bottom: 8, trailing: 20))
                }
                content
            }
            .id(step)
            .companyList("Set up")
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    Menu {
                        ForEach(Self.steps.indices, id: \.self) { index in
                            Button { go(index) } label: {
                                if index == step { Label("\(index + 1). \(Self.steps[index].name)", systemImage: "checkmark") } else { Text("\(index + 1). \(Self.steps[index].name)") }
                            }
                        }
                    } label: { Image(systemName: "list.number") }
                        .accessibilityLabel("Steps")
                }
            }
            .safeAreaInset(edge: .bottom, spacing: 0) { foot }
        } else {
            CompanyBuildingView()
        }
    }

    @ViewBuilder private var content: some View {
        switch step {
        case 0: SetupBusiness()
        case 1: SetupKnowledge()
        case 2: SetupOntology()
        case 3:
            Section("What it reads") { Text("The words in PDF, Word, text and spreadsheet files. You add the files, and you check each fact before it is saved.").companyRow() }
            CompanyChoices(title: "How closely", list: CompanyDraft.depths, chosen: store.draft.depth) { id in store.change { $0.set("depth", .string(id)) } }
            CompanyLeaveOut()
        case 4: SetupTeams()
        case 5: SetupPeople()
        case 6: SetupWhere()
        default: SetupDecides()
        }
    }

    private var foot: some View {
        // Stacked when large text leaves no room for one row.
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 12) {
                back.fixedSize()
                counter.frame(maxWidth: .infinity)
                forward.fixedSize()
            }
            VStack(spacing: 8) {
                counter
                forward
                back
            }
        }
        .controlSize(.large)
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
        .frame(maxWidth: .infinity)
        .background(Color("BgPrimary"))
        .overlay(alignment: .top) { Divider() }
    }

    private var isLast: Bool { step == Self.steps.count - 1 }
    private var back: some View { Button("Back") { go(step - 1) }.buttonStyle(.bordered).disabled(step == 0) }
    private var counter: some View {
        Text("\(step + 1) of \(Self.steps.count)").font(.footnote).monospacedDigit().foregroundStyle(Color("TextSecondary"))
            .accessibilityLabel("Step \(step + 1) of \(Self.steps.count)")
    }
    private var forward: some View {
        Button { if isLast { Haptics.light(); isConfirming = true } else { go(step + 1) } } label: {
            Text(isLast ? (store.isMade ? "Update your company" : "Create your company") : "Next").foregroundStyle(Color("BgPrimary"))
        }
        .buttonStyle(.borderedProminent)
    }

    private func go(_ next: Int) {
        Haptics.selection()
        withAnimation(reduceMotion ? nil : .easeOut(duration: 0.18)) {
            store.change { $0.go(next) }
        }
    }
}

/// One of a few, each with what it means. The same words and choices as in 3D.
private struct CompanyChoices: View {
    let title: String
    let list: [CompanyDraft.Choice]
    let chosen: String?
    var foot: String?
    let pick: (String) -> Void

    var body: some View {
        Section {
            ForEach(list) { one in
                let isOn = one.id == chosen
                Button { if !isOn { Haptics.selection(); pick(one.id) } } label: {
                    HStack {
                        CompanyText(title: one.name, detail: one.note)
                        Spacer(minLength: 8)
                        if isOn { Image(systemName: "checkmark").fontWeight(.semibold).foregroundStyle(Color("TextPrimary")).accessibilityHidden(true) }
                    }
                    .frame(minHeight: 36)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(isOn ? .isSelected : [])
                .companyRow()
            }
        } header: { Text(title) } footer: { if let foot { Text(foot) } }
    }
}

private struct SetupBusiness: View {
    /// Over 3D there is no list of every business to go to; the search finds them.
    var isBeside = false
    @ObservedObject private var store = CompanyStore.shared
    @State private var query = ""

    var body: some View {
        Section {
            CompanyField(label: "Name", value: store.setup("name")?.text ?? "", placeholder: "Your company", allowsEmpty: true) { store.setSetup([("name", .string($0))]); return true }
            CompanyField(label: "Website, if you have one", value: store.setup("site")?.text ?? "", placeholder: "yourcompany.com", allowsEmpty: true) { store.setSetup([("site", .string($0))]); return true }
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .keyboardType(.URL)
        }
        Section {
            TextField("Say what you do, like “I run a bakery”", text: $query).accessibilityLabel("Search businesses").companyRow()
            let searching = !query.trimmingCharacters(in: .whitespaces).isEmpty
            let list = searching ? store.catalog.search(query) : store.draft.businesses
            ForEach(list) { business in
                let chosen = business.id == store.business?.id
                Button {
                    guard !chosen else { return }
                    Haptics.selection()
                    store.change { $0.choose(business) }
                } label: {
                    HStack {
                        CompanyText(title: business.n, detail: CompanyBusinessView.words(store.catalog.ontology(of: business)))
                        Spacer(minLength: 8)
                        if chosen { Image(systemName: "checkmark").fontWeight(.semibold).foregroundStyle(Color("TextPrimary")).accessibilityHidden(true) }
                    }
                    .frame(minHeight: 36)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(chosen ? .isSelected : [])
                .companyRow()
            }
            if searching, list.isEmpty { CompanyNote("Nothing by that name yet. Pick the closest one and change it later.").companyRow() }
        } footer: { Text("Picking another one starts the teams and the ontology again.") }
        if !isBeside { Section { CompanyLink(to: .company(.businesses), title: "See all \(store.catalog.biz.count)") { EmptyView() } } }
    }
}

private struct SetupKnowledge: View {
    @ObservedObject private var store = CompanyStore.shared
    @State private var isPicking = false
    /// The line a picked file belongs to; nil sorts the files by their names.
    @State private var target: String?

    private var list: [CompanyCatalog.Know] { store.business.flatMap { store.catalog.know[$0.k] } ?? [] }
    private var have: CompanyJSON { store.setup("have") ?? .empty }

    var body: some View {
        let list = list, added = list.filter { have[$0.n] != nil }.count
        Section {
            Button { target = nil; isPicking = true } label: { Label("Add files", systemImage: "plus") }.fontWeight(.semibold).disabled(store.reading).companyRow()
            if store.reading { HStack(spacing: 10) { ProgressView(); Text("Reading your files") }.companyRow() }
        } footer: { Text("\(added) of \(list.count) added. It sorts your files into the list below. Passwords and keys don’t go here. Put them in the Vault.") }
            .companyFiles($isPicking, onPick: take)
        section("Start with these", Array(list.prefix(4)))
        section("When you have time", Array(list.dropFirst(4)))
    }

    @ViewBuilder private func section(_ title: String, _ list: [CompanyCatalog.Know]) -> some View {
        if !list.isEmpty {
            Section(title) {
                ForEach(list) { item in
                    let from = have[item.n]?["from"]?.text
                    HStack {
                        CompanyText(title: item.n, detail: from.map { "From \($0)" } ?? "\(store.catalog.team(item.m).map(store.teamName) ?? "Your team") needs it")
                        Spacer(minLength: 8)
                        if from != nil {
                            Button("Change") { var next = have; next[item.n] = nil; store.setSetup([("have", next)]) }.buttonStyle(.borderless).accessibilityLabel("Change the file for \(item.n)")
                        } else {
                            Button("Add") { target = item.n; isPicking = true }.buttonStyle(.borderless).disabled(store.reading).accessibilityLabel("Add a file for \(item.n)")
                        }
                    }
                    .frame(minHeight: 36)
                    .companyRow()
                }
            }
        }
    }

    private func take(_ urls: [URL]) {
        let target = target
        Task {
            let added = await store.addDocs(urls)
            var next = have
            for name in added {
                let open = list.filter { next[$0.n] == nil }
                let line = target.flatMap { t in open.first { $0.n == t } } ?? open.first { item in
                    item.n.lowercased().split { !$0.isLetter }.contains { $0.count > 3 && name.lowercased().contains($0.hasSuffix("s") ? $0.dropLast() : $0) }
                } ?? open.first
                if let line { next[line.n] = .make([("from", .string(name))]) }
            }
            if !added.isEmpty { store.setSetup([("have", next)]) }
        }
    }
}

private struct SetupOntology: View {
    @ObservedObject private var store = CompanyStore.shared

    var body: some View {
        let onto = store.ontology, out = store.draft.types.filter { !$0.isOn }
        Section {
            ForEach(onto.types) { CompanyText(title: $0.name, detail: ($0.fields + $0.examples).joined(separator: ", ")).companyRow() }
                .onDelete { offsets in
                    let gone = Set(offsets.map { onto.types[$0].name })
                    store.change { $0.setTypes(Set(onto.types.map(\.name)).subtracting(gone)) }
                }
            CompanyAddLine(label: "Add a type", placeholder: "Something else you keep track of, like Vehicle") { name in
                store.change { $0.addType(name) }
            }
        } header: { Text("Types") } footer: { Text("Already built for you from the \(store.business?.n ?? "") template. You can stop here, or make it fit better. Swipe one to leave it out.") }
        if !out.isEmpty {
            Section("Left out") {
                ForEach(out) { type in
                    HStack {
                        Text(type.kind.name)
                        Spacer(minLength: 8)
                        Button("Add") { Haptics.selection(); store.change { $0.setTypes(Set(onto.types.map(\.name) + [type.kind.name])) } }
                            .buttonStyle(.borderless).accessibilityLabel("Add \(type.kind.name)")
                    }
                    .companyRow()
                }
            }
        }
        Section("It reads like this") {
            ForEach(Array(onto.links.enumerated()), id: \.offset) { index, link in
                CompanyField(label: "\(link.from) … \(link.to)", value: link.label) { label in
                    save { if $0.links.indices.contains(index) { $0.links[index].label = label } }
                    return true
                }
            }
        }
    }

    private func save(_ change: (inout CompanyOntology) -> Void) {
        var next = store.ontology
        change(&next)
        store.setSetup([("onto", next.json)])
    }
}

private struct SetupTeams: View {
    @ObservedObject private var store = CompanyStore.shared
    /// The team open in the editor. An empty id is a new one.
    @State private var editing: Editing?
    @State private var showsMore = CompanyDebug.opens("more")
    @State private var query = ""
    private struct Editing: Identifiable { let id: String }

    var body: some View {
        let draft = store.draft, teams = draft.teams, off = Set(draft.off)
        Section {
            Text("\(companyCount(draft.teamsOn.count, "team")), \(companyCount(draft.botCount, "bot"))").fontWeight(.semibold).companyRow()
            Button { editing = Editing(id: "") } label: { Label("Make your own team", systemImage: "plus") }.companyRow()
        }
        .sheet(item: $editing) { CompanyOwnTeamView(id: $0.id.isEmpty ? nil : $0.id) }
        group("Your own teams", teams.filter { $0.from == .own }, off)
        group("For your kind of business", teams.filter { $0.from == .kind }, off)
        more(teams.filter { $0.from == .more }, off)
    }

    @ViewBuilder private func group(_ title: String, _ list: [CompanyDraft.TeamChoice], _ off: Set<String>) -> some View {
        if !list.isEmpty { Section(title) { ForEach(list) { row($0, off) } } }
    }

    /// Folded, so the teams your business starts with stay in view. The ones you turned on always show.
    @ViewBuilder private func more(_ list: [CompanyDraft.TeamChoice], _ off: Set<String>) -> some View {
        if !list.isEmpty {
            let words = CompanyWords.trim(query)
            let shown = list.filter { one in
                (showsMore || one.isOn) && (!showsMore || words.isEmpty || "\(store.teamName(one.team)) \(one.team.line) \(one.team.goal)".localizedCaseInsensitiveContains(words))
            }
            Section("More teams") {
                if showsMore {
                    TextField("Find a team, like sales or stock", text: $query).accessibilityLabel("Find a team").submitLabel(.search).companyRow()
                }
                ForEach(shown) { row($0, off) }
                if showsMore, shown.isEmpty { CompanyNote("No team by that name. You can make your own.").companyRow() }
                if !showsMore { Button("Show all \(list.count) more teams") { showsMore = true }.companyRow() }
            }
        }
    }

    @ViewBuilder private func row(_ one: CompanyDraft.TeamChoice, _ off: Set<String>) -> some View {
        let team = one.team, places = team.places(store.nameOf), crew = places.filter { !$0.isLead }
        let kept = crew.filter { !off.contains(CompanyPlace.key(team.id, $0.key)) }.count
        let lead = places.first { $0.isLead }?.name ?? ""
        Toggle(isOn: Binding(get: { one.isOn }, set: { on in if on != one.isOn { Haptics.selection(); store.change { $0.turnTeam(team.id, on: on) } } })) {
            HStack(spacing: 12) {
                CompanyArt(art: team.art, size: 40)
                CompanyText(title: store.teamName(team), detail: companyLeads(lead, kept) + (team.goal.isEmpty ? "" : ". \(team.goal)"))
            }
        }
        .companyRow()
        if one.isOn {
            DisclosureGroup(team.own == nil ? "Names and bots" : "Its bots") {
                if let own = team.own {
                    Button("Edit this team") { editing = Editing(id: team.id) }.companyRow()
                    ForEach(places) { place in
                        let mine = own.bots.first { $0.id == place.key }
                        let label = HStack(spacing: 12) {
                            CompanyPlaceFace(use: mine?.use, art: place.art)
                            CompanyText(title: place.name, detail: "\(mine?.job ?? "")\(place.isLead ? ". Leads the team" : "")")
                        }
                        if place.isLead { label.companyRow() } else { Toggle(isOn: flip(CompanyPlace.key(team.id, place.key), off)) { label }.companyRow() }
                    }
                } else {
                    CompanyField(label: "Team name", value: store.teamName(team)) { store.setName("team:\(team.id)", $0); return true }
                    CompanyField(label: "Lead’s name", value: lead, isBot: true) { store.rename(.init(isBot: true, name: lead, isYou: false, art: nil), to: $0) }
                    ForEach(crew) { bot in
                        Toggle(isOn: flip(CompanyPlace.key(team.id, bot.key), off)) {
                            HStack(spacing: 12) { CompanyArt(art: bot.art, size: 28); Text(bot.name) }
                        }
                        .companyRow()
                    }
                }
            }
            .companyRow()
        }
    }

    private func flip(_ id: String, _ off: Set<String>) -> Binding<Bool> {
        Binding(get: { !off.contains(id) }, set: { on in if on == off.contains(id) { Haptics.selection(); store.change { $0.flipOff(id) } } })
    }
}

private struct SetupPeople: View {
    @ObservedObject private var store = CompanyStore.shared

    var body: some View {
        let size = store.draft.size
        CompanyChoices(title: "How many of you", list: CompanyDraft.sizes, chosen: size) { id in store.change { $0.set("size", .string(id)) } }
        CompanyAddPerson()
        group("Runs it", ["owner", "board", "exec"], size)
        group("Managers", ["mgr"], size)
        group("Doing the work", ["staff", "out"], size)
    }

    @ViewBuilder private func group(_ title: String, _ levels: Set<String>, _ size: String) -> some View {
        let seats = store.seats.filter { seat in
            let level = CompanyChart.findTitle(seat.title)?.lv ?? "staff"
            guard levels.contains(level) else { return false }
            // Someone you added always shows; the size only hides empty places it does not need.
            return size == "big" || seat.isYou || seat.id.hasPrefix("seat-") || (size == "few" && ["owner", "mgr", "staff"].contains(level))
        }
        if !seats.isEmpty { Section(title) { ForEach(seats) { CompanySeatRow(seat: $0) } } }
    }
}

/// The computers and the brain this account really has.
private struct SetupWhere: View {
    @ObservedObject private var store = CompanyStore.shared
    @State private var computers: [ComputerRecord]?
    @State private var failed = false
    @State private var round = 0

    var body: some View {
        let place = store.draft.place
        CompanyChoices(title: "Where it runs", list: CompanyDraft.places.filter { $0.id != "server" || place == "server" }, chosen: place,
                     foot: "Your choice is saved with your set up. The work starts on the computer you pick in Computers.") { id in store.change { $0.set("place", .string(id)) } }
        Section("Your computers") {
            if failed {
                HStack { Text("Your computers could not be listed."); Spacer(); Button("Try again") { round += 1 }.buttonStyle(.borderless) }.companyRow()
            } else if let computers {
                ForEach(computers) { CompanyText(title: $0.name, detail: $0.status.capitalized).companyRow() }
                if computers.isEmpty { CompanyNote("You have none yet. You can create your company now and add one before the first job that needs it.").companyRow() }
            } else {
                HStack(spacing: 10) { ProgressView(); Text("Looking for your computers") }.companyRow()
            }
            CompanyLink(to: .computers, title: "Open Computers") { EmptyView() }
        }
        .task(id: round) {
            failed = false
            do { computers = try await BotModeClient.shared.listComputers() } catch is CancellationError {} catch { failed = true }
        }
        Section("Who does the thinking") {
            Text(MeetTemplateCreate.currentModel().map { "New bots start with \($0.model), the one you use in chat. Each bot can have its own." }
                ?? "No brain is picked yet. Each bot asks you for one in its chat before its first job.").companyRow()
        }
    }
}

private struct SetupDecides: View {
    @ObservedObject private var store = CompanyStore.shared
    var body: some View {
        let seats = store.seats.filter { $0.holder?.isBot == true }
        CompanyChoices(title: "Every bot, to start with", list: CompanySeat.Rule.allCases.map { .init(id: $0.rawValue, name: $0.name, note: $0.text) },
                     chosen: store.draft.decide?.rawValue, foot: "For a bot in a seat with no choice of its own.") { id in store.change { $0.set("decide", .string(id)) } }
        Section {
            CompanyNote(seats.isEmpty ? "No bot holds a seat yet. Give one a seat in Your people, or carry on."
                : "Your computer holds each bot to its rule. The line under a rule says when your computer has confirmed it. \(CompanyCapWords.ask) \(CompanyCapWords.limit(store.caps?.moneyApps)) \(CompanyCapWords.notCovered)").companyRow()
        }
        ForEach(seats) { seat in Section("\(seat.who), \(seat.title)") { CompanyRuleFields(seat: seat) } }
    }
}

// MARK: - Set up over the 3D office

/// Set up while it is open in 3D: the company's name, the Create question, and how far it is.
/// Review opens the list of bots, and Create is only ever pressed there, in the app.
struct CompanySetupBar: View {
    @Binding var isAsking: Bool
    let onName: () -> Void
    @ObservedObject private var store = CompanyStore.shared
    @ReducedMotion private var reduceMotion
    @State private var isConfirming = false

    var body: some View {
        let draft = store.draft, name = draft.name.isEmpty ? "your company" : draft.name
        VStack(spacing: 8) {
            if !store.building.isEmpty {
                Text(progress).font(.subheadline.weight(.medium)).foregroundStyle(Color("TextPrimary"))
                    .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                    .fixedSize(horizontal: false, vertical: true)
            } else if isAsking {
                VStack(alignment: .leading, spacing: 10) {
                    CompanyText(title: "Create \(name)?", detail: "\(companyCount(draft.teamsOn.count, "team")), \(companyCount(draft.botCount, "bot"))")
                        .accessibilityElement(children: .combine)
                    HStack(spacing: 12) {
                        Button { isAsking = false } label: { Text("Not yet").frame(maxWidth: .infinity) }.buttonStyle(.bordered)
                        Button { Haptics.light(); isConfirming = true } label: { Text("Review").foregroundStyle(Color("BgPrimary")).frame(maxWidth: .infinity) }.buttonStyle(.borderedProminent)
                    }
                    .controlSize(.large)
                }
                .padding(.vertical, 8)
                .transition(.opacity)
            } else {
                Button(action: onName) {
                    Label(draft.name.isEmpty ? "Name your company" : draft.name, systemImage: "pencil").lineLimit(1)
                        .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .foregroundStyle(Color("TextPrimary"))
                .accessibilityHint("Opens what you type yourself: the name, files, types and limits")
            }
            CompanyNotices()
        }
        .padding(.horizontal, 16)
        .frame(maxWidth: .infinity)
        .background(Color("BgPrimary"))
        .overlay(alignment: .bottom) { Divider() }
        .sheet(isPresented: $isConfirming) { CompanyConfirmView(target: .company) }
        .animation(reduceMotion ? nil : .easeOut(duration: 0.18), value: isAsking)
        .onChange(of: isAsking) { _, asks in
            if asks { UIAccessibility.post(notification: .announcement, argument: "Create \(name)? Choose Not yet or Review, at the top.") }
        }
        .onChange(of: store.isBuilding) { _, now in
            guard !now, !store.building.isEmpty else { return }
            UIAccessibility.post(notification: .announcement, argument: progress)
        }
    }

    private var progress: String {
        let parts = store.building, failed = parts.filter { $0.why != nil }
        if parts.allSatisfy({ $0.state == .ready }) { return "\(store.name) is ready" }
        if !failed.isEmpty, !store.isBuilding { return "\(failed.map(\.name).formatted(.list(type: .and).locale(Locale(identifier: "en_US")))) could not be made" }
        return "Creating it. \(parts.filter { $0.state == .ready }.count) of \(parts.count) parts ready"
    }
}

/// What 3D may not take, typed in the app: the same pages as Set up's own steps.
struct CompanySetupSheet: View {
    @State var step: Int
    @Environment(\.dismiss) private var dismiss
    private static let tabs = [(0, "Name"), (1, "Files"), (2, "Types"), (7, "Limits")]

    var body: some View {
        NavigationStack {
            List {
                switch step {
                case 0: SetupBusiness(isBeside: true)
                case 1: SetupKnowledge()
                case 2: SetupOntology()
                default: SetupDecides()
                }
            }
            .id(step)
            .companyList("Set up")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
            .safeAreaInset(edge: .top, spacing: 0) {
                Picker("What to add", selection: $step) { ForEach(Self.tabs, id: \.0) { Text($0.1).tag($0.0) } }
                    .pickerStyle(.segmented)
                    .padding(.horizontal, 16)
                    .padding(.vertical, 8)
                    .background(Color("BgPrimary"))
            }
            .safeAreaInset(edge: .bottom, spacing: 0) { CompanyNotices() }
        }
        .presentationDetents([.medium, .large])
        .presentationDragIndicator(.visible)
    }
}

/// The company as it is really made. You can leave while it works.
private struct CompanyBuildingView: View {
    @ObservedObject private var store = CompanyStore.shared
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        let failed = store.building.contains { $0.why != nil }
        List {
            Section {
                VStack(alignment: .leading, spacing: 6) {
                    Text(store.isBuilding ? "Making \(store.name)" : failed ? "Some parts are not made yet" : "\(store.name) is ready")
                        .font(.title2.weight(.semibold)).foregroundStyle(Color("TextPrimary")).accessibilityAddTraits(.isHeader)
                    CompanyNote(store.isBuilding ? "Real teams with real bots, one at a time. You can leave while it works." : failed ? "\(store.building.contains { $0.state == .ready } ? "The rest are ready. " : "")Try again makes only what is missing." : "Open a team to give it its first job.")
                }
                .listRowBackground(Color.clear)
                .listRowInsets(EdgeInsets(top: 8, leading: 20, bottom: 8, trailing: 20))
            }
            Section {
                ForEach(store.building) { item in
                    if item.kind == .team, let team = store.team(item.key) {
                        CompanyLink(to: .company(.team(team.id)), title: store.teamName(team), detail: line(item)) {
                            CompanyArt(art: team.art, size: 36).overlay(alignment: .bottomTrailing) { badge(item.state) }
                        }
                    } else {
                        HStack(spacing: 12) {
                            CompanyIcon(name: item.kind == .file ? "doc.text" : "square.on.circle").overlay(alignment: .bottomTrailing) { badge(item.state) }
                            CompanyText(title: item.name, detail: line(item))
                        }
                        .companyRow()
                    }
                }
            }
            if !store.isBuilding {
                Section {
                    if failed { Button("Try again") { Haptics.light(); store.retryBuild() }.fontWeight(.semibold).companyRow() }
                    Button("Change the set up") { store.clearBuild(); store.change { $0.set("step", .int(0)) } }.companyRow()
                    if !failed { Button("Done") { store.clearBuild(); dismiss() }.fontWeight(.semibold).companyRow() }
                }
            }
        }
        .companyList("Set up")
        .onChange(of: store.isBuilding) { _, now in if !now { failed ? Haptics.warning() : Haptics.success() } }
    }

    private func line(_ part: CompanyStore.Building) -> String {
        switch part.state {
        case .waiting: return "Waiting its turn"
        case .making: return part.kind == .team ? "Making its bots" : "Checking it"
        case .ready: return part.kind == .type ? "In your company brain" : "Ready"
        case .failed(let why): return why
        }
    }

    @ViewBuilder private func badge(_ state: CompanyStore.Building.State) -> some View {
        switch state {
        case .waiting: EmptyView()
        case .making: ProgressView().controlSize(.mini)
        case .ready: Image(systemName: "checkmark.circle.fill").font(.caption).foregroundStyle(Color("BgPanel"), Theme.statusSuccess).accessibilityHidden(true)
        case .failed: Image(systemName: "exclamationmark.circle.fill").font(.caption).foregroundStyle(Color("BgPanel"), Theme.statusError).accessibilityHidden(true)
        }
    }
}
