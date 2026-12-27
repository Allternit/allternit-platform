import XCTest
@testable import Allternit

/// The pool and the pick against contracts/new-bot-character.json.
final class NewBotCharacterTests: XCTestCase {
    private struct Contract: Decodable {
        struct Entry: Decodable { let id: String; let sheetUrl: String }
        struct Case: Decodable { let name: String; let worn: [String]; let preferred: String?; let expect: String }
        let pool: [Entry]
        let cases: [Case]
    }

    private func contract() throws -> Contract {
        let url = try XCTUnwrap(Bundle(for: Self.self).url(forResource: "new-bot-character", withExtension: "json"))
        return try JSONDecoder().decode(Contract.self, from: Data(contentsOf: url))
    }

    func testPoolMatchesContract() throws {
        let pool = try contract().pool
        XCTAssertEqual(NewBotCharacter.pool, pool.map(\.id))
        XCTAssertEqual(NewBotCharacter.pool.map(NewBotCharacter.sheet), pool.map(\.sheetUrl))
    }

    func testContractCases() throws {
        for item in try contract().cases {
            XCTAssertEqual(NewBotCharacter.pick(worn: item.worn, preferred: item.preferred),
                           NewBotCharacter.sheet(item.expect), item.name)
        }
    }
}
