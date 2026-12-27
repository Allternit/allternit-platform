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
        // The web leaves these in; an amount or an address is private however it is written.
        XCTAssertEqual(scrub("The oven plan is 14.50 now", 80), "The oven plan is [left out] now")
        XCTAssertEqual(scrub("Write to josé@harbor.test", 80), "Write to [left out]")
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

    func testOpensOnlyWhatWasSent() throws {
        let cases = try fixture("company-feed.cases"), asks = try XCTUnwrap(cases["toApp"])
        let sent = cases["company"]?.items.first { $0["name"] == asks["after"] }?["message"]
        // Typing and setup need caps this app doesn't answer to yet, so those requests are dropped as well.
        let later: Set<String> = ["say", "setup-set"]
        for ask in asks["ok"]?.items ?? [] {
            let isLater = later.contains(ask["type"]?.text ?? "")
            XCTAssertEqual(OfficeWord(ask, sent: sent) == nil, isLater, ask.serialized)
        }
        for ask in asks["dropped"]?.items ?? [] { XCTAssertNil(OfficeWord(ask, sent: sent), String(ask.serialized.prefix(200))) }
        XCTAssertNil(OfficeWord(.make([("type", .string("company-action")), ("action", .string("open-bot")), ("botId", .string("planner"))]), sent: nil))
    }
}
