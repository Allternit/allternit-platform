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
                        store.choose(business)
                        store.setSetup([("step", .int(0))])
                        navigator.open(.company(.setup))
                    }
                    .fontWeight(.semibold)
                    .companyRow()
                } footer: { Text("It fills in Set up. Nothing is made until you press Create.") }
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

    static let steps: [(name: String, text: String)] = [
        ("Your business", "Pick the closest one. It sets up your teams, ontology and company brain, and you can change all of it."),
        ("Company brain", "What your teams need to know to do good work. Add the first few now and the rest whenever you like."),
        ("Ontology", "The things your business deals with, and how they connect. Every bot uses these words."),
        ("How it reads", "It reads your files and saves what it learns to the company brain. These choices change how."),
        ("Your teams", "Each team has a lead and a few bots. Leave out any team or bot you don’t need."),
        ("Your people", "Titles decide who sees what, and which questions come to whom. A person or a bot can hold any of them."),
        ("Where it runs", "Teams and the company brain are saved in your Allternit account. The work needs a computer."),
        ("What bots decide", "Choose how far each bot can go before it asks someone."),
    ]

    private var step: Int { min(max(store.setup("step")?.int ?? 0, 0), Self.steps.count - 1) }

    var body: some View {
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
        Button { if isLast { Haptics.medium(); store.build() } else { go(step + 1) } } label: {
            Text(isLast ? (store.isMade ? "Update your company" : "Create your company") : "Next").foregroundStyle(Color("BgPrimary"))
        }
        .buttonStyle(.borderedProminent)
    }

    private func go(_ next: Int) {
        Haptics.selection()
        withAnimation(reduceMotion ? nil : .easeOut(duration: 0.18)) {
            store.setSetup([("step", .int(next)), ("far", .int(max(store.setup("far")?.int ?? 0, next)))])
        }
    }
}

private struct SetupBusiness: View {
    @ObservedObject private var store = CompanyStore.shared
    @State private var query = ""
    private static let popular = ["software-company", "restaurant", "online-store", "cleaning", "marketing-agency", "dentist", "builder", "law-office",
                                  "accounting-firm", "hair-salon", "property-manager", "consulting"]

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
            let list = searching ? store.catalog.search(query) : popular
            ForEach(list) { business in
                let chosen = business.id == store.business?.id
                Button {
                    guard !chosen else { return }
                    Haptics.selection()
                    store.choose(business)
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
        Section { CompanyLink(to: .company(.businesses), title: "See all \(store.catalog.biz.count)") { EmptyView() } }
    }

    private var popular: [CompanyCatalog.Business] {
        let list = Self.popular.compactMap(store.catalog.business)
        guard let mine = store.business, !list.contains(where: { $0.id == mine.id }) else { return list }
        return [mine] + list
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
        let onto = store.ontology
        Section {
            ForEach(onto.types) { CompanyText(title: $0.name, detail: ($0.fields + $0.examples).joined(separator: ", ")).companyRow() }
                .onDelete { offsets in
                    let gone = Set(offsets.map { onto.types[$0].name })
                    save { o in
                        o.types.removeAll { gone.contains($0.name) }
                        o.links.removeAll { gone.contains($0.from) || gone.contains($0.to) }
                    }
                }
            CompanyAddLine(label: "Add a type", placeholder: "Something else you keep track of, like Vehicle") { name in
                guard !onto.types.contains(where: { $0.name.lowercased() == name.lowercased() }) else { return }
                save { o in
                    o.links.append(.init(from: name, label: "belongs to", to: o.types.first?.name ?? name))
                    o.types.append(.init(name: name, examples: [], fields: []))
                }
            }
        } header: { Text("Types") } footer: { Text("Already built for you from the \(store.business?.n ?? "") template. You can stop here, or make it fit better. Swipe one to remove it.") }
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
    var body: some View {
        let off = Set(store.off)
        ForEach(store.business.map(store.catalog.teams) ?? []) { team in
            let isOn = !off.contains(team.id)
            Section {
                Toggle(isOn: flip(team.id, off)) {
                    HStack(spacing: 12) {
                        CompanyArt(art: team.art, size: 40)
                        CompanyText(title: store.teamName(team), detail: "\(companyLeads(store.leadName(team), team.bots.filter { !off.contains("\(team.id)/\($0.name)") }.count)). \(team.goal)")
                    }
                }
                .companyRow()
                if isOn {
                    DisclosureGroup("Names and bots") {
                        CompanyField(label: "Team name", value: store.teamName(team)) { store.setName("team:\(team.id)", $0); return true }
                        CompanyField(label: "Lead’s name", value: store.nameOf("bot:\(team.ln)", team.ln)) {
                            store.rename(.init(isBot: true, name: store.nameOf("bot:\(team.ln)", team.ln), isYou: false, art: nil), to: $0)
                        }
                        ForEach(team.bots, id: \.self) { bot in
                            Toggle(isOn: flip("\(team.id)/\(bot.name)", off)) {
                                HStack(spacing: 12) { CompanyArt(art: bot.art, size: 28); Text(store.nameOf("bot:\(team.id)/\(bot.name)", bot.name)) }
                            }
                            .companyRow()
                        }
                    }
                    .companyRow()
                }
            }
        }
    }

    private func flip(_ id: String, _ off: Set<String>) -> Binding<Bool> {
        Binding(get: { !off.contains(id) }, set: { on in if on == off.contains(id) { Haptics.selection(); store.flipOff(id) } })
    }
}

private struct SetupPeople: View {
    @ObservedObject private var store = CompanyStore.shared
    private static let sizes = [("me", "Just me"), ("few", "A few of us"), ("big", "A bigger company")]

    var body: some View {
        let size = store.setup("size")?.text ?? "few"
        Section {
            Picker("How many of you", selection: Binding(get: { size }, set: { store.setSetup([("size", .string($0))]) })) {
                ForEach(Self.sizes, id: \.0) { Text($0.1).tag($0.0) }
            }
            .companyRow()
        }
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
    @State private var computers: [ComputerRecord]?
    @State private var failed = false
    @State private var round = 0

    var body: some View {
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
        Section {
            CompanyNote(seats.isEmpty ? "No bot holds a seat yet. Give one a seat in Your people, or carry on."
                : "Your computer holds each bot to its rule. The line under a rule says when your computer has confirmed it. \(CompanyCapWords.ask) \(CompanyCapWords.limit(store.caps?.moneyApps)) \(CompanyCapWords.notCovered)").companyRow()
        }
        ForEach(seats) { seat in Section("\(seat.who), \(seat.title)") { CompanyRuleFields(seat: seat) } }
    }
}

/// The teams as they are really made. You can leave while it works.
private struct CompanyBuildingView: View {
    @ObservedObject private var store = CompanyStore.shared
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        let failed = store.building.contains { if case .failed = $0.state { return true } else { return false } }
        List {
            Section {
                VStack(alignment: .leading, spacing: 6) {
                    Text(store.isBuilding ? "Making \(store.name)" : failed ? "Some teams are not made yet" : "\(store.name) is ready")
                        .font(.title2.weight(.semibold)).foregroundStyle(Color("TextPrimary")).accessibilityAddTraits(.isHeader)
                    CompanyNote(store.isBuilding ? "Real bots, one team at a time. You can leave while it works." : failed ? "\(store.building.contains { $0.state == .ready } ? "The rest are ready. " : "")Try again makes only what is missing." : "Open a team to give it its first job.")
                }
                .listRowBackground(Color.clear)
                .listRowInsets(EdgeInsets(top: 8, leading: 20, bottom: 8, trailing: 20))
            }
            Section {
                ForEach(store.building) { item in
                    if let team = store.catalog.team(item.id) {
                        CompanyLink(to: .company(.team(team.id)), title: store.teamName(team), detail: line(item.state)) {
                            CompanyArt(art: team.art, size: 36).overlay(alignment: .bottomTrailing) { badge(item.state) }
                        }
                    }
                }
            }
            if !store.isBuilding {
                Section {
                    if failed { Button("Try again") { Haptics.light(); store.retryBuild() }.fontWeight(.semibold).companyRow() }
                    Button("Change the set up") { store.clearBuild(); store.setSetup([("step", .int(0))]) }.companyRow()
                    if !failed { Button("Done") { store.clearBuild(); dismiss() }.fontWeight(.semibold).companyRow() }
                }
            }
        }
        .companyList("Set up")
        .onChange(of: store.isBuilding) { _, now in if !now { failed ? Haptics.warning() : Haptics.success() } }
    }

    private func line(_ state: CompanyStore.Building.State) -> String {
        switch state {
        case .waiting: return "Waiting its turn"
        case .making: return "Making its bots"
        case .ready: return "Ready"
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
