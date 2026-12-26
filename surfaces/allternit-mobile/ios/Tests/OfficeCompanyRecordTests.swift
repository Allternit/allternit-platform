import XCTest
@testable import Allternit

/// The company record Office keeps in the account, shared with the web and
/// Android: nothing another client wrote may be lost or written over.
final class OfficeCompanyRecordTests: XCTestCase {
    private let scope = CompanyScope(userId: "user_1", orgId: nil)

    private func fixture(_ name: String, _ type: String) throws -> String {
        let bundle = Bundle(for: Self.self)
        let url = try XCTUnwrap(bundle.url(forResource: name, withExtension: type)
            ?? bundle.url(forResource: name, withExtension: type, subdirectory: "Fixtures/OfficeCompany"))
        return try String(contentsOf: url, encoding: .utf8).trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private func account() -> CompanyAccount {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [AccountProjectsStubProtocol.self]
        return CompanyAccount(projects: AccountProjectsClient(baseURL: URL(string: "https://cloud.test")!, session: URLSession(configuration: config),
                                                              tokenProvider: { "tok" }))
    }

    override func tearDown() {
        AccountProjectsStubProtocol.handler = nil
        super.tearDown()
    }

    /// The web's packed fixture, one value changed here, packed and read back: only that value differs.
    func testOneChangeKeepsEverythingElse() throws {
        var company = try CompanyPack.unpack(fixture("fixture-packed", "txt"))
        XCTAssertEqual(company, try CompanyJSON(parsing: fixture("fixture-company", "json")))

        company["name"] = .string("Corner Bakery & Café")
        let back = try CompanyPack.unpack(CompanyPack.pack(company))

        var expected = try CompanyJSON(parsing: fixture("fixture-company", "json"))
        expected["name"] = .string("Corner Bakery & Café")
        XCTAssertEqual(back, expected)
        XCTAssertEqual(back.fields.keys, expected.fields.keys, "The web reads the first brain by key order")
        XCTAssertEqual(back["futureField"]?.serialized, #"{"keep":["me",1,null,true]}"#)
    }

    func testSaveWritesNothingOverAnotherDevicesRevision() async throws {
        let packed = try fixture("fixture-packed", "txt")
        nonisolated(unsafe) var wrote = false
        AccountProjectsStubProtocol.handler = { request in
            if request.httpMethod != "GET" { wrote = true }
            // Metadata as a JSON string: older rows come back that way.
            let metadata = #"{\"officeCompany\":\"personal\",\"officeRev\":\"theirs\",\"officeData\":\"\#(packed)\"}"#
            return (200, #"{"projects":[{"id":"p1","kind":"bot","title":"x","metadata":"\#(metadata)"}]}"#)
        }
        let loaded = try await account().load(scope)
        XCTAssertEqual(loaded?.rev, "theirs")
        XCTAssertEqual(loaded?.company["name"]?.text, "Corner Bakery")

        let mine = CompanyKept(id: "p1", rev: "mine", dirty: true, company: .make([("name", .string("Old"))]))
        do {
            _ = try await account().save(mine, scope: scope)
            XCTFail("It must not write")
        } catch { XCTAssertEqual(error as? CompanyAccount.Trouble, .changed) }
        XCTAssertFalse(wrote)
    }

    /// The person sees the other device's version, and is told.
    @MainActor
    func testStoreOpensTheNewestVersionOnAConflict() async throws {
        let packed = try fixture("fixture-packed", "txt")
        AccountProjectsStubProtocol.handler = { _ in
            (200, #"{"projects":[{"id":"p1","kind":"bot","title":"x","metadata":{"officeCompany":"personal","officeRev":"theirs","officeData":"\#(packed)"}}]}"#)
        }
        let cache = CompanyCache(folder: FileManager.default.temporaryDirectory.appending(path: UUID().uuidString))
        defer { cache.clear() }
        cache.write(CompanyKept(id: "p1", rev: "mine", dirty: true, company: .make([("name", .string("Old"))])), scope: scope)
        let store = CompanyStore(account: account(), cache: cache)
        await store.open(scope, you: "Sam Rivera")
        XCTAssertEqual(store.name, "Corner Bakery")
        XCTAssertEqual(store.trouble?.text, "Your company changed on another device, so the newest version was opened.")
        XCTAssertEqual(cache.read(scope)?.rev, "theirs")
    }

    /// Changes left from an earlier launch are saved at sign-out without opening Office; when they can't be, sign-out is told.
    @MainActor
    func testSignOutSavesWhatAnEarlierLaunchLeft() async throws {
        let cache = CompanyCache(folder: FileManager.default.temporaryDirectory.appending(path: UUID().uuidString))
        defer { cache.clear() }
        cache.write(CompanyKept(id: nil, rev: nil, dirty: true, company: .make([("name", .string("Bakery"))])), scope: scope)

        AccountProjectsStubProtocol.handler = { _ in (500, "{}") }
        let failed = await CompanyStore(account: account(), cache: cache).flush(scope)
        XCTAssertFalse(failed)
        XCTAssertTrue(cache.hasUnsaved, "The changes stay on the phone")

        AccountProjectsStubProtocol.handler = { request in
            request.httpMethod == "GET" ? (200, #"{"projects":[]}"#) : (200, #"{"project":{"id":"p1","kind":"bot","title":"x"}}"#)
        }
        let saved = await CompanyStore(account: account(), cache: cache).flush(scope)
        XCTAssertTrue(saved)
        XCTAssertEqual(cache.read(scope)?.id, "p1")
    }

    /// An unreachable account must never look like an account with no company.
    @MainActor
    func testUnreachableAccountOpensNothingNew() async throws {
        AccountProjectsStubProtocol.handler = { _ in (404, "{}") }
        let cache = CompanyCache(folder: FileManager.default.temporaryDirectory.appending(path: UUID().uuidString))
        defer { cache.clear() }
        let store = CompanyStore(account: account(), cache: cache)
        await store.open(scope, you: "Sam Rivera")
        XCTAssertNil(store.kept)
        XCTAssertEqual(store.trouble, .load)
    }

    func testCleanTakesOutWhatIsLeftOut() {
        let text = "Prices: bread $4\r\npassword: hunter2 now\r\nSalary: $70,000\r\nAccount: 12345678\r\nSSN: 123-45-6789\r\nOpen at 7"
        let all = CompanyClean.clean(text, leaveOut: ["bank", "id", "pay", "health"])
        XCTAssertEqual(all, "Prices: bread $4\npassword: [left out]\n[left out]\nAccount: [left out]\nSSN: [left out]\nOpen at 7")
        let none = CompanyClean.clean(text, leaveOut: [])
        XCTAssertTrue(none.contains("$70,000"))
        XCTAssertFalse(none.contains("hunter2"), "Passwords are always taken out")
    }

    func testTeachingReplacesTheOldRules() {
        let first = CompanyCrewMaker.teach("You are Nova.", rules: ["Be kind", "Ask first"])
        let next = CompanyCrewMaker.teach(first, rules: ["Reply in an hour"])
        XCTAssertEqual(next, "You are Nova.\n\nTEAM RULES:\n- Reply in an hour\n")
    }

    /// A list that did not load makes no bots; one that did makes only what is missing.
    @MainActor
    func testBotsAreNeverMadeTwice() async throws {
        let team = try XCTUnwrap(CompanyCatalog.shared.team("support"))
        let roles = [CompanyCrewMaker.Role(key: "lead", name: "Nova", art: team.art), .init(key: "Refunds", name: "Refunds", art: "originals/bloom")]
        nonisolated(unsafe) var made: [String] = []
        var maker = CompanyCrewMaker(api: CompanyBotAPI(roster: { throw URLError(.timedOut) }, create: { made.append($0["name"]?.jString ?? ""); return "new" }))
        do {
            try await maker.make(team: team, roles: roles, rules: [], known: [:], model: nil) { _, _ in }
            XCTFail("It must stop")
        } catch { XCTAssertEqual(CompanyProblem.text(error), "Your bots could not be listed, so none were made. Try again.") }
        XCTAssertEqual(made, [])

        maker.api.roster = {
            [MeetRosterBot(id: "b1", name: "nova", profile: [:], config: ["officeTeam": .string("support"), "officeRole": .string("lead")], enabledModes: [])]
        }
        var crew: [String: String] = [:]
        try await maker.make(team: team, roles: roles, rules: [], known: [:], model: nil) { crew[$0] = $1 }
        XCTAssertEqual(crew, ["lead": "b1", "Refunds": "new"])
        XCTAssertEqual(made, ["refunds"])
    }
}
