import XCTest
@testable import Allternit

final class DeliveryReviewTests: XCTestCase {
    func testServiceHandoffPreservesOnlyCrewScope() throws {
        let url = try XCTUnwrap(DeliveryService.appURL(workspace: "dlw_a", order: "dlo_42"))
        XCTAssertEqual(url.absoluteString, "https://ai.allternit.com/app/vendor/delivery?workspace=dlw_a&order=dlo_42")
        XCTAssertEqual(DeepLink.parse(url: url), .delivery(intake: "dlo_42", workspace: "dlw_a"))
        XCTAssertNil(DeliveryService.appURL(workspace: "dlw_a", order: "dlo_42#fragment"))
        XCTAssertNil(DeliveryService.appURL(workspace: "dlw_a&role=owner", order: nil))
        XCTAssertNil(DeepLink.parse(path: "/app/vendor/delivery?order=dlo_42&workspace=dlw_a%26x"))
    }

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
