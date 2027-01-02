import XCTest
@testable import Allternit

/// Teams of the owner's own in Office, against the cases every app shares (own-teams.cases.json).
@MainActor
final class OfficeOwnTeamsTests: XCTestCase {
    private var cases = CompanyJSON.empty
    private var own: [CompanyOwnTeam] = []
    private let same: CompanyNameOf = { $1 }

    override func setUp() async throws {
        let bundle = Bundle(for: Self.self)
        let url = try XCTUnwrap(bundle.url(forResource: "own-teams.cases", withExtension: "json")
            ?? bundle.url(forResource: "own-teams.cases", withExtension: "json", subdirectory: "Fixtures/OfficeCompany"))
        cases = try CompanyJSON(parsing: Data(contentsOf: url))
        own = CompanyOwnTeam.read(cases["teams"])
    }

    /// The same fields with the same values, in any order.
    private func assertSame(_ a: CompanyJSON, _ b: CompanyJSON?, _ why: String = "", line: UInt = #line) throws {
        func object(_ json: CompanyJSON) throws -> NSObject {
            try XCTUnwrap(JSONSerialization.jsonObject(with: Data(json.serialized.utf8)) as? NSObject)
        }
        XCTAssertEqual(try object(a), try object(XCTUnwrap(b, line: line)), why, line: line)
    }

    private func draft(_ setup: String = "{}", _ own: [CompanyOwnTeam]? = nil) throws -> CompanyDraft {
        CompanyDraft(saved: try CompanyJSON(parsing: setup), catalog: .shared, own: own ?? self.own)
    }

    func testReadsSavedTeamsAndARecordFromBeforeThereWereAny() throws {
        try assertSame(.array(own.map(\.json)), cases["teams"])
        for one in cases["read"]?.items ?? [] {
            XCTAssertEqual(CompanyOwnTeam.read(one["in"]).map(\.id), one["ids"]?.texts, one["why"]?.text ?? "")
        }
        // A field a newer app added is still there.
        try assertSame(CompanyOwnTeam(XCTUnwrap(cases["tidy"]?["in"])).tidied.json, cases["tidy"]?["out"])
    }

    func testNeverCutsAnEmojiInHalf() {
        XCTAssertEqual(CompanyWords.line("Bread 🍞 now", 7), "Bread")
        XCTAssertEqual(CompanyWords.line("Bread 🍞 now", 8), "Bread 🍞")
        XCTAssertEqual(CompanyWords.cut("Plans what to bake", 12), "Plans what…")
    }

    func testSaysWhatHasToChangeBeforeATeamCanBeSaved() throws {
        for team in own { XCTAssertEqual(team.wrong(among: own), [], team.name) }
        for one in cases["wrong"]?.items ?? [] {
            let wrong = CompanyOwnTeam(try XCTUnwrap(one["team"])).wrong(among: own)
            XCTAssertEqual(wrong.map { [$0.at, $0.field.rawValue] }, one["at"]?.items.map(\.texts), one["why"]?.text ?? "")
        }
    }

    func testRefusesANameOtherBotsCannotSendWorkTo() throws {
        var team = try XCTUnwrap(own.first)
        let id = team.bots[0].id, why = "Other bots can’t send work to this name. Pick another one."
        for name in ["Bread/Cakes", "list", " Roster ", "TEAMMATES", "?", "*"] {
            team.bots[0].name = name
            team.bots[0].use = nil
            XCTAssertEqual(team.wrong(among: own), [.init(at: id, field: .name, why: why)], name)
            XCTAssertEqual(CompanyOwnTeam(team.json).bots.first?.id, id, "a saved bot is never dropped for its name")
            team.bots[0].use = "agent-elsewhere"
            XCTAssertEqual(team.wrong(among: own), [], name)
        }
        team.bots[0].use = nil
        team.bots[0].name = "Listings"
        XCTAssertEqual(team.wrong(among: own), [])
    }

    private var account: [CompanyAccountBot] {
        (cases["account"]?.items ?? []).map { .init(id: $0["id"]?.text ?? "", name: $0["name"]?.text ?? "", team: $0["team"]?.text, role: $0["role"]?.text) }
    }
    private func texts(_ json: CompanyJSON?) -> [String: String] {
        Dictionary((json?.fields.pairs ?? []).compactMap { pair in pair.value.text.map { (pair.key, $0) } }, uniquingKeysWith: { a, _ in a })
    }

    func testKnowsWhetherABotIsMadeUsedNewOrStillAQuestion() throws {
        for one in cases["fill"]?.items ?? [] {
            var draft = try draft()
            for (place, what) in texts(one["same"]) { draft.answer(place, what) }
            let rows = CompanyFilled.all(draft.plan(own.map(CompanyCatalog.Team.init)), crew: [:], account: account, answers: draft.same)
            XCTAssertEqual(Dictionary(uniqueKeysWithValues: rows.map { ($0.place.key, $0.fill.rawValue) }), texts(one["out"]), one["why"]?.text ?? "")
            let n = CompanyFilled.count(rows), counts = one["counts"]
            XCTAssertEqual([n.all, n.fresh, n.reused, n.open], ["all", "fresh", "reused", "open"].map { counts?[$0]?.int ?? -1 })
        }
        // A bot that has a place already can't take a second one.
        let plan = CompanyPlan(id: "x", name: "X", places: [.init(key: "k", name: "Otto", art: "")])
        let row = try XCTUnwrap(CompanyFilled.all([plan], crew: ["sales": ["lead": "agent-otto"]], account: account).first)
        XCTAssertEqual(row.fill, .clash)
        XCTAssertEqual(row.twin?.id, "agent-otto")
        XCTAssertTrue(row.isTwinBusy)
    }

    func testTellsEveryBotWhatItOwnsAndWhoHasTheRest() throws {
        let one = try XCTUnwrap(cases["bot"]), teams = CompanyCatalog.shared.teams(with: own)
        let team = try XCTUnwrap(teams.first { $0.id == one["team"]?.text }), wants = one["record"]
        let otto = try XCTUnwrap(CompanyBotRecord(team, key: one["key"]?.text ?? "", nameOf: same))
        XCTAssertEqual([otto.title, otto.tagline, otto.description, otto.welcomeMessage], ["title", "tagline", "description", "welcomeMessage"].map { wants?[$0]?.text })
        XCTAssertEqual(otto.owns, wants?["owns"]?.texts)
        XCTAssertEqual(otto.starterPrompts, wants?["starterPrompts"]?.texts)
        XCTAssertTrue(otto.systemPrompt.hasPrefix("OFFICE JOB:\nYou are Otto, a bot on the Morning bake team. The other bots on it: Mila.\n\n"))
        XCTAssertTrue(otto.systemPrompt.contains("- Ordering from a supplier"))
        XCTAssertTrue(otto.systemPrompt.hasSuffix("\nEND OF OFFICE JOB"))
        for team in teams {
            for place in team.places(same) {
                let record = try XCTUnwrap(CompanyBotRecord(team, key: place.key, nameOf: same)), at = CompanyPlace.key(team.id, place.key)
                XCTAssertFalse(record.owns.isEmpty, at)
                XCTAssertNotEqual(record.description, record.tagline, at)
                XCTAssertEqual(record.systemPrompt.contains("Split a big job"), place.isLead || ["leadership/Chief of Staff", "own-c4k3zz/b-r0s4cc"].contains(at), at)
            }
        }
    }

    func testChangesItsOwnPartOfTheInstructionsAndLeavesTheRest() throws {
        var team = own[0]
        let block = try XCTUnwrap(CompanyBotRecord(.init(team), key: "b-0tt0bb", nameOf: same)).systemPrompt
        team.name = "Oven"
        let next = try XCTUnwrap(CompanyBotRecord(.init(team), key: "b-0tt0bb", nameOf: same)).systemPrompt
        XCTAssertEqual(CompanyBotRecord.withJob("Speak softly.", block), "Speak softly.\n\n\(block)")
        XCTAssertEqual(CompanyBotRecord.withJob("Speak softly.\n\n\(block)\n\nTEAM RULES:\n- Wash hands\n", next), "Speak softly.\n\n\(next)\n\nTEAM RULES:\n- Wash hands\n")
        XCTAssertEqual(CompanyBotRecord.withJob(" \n", block), block)
    }

    func testNoTwoBotsOfACompanyHaveTheSameNameAndYoursKeepTheirs() throws {
        let shop = CompanyOwnTeam(id: "own-pppppp", name: "Shop", bots: [.init(id: "b-pppppp", name: "planner", job: "Plans the shop")])
        let names = try draft("{}", [shop]).plan(CompanyCatalog.shared.teams(with: [shop])).flatMap(\.places).map(\.name)
        XCTAssertEqual(names.first, "planner")
        XCTAssertTrue(names.contains("Planner (Engineering)"))
        XCTAssertEqual(Set(names.map { $0.lowercased() }).count, names.count)
    }

    func testAnotherBusinessKeepsYourOwnTeamsOnOrOff() throws {
        var draft = try draft(#"{"biz":"restaurant","off":["own-c4k3zz","finance"],"more":["sales"]}"#)
        XCTAssertTrue(draft.teamsOn.contains { $0.id == "sales" })
        draft.choose(try XCTUnwrap(CompanyCatalog.shared.business("dentist")))
        XCTAssertEqual(draft.off, ["own-c4k3zz"])
        XCTAssertEqual(draft.more, [])
        let first = try XCTUnwrap(draft.plan(draft.teamsOn).first)
        XCTAssertEqual(first.id, "own-k3f9a2")
        XCTAssertEqual(first.places.map(\.name), ["Mila", "Otto"])
        XCTAssertEqual(first.places.map(\.isLead), [true, false])
    }

    func testEveryBuiltInTeamCanBeTurnedOnForEveryBusiness() throws {
        for business in CompanyCatalog.shared.biz {
            let ids = try draft(#"{"biz":"\#(business.id)"}"#).teams.map(\.id)
            XCTAssertEqual(ids.count, Set(ids).count, business.id)
            XCTAssertEqual(Set(ids), Set(CompanyCatalog.shared.teams.map(\.id) + own.map(\.id)), business.id)
        }
        var draft = try draft(#"{"biz":"restaurant"}"#)
        draft.turnTeam("engineering", on: true)
        draft.turnTeam("own-c4k3zz", on: false)
        XCTAssertEqual([draft.more, draft.off], [["engineering"], ["own-c4k3zz"]])
        draft.turnTeam("engineering", on: false)
        XCTAssertEqual(draft.more, [])
    }

    private func roles(_ team: CompanyOwnTeam) -> [CompanyCrewMaker.Role] {
        let shown = CompanyCatalog.Team(team), places = shown.places(same).map { place in
            var place = place
            place.use = team.bots.first { $0.id == place.key }?.use
            return place
        }
        return places.compactMap { place in CompanyBotRecord(shown, key: place.key, nameOf: same, places: places).map { .init(place: place, record: $0) } }
    }

    /// One that fails does not stop the others, a second try makes only that one, and no two share a handle.
    func testARetryMakesOnlyWhatIsMissing() async throws {
        final class Fake: @unchecked Sendable {
            var rows = [MeetRosterBot(id: "agent-otto", name: "otto", profile: [:], config: [:], enabledModes: [])]
            var fails = true
            var bodies: [[String: JSONValue]] = []
        }
        let fake = Fake()
        let maker = CompanyCrewMaker(api: CompanyBotAPI(roster: { fake.rows }, create: { body in
            if fake.fails, body["name"]?.jString == "mila" { throw CompanyProblem("The bot service is busy.") }
            let id = "new-\(fake.bodies.count)"
            fake.bodies.append(body)
            fake.rows.append(MeetRosterBot(id: id, name: body["name"]?.jString ?? "", profile: body["bot_profile"]?.jObject ?? [:], config: body["config"]?.jObject ?? [:], enabledModes: []))
            return id
        }, update: { _, _ in XCTFail("Making a bot changes no other") }))
        var crew: [String: String] = [:]
        do {
            try await maker.make(team: own[0].id, roles: roles(own[0]), rules: [], known: crew, model: nil) { crew[$0] = $1 }
            XCTFail("Mila could not be made")
        } catch { XCTAssertEqual(CompanyProblem.text(error), "Still missing: Mila. The bot service is busy.") }
        XCTAssertEqual(crew, ["b-0tt0bb": "new-0"])
        XCTAssertEqual(fake.bodies[0]["name"], .string("otto-2"))
        XCTAssertEqual(fake.bodies[0]["owns"], .array([.string("Ingredient list")]))
        XCTAssertEqual(fake.bodies[0]["bot_profile"]?.jObject?["displayName"], .string("Otto"))

        fake.fails = false
        try await maker.make(team: own[0].id, roles: roles(own[0]), rules: [], known: [:], model: nil) { crew[$0] = $1 }
        XCTAssertEqual(crew, ["b-0tt0bb": "new-0", "b-m1l4aa": "new-1"])
        XCTAssertEqual(fake.bodies.count, 2)

        // A place for a bot of yours that is gone: the other one is still made.
        do {
            try await maker.make(team: own[1].id, roles: roles(own[1]), rules: [], known: [:], model: nil) { crew[$0] = $1 }
            XCTFail("Its bot is gone")
        } catch { XCTAssertEqual(CompanyProblem.text(error), "Still missing: Pippo. The bot you picked is not in your account any more. Pick another one.") }
        XCTAssertNotNil(crew["b-r0s4cc"])
    }

    /// Your own name and picture on a bot stay, and what you wrote in its instructions too.
    func testAChangeToATeamOnlyWritesWhatOfficeGaveTheBot() throws {
        let role = roles(own[0])[1], body = CompanyCrewMaker.body(team: own[0].id, role: role, rules: ["Wash hands"], model: nil)
        var profile = try XCTUnwrap(body["bot_profile"]?.jObject)
        profile["displayName"] = .string("Ottavia")
        func bot(_ prompt: String) -> MeetRosterBot {
            MeetRosterBot(id: "b1", name: "otto", profile: profile, config: body["config"]?.jObject ?? [:], enabledModes: [], systemPrompt: prompt,
                          description: body["description"]?.jString ?? "", owns: role.record.owns)
        }
        let prompt = try XCTUnwrap(body["system_prompt"]?.jString)
        XCTAssertNil(CompanyCrewMaker.change(bot(prompt), role), "Nothing changed")

        var team = own[0]
        team.goal = "Warm bread by six"
        let next = try XCTUnwrap(CompanyCrewMaker.change(bot("Speak softly.\n\n\(prompt)"), roles(team)[1]))
        XCTAssertEqual(next["bot_profile"]?.jObject?["displayName"], .string("Ottavia"))
        XCTAssertNil(next["avatar"])
        let told = try XCTUnwrap(next["system_prompt"]?.jString)
        XCTAssertTrue(told.hasPrefix("Speak softly.\n\nOFFICE JOB:\n"))
        XCTAssertTrue(told.contains("Warm bread by six"))
        XCTAssertTrue(told.hasSuffix("TEAM RULES:\n- Wash hands\n"))
    }

    func testAddingAJobKeepsWhatTheBotOwned() async throws {
        nonisolated(unsafe) var sent: [String: JSONValue] = [:]
        let maker = CompanyCrewMaker(api: CompanyBotAPI(roster: {
            [MeetRosterBot(id: "agent-calendar", name: "calendar", profile: [:], config: [:], enabledModes: [], systemPrompt: "Speak softly.", owns: ["Bookings"])]
        }, create: { _ in XCTFail("It makes no bot"); return "" }, update: { _, body in sent = body }))
        let record = try XCTUnwrap(CompanyBotRecord(.init(own[1]), key: "b-p1p0dd", nameOf: same))
        try await maker.addJob(record, to: "agent-calendar")
        XCTAssertEqual(sent["owns"], .array([.string("Bookings"), .string("Pick-up times")]))
        XCTAssertEqual(sent["system_prompt"], .string("Speak softly.\n\n\(record.systemPrompt)"))
        XCTAssertEqual(sent.count, 2)
    }

    private struct Off: Error {}
    private func store(_ company: CompanyJSON, api: CompanyBotAPI) async -> CompanyStore {
        let folder = URL.temporaryDirectory.appending(path: UUID().uuidString), scope = CompanyScope(userId: "user_1", orgId: nil)
        let cache = CompanyCache(folder: folder)
        cache.write(CompanyKept(id: "p1", rev: "r1", company: company), scope: scope)
        let account = CompanyAccount(projects: AccountProjectsClient(baseURL: URL(string: "https://cloud.test")!, tokenProvider: { nil }))
        let store = CompanyStore(account: account, cache: cache, crewMaker: CompanyCrewMaker(api: api))
        await store.open(scope, you: "You")
        return store
    }

    func testABuiltInBotIsNotRenamedToANameOtherBotsCannotReach() async throws {
        let api = CompanyBotAPI(roster: { [] }, create: { _ in throw Off() }, update: { _, _ in throw Off() })
        let store = await store(try CompanyJSON(parsing: #"{"made":true,"joined":["support"],"names":{},"seats":[]}"#), api: api)
        let team = try XCTUnwrap(store.team("support")), was = store.leadName(team)
        let lead = CompanySeat.Holder(isBot: true, name: was, isYou: false, art: nil)
        for name in ["Help/Desk", "list", "ROSTER", " teammates ", "?", "*"] {
            XCTAssertFalse(store.rename(lead, to: name), name)
            XCTAssertEqual(store.leadName(team), was, name)
        }
        XCTAssertTrue(store.rename(lead, to: "Listings"))
        XCTAssertEqual(store.leadName(team), "Listings")
    }

    func testATeamCanBeMadeChangedAndRemovedAndNothingElseIsLost() async throws {
        let api = CompanyBotAPI(roster: { [] }, create: { _ in throw Off() }, update: { _, _ in throw Off() })
        let store = await store(try CompanyJSON(parsing: #"{"made":true,"joined":["support"],"crew":{"support":{"lead":"a"}},"futureField":{"keep":1},"setup":{"off":[]}}"#), api: api)
        XCTAssertEqual(store.own, [])
        for team in own { try await store.saveTeam(team) }
        XCTAssertEqual(store.joined, ["own-k3f9a2", "own-c4k3zz", "support"])
        XCTAssertEqual(store.company["joined"]?.texts, ["support"], "A team of your own is never in the saved list")
        XCTAssertEqual(store.crew("own-c4k3zz"), ["b-p1p0dd": "agent-calendar"])
        XCTAssertNil(store.team("own-c4k3zz")?.leadKey)
        XCTAssertEqual(store.missing("own-k3f9a2").map(\.name), ["Mila", "Otto"])

        store.toggleTeam("own-c4k3zz")
        XCTAssertEqual(store.joined, ["own-k3f9a2", "support"])
        store.toggleTeam("own-c4k3zz")

        var twin = own[1]
        twin.name = "MORNING BAKE"
        do { try await store.saveTeam(twin); XCTFail("The name is taken") } catch { XCTAssertEqual(CompanyProblem.text(error), "You already have a team with this name.") }

        store.removeTeam("own-c4k3zz")
        XCTAssertEqual(store.own.map(\.id), ["own-k3f9a2"])
        XCTAssertNil(store.company["crew"]?["own-c4k3zz"])
        XCTAssertEqual(store.crew("support"), ["lead": "a"])
        XCTAssertEqual(store.company["futureField"]?.serialized, #"{"keep":1}"#)
    }

    func testATeamThatDoesNotFitIsNotSaved() async throws {
        let api = CompanyBotAPI(roster: { [] }, create: { _ in throw Off() }, update: { _, _ in throw Off() })
        // Random letters don't pack, so this is just under what the account keeps.
        var company = try CompanyJSON(parsing: #"{"joined":[]}"#), text = ""
        while (try CompanyPack.pack(company).utf8.count) < CompanyPack.maxPacked - 300 {
            text += (0..<200).map { _ in String("abcdefghijklmnopqrstuvwxyz0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ".randomElement()!) }.joined()
            company["note"] = .string(text)
        }
        let store = await store(company, api: api)
        do { try await store.saveTeam(own[0]); XCTFail("It does not fit") } catch { XCTAssertTrue(CompanyProblem.text(error).hasPrefix("Your company would be bigger than your account can keep.")) }
        XCTAssertEqual(store.own, [])
    }

    func test3DGetsYourOwnTeamsThroughTheFilter() throws {
        var teams = own
        teams[0].goal = "Heron deal by seven"
        var company = try CompanyJSON(parsing: #"{"joined":[],"crew":{"own-k3f9a2":{"b-m1l4aa":"m"}},"docs":[],"brains":{}}"#)
        company["own"] = .array(teams.map(\.json))
        var source = CompanyFeedSource(status: .ready, company: company, catalog: .shared)
        source.bots = [.init(id: "m", name: "Mila", art: "originals/pip", state: "idle", task: "")]
        source.cards = [.init(id: "c1", bot: "m", col: 1, title: "Plan", status: "Working", percent: 0, need: "permission:p1")]
        source.needs = [.init(id: "permission:p1", bot: "m", title: "Mila wants to order")]
        let sent = CompanyFeed.make(source, scrub: CompanyScrubber(company: company, mail: []))
        let mine = sent["teams"]?.items ?? []
        XCTAssertEqual(mine.compactMap { $0["id"]?.text }, ["own-k3f9a2", "own-c4k3zz"])
        XCTAssertEqual([mine[0]["lead"]?.text, mine[0]["leadId"]?.text], ["Mila", "m"])
        XCTAssertEqual(mine[1]["lead"]?.text, "")
        XCTAssertNil(mine[1]["leadArt"])
        XCTAssertNil(mine[1]["leadId"])
        XCTAssertEqual(mine.map { $0["jobs"]?.items.count }, [0, 0])
        XCTAssertEqual(sent["cards"]?.items.map { $0["col"]?.int }, [2], "It waits for an answer")
        XCTAssertEqual(sent["seats"]?.items.map { $0["count"]?.int }, [2, 2])
    }

    func testOneQuestionIsShownOnce() throws {
        func item(_ id: String) throws -> InboxItem {
            try JSONDecoder().decode(InboxItem.self, from: Data(#"{"id":"\#(id)","kind":"permission","botId":"b","botName":"Mila","summary":"Order flour","at":"2026-12-30T10:00:00Z","primary":{"action":"approve","label":"Approve"},"actions":["approve"]}"#.utf8))
        }
        let inbox = try [item("permission:per_1"), item("per_1"), item("permission:per_2")]
        XCTAssertEqual(OfficeNeeds.rest(of: inbox, after: ["permission:per_1"]).map(\.id), ["permission:per_2"])
        XCTAssertEqual(OfficeNeeds.rest(of: inbox, after: []).count, 3)
    }
}
