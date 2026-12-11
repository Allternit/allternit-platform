import XCTest
@testable import Allternit

final class DeliveryReviewTests: XCTestCase {
    func testReviewRequiresExactRecipientAndUnexpiredServerHash() throws {
        let valid = """
        {"id":"dlm_1","status":"held","body":"Exact text","body_hash":"hash","recipient_e164":"+16125550100","expires_at":"2099-01-01T00:00:00Z"}
        """
        let decode: (String) throws -> DeliveryHold = { try JSONDecoder().decode(DeliveryHold.self, from: Data($0.utf8)) }
        XCTAssertTrue(try decode(valid).isApprovable)
        XCTAssertFalse(try decode(valid.replacingOccurrences(of: "2099-", with: "2000-")).isApprovable)
        XCTAssertFalse(try decode(valid.replacingOccurrences(of: "\"recipient_e164\":\"+16125550100\",", with: "")).isApprovable)
        XCTAssertFalse(try decode(valid.replacingOccurrences(of: "\"held\"", with: "\"unknown\"")).isApprovable)
    }
}
