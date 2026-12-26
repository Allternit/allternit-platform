import XCTest
@testable import Allternit

final class PointAtScreenTests: XCTestCase {
    /// A 1280 by 800 screen on a phone 640 wide: drawn 640 by 400, 200 from the top.
    private let screen = CGSize(width: 1280, height: 800)
    private var shown: CGRect { PointAtScreen.containRect(CGSize(width: 640, height: 800), picture: screen) }

    private func box(_ a: CGPoint, _ b: CGPoint) -> CGRect? {
        PointAtScreen.boxOnPicture(a, b, shown: shown, picture: screen, minSize: 20)
    }

    func testPictureFitsWhole() {
        XCTAssertEqual(shown, CGRect(x: 0, y: 200, width: 640, height: 400))
    }

    func testDragInAnyDirectionGivesTheSameBox() {
        let expected = CGRect(x: 200, y: 100, width: 200, height: 200)
        XCTAssertEqual(box(CGPoint(x: 100, y: 250), CGPoint(x: 200, y: 350)), expected)
        XCTAssertEqual(box(CGPoint(x: 200, y: 350), CGPoint(x: 100, y: 250)), expected)
    }

    func testBoxStaysOnThePicture() {
        XCTAssertEqual(box(CGPoint(x: 600, y: 550), CGPoint(x: 640, y: 600)), CGRect(x: 1200, y: 700, width: 80, height: 100))
    }

    func testShortDragIsATap() {
        XCTAssertNil(box(CGPoint(x: 100, y: 250), CGPoint(x: 110, y: 400)))
    }
}
