import ImageIO
import SwiftUI

/// "Pages" or "3D", at the top right of every Office page and of the 3D office itself.
struct OfficeSwitch: View {
    /// Nil on the 3D office.
    let place: OfficePlace?
    @EnvironmentObject private var navigator: BotNavigator

    var body: some View {
        Picker("Show Office as", selection: Binding(get: { place == nil }, set: { threeD in
            Haptics.light()
            if threeD { navigator.showTower(at: place ?? .lobby) } else { navigator.leaveTower() }
        })) {
            Text("Pages").tag(false)
            Text("3D").tag(true)
        }
        .pickerStyle(.segmented)
        .fixedSize()
    }
}

extension View {
    /// The switch on one of Office's pages.
    @ViewBuilder func officeSwitch(_ place: OfficePlace) -> some View {
        if OfficeFloorFlag.isOn {
            toolbar { ToolbarItem(placement: .topBarTrailing) { OfficeSwitch(place: place) } }
        } else {
            self
        }
    }
}

/// The switch on Rooms, Computers and one of them, which Bots opens too: there only when Office opened them.
struct OfficeSwitchFromOffice: ViewModifier {
    let place: OfficePlace
    /// Its own buttons fill the bar, so the switch gets a row under it.
    var ownRow = false
    @EnvironmentObject private var navigator: BotNavigator

    func body(content: Content) -> some View {
        if !OfficeFloorFlag.isOn || !navigator.isInOffice {
            content
        } else if ownRow {
            content.safeAreaInset(edge: .top, spacing: 0) {
                OfficeSwitch(place: place)
                    .frame(maxWidth: .infinity, alignment: .trailing)
                    .padding(.horizontal, 16)
                    .padding(.bottom, 8)
                    .background(Color("BgPrimary"))
            }
        } else {
            content.officeSwitch(place)
        }
    }
}

extension BotNavigator {
    var isInOffice: Bool {
        path.contains { route in
            switch route {
            case .office, .officeTower, .company: return true
            default: return false
            }
        }
    }

    /// 3D goes on top of the page you are on, so Pages and Back both return to that page.
    func showTower(at place: OfficePlace) {
        if place.kind != "setup" { CompanyStore.shared.leaveFinishedBuild() }
        OfficeTower.shared.go(place)
        turn(to: path.filter { $0 != .officeTower } + [.officeTower])
    }

    func leaveTower() {
        guard path.last == .officeTower else { return }
        let below = Array(path.dropLast()), store = CompanyStore.shared
        // Set up goes on where it was left in 3D, also when it was started from another page.
        let toSetup = OfficeTower.shared.isSettingUp && (store.canSetUp || !store.building.isEmpty) && below.last != .company(.setup)
        turn(to: toSetup ? below + [.company(.setup)] : below)
    }

    /// Two views of one place: it changes at once, without sliding.
    private func turn(to next: [BotRoute]) {
        var still = Transaction()
        still.disablesAnimations = true
        withTransaction(still) { path = next }
    }
}

/// The 3D office with the company in it. What it opens goes on top, and Back returns to it.
struct OfficeTowerView: View {
    @ObservedObject private var tower = OfficeTower.shared
    @ObservedObject private var store = CompanyStore.shared
    @ObservedObject private var bots = BotModeStore.shared
    @ObservedObject private var rounds = GroupChatRounds.shared
    @ObservedObject private var colors = BotColorStore.shared
    @ObservedObject private var asks = AgentAskStore.shared
    @ObservedObject private var inbox = InboxStore.shared
    @ObservedObject private var auth = AuthManager.shared
    @EnvironmentObject private var navigator: BotNavigator
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.colorScheme) private var colorScheme
    @State private var maker = CompanyFeedMaker()
    @State private var isOnScreen = false
    /// The inbox was read once, so the words of waiting mail are known and can be taken out.
    @State private var hasRead = false
    /// The Create question is open.
    @State private var isAsking = false
    /// What to type in the app, by its step of Set up.
    @State private var beside: Beside?
    private struct Beside: Identifiable { let id: Int }

    var body: some View {
        let feed = maker.feed(hasRead: hasRead), setup = maker.setup(hasRead: hasRead, isAsking: isAsking)
        ZStack {
            if let web = tower.web {
                OfficeTowerPage(web: web).ignoresSafeArea(edges: .bottom)
            }
            switch tower.state {
            case .loading, .off:
                ProgressView("Opening the 3D office")
                    .padding(16)
                    .background(RoundedRectangle(cornerRadius: 12).fill(Color("BgPanel")))
            case .updating:
                FriendlyStateView(title: "3D office is updating", message: "Your pages work as usual. Try 3D again in a few minutes.",
                                  actionTitle: "Back to Pages", action: { navigator.leaveTower() }, art: .gizzi)
            case .failed:
                FriendlyStateView(style: .error, icon: "wifi.exclamationmark", title: "The 3D office didn’t load",
                                  message: "Check your connection and try again.", actionTitle: "Try again", action: { tower.retry(dark: colorScheme == .dark) })
            case .ready:
                EmptyView()
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .safeAreaInset(edge: .top, spacing: 0) {
            if tower.isSettingUp, tower.showsSetup, store.canSetUp || !store.building.isEmpty {
                CompanySetupBar(isAsking: $isAsking) { beside = Beside(id: 0) }
            }
        }
        .sheet(item: $beside) { CompanySetupSheet(step: $0.id) }
        // Made, or another person: there is nothing left to type.
        .onChange(of: store.canSetUp) { _, can in if !can { (isAsking, beside) = (false, nil) } }
        .background(Color("BgPrimary").ignoresSafeArea())
        .navigationTitle("Office")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar { ToolbarItem(placement: .topBarTrailing) { OfficeSwitch(place: nil) } }
        .onAppear {
            isOnScreen = true
            show()
        }
        .onDisappear {
            isOnScreen = false
            isAsking = false
            tower.hide()
        }
        .onChange(of: scenePhase) { _, phase in
            guard isOnScreen else { return }
            if phase == .active { show() } else if phase == .background { tower.hide() }
        }
        .onChange(of: auth.currentUserId) { _, _ in if isOnScreen { show() } }
        // Let go while it was on screen: another company was opened.
        .onChange(of: tower.state) { _, state in if state == .off, isOnScreen { show() } }
        .onChange(of: feed, initial: true) { _, next in tower.send(feed: next, roster: maker.roster(), setup: setup) }
        .onChange(of: setup, initial: true) { _, next in tower.send(feed: feed, roster: maker.roster(), setup: next) }
        .task(id: auth.currentUserId) { await store.open() }
        .task(id: auth.currentUserId) {
            hasRead = false
            // The same calls Today makes: the threads carry each bot's state and questions.
            while !Task.isCancelled {
                await CompanyTodayView.refresh()
                guard !Task.isCancelled else { return }
                hasRead = true
                try? await Task.sleep(for: .seconds(15))
            }
        }
    }

    private func show() {
        guard let user = auth.currentUserId else { return navigator.leaveTower() }
        tower.open = { [weak navigator] route in
            // While Set up is open in 3D, what has to be typed comes up over it.
            if tower.isSettingUp, store.canSetUp, case .company(let page) = route, let step = CompanyFeed.stepBeside(page) {
                beside = Beside(id: step)
            } else {
                if route != .company(.setup) { store.leaveFinishedBuild() }
                navigator?.open(route)
            }
        }
        tower.setUp = { word in
            // Choices go into the draft and nowhere else. Only a press on Create here makes anything.
            switch word {
            case .makeAgain(let id) where store.isMine: store.retryBuild(id)
            case .askToCreate where store.canSetUp: isAsking = true
            case .choose(let key, let value) where store.canSetUp:
                isAsking = false
                store.change { $0.apply(key, value) }
            default: break
            }
        }
        tower.show(account: user, dark: colorScheme == .dark)
    }
}

/// One bot's own computer screen, again and again, while the person looks at
/// it in 3D (web bot-screen.ts). A picture is handed over and forgotten: it is
/// never written down, logged or kept.
@MainActor
enum BotScreen {
    /// The account's computers answer 30 requests a minute together.
    private static let every = 3.0, slowest = 60.0
    /// 3D reads no picture bigger than this.
    private nonisolated static let biggest = 2_000_000

    /// Until its task is cancelled. Nil when there is no live picture. The server says whether this person may see it.
    static func watch(_ bot: String, client: BotDesktopClient = BotDesktopClient(), show: @MainActor (String?) -> Void) async {
        var computer: String?, misses = 0, isDark = false
        while !Task.isCancelled {
            if computer == nil, let now = try? await client.status(botId: bot, sandboxId: nil), now.status == .running, !now.sandboxId.isEmpty { computer = now.sandboxId }
            var image: String?
            if let computer, !Task.isCancelled, let data = try? await client.screenshot(botId: bot, sandboxId: computer) { image = await picture(data) }
            guard !Task.isCancelled else { return }
            var wait = every
            if let image {
                (misses, isDark) = (0, false)
                show(image)
            } else {
                misses += 1
                // One lost picture keeps the last one up; two in a row, or no computer, is not live any more.
                if computer == nil || misses > 1, !isDark {
                    isDark = true
                    show(nil)
                }
                computer = nil
                wait = min(every * pow(2, Double(misses)), slowest)
            }
            try? await Task.sleep(for: .seconds(wait))
        }
    }

    /// At most 1920 on its long side, as a small JPEG.
    private nonisolated static func picture(_ data: Data) async -> String? {
        await Task.detached(priority: .utility) {
            let options: [CFString: Any] = [kCGImageSourceCreateThumbnailFromImageAlways: true, kCGImageSourceThumbnailMaxPixelSize: 1920, kCGImageSourceShouldCache: false]
            guard let source = CGImageSourceCreateWithData(data as CFData, [kCGImageSourceShouldCache: false] as CFDictionary),
                  let small = CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary),
                  let jpeg = UIImage(cgImage: small).jpegData(compressionQuality: 0.8) else { return nil }
            let text = "data:image/jpeg;base64,\(jpeg.base64EncodedString())"
            return text.utf8.count < biggest ? text : nil
        }.value
    }
}

/// Reads the app's stores into the company 3D gets.
@MainActor
final class CompanyFeedMaker {
    private var scrub: (company: CompanyJSON, mail: [String], by: CompanyScrubber)?

    func feed(hasRead: Bool) -> CompanyJSON {
        let store = CompanyStore.shared, bots = BotModeStore.shared
        guard hasRead else {
            return CompanyFeed.make(CompanyFeedSource(status: .loading, company: .make([]), catalog: store.catalog), scrub: CompanyScrubber(company: .make([]), mail: []))
        }
        let inbox = InboxStore.shared.items, mail = inbox.filter(Self.isMail).compactMap(\.text)
        let company = store.company
        // Reading every document again is slow, so only when one of them changed.
        if scrub?.company != company || scrub?.mail != mail { scrub = (company, mail, CompanyScrubber(company: company, mail: mail)) }

        let needs = Self.needs(bots, inbox)
        let status: CompanyFeed.Status = store.kept == nil ? .loading : store.hasCompany ? .ready : .none
        return CompanyFeed.make(CompanyFeedSource(
            status: status, company: company, catalog: store.catalog,
            bots: bots.bots.map { Self.bot($0, bots.threads(for: $0.id)) }, cards: Self.cards(bots.threads, needs),
            needs: needs.map(\.need), rooms: bots.groups.sorted { $0.updatedAt > $1.updatedAt }.map(Self.room)
        ), scrub: scrub!.by)
    }

    /// Set up's draft for 3D. Nil until the company and the words to keep out are known.
    func setup(hasRead: Bool, isAsking: Bool) -> CompanyJSON? {
        let store = CompanyStore.shared
        guard hasRead, store.kept != nil, store.isMine, let scrub else { return nil }
        return CompanyFeed.setup(store.draft, isMade: store.isMade, isAsking: isAsking && store.canSetUp, building: store.building, nameOf: store.nameOf, scrub: scrub.by)
    }

    /// The bots as the 3D page's own character list reads them: a name and a look, nothing about their work.
    func roster() -> CompanyJSON {
        // Nobody before the first feed: a bot's name is cleaned like the rest.
        let scrub = scrub?.by
        return .make([("type", .string("allternit:workspace")), ("bots", .array((scrub == nil ? [] : BotModeStore.shared.bots).map { bot in
            var out: [(String, CompanyJSON)] = [
                ("id", .string(bot.id)), ("name", .string(scrub?(bot.botDisplayName, 40, or: "Bot") ?? "Bot")),
                ("color", .string(BotColorStore.shared.hex(for: bot) ?? "#9CA3AF")), ("status", .string("idle")), ("task", .string("")),
                ("chief", .bool(bot.isPrimaryTemplateBot)),
            ]
            if let (sheet, still) = Self.picture(bot) {
                out.append(("avatar", .make([("sheet", .string(sheet))] + (still ? [("layout", .string("still"))] : []))))
            }
            return .make(out)
        }))])
    }

    static func isMail(_ item: InboxItem) -> Bool {
        item.kind == "email_draft" || item.kind == "held_send"
            || [item.provenance?.source, item.provenance?.sourceKind].contains { $0?.localizedCaseInsensitiveContains("mail") == true }
    }

    /// What Today lists: the bots' questions, then the inbox. `session` and `thread` tie one to its job.
    private static func needs(_ bots: BotModeStore, _ inbox: [InboxItem]) -> [(need: CompanyFeedSource.Need, thread: String?, session: String?)] {
        let quiet = bots.threads.filter(\.incognito)
        func isQuiet(_ thread: String?, _ session: String?) -> Bool {
            quiet.contains { $0.id == thread || (session != nil && $0.currentSessionId == session) }
        }
        var out: [(need: CompanyFeedSource.Need, thread: String?, session: String?)] = bots.bots.flatMap { bot in
            OfficeNeeds.all(for: bot.id).map { need in
                let title: String, thread: String?
                switch need {
                case .permission(let ask): (title, thread) = ("\(bot.botDisplayName) wants to \(ask.permission)", nil)
                case .question(let request): (title, thread) = (request.questions.first?.question ?? "", nil)
                case .suggestion(let t): (title, thread) = ("\(bot.botDisplayName) suggests: \(t.displayTitle)", t.id)
                case .waiting(let t): (title, thread) = (t.statusLine.flatMap { $0.isEmpty ? nil : $0 } ?? t.displayTitle, t.id)
                }
                return (.init(id: need.id, bot: bot.id, title: title, isQuiet: isQuiet(thread, need.sessionId)), thread, need.sessionId)
            }
        }
        let told = Set(out.compactMap(\.thread))
        let rest = OfficeNeeds.rest(of: inbox, after: Set(out.map(\.need.id)))
        for item in rest where item.threadId.map({ !told.contains($0) }) ?? true {
            out.append((.init(id: "inbox:\(item.id)", bot: bots.bot(item.botId) == nil ? nil : item.botId, title: item.summary,
                              isMail: isMail(item), isQuiet: isQuiet(item.threadId, nil)), item.threadId, nil))
        }
        return out
    }

    private static func bot(_ bot: AgentRecord, _ threads: [BotThread]) -> CompanyFeedSource.Bot {
        let open = threads.filter { $0.archived != true }
        let state = open.contains { $0.group == "waiting" } ? "waiting" : open.contains { $0.group == "working" } ? "working" : "idle"
        // The words of an incognito thread stay in the app, so its bot is only "Working".
        let work = open.first { $0.group == "working" && !$0.incognito }
        let task = work.map { $0.statusLine.flatMap { $0.isEmpty ? nil : $0 } ?? $0.displayTitle } ?? (state == "idle" ? "Nothing right now" : "Working")
        let today = open.compactMap { t -> (at: Date, label: String)? in
            guard !t.incognito, let at = date(t.lastActivityAt), Calendar.current.isDateInToday(at) else { return nil }
            return (at, label(t.group))
        }.sorted { $0.at < $1.at }.suffix(8)
        let steps = today.map { (minute: Int($0.at.timeIntervalSince(today.first!.at) / 60), label: $0.label) }
        return .init(id: bot.id, name: bot.botDisplayName, art: art(bot), state: state, task: task, steps: steps)
    }

    private static func cards(_ threads: [BotThread], _ needs: [(need: CompanyFeedSource.Need, thread: String?, session: String?)]) -> [CompanyFeedSource.Card] {
        threads.filter { !$0.incognito && $0.archived != true && $0.kind == "task" }.sorted { $0.lastActivityAt > $1.lastActivityAt }.prefix(200).map { t in
            let need = needs.first { $0.thread == t.id || ($0.session != nil && $0.session == t.currentSessionId) }
            return .init(id: t.id, bot: t.botId, col: ["working": 1, "waiting": 2, "resolved": 3][t.group] ?? 0, title: t.displayTitle,
                         status: t.statusLine.flatMap { $0.isEmpty ? nil : $0 } ?? label(t.group),
                         percent: t.progress.count > 1 && t.progress[1] > 0 ? t.progress[0] * 100 / t.progress[1] : 0, need: need?.need.id)
        }
    }

    private static func label(_ group: String) -> String {
        ["working": "Working on it", "waiting": "Waiting for you", "resolved": "Finished"][group] ?? "Not started"
    }

    private static func room(_ room: BotGroupChat) -> CompanyFeedSource.Room {
        .init(id: room.id, name: room.name, who: room.members.map(\.botId), messages: room.log.suffix(12).map { m in
            (m.from == "user" ? "you" : m.botId ?? "bot", m.text, date(m.timestamp).map { at in
                Calendar.current.isDateInToday(at) ? at.formatted(date: .omitted, time: .shortened) : at.formatted(.dateTime.month(.abbreviated).day())
            } ?? "")
        }, isInSession: GroupChatRounds.shared.isRunning(room.id))
    }

    private static func art(_ bot: AgentRecord) -> String {
        bot.isPrimaryTemplateBot ? "brand/orb" : CompanyFeed.art(picture(bot)?.sheet)
    }

    /// The bot's picture on allternit.com, the only host the 3D page loads pictures from.
    private static func picture(_ bot: AgentRecord) -> (sheet: String, still: Bool)? {
        // A:// is the Allternit orb: 3D sees this picture and draws the living one.
        if bot.isPrimaryTemplateBot { return ("https://ai.allternit.com/brand/allternit-orb.svg", true) }
        switch BotAvatarSource.resolve(bot) {
        case .sprite(let url) where isOurs(url): return (url.absoluteString, false)
        case .image(let url) where isOurs(url): return (url.absoluteString, true)
        case .gizzi: return ("https://ai.allternit.com/avatar-packs/gizzi-brawl/gizzi.webp", true)
        default: return nil
        }
    }

    private static func isOurs(_ url: URL) -> Bool {
        guard url.scheme == "https", let host = url.host()?.lowercased() else { return false }
        return host == "allternit.com" || host.hasSuffix(".allternit.com")
    }

    private static func date(_ text: String) -> Date? {
        (try? Date(text, strategy: .iso8601.year().month().day().time(includingFractionalSeconds: true))) ?? (try? Date(text, strategy: .iso8601))
    }
}
