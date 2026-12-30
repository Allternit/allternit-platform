import ClerkKit
import Combine
import Foundation

/// The company the person set up in Office, the same record the web and
/// Desktop use (allternit-ai src/views/office/company). Loaded once, kept on
/// this phone, and saved to the account a moment after every change.
///
/// Every change edits the raw tree (`CompanyJSON`), so a field this app
/// doesn't know is never dropped. A save that finds another device's revision
/// writes nothing and opens that one.
@MainActor
final class CompanyStore: ObservableObject {
    static let shared = CompanyStore()

    enum Trouble: Equatable {
        /// It could not be opened, and there is no copy here.
        case load
        /// The sign-in ended before it could be opened, and there is no copy here.
        case signIn
        case account(CompanyAccount.Trouble)

        var text: String {
            switch self {
            case .load: return "Your company could not be opened."
            case .signIn: return "Sign in again to open your company."
            case .account(.offline): return "You’re offline. Your changes are kept on this phone and save when you’re back."
            case .account(.signin): return "Sign in again to save your company to your account. Your changes are kept on this phone."
            case .account(.big): return "Your company has more text than your account can keep. Remove a document you don’t need, or make a team’s text shorter."
            case .account(.changed): return "Your company changed on another device, so the newest version was opened."
            case .account(.failed): return "Your changes did not save to your account. They are kept on this phone."
            }
        }
        var canRetry: Bool { self != .account(.changed) }
    }

    /// One part of the company while it is made: a type and a file are there or not, a team takes a while.
    struct Building: Identifiable, Equatable {
        enum Kind: String { case type, file, team }
        enum State: Equatable { case waiting, making, ready, failed(String) }
        let kind: Kind
        /// The type's id, the catalog's name for the file, or the team's id.
        let key: String
        let name: String
        var state: State
        var id: String { "\(kind.rawValue):\(key)" }
        var why: String? { if case .failed(let why) = state { return why } else { return nil } }
    }

    @Published private(set) var kept: CompanyKept?
    @Published private(set) var trouble: Trouble?
    /// Something that did not work, in plain words.
    @Published var problem: String?
    /// The parts of the last Create or Update, with how each is going.
    @Published private(set) var building: [Building] = []
    /// Teams whose bots are being made now.
    @Published private(set) var making: Set<String> = []
    @Published private(set) var reading = false
    /// What the computer holds the bots to, as it last said. Nil until it answered.
    @Published private(set) var caps: CompanyCapsAPI.Book?
    /// Why the computer could not be asked.
    @Published private(set) var capsTrouble: CompanyCapsAPI.Trouble?
    /// Why one bot's rule was not saved there.
    @Published private(set) var capTroubles: [String: CompanyCapsAPI.Trouble] = [:]
    /// Bots whose rule is on its way to the computer.
    @Published private(set) var capSaving: Set<String> = []

    let catalog = CompanyCatalog.shared
    private let account: CompanyAccount
    private let cache: CompanyCache
    private let model: CompanyModel
    private let capsAPI: CompanyCapsAPI
    private var capsPlace: String?
    /// What the person changed on each bot's seats, not yet on the computer.
    private var capEdits: [String: (edits: CompanyCap.Edits, seat: String?)] = [:]
    private var capTasks: [String: Task<Void, Never>] = [:]
    private let jobs = CompanyJobs()
    private let crewMaker: CompanyCrewMaker
    /// The teams and bots as the person confirmed them, so a second try makes the same ones.
    private var buildPlan: [CompanyPlan] = []
    private var ownRead: (raw: CompanyJSON?, own: [CompanyOwnTeam], teams: [CompanyCatalog.Team])?
    private var scope: CompanyScope?
    private var you = "You"
    private var timer: Task<Void, Never>?
    private var pushing: Task<Void, Never>?
    private var again = false
    private var isWorking = false
    /// Goes up when the account changes, so an answer for the old one is dropped.
    private var epoch = 0
    private var opened = false

    init(account: CompanyAccount = CompanyAccount(), cache: CompanyCache = CompanyCache(), model: CompanyModel = CompanyModel(),
         capsAPI: CompanyCapsAPI = CompanyCapsAPI(), crewMaker: CompanyCrewMaker = CompanyCrewMaker()) {
        self.account = account
        self.cache = cache
        self.model = model
        self.capsAPI = capsAPI
        self.crewMaker = crewMaker
        // The pages show names, faces and jobs from the account's bots, so they redraw when a bot does.
        botsWatch = AgentHubStore.shared.$agents.dropFirst().removeDuplicates().sink { [weak self] _ in self?.objectWillChange.send() }
    }

    private var botsWatch: AnyCancellable?

    // MARK: Open

    static func currentScope() -> CompanyScope? {
        guard let user = AuthManager.shared.currentUserId else { return nil }
        return CompanyScope(userId: user, orgId: SampleWorkspace.isEnabled ? nil : Clerk.shared.session?.lastActiveOrganizationId)
    }

    /// Opens the signed-in person's company: the copy here at once, then the account's.
    func open() async {
        guard let scope = Self.currentScope() else { return }
        opened = true
        await open(scope, you: AuthManager.shared.displayName)
        await checkCaps()
    }

    /// After an account switch: opens the new account's company when its pages were in use.
    func reopen() async { if opened { await open() } }

    func open(_ scope: CompanyScope, you: String) async {
        if self.scope != scope {
            reset()
            self.scope = scope
            kept = cache.read(scope)
        }
        self.you = you
        await load()
    }

    private func load() async {
        // A save on its way decides the revision; reading beside it could undo it.
        if timer != nil || pushing != nil { return }
        guard let scope else { return }
        let started = epoch
        do {
            let theirs = try await account.load(scope)
            guard started == epoch, timer == nil, pushing == nil else { return }
            if trouble != .account(.changed) { trouble = nil }
            guard let theirs else {
                if var mine = kept, mine.dirty || mine.rev != nil {
                    (mine.id, mine.rev) = (nil, nil)
                    kept = mine
                    await push()
                } else if kept == nil {
                    // Not saved until something changes.
                    kept = CompanyKept(id: nil, rev: nil, company: Self.blank(you: you))
                }
                return
            }
            if let mine = kept, mine.dirty, mine.rev == theirs.rev { await push(); return }
            guard kept?.rev != theirs.rev || kept?.id != theirs.id else { return }
            if kept?.dirty == true { trouble = .account(.changed) }
            showTheirs(theirs)
        } catch is CancellationError {
        } catch {
            guard started == epoch else { return }
            let why = error as? CompanyAccount.Trouble
            trouble = kept == nil ? (why == .signin ? .signIn : .load) : .account(why ?? .failed)
        }
    }

    func retry() {
        Task { if kept?.dirty == true { await push() } else { await load() } }
    }
    func dismissTrouble() { trouble = nil }

    /// Saves what is still unsaved, before the account goes away, also changes
    /// left from an earlier launch. False when a copy on this phone still has
    /// changes the account does not: signing out then deletes them.
    @discardableResult
    func flush() async -> Bool {
        if SampleWorkspace.isEnabled { return true }
        return await flush(Self.currentScope())
    }

    func flush(_ current: CompanyScope?) async -> Bool {
        if scope == nil, let current, let mine = cache.read(current), mine.dirty { (scope, kept) = (current, mine) }
        if kept?.dirty == true {
            timer?.cancel()
            timer = nil
            await push()
        }
        return kept?.dirty != true && !cache.hasUnsaved
    }

    /// Forgets the open company. `clearDisk`: every copy on this phone too (sign-out, another person).
    func reset(clearDisk: Bool = false) {
        // The 3D office holds a copy too. The first company to open has nothing to take back.
        if clearDisk || scope != nil { OfficeTower.shared.forget() }
        epoch += 1
        timer?.cancel()
        pushing?.cancel()
        (timer, pushing, again) = (nil, nil, false)
        (scope, kept, trouble, problem) = (nil, nil, nil, nil)
        (building, buildPlan, making, reading, isWorking) = ([], [], [], false, false)
        jobs.stopWatching()
        for task in capTasks.values { task.cancel() }
        (caps, capsTrouble, capsPlace) = (nil, nil, nil)
        (capTroubles, capSaving, capEdits, capTasks) = ([:], [], [:], [:])
        if clearDisk { cache.clear() }
    }

    static func blank(you: String) -> CompanyJSON {
        .make([
            ("seats", .array([.make([("id", .string("you")), ("title", .string("Owner")), ("boss", .null), ("holder", person(you, isYou: true))])])),
            ("names", .empty), ("joined", .array([])), ("over", .empty), ("rules", .empty), ("renewals", .array([])),
            ("brains", .make([("main", .make([
                ("name", .string("Company brain")), ("home", .string("company")),
                ("kinds", .make([("Company", .make([("p", .strings(["Name"])), ("must", .null)]))])),
                ("s", .array([])),
                ("n", .make([("company", .array([.string("Your company"), .string("Company"), .string("all"), .array([])]))])),
                ("l", .array([])),
            ]))])),
            ("docs", .array([])), ("crew", .empty),
            ("leaveOut", .make(["bank", "id", "pay", "health"].map { ($0, .bool(true)) })),
        ])
    }

    private static func person(_ name: String, isYou: Bool) -> CompanyJSON {
        .make([("kind", .string("person")), ("name", .string(name))] + (isYou ? [("you", .bool(true))] : []))
    }

    // MARK: Save

    private func show(_ next: CompanyKept) {
        kept = next
        if let scope { cache.write(next, scope: scope) }
    }

    /// Another device's version. Its rules may tighten a bot here, but only this
    /// person's own change may loosen one, so what was on its way loses that.
    private func showTheirs(_ theirs: CompanyKept) {
        for bot in capEdits.keys { capEdits[bot]?.edits = [] }
        show(theirs)
    }

    /// One change to the record: kept here now, saved to the account a moment later.
    func edit(_ change: (inout CompanyJSON) -> Void) {
        guard var next = kept else { return }
        change(&next.company)
        guard next.company != kept?.company else { return }
        next.dirty = true
        show(next)
        timer?.cancel()
        timer = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(900))
            guard !Task.isCancelled, let self else { return }
            self.timer = nil
            await self.push()
        }
    }

    private func push() async {
        if let pushing {
            again = true
            await pushing.value
            return
        }
        let started = epoch
        let task = Task { [weak self] in
            guard let self else { return }
            repeat {
                self.again = false
                await self.pushOnce()
            } while self.again && !Task.isCancelled
            // Cleared here, not after the wait below: a save asked for in between would be skipped.
            if started == self.epoch { self.pushing = nil }
        }
        pushing = task
        await task.value
        if pushing == task { pushing = nil }
    }

    private func pushOnce() async {
        guard let scope, let mine = kept else { return }
        let started = epoch
        do {
            let saved = try await account.save(mine, scope: scope)
            guard started == epoch, var now = kept else { return }
            let changedSince = now.company != mine.company
            (now.id, now.rev, now.dirty) = (saved.id, saved.rev, changedSince)
            show(now)
            trouble = nil
        } catch is CancellationError {
        } catch CompanyAccount.Trouble.changed {
            let theirs = try? await account.load(scope)
            guard started == epoch else { return }
            if let theirs { showTheirs(theirs) }
            trouble = .account(theirs == nil ? .failed : .changed)
        } catch {
            guard started == epoch else { return }
            trouble = .account(error as? CompanyAccount.Trouble ?? .failed)
        }
    }

    // MARK: Reading

    var company: CompanyJSON { kept?.company ?? .empty }
    var isMade: Bool { company["made"]?.flag == true }
    /// The open company belongs to who is signed in now.
    var isMine: Bool { scope != nil && scope == Self.currentScope() }
    /// Choices count only before the company is made. After that only its progress is left to show.
    var canSetUp: Bool { kept != nil && isMine && !isMade && building.isEmpty }
    var name: String {
        let name = company["name"]?.text ?? ""
        return name.isEmpty ? "Your company" : name
    }
    var seats: [CompanySeat] { (company["seats"]?.items ?? []).compactMap(CompanySeat.init) }
    private func readOwn() -> (own: [CompanyOwnTeam], teams: [CompanyCatalog.Team]) {
        let raw = company["own"]
        if let ownRead, ownRead.raw == raw { return (ownRead.own, ownRead.teams) }
        let own = CompanyOwnTeam.read(raw), teams = catalog.teams(with: own)
        ownRead = (raw, own, teams)
        return (own, teams)
    }
    /// The teams the owner made.
    var own: [CompanyOwnTeam] { readOwn().own }
    /// Every team there is: the owner's own first, then the built-in ones.
    var teams: [CompanyCatalog.Team] { readOwn().teams }
    func team(_ id: String) -> CompanyCatalog.Team? { teams.first { $0.id == id } }
    /// The teams in the company, the owner's own first.
    var joined: [String] { CompanyCatalog.joined(company, own: own) }
    /// Whether there is a company to show: it was made, a built-in team was turned on, or a team has its bots.
    /// Own teams that are only planned don't make one.
    var hasCompany: Bool { isMade || joined.contains { !$0.hasPrefix("own-") } || !(company["crew"]?.fields.pairs ?? []).isEmpty }
    var renewals: [CompanyRenewal] { (company["renewals"]?.items ?? []).compactMap(CompanyRenewal.init) }
    var docs: [CompanyDoc] { (company["docs"]?.items ?? []).compactMap(CompanyDoc.init) }
    /// The first one is the company's own.
    private var brainKey: String { company["brains"]?.fields.keys.first ?? "main" }
    var brain: CompanyBrain { CompanyBrain(company["brains"]?[brainKey] ?? Self.blank(you: you)["brains"]?["main"] ?? .empty) }
    /// The thing a page or 3D names, in whichever brain holds it.
    func find(_ thing: String) -> (key: String, id: String)? {
        CompanyBrains.find(company["brains"], thing) ?? (brain.thing(thing) == nil ? nil : (brainKey, thing))
    }
    func brain(_ key: String) -> CompanyBrain { key == brainKey ? brain : CompanyBrain(company["brains"]?[key] ?? .empty) }
    func outside(_ thing: String, in key: String) -> String { CompanyBrains.outside(company["brains"], key, thing) }
    /// The page's place in 3D, which knows a thing by its name outside its brain.
    func place(_ page: CompanyPage) -> OfficePlace {
        if case .thing(let name) = page, let at = find(name) { return OfficePlace(kind: "thing", id: outside(at.id, in: at.key)) }
        return OfficePlace(page)
    }
    var leaveOut: Set<String> { Set((company["leaveOut"]?.fields.pairs ?? []).filter { $0.value.flag == true }.map(\.key)) }

    func nameOf(_ key: String, _ was: String) -> String { company["names"]?[key]?.text ?? was }
    func teamName(_ team: CompanyCatalog.Team) -> String { team.name(nameOf) }
    /// Empty when nobody leads the team.
    func leadName(_ team: CompanyCatalog.Team) -> String {
        if let bot = lead(team) { return bot.botDisplayName }
        return team.leadName(nameOf)
    }
    /// The team's lead, once it is in the account.
    func lead(_ team: CompanyCatalog.Team) -> AgentRecord? { team.leadKey.flatMap { crew(team.id)[$0] }.flatMap(BotModeStore.shared.bot) }
    /// The bots of a team by place (`CompanyPlace.key`), then the real bot.
    func crew(_ team: String) -> [String: String] {
        Dictionary((company["crew"]?[team]?.fields.pairs ?? []).compactMap { pair in pair.value.text.map { (pair.key, $0) } }, uniquingKeysWith: { a, _ in a })
    }
    /// The team's bots that are in the account now, its lead first.
    func bots(of team: String) -> [AgentRecord] {
        let crew = crew(team), ids = Set(crew.values), lead = self.team(team)?.leadKey.flatMap { crew[$0] }
        let all = BotModeStore.shared.bots.filter { ids.contains($0.id) }
        return all.filter { $0.id == lead } + all.filter { $0.id != lead }
    }
    /// A bot belongs to the team it was made for; the rest are yours without a team.
    func team(ofBot id: String) -> String? { joined.first { crew($0).values.contains(id) } }

    func rules(_ team: CompanyCatalog.Team) -> [String] { company["rules"]?[team.id].map(\.texts) ?? team.rules }

    func overseer(_ team: CompanyCatalog.Team) -> CompanySeat? {
        let seats = seats
        if let chosen = company["over"]?[team.id]?.text, let seat = seats.first(where: { $0.id == chosen }) { return seat }
        let id = CompanyChart.overseer(seats, team: team.id, lead: team.leadName(nameOf))
        return seats.first { $0.id == id }
    }

    // MARK: Seats

    private func editSeat(_ id: String, _ change: (inout CompanyJSON) -> Void) {
        edit { c in
            c["seats"] = .array((c["seats"]?.items ?? []).map { seat in
                guard seat["id"]?.text == id else { return seat }
                var seat = seat
                change(&seat)
                return seat
            })
        }
    }

    @discardableResult
    func addSeat(title: String, person: String?) -> String {
        let all = seats
        let id = "seat-\(Self.stamp())-\(all.count)"
        let isYou = all.contains { $0.isYou && $0.holder?.name == person }
        edit { c in
            c["seats"] = .array((c["seats"]?.items ?? []) + [.make([
                ("id", .string(id)), ("title", .string(title)),
                ("holder", person.map { Self.person($0, isYou: isYou) } ?? .null),
                ("boss", CompanyChart.boss(for: title, in: all).map(CompanyJSON.string) ?? .null),
            ])])
        }
        return id
    }

    /// "Priya Shah, CTO": takes the empty seat with that title, else adds one.
    func add(person: String, title: String) {
        if let empty = seats.first(where: { $0.holder == nil && $0.title.lowercased() == title.lowercased() }) {
            fill(empty.id, person: person)
        } else {
            addSeat(title: title, person: person)
        }
    }

    func fill(_ seat: String, person: String) {
        let isYou = seats.contains { $0.isYou && $0.holder?.name == person }
        editSeat(seat) { $0["holder"] = Self.person(person, isYou: isYou) }
    }
    func fill(_ seat: String, bot: AgentRecord) {
        // A bot that gets a seat after Create follows the answer from Set up, unless the seat has its own.
        let known = seats.first { $0.id == seat }
        let rule = isMade && known?.rule == nil && known?.holder?.isBot != true ? draft.decide : nil
        editSeat(seat) {
            if let rule { $0["yes"] = .string(rule.rawValue) }
            $0["holder"] = .make([("kind", .string("bot")), ("look", .string("host")), ("name", .string(bot.botDisplayName)), ("job", .string(bot.botTagline)), ("botId", .string(bot.id))])
        }
        syncCap(bot.id, seat: seat, edits: [])
    }
    /// Ties a seat from before seats kept their bot to the real one.
    func link(_ seat: String, to bot: AgentRecord) {
        editSeat(seat) { $0["holder"]?["botId"] = .string(bot.id) }
        syncCap(bot.id, seat: seat, edits: [])
    }
    /// The one bot in the account with this seat's name, when the seat has no bot of its own yet.
    func bot(named holder: CompanySeat.Holder?) -> AgentRecord? {
        guard let holder, holder.isBot, holder.botId == nil else { return nil }
        let found = BotModeStore.shared.bots.filter { $0.botDisplayName == holder.name }
        return found.count == 1 ? found[0] : nil
    }
    func empty(_ seat: String) { editSeat(seat) { $0["holder"] = .null } }
    func setTitle(_ seat: String, _ title: String) { editSeat(seat) { $0["title"] = .string(CompanyChart.findTitle(title)?.n ?? title) } }
    func setBoss(_ seat: String, _ boss: String?) { editSeat(seat) { $0["boss"] = boss.map(CompanyJSON.string) ?? .null } }
    func setRule(_ seat: String, _ rule: CompanySeat.Rule) {
        editSeat(seat) { $0["yes"] = .string(rule.rawValue) }
        syncCap(ofSeat: seat, edits: .mode)
    }
    func setLimit(_ seat: String, _ limit: Double) {
        editSeat(seat) { $0["limit"] = .double(max(0, limit)) }
        syncCap(ofSeat: seat, edits: .item)
    }
    /// Nil: no daily amount.
    func setLimitDay(_ seat: String, _ limit: Double?) {
        editSeat(seat) { $0["limitDay"] = limit.map { .double(max(0, $0)) } }
        syncCap(ofSeat: seat, edits: .day)
    }

    // MARK: Caps on the computer

    enum CapState: Equatable {
        /// The seat has no real bot, so there is nobody to hold to the rule.
        case unlinked
        case checking, saving
        /// The computer confirmed exactly this.
        case applied(CompanyCapsAPI.Row?)
        /// The computer has a tighter one, and keeps it until the person loosens it.
        case tighter(CompanyCap)
        /// The computer does not hold the bot to this yet.
        case missing
        case trouble(CompanyCapsAPI.Trouble)
    }

    /// A bot in several seats is held to the tightest of them.
    func wantedCap(_ bot: String) -> CompanyCap {
        seats.filter { $0.holder?.isBot == true && $0.holder?.botId == bot }.map(CompanyCap.init).reduce(.open, CompanyCap.tighter)
    }

    func capState(_ bot: String?) -> CapState {
        guard let bot else { return .unlinked }
        if capSaving.contains(bot) { return .saving }
        let row = caps?.rows[bot], known = row?.cap ?? .open, wanted = wantedCap(bot)
        if caps != nil, known == wanted { return .applied(row) }
        if let trouble = capTroubles[bot] ?? capsTrouble { return .trouble(trouble) }
        guard caps != nil else { return .checking }
        return wanted.isLooser(than: known) && !known.isLooser(than: wanted) ? .tighter(known) : .missing
    }

    /// Caps for bots without a seat here: they left it, or another bot made them. They stay until a person lifts them.
    var leftoverCaps: [(bot: String, cap: CompanyCap)] {
        let seated = Set(seats.compactMap { $0.holder?.botId })
        return (caps?.rows ?? [:]).filter { !seated.contains($0.key) && ($0.value.org.isEmpty || $0.value.org == scope?.org) && $0.value.cap != .open }
            .map { ($0.key, $0.value.cap) }.sorted { $0.bot < $1.bot }
    }

    /// Asks the computer what it has. Opening the pages only reads: a rule the
    /// person lifted elsewhere stays lifted until they turn it on again.
    func checkCaps() async {
        guard scope != nil, kept != nil, capSaving.isEmpty else { return }
        await loadCaps()
        guard caps != nil, capSaving.isEmpty else { return }
        (capTroubles, capEdits) = ([:], [:])
    }

    private func loadCaps() async {
        let started = epoch, place = await capsAPI.place()
        do {
            let book = try await capsAPI.load()
            guard started == epoch else { return }
            (caps, capsPlace, capsTrouble) = (book, place, nil)
        } catch is CancellationError {
        } catch {
            guard started == epoch else { return }
            // What it said before is not confirmed any more.
            (caps, capsTrouble) = (nil, error as? CompanyCapsAPI.Trouble ?? .failed)
        }
    }

    private func syncCap(ofSeat id: String, edits: CompanyCap.Edits) {
        guard let holder = seats.first(where: { $0.id == id })?.holder, holder.isBot else { return }
        if let bot = holder.botId { syncCap(bot, seat: id, edits: edits) } else if let bot = bot(named: holder) { link(id, to: bot) }
    }

    /// The person's own press: the computer gets the seats' rule, also when that is looser.
    func useSeatRule(_ bot: String) {
        capTroubles[bot] = nil
        syncCap(bot, seat: nil, edits: .all)
    }

    /// Tries what did not go through again.
    func retryCap(_ bot: String) {
        guard caps == nil, capEdits[bot] == nil else { return syncCap(bot, seat: nil, edits: []) }
        capsTrouble = nil
        Task { await checkCaps() }
    }

    /// Sends one bot's rule a moment after the last change.
    private func syncCap(_ bot: String, seat: String?, edits: CompanyCap.Edits) {
        let before = capEdits[bot]
        // Someone who could not see the computer's rule can't have meant to loosen it.
        capEdits[bot] = ((before?.edits ?? []).union(caps == nil ? [] : edits), seat ?? before?.seat)
        capTroubles[bot] = nil
        capSaving.insert(bot)
        let last = capTasks[bot], started = epoch
        last?.cancel()
        capTasks[bot] = Task { [weak self] in
            await last?.value
            try? await Task.sleep(for: .milliseconds(700))
            guard !Task.isCancelled, let self, started == self.epoch else { return }
            // Its own task: a new change stops the wait, never a write on its way.
            let write = Task { await self.writeCap(bot) }
            await write.value
            guard !Task.isCancelled, started == self.epoch else { return }
            self.capTasks[bot] = nil
            self.capSaving.remove(bot)
        }
    }

    private func writeCap(_ bot: String) async {
        let started = epoch
        let place = await capsAPI.place()
        guard started == epoch else { return }
        capTroubles[bot] = nil
        if caps == nil || place != capsPlace {
            // Another computer: its own rule was not on screen when this was changed.
            capEdits[bot]?.edits = []
            await loadCaps()
        }
        // Read after the waits: another device's version may have come in.
        guard started == epoch, let change = capEdits.removeValue(forKey: bot), let org = scope?.org, let book = caps else { return }
        let row = book.rows[bot], known = row?.cap ?? .open
        let next = CompanyCap.next(seat: wantedCap(bot), known: known, edits: change.edits)
        guard next != known else { return }
        let held = seats.filter { $0.holder?.botId == bot }
        // Nil for a bot that left its seat.
        let seat = (held.first { $0.id == change.seat } ?? held.first)?.id
        do {
            try await capsAPI.save(bot, CompanyCapsAPI.body(next, seat: seat, org: org, version: row?.version), !change.edits.isEmpty)
            guard started == epoch else { return }
            // Read back: only what the computer says it has counts as enforced.
            await loadCaps()
        } catch {
            guard started == epoch else { return }
            let why = error as? CompanyCapsAPI.Trouble ?? .failed
            if why == .changed {
                await loadCaps()
                guard started == epoch else { return }
            } else {
                capEdits[bot] = (change.edits.union(capEdits[bot]?.edits ?? []), change.seat)
            }
            capTroubles[bot] = why
        }
    }

    /// Its team moves up to the seat above.
    func removeSeat(_ id: String) {
        edit { c in
            let all = c["seats"]?.items ?? []
            let up = all.first { $0["id"]?.text == id }?["boss"] ?? .null
            c["seats"] = .array(all.filter { $0["id"]?.text != id }.map { seat in
                guard seat["boss"]?.text == id else { return seat }
                var seat = seat
                seat["boss"] = up
                return seat
            })
        }
    }

    /// Renames a person or bot on every seat they hold. False when someone else has the name, or other bots can't send work to it.
    @discardableResult
    func rename(_ holder: CompanySeat.Holder, to raw: String) -> Bool {
        let to = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !to.isEmpty else { return false }
        if to == holder.name { return true }
        let taken = seats.contains { $0.holder?.isBot == holder.isBot && $0.holder?.name != holder.name && $0.holder?.name.lowercased() == to.lowercased() }
        guard !taken else { return false }
        // A bot of your own has its name in its team.
        if holder.isBot, var team = own.first(where: { $0.bots.contains { CompanyWords.same($0.name, holder.name) } }) {
            for i in team.bots.indices where CompanyWords.same(team.bots[i].name, holder.name) { team.bots[i].name = to }
            guard team.wrong(among: own).isEmpty else { return false }
            Task { [team] in do { try await saveTeam(team) } catch { problem = CompanyProblem.text(error) } }
            return true
        }
        guard !holder.isBot || !CompanyWords.cantReach(to) else { return false }
        edit { c in
            c["seats"] = .array((c["seats"]?.items ?? []).map { seat in
                guard seat["holder"]?["name"]?.text == holder.name, (seat["holder"]?["kind"]?.text == "bot") == holder.isBot, var next = seat["holder"] else { return seat }
                var seat = seat
                next["name"] = .string(to)
                seat["holder"] = next
                return seat
            })
            if holder.isBot {
                let key = c["names"]?.fields.pairs.first { $0.key.hasPrefix("bot:") && $0.value.text == holder.name }?.key ?? "bot:\(holder.name)"
                Self.set(&c, "names", key, .string(to))
            }
        }
        return true
    }

    // MARK: Teams

    private static func set(_ c: inout CompanyJSON, _ group: String, _ key: String, _ value: CompanyJSON?) {
        var next = c[group] ?? .empty
        next[key] = value
        c[group] = next
    }

    func setName(_ key: String, _ to: String) { edit { Self.set(&$0, "names", key, .string(to)) } }
    func setOverseer(_ team: String, seat: String) { edit { Self.set(&$0, "over", team, .string(seat)) } }
    /// Set up shows the same teams, so updating the company from there keeps this choice.
    func toggleTeam(_ id: String) {
        let on = !joined.contains(id)
        if catalog.team(id) != nil {
            edit { c in
                let rest = (c["joined"]?.texts ?? []).filter { $0 != id }
                c["joined"] = .strings(on ? rest + [id] : rest)
            }
        }
        change { $0.turnTeam(id, on: on) }
    }

    /// Rules go into the record and into the instructions of every bot made for the team.
    func setRules(_ team: CompanyCatalog.Team, _ rules: [String]) {
        edit { Self.set(&$0, "rules", team.id, .strings(rules)) }
        let crew = crew(team.id), started = epoch
        Task {
            do { try await crewMaker.teach(team: team.id, crew: crew, rules: rules) } catch {
                if started == epoch { problem = CompanyProblem.text(error) }
            }
            if started == epoch { AgentHubStore.shared.fetchAgentsIfNeeded(force: true) }
        }
    }

    // MARK: Teams of your own

    /// Every team's bots, as `crew(_:)`.
    var crews: [String: [String: String]] {
        Dictionary((company["crew"]?.fields.keys ?? []).map { ($0, crew($0)) }, uniquingKeysWith: { a, _ in a })
    }

    /// Whether the record still fits in the account after a change. One that is too big already may still get smaller.
    private func hasRoom(_ change: (inout CompanyJSON) -> Void) -> Bool {
        var next = company
        change(&next)
        guard let size = try? CompanyPack.pack(next).utf8.count else { return false }
        return size <= CompanyPack.maxPacked || size <= (try? CompanyPack.pack(company).utf8.count) ?? 0
    }

    /// The same, with the bots of these teams in it.
    func fits(_ plan: [CompanyPlan]) -> Bool {
        let crews = crews
        return hasRoom { c in
            for team in plan {
                Self.set(&c, "crew", team.id, .make(team.places.map { ($0.key, .string(crews[team.id]?[$0.key] ?? UUID().uuidString.lowercased())) }))
            }
        }
    }

    private static func put(_ team: CompanyOwnTeam, in all: [CompanyOwnTeam]) -> CompanyJSON {
        .array((all.contains { $0.id == team.id } ? all.map { $0.id == team.id ? team : $0 } : all + [team]).map(\.json))
    }

    /// Adds or changes a team of your own. No bot is made here; the ones made for it get the change.
    /// Throws the reason in plain words. After "The team is saved, but" only its bots are behind, and saving again tries them.
    func saveTeam(_ team: CompanyOwnTeam) async throws {
        guard kept != nil else { throw CompanyProblem("Your company is not open. Try again.") }
        guard !isBuilding, !making.contains(team.id) else { throw CompanyProblem("Your company is still being made. Change the team when it is ready.") }
        let next = team.tidied, all = own, was = all.first { $0.id == next.id }
        if let wrong = next.wrong(among: all).first { throw CompanyProblem(wrong.why) }
        guard hasRoom({ $0["own"] = Self.put(next, in: all) }) else {
            throw CompanyProblem("Your company would be bigger than your account can keep. Make this team’s text shorter, or remove a document you don’t need.")
        }
        func before(_ bot: CompanyOwnBot) -> CompanyOwnBot? { was?.bots.first { $0.id == bot.id } }
        let moved = Set(next.bots.filter { before($0)?.use != $0.use }.map(\.id)), had = crew(next.id)
        let renamed = Dictionary(next.bots.compactMap { bot in before(bot).flatMap { $0.name == bot.name ? nil : ($0.name.lowercased(), bot.name) } }, uniquingKeysWith: { a, _ in a })
        let isInUse = isMade || company["crew"]?[next.id] != nil
        edit { c in
            c["own"] = Self.put(next, in: all)
            if isInUse {
                Self.set(&c, "crew", next.id, .make(next.bots.compactMap { bot in (bot.use ?? (moved.contains(bot.id) ? nil : had[bot.id])).map { (bot.id, .string($0)) } }))
            }
            if !renamed.isEmpty {
                c["seats"] = .array((c["seats"]?.items ?? []).map { seat in
                    guard var holder = seat["holder"], holder["kind"]?.text == "bot", let to = renamed[holder["name"]?.text?.lowercased() ?? ""] else { return seat }
                    var seat = seat
                    holder["name"] = .string(to)
                    seat["holder"] = holder
                    return seat
                })
            }
        }
        // What was said about a name does not count for another bot in the place.
        if !moved.isEmpty { change { draft in for id in moved { draft.answer(CompanyPlace.key(next.id, id), nil) } } }

        let shown = CompanyCatalog.Team(next), made = crew(next.id), off = Set(off), started = epoch
        let here = shown.places(nameOf).filter { $0.isLead || made[$0.key] != nil || !off.contains(CompanyPlace.key(next.id, $0.key)) }
        let used = Set(next.bots.filter { $0.use != nil }.map(\.id))
        let mine = roles(shown, here).filter { made[$0.place.key] != nil && !used.contains($0.place.key) }
        guard !mine.isEmpty else { return }
        defer { if started == epoch { AgentHubStore.shared.fetchAgentsIfNeeded(force: true) } }
        try await crewMaker.update(team: next.id, roles: mine, crew: made)
    }

    /// Takes a team of your own out of the company. Its bots stay in the account.
    func removeTeam(_ id: String) {
        guard !isBuilding, !making.contains(id) else {
            problem = "Your company is still being made. Remove the team when it is ready."
            return
        }
        let left = own.filter { $0.id != id }
        func isIts(_ key: String) -> Bool { key == id || key.hasPrefix("\(id)/") }
        edit { c in
            c["own"] = .array(left.map(\.json))
            for group in ["crew", "rules", "over"] where c[group]?[id] != nil { Self.set(&c, group, id, nil) }
            if var setup = c["setup"] {
                if let off = setup["off"]?.texts { setup["off"] = .strings(off.filter { !isIts($0) }) }
                if var same = setup["same"] {
                    for key in same.fields.keys where isIts(key) { same[key] = nil }
                    setup["same"] = same
                }
                c["setup"] = setup
            }
        }
    }

    /// The bots of the account, with the place each was made for. Asked now.
    func accountBots() async throws -> [CompanyAccountBot] { try await crewMaker.accountBots() }

    /// Everything Create makes, under the names the bots get.
    var plan: [CompanyPlan] { let draft = draft; return draft.plan(draft.teamsOn, nameOf: nameOf, crew: crews) }

    /// One team as it would be made now, next to the other teams of the company.
    func plan(for id: String) -> CompanyPlan? {
        guard let team = team(id) else { return nil }
        let joined = Set(joined)
        return draft.plan(teams.filter { $0.id != id && joined.contains($0.id) } + [team], nameOf: nameOf, crew: crews).last
    }

    /// The places of a team without a bot in the account.
    func missing(_ id: String) -> [CompanyPlace] {
        let crew = crew(id), here = Set(BotModeStore.shared.bots.map(\.id))
        return (plan(for: id)?.places ?? []).filter { place in
            guard let bot = crew[place.key] else { return true }
            return !here.isEmpty && !here.contains(bot)
        }
    }

    /// The place a bot has in the company.
    func place(ofBot id: String) -> (team: CompanyCatalog.Team, key: String)? {
        for team in joined.compactMap({ self.team($0) }) {
            if let key = crew(team.id).first(where: { $0.value == id })?.key { return (team, key) }
        }
        return nil
    }
    /// What the bot in this place is told, under the name it has.
    func record(_ team: CompanyCatalog.Team, _ key: String, name: String) -> CompanyBotRecord? {
        var places = team.places(nameOf)
        for i in places.indices where places[i].key == key { places[i].name = name }
        return CompanyBotRecord(team, key: key, nameOf: nameOf, places: places)
    }

    /// Your own press: puts this job in the instructions of a bot that took a place, and in the work it takes.
    func addJob(_ record: CompanyBotRecord, to bot: String) async {
        let started = epoch
        do {
            try await crewMaker.addJob(record, to: bot)
            try await AgentHubStore.shared.refreshAgent(id: bot)
        } catch { if started == epoch { problem = CompanyProblem.text(error) } }
    }

    private func roles(_ team: CompanyCatalog.Team, _ places: [CompanyPlace]) -> [CompanyCrewMaker.Role] {
        places.compactMap { place in CompanyBotRecord(team, key: place.key, nameOf: nameOf, places: places).map { .init(place: place, record: $0) } }
    }

    /// Makes the bots a team still misses. The problem is told here.
    func makeTeam(_ plan: CompanyPlan) async {
        let started = epoch
        do { try await makeCrew(plan) } catch { if started == epoch { problem = CompanyProblem.text(error) } }
    }

    private func makeCrew(_ plan: CompanyPlan) async throws {
        guard let team = team(plan.id) else { return }
        // One at a time per team: two at once would make its bots twice.
        guard making.insert(team.id).inserted else { throw CompanyProblem("Its bots are already being made.") }
        let started = epoch
        defer { if started == epoch { making.remove(team.id) } }
        // A try after a change to a team of your own makes the bots it has now.
        let now = team.places(nameOf)
        let places = plan.places.compactMap { place -> CompanyPlace? in
            guard var known = now.first(where: { $0.key == place.key }) else { return nil }
            guard team.own != nil else { return place }
            known.use = place.use
            return known
        }
        // Also after a failure: the bots made before it are there.
        defer { if started == epoch { AgentHubStore.shared.fetchAgentsIfNeeded(force: true) } }
        try await crewMaker.make(team: team.id, roles: roles(team, places), rules: rules(team), known: crew(team.id), model: MeetTemplateCreate.currentModel()) { [weak self] key, id in
            guard let self, started == self.epoch else { return }
            self.edit { c in
                var crew = c["crew"]?[team.id] ?? .empty
                crew[key] = .string(id)
                Self.set(&c, "crew", team.id, crew)
            }
            // A seat already held by this name now has its real bot.
            let name = places.first { $0.key == key }?.name
            for seat in self.seats where seat.holder?.isBot == true && seat.holder?.botId == nil && seat.holder?.name == name {
                self.editSeat(seat.id) { $0["holder"]?["botId"] = .string(id) }
                self.syncCap(id, seat: seat.id, edits: [])
            }
        }
    }

    /// A new name for a made bot, in its own profile.
    func renameBot(_ bot: AgentRecord, to name: String) async {
        do {
            guard !CompanyWords.cantReach(name) else { throw CompanyProblem(CompanyWords.unreachable) }
            guard let row = try await MeetAgentsAPI.roster().first(where: { $0.id == bot.id }) else { throw CompanyProblem("That bot is not here any more.") }
            var profile = row.profile, config = row.config
            profile["displayName"] = .string(name)
            config["botProfile"] = .object(profile)
            try await MeetAgentsAPI.update(id: bot.id, body: ["bot_profile": .object(profile), "config": .object(config)])
            try await AgentHubStore.shared.refreshAgent(id: bot.id)
        } catch { problem = CompanyProblem.text(error) }
    }

    /// Throws when the job cannot start, so the page keeps the words. A later failure is told here.
    func giveJob(_ text: String, to bot: AgentRecord) async throws {
        let started = epoch
        try await jobs.give(text, to: bot) { [weak self] why in
            guard let self, started == self.epoch else { return }
            self.problem = "\(bot.botDisplayName) could not finish “\(text)”. \(why)"
        }
    }

    // MARK: Renewals

    func addRenewal(name: String, day: Int, price: Double, yearlyMonth: Int?) {
        var pairs: [(String, CompanyJSON)] = [
            ("id", .string("added-\(Int(Date().timeIntervalSince1970 * 1000))")), ("n", .string(name)), ("d", .int(min(max(day, 1), 31))), ("a", .double(price)),
        ]
        if let yearlyMonth { pairs += [("year", .int(1)), ("m", .int(yearlyMonth))] }
        edit { $0["renewals"] = .array(($0["renewals"]?.items ?? []) + [.make(pairs)]) }
    }
    func removeRenewal(_ id: String) { edit { $0["renewals"] = .array(($0["renewals"]?.items ?? []).filter { $0["id"]?.text != id }) } }

    // MARK: Company brain

    private func editBrain(_ other: String? = nil, _ change: (inout CompanyJSON) -> Void) {
        let key = other ?? brainKey
        edit { c in
            var brain = c["brains"]?[key] ?? Self.blank(you: you)["brains"]?["main"] ?? .empty
            change(&brain)
            Self.set(&c, "brains", key, brain)
        }
    }

    /// The thing with this name, made when there is none.
    private static func thing(_ b: inout CompanyJSON, _ name: String, _ type: String) -> String {
        if let known = b["n"]?.fields.pairs.first(where: { $0.value[0]?.text?.lowercased() == name.lowercased() }) { return known.key }
        let id = "t-\(stamp())-\(b["n"]?.fields.count ?? 0)"
        if b["kinds"]?[type] == nil { set(&b, "kinds", type, .make([("p", .strings(["Name"])), ("must", .null)])) }
        set(&b, "n", id, .array([.string(name), .string(type), .string("all"), .array([])]))
        return id
    }

    private static func editFacts(_ b: inout CompanyJSON, _ id: String, _ change: (inout [CompanyJSON]) -> Void) {
        var parts = b["n"]?[id]?.items ?? []
        guard parts.count > 3 else { return }
        var facts = parts[3].items
        change(&facts)
        parts[3] = .array(facts)
        set(&b, "n", id, .array(parts))
    }

    @discardableResult
    func addThing(_ name: String, type: String, fact: String? = nil) -> String {
        var id = ""
        if let fact {
            addFacts([.init(thing: name, type: type, fact: fact)], from: nil)
            return brain.things.first { $0.name.lowercased() == name.lowercased() }?.id ?? ""
        }
        editBrain { id = Self.thing(&$0, name, type) }
        return id
    }
    func addFact(_ text: String, to thing: String, in brain: String? = nil) {
        editBrain(brain) { Self.editFacts(&$0, thing) { $0.append(.array([.string(text), .string("You wrote it")])) } }
    }
    /// Changes one fact and keeps what it said before.
    func editFact(_ row: Int, of thing: String, to text: String, in brain: String? = nil) {
        editBrain(brain) { b in
            var old: CompanyJSON?
            Self.editFacts(&b, thing) { facts in
                guard facts.indices.contains(row) else { return }
                old = facts[row]
                facts[row] = .array([.string(text), .string("You, just now")])
            }
            guard let old else { return }
            let before = CompanyJSON.array([.string(old[0]?.text ?? ""), .string(old[1]?.text ?? "")])
            Self.set(&b, "before", thing, .array([before] + (b["before"]?[thing]?.items ?? [])))
        }
    }
    func connect(_ from: String, _ label: String, _ to: String, in brain: String? = nil) {
        let link = CompanyJSON.strings([from, to, label])
        editBrain(brain) { b in
            let all = b["l"]?.items ?? []
            if !all.contains(link) { b["l"] = .array(all + [link]) }
        }
    }
    func removeThing(_ id: String, in brain: String? = nil) {
        editBrain(brain) { b in
            Self.set(&b, "n", id, nil)
            b["l"] = .array((b["l"]?.items ?? []).filter { $0[0]?.text != id && $0[1]?.text != id })
        }
    }

    func ask(_ question: String) async throws -> (answer: String, used: [String])? {
        try await model.answer(question, brain: brain, docs: docs)
    }

    // MARK: Documents

    func setLeaveOut(_ id: String, _ on: Bool) { edit { Self.set(&$0, "leaveOut", id, .bool(on)) } }

    /// Reads the words of each file here on the phone, takes out what is left out, and keeps the rest.
    @discardableResult
    func addDocs(_ urls: [URL]) async -> [String] {
        reading = true
        let started = epoch
        defer { if started == epoch { reading = false } }
        var added: [String] = []
        for (index, url) in urls.enumerated() {
            let name = url.lastPathComponent
            let text = await Task.detached(priority: .userInitiated) { CompanyFileText.read(url) }.value
            guard started == epoch else { return added }
            guard let text else {
                problem = "\(name) has no words it can read. Try a PDF, Word, text or spreadsheet file."
                continue
            }
            // Read now, so a switch changed while the file was being read still counts.
            let words = CompanyClean.clean(text, leaveOut: leaveOut)
            let day = Date().formatted(.dateTime.month(.abbreviated).day().locale(Locale(identifier: "en_US")))
            let doc = CompanyJSON.make([
                ("id", .string("d-\(Self.stamp())-\(index)")), ("n", .string(name)), ("s", .string("Added \(day)")), ("from", .string("Your files")),
                ("b", .array([.array([.string("text"), .string("What it says"), .string(words), .array([])])])),
            ])
            edit { c in c["docs"] = .array((c["docs"]?.items ?? []).filter { $0["n"]?.text != name } + [doc]) }
            added.append(name)
        }
        return added
    }
    func removeDoc(_ id: String) { edit { $0["docs"] = .array(($0["docs"]?.items ?? []).filter { $0["id"]?.text != id }) } }

    /// Looks for facts in a document. Nothing is saved until you add them.
    func findFacts(_ id: String) async throws -> [CompanyModel.Found] {
        guard let doc = docs.first(where: { $0.id == id }) else { return [] }
        return try await model.learn(from: doc, brain: brain, depth: draft.depth)
    }

    func addFacts(_ list: [CompanyModel.Found], from docId: String?) {
        let doc = docs.first { $0.id == docId }
        var learned: [CompanyJSON] = []
        editBrain { b in
            let home = b["home"]?.text ?? "company"
            for found in list {
                let id = Self.thing(&b, found.thing, found.type)
                Self.editFacts(&b, id) { facts in
                    guard !facts.contains(where: { $0[0]?.text == found.fact }) else { return }
                    facts.append(.array([.string(found.fact)] + (doc.map { [.string($0.name), .string($0.id), .int(0)] } ?? [.string("You wrote it")])))
                }
                let links = b["l"]?.items ?? []
                if id != home, !links.contains(where: { $0[0]?.text == id || $0[1]?.text == id }) {
                    b["l"] = .array(links + [.strings([home, id, "has"])])
                }
                learned.append(.strings([id, found.fact]))
            }
        }
        guard let doc else { return }
        edit { c in
            c["docs"] = .array((c["docs"]?.items ?? []).map { item in
                guard item["id"]?.text == doc.id, var parts = item["b"]?.items, var first = parts.first?.items, first.count > 3 else { return item }
                first[3] = .array(first[3].items + learned)
                parts[0] = .array(first)
                var item = item
                item["b"] = .array(parts)
                return item
            })
        }
    }

    // MARK: Set up

    func setup(_ key: String) -> CompanyJSON? { company["setup"]?[key] }
    func setSetup(_ pairs: [(String, CompanyJSON)]) {
        edit { c in for (key, value) in pairs { Self.set(&c, "setup", key, value) } }
    }

    /// Set up's one saved draft, for the pages and for 3D.
    var draft: CompanyDraft { CompanyDraft(saved: company["setup"] ?? .empty, catalog: catalog, own: own) }
    func change(_ change: (inout CompanyDraft) -> Void) {
        let was = draft
        var next = was
        change(&next)
        guard next.saved != was.saved else { return }
        edit { $0["setup"] = next.saved }
    }

    var business: CompanyCatalog.Business? { draft.business }
    var ontology: CompanyOntology { draft.ontology }
    var off: [String] { draft.off }

    var isBuilding: Bool { building.contains { $0.state == .waiting || $0.state == .making } }

    /// Create or update: the record first, then each team's bots, one team at a time.
    /// Goes on when the page is closed. Only the person's yes on the list of bots (`CompanyConfirmView`) calls it.
    func build() {
        guard building.isEmpty, kept != nil, let business else { return }
        let draft = draft, title = draft.name.isEmpty ? "Your company" : draft.name
        let onto = draft.ontology, teams = draft.teamsOn
        buildPlan = plan
        edit { c in
            c["name"] = .string(title)
            c["kind"] = .string(business.n)
            c["made"] = .bool(true)
            // A team of your own is in the company unless it is off, so it is never in this list.
            c["joined"] = .strings(teams.filter { $0.own == nil }.map(\.id))
        }
        // What the person already taught it stays; new types and relationships are added.
        editBrain { b in
            b["name"] = .string(title)
            var kinds = CompanyJSON.make(onto.types.map { ($0.name, .make([("p", .strings($0.fields.isEmpty ? ["Name"] : $0.fields)), ("must", .null)])) })
            for (key, value) in b["kinds"]?.fields.pairs ?? [] { kinds[key] = value }
            b["kinds"] = kinds
            let known = b["s"]?.items ?? []
            b["s"] = .array(known + onto.links.map { .strings([$0.from, $0.label, $0.to]) }.filter { !known.contains($0) })
            let home = b["home"]?.text ?? "company"
            Self.set(&b, "n", home, .array([.string(title), .string("Company"), .string("all"), b["n"]?[home]?[3] ?? .array([])]))
        }
        if let rule = draft.decide {
            for seat in seats where seat.holder?.isBot == true && seat.rule == nil {
                editSeat(seat.id) { $0["yes"] = .string(rule.rawValue) }
                // Without `edits` the computer may only become stricter: one answer for all bots never loosens a rule it holds.
                syncCap(ofSeat: seat.id, edits: [])
            }
        }
        // The types are in the record now, so they are ready. The rest is checked or made.
        building = draft.types.filter(\.isOn).map { Building(kind: .type, key: $0.id, name: $0.kind.name, state: .ready) }
            + draft.files.map { Building(kind: .file, key: $0.name, name: $0.name, state: .waiting) }
            + teams.map { Building(kind: .team, key: $0.id, name: teamName($0), state: .waiting) }
        work()
    }

    /// Makes only what is missing: one part, or all that failed. What is ready, being made or waiting stays as it is.
    func retryBuild(_ id: String? = nil) {
        for part in building where part.why != nil && (id == nil || part.id == id) { mark(part.id, .waiting) }
        work()
    }

    func clearBuild() { if !isBuilding { building = [] } }
    /// The finished company's last screen goes when another page is opened in 3D.
    func leaveFinishedBuild() { if !building.isEmpty, building.allSatisfy({ $0.state == .ready }) { building = [] } }

    /// One part after another, until none waits. A part tried again joins the end of the same line.
    private func work() {
        guard !isWorking, isBuilding else { return }
        isWorking = true
        let started = epoch
        Task {
            while started == epoch, let part = building.first(where: { $0.state == .waiting }) {
                mark(part.id, .making)
                var end = Building.State.ready
                do { try await make(part) } catch { end = .failed(CompanyProblem.text(error)) }
                if started == epoch { mark(part.id, end) }
            }
            if started == epoch { isWorking = false }
        }
    }

    private func make(_ part: Building) async throws {
        switch part.kind {
        case .type: return
        case .file:
            // The words of a file are kept when it is added. One it could not read never got there.
            guard let file = draft.files.first(where: { $0.name == part.key }), !file.isFromApp else { return }
            guard docs.contains(where: { $0.name == file.from }) else { throw CompanyProblem("The file could not be read. Add it again.") }
        case .team:
            if let plan = buildPlan.first(where: { $0.id == part.key }) { try await makeCrew(plan) }
        }
    }

    private func mark(_ id: String, _ state: Building.State) {
        if let index = building.firstIndex(where: { $0.id == id }) { building[index].state = state }
    }

    /// The web's id stamp: milliseconds in base 36.
    private static func stamp() -> String { String(Int(Date().timeIntervalSince1970 * 1000), radix: 36) }
}
