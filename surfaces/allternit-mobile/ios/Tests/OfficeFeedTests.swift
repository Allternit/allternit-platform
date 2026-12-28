import XCTest
@testable import Allternit

/// What leaves the app for the 3D office, and what 3D may ask for. The cases
/// are shared with the web, Android and the 3D page (COMPANY-FEED.md).
final class OfficeFeedTests: XCTestCase {
    private func fixture(_ name: String) throws -> CompanyJSON {
        let bundle = Bundle(for: Self.self)
        let url = try XCTUnwrap(bundle.url(forResource: name, withExtension: "json")
            ?? bundle.url(forResource: name, withExtension: "json", subdirectory: "Fixtures/OfficeCompany"))
        return try CompanyJSON(parsing: Data(contentsOf: url))
    }

    private func privateWords() throws -> (company: CompanyJSON, mail: [String], texts: [CompanyJSON]) {
        let cases = try fixture("office-scrub.cases")
        let mail = (cases["needs"]?.items ?? []).flatMap { [$0["mail"]?.text, $0["draft"]?.text].compactMap { $0 } }
        return (try XCTUnwrap(cases["company"]), mail, cases["texts"]?.items ?? [])
    }

    /// `office-scrub.cases.json` holds what the web's own scrubber answered.
    func testTakesOutWhatTheWebTakesOut() throws {
        let words = try privateWords(), scrub = CompanyScrubber(company: words.company, mail: words.mail)
        XCTAssertGreaterThan(words.texts.count, 40)
        for line in words.texts {
            let text = line["text"]?.text ?? ""
            XCTAssertEqual(scrub(text, line["max"]?.int ?? 0), line["out"]?.text, text)
        }
        let strict = try fixture("office-scrub.cases")["strict"]?.items ?? []
        XCTAssertGreaterThan(strict.count, 10)
        for line in strict {
            let text = line["text"]?.text ?? ""
            XCTAssertEqual(scrub.strictly(text, line["max"]?.int ?? 0), line["out"]?.text, text)
        }
    }

    func testNothingPrivateLeavesInAnyField() throws {
        let words = try privateWords(), dirty = words.texts.compactMap { $0["text"]?.text }.filter { !$0.contains("Refund $90") }
        var company = words.company
        let team = try XCTUnwrap(CompanyCatalog.shared.team("engineering"))
        company["joined"] = .strings([team.id])
        company["crew"] = .make([(team.id, .make(dirty.indices.map { ("r\($0)", .string("b\($0)")) }))])
        company["rules"] = .make([(team.id, .strings(dirty))])
        company["seats"] = .array(dirty.enumerated().map { i, t in
            .make([("id", .string("s\(i)")), ("title", .string(t)), ("limit", .int(98765)), ("holder", .make([("kind", .string("person")), ("name", .string(t))]))])
        })
        company["kind"] = .string("A bakery that pays late")
        company["brains"]?["film"] = .make([
            ("name", .string(dirty[0])), ("kinds", .make(dirty.map { ($0, .empty) })), ("s", .array([.strings([dirty[0], "owns heron", dirty[1]])])),
            ("n", .make(dirty.enumerated().map { ("f\($0)", .array([.string($1), .string($1), .string("all"), .array([.array([.string("heron fact")])])])) }
                + [("secret", .array([.string("Heron plan"), .string("Heron kind"), .string("hiring"), .array([])]))])),
            ("l", .array([.strings(["f0", "f1", "owns heron"]), .strings(["f0", "secret", "owns heron"])])),
        ])
        company["docs"] = .array((company["docs"]?.items ?? []) + dirty.enumerated().map { i, t in
            .make([("id", .string("x\(i)")), ("n", .string(t)), ("b", .array([.array([.string("p1"), .string("Heron part"), .string("heron text"), .array([])])]))])
        })
        let feed = CompanyFeed.make(CompanyFeedSource(
            status: .ready, company: company, catalog: .shared,
            bots: dirty.enumerated().map { .init(id: "b\($0)", name: $1, art: "originals/pip", state: "working", task: $1, steps: [(0, $1)]) },
            cards: dirty.enumerated().map { .init(id: "c\($0)", bot: "b\($0)", col: 1, title: $1, status: $1, percent: 0, need: nil) },
            needs: dirty.enumerated().map { .init(id: "n\($0)", bot: "b\($0)", title: $1) } + [
                .init(id: "mail", bot: "b0", title: "Offer for Pine Street", isMail: true), .init(id: "quiet", bot: "b0", title: "Project Heron?", isQuiet: true)],
            rooms: dirty.enumerated().map { .init(id: "r\($0)", name: $1, who: ["b0"], messages: [("b0", $1, "2:01")]) }
        ), scrub: CompanyScrubber(company: company, mail: words.mail)).serialized.lowercased()
        for secret in ["landlord wants twelve percent more", "pine street", "pays late", "4417", "$45", "14.5", "hunter2", "abc def", "4111", "6789", "x1234567",
                       "12345678", "salary", "prescription", "joe@", "x.test", "base64", "heron", "98765", "limit\":9", "bakery"] {
            XCTAssertFalse(feed.contains(secret), secret)
        }
        XCTAssertTrue(feed.contains("writing the export"), "What isn't private still reads normally")
    }

    func testTheArchiveNamesOnlyWhatThePersonMayRead() throws {
        func thing(_ name: String, _ readers: String?) -> CompanyJSON { .array([.string(name), .string("Customer"), readers.map(CompanyJSON.string) ?? .null, .array([])]) }
        let company = CompanyJSON.make([
            ("seats", .array([
                .make([("id", .string("you")), ("title", .string("Owner")), ("reads", .strings(["support"])), ("holder", .make([("kind", .string("person")), ("name", .string("Joe")), ("you", .bool(true))]))]),
                .make([("id", .string("s2")), ("title", .string("Hiring")), ("reads", .strings(["hiring"])), ("holder", .make([("kind", .string("person")), ("name", .string("Ann"))]))]),
            ])),
            ("brains", .make([
                ("main", .make([
                    ("name", .string("Company brain")), ("kinds", .make([("Customer", .empty)])), ("s", .array([.strings(["Customer", "knows", "Customer"]), .strings(["Customer", "has", "Gone"])])),
                    ("n", .make([("a", thing("Alone", "all")), ("co", thing("Harbor", "support office")), ("b", thing("Bakery", "all")), ("no", thing("Not yours", "hiring")), ("bad", thing("No readers", nil))])),
                    ("l", .array([.strings(["co", "b", "sells to"]), .strings(["co", "b", "again"]), .strings(["co", "no", "x"]), .strings(["b", "b", "x"])])),
                ])),
                ("film", .make([("name", .string("Film")), ("n", .make([("co", thing("Studio", "all")), ("cut", thing("Cut", "all"))])), ("l", .array([.strings(["cut", "co", "of"])]))])),
            ])),
            ("docs", .array([.make([("id", .string("d1")), ("n", .string("Prices.XLSX")), ("b", .array([.array([]), .array([])]))]), .make([("id", .string("d2")), ("n", .string("notes"))])])),
        ])
        func make(_ status: CompanyFeed.Status) -> CompanyJSON {
            CompanyFeed.make(CompanyFeedSource(status: status, company: company, catalog: .shared), scrub: CompanyScrubber(company: company, mail: []))
        }
        let feed = make(.ready), main = feed["brains"]?[0], film = feed["brains"]?[1]
        // Most links first. An id two brains share goes out with its brain in front.
        XCTAssertEqual(main?["things"]?.items.compactMap { $0["id"]?.text }, ["main/co", "b", "a"])
        XCTAssertEqual(main?["links"]?.serialized, #"[{"from":"main/co","to":"b"}]"#)
        XCTAssertEqual(main?["kinds"]?.serialized, #"[{"name":"Customer","count":3}]"#)
        XCTAssertEqual(main?["kindLinks"]?.serialized, #"[["Customer","Customer"]]"#)
        XCTAssertEqual(main?["hidden"]?.int, 2)
        XCTAssertFalse(feed.serialized.contains("Not yours") || feed.serialized.contains("No readers"))
        XCTAssertEqual(film?["links"]?.serialized, #"[{"from":"cut","to":"film/co"}]"#)
        XCTAssertEqual(feed["docs"]?.serialized, #"[{"id":"d1","name":"Prices.XLSX","kind":"Sheet","parts":2},{"id":"d2","name":"notes","kind":"File","parts":0}]"#)
        XCTAssertEqual(make(.loading)["brains"], .array([]))

        // Back from 3D: each name finds its own thing.
        for (name, key, id) in [("film/co", "film", "co"), ("main/co", "main", "co"), ("cut", "film", "cut"), ("co", "main", "co")] {
            let at = CompanyBrains.find(company["brains"], name)
            XCTAssertEqual(at?.key, key, name)
            XCTAssertEqual(at?.id, id, name)
        }
        XCTAssertNil(CompanyBrains.find(company["brains"], "film/b"))
        // A thing this person may not read has no place in 3D.
        XCTAssertEqual(CompanyFeed.place(.init(kind: "thing", id: "no"), in: feed), .init(kind: "archive"))
        XCTAssertEqual(CompanyFeed.place(.init(kind: "thing", id: "film/co"), in: feed), .init(kind: "thing", id: "film/co"))
    }

    func testOffersOnlyWhatThisPageCanShow() {
        let feed = CompanyFeed.make(CompanyFeedSource(status: .none, company: .make([]), catalog: .shared), scrub: CompanyScrubber(company: .make([]), mail: []))
        let old = CompanyFeed.fitted(feed, to: ["company", "places"])
        for key in ["brains", "docs", "channels", "appCaps"] { XCTAssertNil(old[key], key) }
        XCTAssertEqual(CompanyFeed.fitted(feed, to: ["company", "places", "screen"])["appCaps"]?.texts, ["watch-screen"])
        XCTAssertEqual(CompanyFeed.fitted(feed, to: ["company", "places", "archive", "screen", "chats", "setup"])["appCaps"]?.texts, ["say", "watch-screen", "setup"])
    }

    func testARoomIsAMeetingWhileItsBotsTalk() {
        func end(_ live: Bool) -> CompanyJSON? {
            CompanyFeed.make(CompanyFeedSource(status: .none, company: .make([]), catalog: .shared, rooms: [
                .init(id: "r", name: "launch", who: ["b"], messages: [("b", "Friday works", "9:41")], isInSession: live),
            ]), scrub: CompanyScrubber(company: .make([]), mail: []))["rooms"]?[0]
        }
        XCTAssertEqual(end(true)?["kind"]?.text, "meeting")
        XCTAssertEqual(end(true)?["end"]?.texts, ["", "", ""])
        XCTAssertEqual(end(false)?["kind"]?.text, "chat")
        XCTAssertEqual(end(false)?["end"]?.texts, ["quiet", "Friday works", ""])
    }

    func testQuestionsColorsAndTeamsAsThePagesShowThem() throws {
        let company = CompanyJSON.make([
            ("joined", .strings(["support", "engineering"])), ("crew", .make([("engineering", .make([("lead", .string("kai"))]))])),
            ("renewals", .array([.make([("id", .string("r1")), ("n", .string("Domain")), ("d", .int(14)), ("a", .int(12)), ("year", .int(1)), ("m", .int(3))])])),
            ("seats", .array([.make([("id", .string("you")), ("title", .string("Owner")), ("boss", .null)])])),
        ])
        func make(_ status: CompanyFeed.Status) -> CompanyJSON {
            CompanyFeed.make(CompanyFeedSource(
                status: status, company: company, catalog: .shared,
                bots: [.init(id: "kai", name: "Kai", art: "originals/lovo#2", state: "working", task: "Fixing"), .init(id: "pal", name: "Pal", art: "originals/pip", state: "idle", task: "")],
                cards: [.init(id: "t1", bot: "kai", col: 2, title: "Sign-in", status: "", percent: 140, need: "q1")],
                needs: [.init(id: "q1", bot: "kai", title: "Release it?"), .init(id: "q2", bot: "kai", title: "Which name?")]
            ), scrub: CompanyScrubber(company: company, mail: []))
        }
        let feed = make(.ready)
        // The catalog's order, whatever order the teams were added in, and bots without a team last.
        let order = CompanyCatalog.shared.teams.map(\.id).filter { ["support", "engineering"].contains($0) }
        XCTAssertEqual(feed["teams"]?.items.compactMap { $0["id"]?.text }, order + ["yours"])
        XCTAssertEqual(feed["bots"]?[0]?["art"]?.text, "originals/lovo#2")
        XCTAssertEqual(feed["bots"]?[0]?["state"]?.text, "waiting")
        // The question no job carries is on the board too, once, under "Needs you".
        XCTAssertEqual(feed["cards"]?.items.compactMap { $0["need"]?.text }, ["q1", "q2"])
        XCTAssertEqual(feed["cards"]?.items.compactMap { $0["col"]?.int }, [2, 2])
        XCTAssertEqual(feed["cards"]?[0]?["p"]?.int, 100)
        XCTAssertEqual(feed["renewals"]?.serialized, #"[{"id":"r1","name":"Domain","day":14,"month":3,"yearly":true}]"#)
        XCTAssertEqual(feed["people"]?.serialized, #"[{"id":"you","title":"Owner","holder":"empty","name":""}]"#)
        // No company: no floors, but its bots still go.
        XCTAssertEqual(make(.none)["teams"], .array([]))
        XCTAssertEqual(make(.none)["bots"]?.items.count, 2)

        // Every field is one the contract names, in a list the contract names.
        let messages = try fixture("company-feed.cases")["company"]?.items.compactMap { $0["message"] } ?? []
        for (key, value) in feed.fields.pairs {
            XCTAssertTrue(messages.contains { $0[key] != nil }, key)
            let allowed = Set(messages.flatMap { $0[key]?.items ?? [] }.flatMap(\.fields.keys))
            for item in value.items where !item.fields.isEmpty { XCTAssertTrue(allowed.isSuperset(of: item.fields.keys), "\(key): \(item.fields.keys)") }
        }
    }

    func testDoesOnlyWhatWasSent() throws {
        let cases = try fixture("company-feed.cases"), asks = try XCTUnwrap(cases["toApp"])
        let sent = cases["company"]?.items.first { $0["name"] == asks["after"] }?["message"]
        let all: Set<String> = ["company", "places", "archive", "screen", "chats", "setup"]
        func wrong(_ ask: CompanyJSON) -> GroupNotSaid.Reason?? {
            if case .say(_, _, _, let wrong)? = OfficeWord(ask, sent: sent, caps: all) { return .some(wrong) }
            return nil
        }
        let setup = cases["toFloor"]?["company-setup"]?.items.first { $0["build"]?.items.isEmpty == false }
        for ask in asks["ok"]?.items ?? [] {
            XCTAssertNotNil(OfficeWord(ask, sent: sent, caps: all, setup: setup), ask.serialized)
            if ask["type"]?.text == "say" { XCTAssertEqual(wrong(ask), .some(nil), ask.serialized) }
        }
        var refused: [GroupNotSaid.Reason?] = []
        for ask in asks["dropped"]?.items ?? [] {
            if ask["type"]?.text == "say", let why = wrong(ask) { refused.append(why) } else {
                XCTAssertNil(OfficeWord(ask, sent: sent, caps: all, setup: setup), String(ask.serialized.prefix(200)))
            }
        }
        // Words always get an answer, also when they can't go.
        XCTAssertEqual(Array(refused.prefix(3)), [.room, .empty, .long])
        XCTAssertFalse(refused.contains(nil))

        func say(_ text: String, _ n: Double = 1) -> CompanyJSON { .make([("type", .string("say")), ("n", .double(n)), ("roomId", .string("chat1")), ("text", .string(text))]) }
        XCTAssertEqual(OfficeWord(say("  /delete \n"), sent: sent, caps: all), .say(n: 1, room: "chat1", text: "/delete", wrong: nil))
        XCTAssertEqual(wrong(say(String(repeating: "x", count: 4000))), .some(nil))
        XCTAssertEqual(wrong(say(String(repeating: "\u{1F600}", count: 2001))), .some(.long))
        XCTAssertNil(OfficeWord(say("Hi", 1.5), sent: sent, caps: all))
        XCTAssertNil(OfficeWord(say("Hi"), sent: sent, caps: ["company", "places"]))
        XCTAssertEqual(OfficeWord(say("Hi"), sent: nil, caps: all), .say(n: 1, room: "chat1", text: "Hi", wrong: .room))

        func watch(_ bot: CompanyJSON) -> CompanyJSON { .make([("type", .string("watch-screen")), ("botId", bot)]) }
        XCTAssertEqual(OfficeWord(watch(.string("planner")), sent: sent, caps: all), .watch("planner"))
        XCTAssertEqual(OfficeWord(watch(.null), sent: sent, caps: all), .watch(nil))
        XCTAssertNil(OfficeWord(watch(.string("nobody")), sent: sent, caps: all))
        XCTAssertNil(OfficeWord(watch(.string("planner")), sent: sent, caps: ["company", "places", "chats"]))
        XCTAssertNil(OfficeWord(.make([("type", .string("company-action")), ("action", .string("open-bot")), ("botId", .string("planner"))]), sent: nil, caps: all))
    }

    /// 3D still says `map` for what the pages call "Right now" in People and teams.
    func testTheMapOf3DIsRightNow() throws {
        let ask = CompanyJSON.make([("type", .string("company-action")), ("action", .string("open-page")), ("page", .string("map"))])
        guard case .open(let route)? = OfficeWord(ask, sent: .make([]), caps: ["company", "places"]) else { return XCTFail("It opens nothing") }
        XCTAssertEqual(route, .company(.now))
        XCTAssertEqual(OfficePlace(CompanyPage.now), .init(kind: "map"))
        XCTAssertEqual(OfficePlace(CompanyPage.people), .init(kind: "people"))
    }

    func testTakesOnlyChoicesTheOpenSetupWasSent() throws {
        let setups = try XCTUnwrap(fixture("company-feed.cases")["toFloor"]?["company-setup"]?.items)
        let (open, building, closed) = (setups[0], setups[1], setups[2]), all: Set<String> = ["company", "places", "setup"]
        func set(_ key: String, _ value: CompanyJSON) -> CompanyJSON { .make([("type", .string("setup-set")), ("key", .string(key)), ("value", value)]) }
        func reads(_ ask: CompanyJSON) -> OfficeWord? { OfficeWord(ask, sent: nil, caps: all, setup: open) }
        XCTAssertEqual(reads(set("business", .string("shop"))), .choose(.business, ["shop"]))
        XCTAssertEqual(reads(set("types", .strings(["dish", "booking", "dish"]))), .choose(.types, ["dish", "booking"]))
        XCTAssertEqual(reads(set("teams", .strings([]))), .choose(.teams, []))
        for bad in [set("name", .string("Evil")), set("business", .string("not-in-options")), set("business", .strings(["shop"])), set("types", .string("dish")),
                    set("types", .strings(["dish", "made-up"])), set("size", .null), set("limit", .string("5000"))] {
            XCTAssertNil(reads(bad), bad.serialized)
        }
        let create = CompanyJSON.make([("type", .string("setup-ask-create"))])
        XCTAssertEqual(reads(create), .askToCreate)
        for ask in [create, set("business", .string("shop"))] {
            XCTAssertNil(OfficeWord(ask, sent: nil, caps: all, setup: closed))
            XCTAssertNil(OfficeWord(ask, sent: nil, caps: all))
            XCTAssertNil(OfficeWord(ask, sent: nil, caps: ["company", "places"], setup: open))
        }
        func retry(_ id: String) -> OfficeWord? { OfficeWord(.make([("type", .string("setup-retry")), ("id", .string(id))]), sent: nil, caps: all, setup: building) }
        XCTAssertEqual(retry("brain"), .makeAgain("brain"))
        XCTAssertNil(retry("hiring"))
        XCTAssertNil(retry("nobody"))
    }

    // MARK: Set up's one draft. The same cases as the web's setup-link.test.ts and Android.

    private let nothing = CompanyScrubber(company: .make([]), mail: [])
    private func draft(_ json: String) throws -> CompanyDraft { CompanyDraft(saved: try CompanyJSON(parsing: json), catalog: .shared) }
    private func cafe() throws -> CompanyDraft { try draft(#"{"biz":"restaurant","step":4,"far":4}"#) }
    private func picked(_ d: CompanyDraft, _ key: CompanyDraft.Key, _ value: [String]) -> CompanyDraft {
        var next = d
        next.apply(key, value)
        return next
    }

    func testBothViewsStandAtTheSameStep() throws {
        func steps(_ d: CompanyDraft, asking: Bool = false) -> [Int?] {
            let sent = CompanyFeed.setup(d, isAsking: asking, scrub: nothing)
            return [sent["step"]?.int, sent["far"]?.int]
        }
        XCTAssertEqual(steps(try draft("{}")), [0, 0])
        XCTAssertEqual(steps(try draft(#"{"step":0}"#)), [1, 1])
        XCTAssertEqual(steps(try cafe()), [5, 5])
        XCTAssertEqual(steps(try draft(#"{"biz":"restaurant","step":1,"far":4}"#)), [2, 5])
        XCTAssertEqual(steps(try cafe(), asking: true), [9, 9])
        let placed = picked(try cafe(), .place, ["here"]), read = picked(try cafe(), .read, ["deep"])
        XCTAssertEqual(placed.place, "here")
        XCTAssertEqual([placed.step, placed.far], [6, 6])
        XCTAssertEqual(read.depth, "deep")
        XCTAssertEqual([read.step, read.far], [3, 4])
        XCTAssertEqual(CompanyFeed.setup(try cafe(), isMade: true, scrub: nothing), .make([("step", .null)]))
    }

    func testRefusesAValueThatIsNotOnItsLists() throws {
        let bad: [(CompanyDraft.Key, [String])] = [(.business, ["nope"]), (.read, ["Read it all"]), (.size, ["me", "few"]), (.place, []), (.decide, ["5000"]),
                                                   (.types, ["dish", "made-up"]), (.teams, ["field", "engineering"])]
        for (key, value) in bad { XCTAssertEqual(picked(try cafe(), key, value).saved, try cafe().saved, key.rawValue) }
    }

    func testAnotherBusinessStartsOverAndTheSameOneDoesNot() throws {
        let less = picked(try cafe(), .teams, ["field"])
        XCTAssertEqual(picked(less, .business, ["restaurant"]).teamsOn.map(\.id), ["field"])
        let other = picked(less, .business, ["dentist"])
        XCTAssertEqual(other.business?.id, "dentist")
        XCTAssertGreaterThan(other.teamsOn.count, 1)
    }

    func testATypeComesBackWithItsRelationshipsAndALeftOutBotStaysOut() throws {
        let was = try cafe(), ids = was.types.map(\.id), less = picked(was, .types, Array(ids.dropFirst())), back = picked(less, .types, ids)
        func words(_ d: CompanyDraft) -> Set<[String]> { Set(d.ontology.links.map { [$0.from, $0.label, $0.to] }) }
        XCTAssertLessThan(less.ontology.links.count, was.ontology.links.count)
        XCTAssertEqual(words(back), words(was))
        XCTAssertEqual(back.ontology.types, was.ontology.types)
        let alone = picked(try draft(#"{"biz":"restaurant","off":["field/Booking Desk"]}"#), .teams, ["field"])
        XCTAssertTrue(alone.off.contains("field/Booking Desk"))
        XCTAssertEqual(alone.teamsOn.map(\.id), ["field"])
    }

    func testNoPrivateWordOfYoursIsInTheSetupNotEvenInAnId() throws {
        var mine = try cafe()
        let business = try XCTUnwrap(mine.business), file = try XCTUnwrap(CompanyCatalog.shared.know[business.k]?.first?.n), count = mine.types.count
        mine.addType("Heron deal")
        mine.set("name", .string("Heron deal"))
        mine.set("have", .make([(file, .make([("from", .string("Heron salaries.pdf"))]))]))
        // A mail that says it makes it private.
        let sent = CompanyFeed.setup(mine, building: [.init(kind: .type, key: "own-1", name: "Heron deal", state: .failed("Heron deal")), .init(kind: .file, key: file, name: file, state: .waiting)],
                                     scrub: CompanyScrubber(company: .make([]), mail: ["Heron deal"]))
        XCTAssertFalse(sent.serialized.lowercased().contains("heron"), sent.serialized)
        let ids = sent["draft"]?["types"]?.texts ?? []
        XCTAssertEqual(ids.count, count + 1)
        // The code the web gives the same name, so a choice made there is known here.
        XCTAssertEqual(ids.last, "own-tjnlef")
        XCTAssertEqual(picked(mine, .types, Array(ids.suffix(1))).ontology.types.map(\.name), ["Heron deal"])
    }

    func testTheSameWordsNeverGoOutTwice() {
        var book = OfficeSayBook()
        XCTAssertEqual(book.take(1), .send)
        XCTAssertEqual(book.take(1), .wait)
        XCTAssertEqual(book.take(2), .answer(OfficeSaid(n: 2, reason: .busy)))
        book.done(OfficeSaid(n: 1, ok: true))
        XCTAssertEqual(book.take(1), .answer(OfficeSaid(n: 1, ok: true)))
        // A refused one never went out, so its number may try again.
        XCTAssertEqual(book.take(2), .send)
        book.done(OfficeSaid(n: 2, reason: .offline))
        XCTAssertEqual(book.take(2), .send)
        XCTAssertEqual(OfficeSaid(n: 2, reason: .offline).json.serialized, #"{"type":"said","n":2,"ok":false,"reason":"offline"}"#)
    }
}
