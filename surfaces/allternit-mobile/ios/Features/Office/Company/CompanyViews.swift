import SwiftUI

/// The company's pages, pushed from the Office floor's menu ("Your company")
/// on the Bots stack. Rooms, Computers and bot chats are the app's own screens.
enum CompanyPage: Hashable {
    case home, today, map
    case people, seat(String), whoSaysYes, titles
    case teams, team(String), handovers
    case renewals
    case brain, thing(String), ontology
    case documents, document(String), reading
    case businesses, business(String)
    case setup

    #if DEBUG
    /// `today`, `team:support`: a page by name, for `-open-office-company`.
    init?(debugName: String) {
        let parts = debugName.split(separator: ":", maxSplits: 1).map(String.init)
        let id = parts.count > 1 ? parts[1] : ""
        let pages: [String: CompanyPage] = [
            "home": .home, "today": .today, "map": .map, "people": .people, "seat": .seat(id), "whoSaysYes": .whoSaysYes, "titles": .titles,
            "teams": .teams, "team": .team(id), "handovers": .handovers, "renewals": .renewals, "brain": .brain, "thing": .thing(id),
            "ontology": .ontology, "documents": .documents, "document": .document(id), "reading": .reading, "businesses": .businesses,
            "business": .business(id), "setup": .setup,
        ]
        guard let name = parts.first, let page = pages[name] else { return nil }
        self = page
    }
    #endif
}

struct CompanyPageView: View {
    let page: CompanyPage
    @ObservedObject private var store = CompanyStore.shared
    @ObservedObject private var auth = AuthManager.shared
    @Environment(\.scenePhase) private var scenePhase

    var body: some View {
        content
            .navigationBarTitleDisplayMode(.inline)
            .background(Color("BgPrimary").ignoresSafeArea())
            .safeAreaInset(edge: .bottom, spacing: 0) { CompanyNotices() }
            .task(id: auth.currentUserId) { await store.open() }
            .onChange(of: scenePhase) { _, phase in
                // Coming back picks up what another device saved; leaving saves what is not saved yet.
                if phase == .active { Task { await store.open() } } else if phase == .background { Task { await store.flush() } }
            }
    }

    @ViewBuilder private var content: some View {
        if store.kept == nil {
            Group {
                if store.trouble != nil {
                    FriendlyStateView(style: .error, icon: "building.2", title: "Your company could not be opened",
                                      message: "Check your connection and try again.", actionTitle: "Try again", action: { store.retry() })
                } else {
                    ProgressView("Opening your company")
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .navigationTitle("Your company")
        } else {
            switch page {
            case .home: CompanyHomeView()
            case .today: CompanyTodayView()
            case .map: CompanyMapView()
            case .people: CompanyPeopleView()
            case .seat(let id): CompanySeatView(id: id)
            case .whoSaysYes: CompanyWhoSaysYesView()
            case .titles: CompanyTitlesView()
            case .teams: CompanyTeamsView()
            case .team(let id): CompanyTeamView(id: id)
            case .handovers: CompanyHandoversView()
            case .renewals: CompanyRenewalsView()
            case .brain: CompanyBrainView()
            case .thing(let id): CompanyThingView(id: id)
            case .ontology: CompanyOntologyView()
            case .documents: CompanyDocumentsView()
            case .document(let id): CompanyDocumentView(id: id)
            case .reading: CompanyReadingView()
            case .businesses: CompanyBusinessesView()
            case .business(let id): CompanyBusinessView(id: id)
            case .setup: CompanySetupView()
            }
        }
    }
}

// MARK: - Shared pieces

extension View {
    /// The pages' list: grouped rows on the app's white (or graphite) ground.
    func companyList(_ title: String) -> some View {
        listStyle(.insetGrouped)
            .scrollContentBackground(.hidden)
            .background(Color("BgPrimary"))
            .navigationTitle(title)
    }
    func companyRow() -> some View { listRowBackground(CompanyRowGround()) }
}

private struct CompanyRowGround: View {
    var body: some View { Color("BgPanel").overlay(Color("FillNeutral")) }
}

/// What did not save and what went wrong, over the bottom of every page.
private struct CompanyNotices: View {
    @ObservedObject private var store = CompanyStore.shared

    var body: some View {
        VStack(spacing: 8) {
            if let problem = store.problem {
                notice(problem, "OK") { store.problem = nil }
            }
            if let trouble = store.trouble, trouble != .load {
                if trouble.canRetry { notice(trouble.text, "Try again") { store.retry() } } else { notice(trouble.text, "OK") { store.dismissTrouble() } }
            }
        }
        .padding(.horizontal, 12)
        .padding(.bottom, store.problem == nil && store.trouble == nil ? 0 : 8)
    }

    private func notice(_ text: String, _ action: String, run: @escaping () -> Void) -> some View {
        HStack(alignment: .center, spacing: 12) {
            Text(text)
                .font(.footnote)
                .foregroundStyle(Color("TextPrimary"))
                .frame(maxWidth: .infinity, alignment: .leading)
                .fixedSize(horizontal: false, vertical: true)
            Button(action, action: run)
                .font(.footnote.weight(.semibold))
                .frame(minHeight: 44)
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 4)
        .background(RoundedRectangle(cornerRadius: 14, style: .continuous).fill(Color("BgPanel")))
        .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).stroke(Color("BorderStrong"), lineWidth: 1))
        .onAppear { UIAccessibility.post(notification: .announcement, argument: text) }
    }
}

/// A row that opens another page: a picture, a name and a line under it.
struct CompanyLink<Lead: View>: View {
    let to: BotRoute
    let title: String
    var detail: String?
    var trailing: String?
    @ViewBuilder var lead: Lead

    var body: some View {
        NavigationLink(value: to) {
            HStack(spacing: 12) {
                lead
                CompanyText(title: title, detail: detail)
                if let trailing {
                    Spacer(minLength: 8)
                    Text(trailing).font(.footnote).foregroundStyle(Color("TextSecondary"))
                }
            }
            .frame(minHeight: 36)
        }
        .companyRow()
    }
}

struct CompanyText: View {
    let title: String
    var detail: String?
    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(title).foregroundStyle(Color("TextPrimary"))
            if let detail, !detail.isEmpty {
                Text(detail).font(.footnote).foregroundStyle(Color("TextSecondary")).lineLimit(3)
            }
        }
    }
}

struct CompanyIcon: View {
    let name: String
    @ScaledMetric(relativeTo: .body) private var size: CGFloat = 28
    var body: some View {
        Image(systemName: name).foregroundStyle(Color("TextSecondary")).frame(width: size, height: size).accessibilityHidden(true)
    }
}

/// A small grey line under or instead of rows.
struct CompanyNote: View {
    let text: String
    init(_ text: String) { self.text = text }
    var body: some View {
        Text(text).font(.footnote).foregroundStyle(Color("TextSecondary")).fixedSize(horizontal: false, vertical: true)
    }
}

/// The catalog's picture for a team's lead or bot.
struct CompanyArt: View {
    let art: String
    var size: CGFloat = 32
    var body: some View {
        if let url = BotAvatarSource.webAssetURL(CompanyCatalog.artPaths(art).portrait) {
            PortraitAvatar(url: url, size: size).frame(width: size, height: size).accessibilityHidden(true)
        }
    }
}

/// Who holds a seat: the bot's own look, or a person's initial.
struct CompanyFace: View {
    let holder: CompanySeat.Holder?
    var size: CGFloat = 32
    @ObservedObject private var bots = BotModeStore.shared

    var body: some View {
        Group {
            if let holder, holder.isBot, let bot = bots.bots.first(where: { $0.botDisplayName == holder.name }) {
                BotAvatarView(bot: bot, size: size)
            } else if let art = holder?.art, holder?.isBot == true {
                CompanyArt(art: art, size: size)
            } else {
                Circle()
                    .fill(holder == nil ? Color.clear : Color("FillNeutral"))
                    .overlay(Circle().stroke(Color("BorderStrong"), style: StrokeStyle(lineWidth: 1, dash: holder == nil ? [3, 3] : [])))
                    .overlay {
                        if let holder {
                            Text(holder.name.prefix(1).uppercased()).font(.system(size: size * 0.42, weight: .semibold)).foregroundStyle(Color("TextPrimary"))
                        }
                    }
            }
        }
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }
}

/// A row that opens a menu: the choice sits at the end.
struct CompanyMenuRow<Items: View>: View {
    let label: String
    let value: String
    @ViewBuilder var items: Items

    var body: some View {
        Menu { items } label: {
            HStack(spacing: 6) {
                Text(label).foregroundStyle(Color("TextPrimary")).layoutPriority(1)
                Spacer(minLength: 12)
                Text(value).foregroundStyle(Color("TextSecondary")).multilineTextAlignment(.trailing)
                Image(systemName: "chevron.up.chevron.down").font(.footnote).foregroundStyle(Color("TextSecondary")).accessibilityHidden(true)
            }
            .frame(minHeight: 28)
            .contentShape(Rectangle())
        }
        .accessibilityElement(children: .combine)
        .companyRow()
    }
}

/// A field that saves when you leave it or press return. `onSave` answers false when the name is taken.
struct CompanyField: View {
    let label: String
    let value: String
    var placeholder = ""
    var allowsEmpty = false
    let onSave: (String) -> Bool

    @State private var text = ""
    @State private var taken = false
    @FocusState private var focused: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(label).font(.caption).foregroundStyle(Color("TextSecondary")).accessibilityHidden(true)
            TextField(placeholder.isEmpty ? label : placeholder, text: $text)
                .focused($focused)
                .submitLabel(.done)
                .accessibilityLabel(label)
                .frame(minHeight: 28)
            if taken { Text("Someone here already has that name.").font(.footnote).foregroundStyle(Theme.statusError) }
        }
        .onAppear { text = value }
        .onChange(of: value) { _, next in if !focused { text = next } }
        .onChange(of: text) { _, _ in taken = false }
        .onChange(of: focused) { _, now in if !now { save() } }
        .onDisappear(perform: save)
        .companyRow()
    }

    private func save() {
        let next = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard next != value else { return }
        guard !next.isEmpty || allowsEmpty else { text = value; return }
        taken = !onSave(next)
    }
}

/// One line and an Add button; the words stay until they are taken.
struct CompanyAddLine: View {
    let label: String
    let placeholder: String
    let onAdd: (String) -> Void
    @State private var text = ""

    private var typed: String { text.trimmingCharacters(in: .whitespacesAndNewlines) }

    var body: some View {
        HStack(spacing: 10) {
            TextField(placeholder, text: $text, axis: .vertical)
                .accessibilityLabel(label)
                .onSubmit(add)
            Button("Add", action: add).disabled(typed.isEmpty).buttonStyle(.borderless).font(.body.weight(.semibold))
        }
        .frame(minHeight: 36)
        .companyRow()
    }

    private func add() {
        guard !typed.isEmpty else { return }
        Haptics.light()
        onAdd(typed)
        text = ""
    }
}

func companyLeads(_ name: String, _ bots: Int) -> String { bots == 0 ? "\(name) leads it" : "\(name) leads \(companyCount(bots, "bot"))" }
func companyCount(_ n: Int, _ one: String) -> String { "\(n) \(one)\(n == 1 ? "" : "s")" }

// MARK: - Home

struct CompanyHomeView: View {
    @ObservedObject private var store = CompanyStore.shared
    @ObservedObject private var bots = BotModeStore.shared
    @ObservedObject private var asks = AgentAskStore.shared

    var body: some View {
        List {
            if !store.isMade || !store.building.isEmpty {
                Section {
                    CompanyLink(to: .company(.setup), title: store.building.isEmpty ? "Set up your company" : "Making your teams",
                                detail: store.building.isEmpty ? "Pick your kind of business and it fills in teams, words and documents. You can change all of it."
                                    : "\(store.building.filter { $0.state == .ready }.count) of \(companyCount(store.building.count, "team")) ready") {
                        CompanyIcon(name: "sparkles")
                    }
                }
            }
            Section {
                row(.today, "Today", "tray", needs == 0 ? "Nothing needs you right now" : "\(needs) \(needs == 1 ? "needs" : "need") you")
                row(.map, "Map", "point.3.connected.trianglepath.dotted", "You, your rooms and every team")
                CompanyLink(to: .groups, title: "Rooms", detail: bots.groups.isEmpty ? "Put two or more bots in one" : companyCount(bots.groups.count, "room")) { CompanyIcon(name: "bubble.left.and.bubble.right") }
                CompanyLink(to: .computers, title: "Computers", detail: "Watch a screen or take over") { CompanyIcon(name: "desktopcomputer") }
            }
            Section {
                row(.people, "People and teams", "person.2", "\(companyCount(store.seats.count, "seat")), \(companyCount(store.joined.count, "team"))")
                row(.renewals, "Renewals", "calendar", store.renewals.isEmpty ? "What you pay for, on a calendar" : companyCount(store.renewals.count, "renewal"))
                row(.brain, "Company brain", "brain", companyCount(store.brain.things.count, "thing"))
                row(.documents, "Documents", "doc.text", store.docs.isEmpty ? "Files the company brain learns from" : companyCount(store.docs.count, "document"))
            }
            Section {
                row(.businesses, "Your business", "storefront", store.company["kind"]?.text ?? "Kinds of business to start from")
                if store.isMade { row(.setup, "Set up", "slider.horizontal.3", "Change anything and update your company") }
            }
        }
        .companyList(store.name)
        .task { await CompanyTodayView.refresh() }
    }

    private var needs: Int { bots.bots.reduce(0) { $0 + OfficeNeeds.all(for: $1.id).count } }

    private func row(_ page: CompanyPage, _ title: String, _ icon: String, _ detail: String) -> some View {
        CompanyLink(to: .company(page), title: title, detail: detail) { CompanyIcon(name: icon) }
    }
}

// MARK: - Today

/// Every question the bots have, answered with the floor's own approval card; the rest opens in the inbox.
struct CompanyTodayView: View {
    @ObservedObject private var bots = BotModeStore.shared
    @ObservedObject private var asks = AgentAskStore.shared
    @ObservedObject private var inbox = InboxStore.shared
    @EnvironmentObject private var navigator: BotNavigator
    @State private var skipped: Set<String> = []
    @State private var isInboxPresented = false

    private var waiting: [(bot: AgentRecord, need: OfficeNeed)] {
        bots.bots.flatMap { bot in OfficeNeeds.all(for: bot.id, skipping: skipped).map { (bot, $0) } }
    }

    var body: some View {
        let waiting = waiting
        List {
            if waiting.isEmpty, inbox.items.isEmpty {
                FriendlyStateView(style: .empty, icon: "checkmark.circle", title: "Nothing needs you right now",
                                  message: "When a bot has a question, it shows here.")
                    .listRowBackground(Color.clear)
            }
            ForEach(waiting, id: \.need.id) { item in
                Section {
                    OfficeApprovalCard(bot: item.bot, need: item.need, onDone: { _ in Haptics.success(); Task { await Self.refresh() } },
                                       onSkip: { skipped.insert(item.need.id) },
                                       onAnswerInThread: { navigator.openThread($0) })
                        // Clear of the row's rounded corners, which clip.
                        .listRowInsets(EdgeInsets(top: 8, leading: 8, bottom: 8, trailing: 8))
                        .listRowBackground(Color.clear)
                } header: {
                    HStack(spacing: 8) {
                        BotAvatarView(bot: item.bot, size: 22)
                        Text(item.bot.botDisplayName)
                    }
                    .textCase(nil)
                }
            }
            if !inbox.items.isEmpty {
                Section("Inbox") {
                    ForEach(inbox.items) { item in
                        Button {
                            inbox.focusedId = item.id
                            isInboxPresented = true
                        } label: {
                            HStack(spacing: 12) {
                                CompanyIcon(name: item.kind == "email_draft" ? "envelope" : "tray")
                                CompanyText(title: item.summary, detail: inbox.failures[item.id].map { FriendlyErrorMessage.from($0) } ?? item.botName)
                            }
                            .frame(maxWidth: .infinity, minHeight: 36, alignment: .leading)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .companyRow()
                    }
                }
            }
        }
        .companyList("Today")
        .refreshable { await Self.refresh() }
        .sheet(isPresented: $isInboxPresented) { InboxSheet() }
        .task {
            while !Task.isCancelled {
                await Self.refresh()
                try? await Task.sleep(for: .seconds(15))
            }
        }
    }

    /// The same calls the floor makes for its bots.
    static func refresh() async {
        AgentHubStore.shared.fetchAgentsIfNeeded()
        async let threads: Void = BotModeStore.shared.refreshThreads()
        async let groups: Void = BotModeStore.shared.refreshGroups()
        async let inbox: Void = InboxStore.shared.refresh()
        _ = await (threads, groups, inbox)
        await AgentAskStore.shared.refreshAll()
        let waiting = BotModeStore.shared.bots.filter { bot in
            BotModeStore.shared.threads(for: bot.id).contains { $0.archived != true && $0.group == "waiting" }
        }
        for bot in waiting.prefix(4) { await OfficeNeeds.refresh(botId: bot.id) }
    }
}

// MARK: - Map

struct CompanyMapView: View {
    @ObservedObject private var store = CompanyStore.shared
    @ObservedObject private var bots = BotModeStore.shared
    @State private var query = ""

    var body: some View {
        let you = store.seats.first(where: \.isYou)
        let teams = store.joined.compactMap(store.catalog.team).filter { !store.bots(of: $0.id).isEmpty }
        let others = bots.bots.filter { store.team(ofBot: $0.id) == nil }
        List {
            Section {
                CompanyLink(to: .company(.today), title: "You, \(you?.title ?? "Owner")", detail: waitingLine) { CompanyFace(holder: you?.holder) }
            }
            if teams.isEmpty {
                Section { CompanyNote("No teams yet. Create your company in Set up and they show up here.").companyRow() }
            }
            if !bots.groups.isEmpty {
                Section("Rooms") {
                    ForEach(bots.groups) { room in
                        CompanyLink(to: .group(room.id), title: room.name, detail: room.log.last?.text ?? "Nothing said yet") { CompanyIcon(name: "bubble.left.and.bubble.right") }
                    }
                }
            }
            ForEach(teams) { team in
                let crew = store.bots(of: team.id)
                Section {
                    CompanyLink(to: .company(.team(team.id)), title: store.teamName(team),
                                detail: companyLeads(store.leadName(team), max(0, crew.count - 1))) { CompanyArt(art: team.art) }
                    ForEach(shown(crew)) { CompanyBotRow(bot: $0) }
                }
            }
            if !shown(others).isEmpty {
                Section("Your other bots") { ForEach(shown(others)) { CompanyBotRow(bot: $0) } }
            }
        }
        .companyList("Map")
        .searchable(text: $query, prompt: "Search the map")
        .task { await CompanyTodayView.refresh() }
    }

    private var waitingLine: String {
        let n = bots.bots.reduce(0) { $0 + OfficeNeeds.all(for: $1.id).count }
        return n == 0 ? "Nothing needs you" : "\(companyCount(n, "question")) \(n == 1 ? "needs" : "need") you"
    }
    private func shown(_ list: [AgentRecord]) -> [AgentRecord] {
        let q = query.trimmingCharacters(in: .whitespaces)
        return q.isEmpty ? list : list.filter { $0.botDisplayName.localizedCaseInsensitiveContains(q) }
    }
}

/// A bot and what it does now; opens its computer.
struct CompanyBotRow: View {
    let bot: AgentRecord
    @ObservedObject private var store = BotModeStore.shared

    var body: some View {
        CompanyLink(to: .botComputer(bot.id), title: bot.botDisplayName, detail: Self.doing(bot, store.threads(for: bot.id))) {
            BotAvatarView(bot: bot, size: 32).accessibilityHidden(true)
        }
        .accessibilityHint("Opens its computer")
    }

    static func doing(_ bot: AgentRecord, _ threads: [BotThread]) -> String {
        let open = threads.filter { $0.archived != true }
        if open.contains(where: { $0.group == "waiting" }) { return "Waiting for your yes" }
        guard let work = open.first(where: { $0.group == "working" }) else { return "Asleep until its next job" }
        return work.statusLine.flatMap { $0.isEmpty ? nil : $0 } ?? work.displayTitle
    }
}

extension View {
    /// Asked before a sign-out that would delete company changes the account
    /// does not have. `leave` is what to do when the person agrees.
    func unsavedCompanyAlert(_ leave: Binding<(@MainActor () -> Void)?>) -> some View {
        alert("Some changes aren’t saved",
              isPresented: Binding(get: { leave.wrappedValue != nil }, set: { if !$0 { leave.wrappedValue = nil } }),
              presenting: leave.wrappedValue) { go in
            Button("Log out anyway", role: .destructive) { go() }
            Button("Stay logged in", role: .cancel) {}
        } message: { _ in
            Text("Your company in Office has changes that could not be saved to your account. Logging out deletes them from this phone.")
        }
    }
}
