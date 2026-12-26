import SwiftUI

/// The 3D floor in Office, off while it is rebuilt as a 3D view of the company
/// (web `office.floor`). Turn it on for one phone with the launch argument
/// `-allternit.flag.office.floor YES`.
enum OfficeFloorFlag {
    static let key = "allternit.flag.office.floor"
    static var isOn: Bool { UserDefaults.standard.bool(forKey: key) }
}

/// The company's pages on the Bots stack, opened from Office. Rooms, Computers and bot chats are the app's own screens.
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

/// Office without the 3D floor: the company home, or a way to sign in.
struct CompanyOfficeView: View {
    @ObservedObject private var auth = AuthManager.shared

    var body: some View {
        // The company is kept in the account, so signed out there is none to open.
        if auth.currentUserId != nil {
            CompanyPageView(page: .home)
        } else {
            FriendlyStateView(title: "Sign in to open your office", message: "Your company, its bots and what they are working on.",
                              actionTitle: "Sign in", action: { auth.isPresentingAuth = true }, art: .gizzi)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .background(Color("BgPrimary").ignoresSafeArea())
                .navigationTitle("Office")
                .navigationBarTitleDisplayMode(.inline)
        }
    }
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
    @StateObject private var top = CompanyHomeTop()

    var body: some View {
        List {
            // With the floor on, it shows these itself.
            if !OfficeFloorFlag.isOn { CompanyHomeNews(top: top) }
            if !store.isMade, store.building.isEmpty {
                CompanyEmpty(art: .gizzi, title: "Your office is empty", message: "Say what your business does. It builds your teams, their bots and a company brain.")
            } else if !store.building.isEmpty {
                Section {
                    CompanyLink(to: .company(.setup), title: "Making your teams",
                                detail: "\(store.building.filter { $0.state == .ready }.count) of \(companyCount(store.building.count, "team")) ready") {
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
        .modifier(CompanyHomeSheets(top: top))
        .task { await CompanyTodayView.refresh() }
        .task { if !OfficeFloorFlag.isOn { await top.load() } }
        .onDisappear { top.left() }
    }

    private var needs: Int { bots.bots.reduce(0) { $0 + OfficeNeeds.all(for: $1.id).count } }

    private func row(_ page: CompanyPage, _ title: String, _ icon: String, _ detail: String) -> some View {
        CompanyLink(to: .company(page), title: title, detail: detail) { CompanyIcon(name: icon) }
    }
}

/// A page with nothing in it yet: moving art, a line, and a way into Set up until there is a company.
struct CompanyEmpty: View {
    let art: EmptyArtKind
    let title: String
    let message: String
    var actionTitle: String?
    var action: (() -> Void)?
    @ObservedObject private var store = CompanyStore.shared
    @EnvironmentObject private var navigator: BotNavigator

    var body: some View {
        let setUp = action == nil && !store.isMade && store.building.isEmpty
        FriendlyStateView(title: title, message: message,
                          actionTitle: setUp ? (store.company["setup"] == nil ? "Set up your company" : "Finish setting up") : actionTitle,
                          action: setUp ? { navigator.open(.company(.setup)) } : action, art: art)
            .listRowInsets(EdgeInsets())
            .listRowBackground(Color.clear)
            .listRowSeparator(.hidden)
    }
}

/// What Office tells you before its pages: documents to sign, what happened
/// while you were away, and Autopilot. The same server calls the 3D floor makes.
@MainActor
final class CompanyHomeTop: ObservableObject {
    @Published var digest: FloorDigest?
    @Published var isAutopilotPresented = false
    @Published var isMainSetupPresented = false
    @Published var isTeamMapPresented = false
    /// The map's "Add a bot": the main-bot setup opens once the map has closed.
    var addBotAfterTeamMap = false
    @Published private(set) var floor: FloorStateV2?
    let autopilot = FloorAutopilotModel()
    let signs = OfficeSignRequestsModel()
    private var checked = false

    var mainBot: AgentRecord? {
        let store = BotModeStore.shared
        if let id = floor?.mainBotId, let bot = store.bot(id) { return bot }
        return store.bots.first { $0.isMainBot } ?? store.bots.first { $0.isPrimaryTemplateBot }
    }
    var mainBotName: String { mainBot?.botDisplayName ?? "your main bot" }

    func load() async {
        async let rules: Void = autopilot.load()
        async let sign: Void = signs.refresh(signedIn: true)
        async let news: Void = checkDigest()
        if let state = try? await BotModeClient.shared.floorState() { floor = state }
        _ = await (rules, sign, news)
    }

    /// Once per visit; shown after 30 minutes away. A failed load leaves last-seen alone for the next visit.
    private func checkDigest() async {
        guard !checked, let latest = try? await BotModeClient.shared.floorDigest() else { return }
        checked = true
        if latest.until - latest.since >= 30 * 60 * 1000, latest.count > 0 { digest = latest } else { markSeen() }
    }

    func markSeen() { Task { _ = try? await BotModeClient.shared.markFloorSeen() } }
    /// Leaving counts as seen, so the next digest covers only the time away.
    func left() { if checked { markSeen() } }
}

private struct CompanyHomeNews: View {
    @ObservedObject var top: CompanyHomeTop
    @ObservedObject private var autopilot: FloorAutopilotModel
    @ObservedObject private var signs: OfficeSignRequestsModel
    @ObservedObject private var bots = BotModeStore.shared
    @ObservedObject private var store = CompanyStore.shared
    @EnvironmentObject private var navigator: BotNavigator

    init(top: CompanyHomeTop) {
        self.top = top
        autopilot = top.autopilot
        signs = top.signs
    }

    var body: some View {
        if !signs.pending.isEmpty {
            OfficeSignCards(model: signs, signedIn: true).modifier(CompanyCardRow())
        }
        if let digest = top.digest {
            OfficeDigestView(digest: digest, mainBotName: top.mainBotName, onOpenBot: { id in
                top.digest = nil
                navigator.open(.chat(botId: id, sessionId: nil))
            }, onClose: { top.digest = nil })
                .modifier(CompanyCardRow())
                .onAppear { top.markSeen() }
        }
        // Before there is a company, one that can't be read yet is not worth a warning.
        if !bots.bots.isEmpty, store.isMade || autopilot.autopilot != nil {
            Section { autopilotRow }
        }
    }

    @ViewBuilder private var autopilotRow: some View {
        if top.mainBot == nil {
            Button { top.isMainSetupPresented = true } label: {
                HStack(spacing: 12) {
                    CompanyIcon(name: "bolt")
                    CompanyText(title: "Pick your main bot", detail: "It runs Autopilot for you")
                }
                .frame(maxWidth: .infinity, minHeight: 36, alignment: .leading)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .companyRow()
        } else {
            HStack(spacing: 12) {
                CompanyIcon(name: "bolt")
                CompanyText(title: "Autopilot", detail: line)
                Spacer(minLength: 8)
                if autopilot.autopilot != nil {
                    Toggle("Autopilot", isOn: Binding(get: { autopilot.enabled }, set: { on in Task { await autopilot.setEnabled(on) } }))
                        .labelsHidden()
                        .tint(Color("AccentPrimary"))
                        .disabled(autopilot.saving)
                } else if autopilot.state == .loading || autopilot.state == .idle {
                    ProgressView().controlSize(.small)
                } else {
                    Button("Try again") { Task { await autopilot.load() } }.buttonStyle(.borderless)
                }
                Button { top.isAutopilotPresented = true } label: {
                    Image(systemName: "info.circle").foregroundStyle(Color("TextSecondary")).frame(width: 36, height: 44).contentShape(Rectangle())
                }
                .buttonStyle(.borderless)
                .accessibilityLabel("Autopilot rules")
            }
            .companyRow()
        }
    }

    private var line: String {
        if let error = autopilot.saveError { return error }
        guard let now = autopilot.autopilot else {
            switch autopilot.state {
            case .offline: return "You're offline"
            case .failed: return "Unavailable right now"
            default: return "Checking"
            }
        }
        return now.enabled ? "On, \(companyCount(now.rules.count, "rule"))" : "Off"
    }
}

/// One of Office's own cards, as a row of its own.
private struct CompanyCardRow: ViewModifier {
    func body(content: Content) -> some View {
        Section {
            content.frame(maxWidth: .infinity).listRowInsets(EdgeInsets()).listRowBackground(Color.clear).listRowSeparator(.hidden)
        }
    }
}

/// The home's sheets, and the Team map button when that is on.
private struct CompanyHomeSheets: ViewModifier {
    @ObservedObject var top: CompanyHomeTop
    @ObservedObject private var bots = BotModeStore.shared
    @EnvironmentObject private var navigator: BotNavigator

    func body(content: Content) -> some View {
        content
            .sheet(isPresented: $top.isAutopilotPresented) {
                AutopilotSheet(model: top.autopilot, mainBotName: top.mainBotName, bots: bots.bots, pods: top.floor?.pods ?? [],
                               onOpenBotSettings: top.mainBot.map { bot -> () -> Void in { openSettings(bot.id) } })
                    .presentationDragIndicator(.visible)
            }
            .sheet(isPresented: $top.isMainSetupPresented) {
                MainBotSetupSheet(bots: bots.bots) { _ in
                    AgentHubStore.shared.fetchAgentsIfNeeded(force: true)
                    Task { await top.load() }
                }
                .presentationDetents([.medium, .large])
            }
            .sheet(isPresented: $top.isTeamMapPresented, onDismiss: {
                if top.addBotAfterTeamMap {
                    top.addBotAfterTeamMap = false
                    top.isMainSetupPresented = true
                }
            }) {
                TeamMapSheet(onAddBot: { top.addBotAfterTeamMap = true })
                    .presentationDetents([.large])
                    .presentationDragIndicator(.visible)
            }
            .toolbar {
                if TeamMapFlag.isOn, !OfficeFloorFlag.isOn {
                    ToolbarItem(placement: .topBarTrailing) {
                        Button { top.isTeamMapPresented = true } label: { Image(systemName: "person.3") }.accessibilityLabel("Team map")
                    }
                }
            }
    }

    /// Pushed once the Autopilot sheet has closed.
    private func openSettings(_ botId: String) {
        Task {
            try? await Task.sleep(for: .milliseconds(400))
            navigator.open(.settings(botId))
        }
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
                CompanyEmpty(art: .bell, title: "Nothing needs you right now", message: "When a bot has a question, it shows here.")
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
                CompanyEmpty(art: .people, title: "No teams yet", message: "Your teams and their bots show up here.")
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
