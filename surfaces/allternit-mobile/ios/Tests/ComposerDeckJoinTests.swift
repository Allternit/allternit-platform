import SwiftUI
import UIKit
import XCTest
@testable import Allternit

/// The composer's trays stay joined to the card (TestFlight feedback 34: the
/// bottom mode deck kept coming apart from the card after fixes that used
/// hard-coded tuck numbers). The card and trays use the production chrome
/// (ComposerCardChrome, ComposerTopDeckTray, the bottom deck's `.deckTray`)
/// laid out the way ComposerView stacks them. The test reads their drawn
/// rects through DeckJoinProbeKey and checks, for the open card (22) and the
/// rest pill (26), top and bottom:
/// - the tray runs in under the card at least one radius past its edge, so it
///   passes the card's corner;
/// - the tray is exactly as wide as the card (no inset);
/// - the card has no shadow while a tray is joined, and has one with none.
/// The launch composers' dock (item 61, Desktop's ComposerDeck) is checked
/// on its own: a separate tray behind a card that keeps its shadow, inset
/// 6 pt a side and tucked 18 pt under the card's bottom edge.
@MainActor
final class ComposerDeckJoinTests: XCTestCase {
    private static let openRadius: CGFloat = 22
    private static let restRadius: CGFloat = 26
    /// ComposerView's chip room above the card.
    private static let chipRoom: CGFloat = 10

    // MARK: Tuck formula

    func testTuckPassesTheContinuousCornerForEveryRadius() {
        for radius in stride(from: CGFloat(1), through: 40, by: 1) {
            let tuck = DeckTuck.underCard(cardRadius: radius)
            XCTAssertGreaterThanOrEqual(tuck, radius * DeckTuck.continuousReach, "radius \(radius)")
            XCTAssertGreaterThan(tuck, DeckTuck.cornerReach(cardRadius: radius), "radius \(radius)")
        }
        XCTAssertEqual(DeckTuck.underCard(cardRadius: 0), 0)
    }

    func testTuckStopsAtTheMiddleOfAShortCard() {
        // The rest pill (52pt, radius 26) is all curve: the tray meets it where
        // its side is widest, never deeper.
        XCTAssertEqual(DeckTuck.underCard(cardRadius: Self.restRadius, cardHeight: 52), 26)
        XCTAssertEqual(DeckTuck.cornerReach(cardRadius: Self.restRadius, cardHeight: 52), 26)
    }

    // MARK: Layout probes

    func testBottomDeckJoinsTheOpenCard() {
        assertJoined(radius: Self.openRadius, cardHeight: 120, join: .bottom)
    }

    func testBottomDeckJoinsTheRestCard() {
        assertJoined(radius: Self.restRadius, cardHeight: 120, join: .bottom)
    }

    func testTopDeckJoinsTheOpenCard() {
        assertJoined(radius: Self.openRadius, cardHeight: 120, join: .top)
    }

    func testTopDeckJoinsTheRestPill() {
        assertJoined(radius: Self.restRadius, cardHeight: 52, join: .top)
    }

    func testBothDecksJoinTheOpenCard() {
        assertJoined(radius: Self.openRadius, cardHeight: 120, join: [.top, .bottom])
    }

    func testCardKeepsItsShadowWithNoDeck() throws {
        let probes = layout(radius: Self.openRadius, cardHeight: 120, join: [])
        let card = try XCTUnwrap(probes[.card])
        XCTAssertGreaterThan(card.shadowOpacity, 0)
        XCTAssertNil(probes[.topTray])
        XCTAssertNil(probes[.bottomTray])
    }

    func testDockSitsBehindTheCardLikeDesktop() throws {
        for radius in [Self.openRadius, Self.restRadius] {
            let probes = layout(radius: radius, cardHeight: radius == Self.restRadius ? 52 : 120, join: [], dock: true)
            let card = try XCTUnwrap(probes[.card])
            let tray = try XCTUnwrap(probes[.bottomTray])
            XCTAssertGreaterThan(card.shadowOpacity, 0, "card keeps its shadow over the dock, radius \(radius)")
            XCTAssertEqual(tray.rect.minY, card.rect.maxY - DeckTuck.dockTuck, accuracy: 0.5, "dock tucks 18 pt under the card")
            XCTAssertGreaterThan(tray.rect.maxY, card.rect.maxY, "dock shows below the card")
            XCTAssertEqual(tray.rect.minX, card.rect.minX + DeckTuck.dockInset, accuracy: 0.5, "dock inset leading")
            XCTAssertEqual(tray.rect.maxX, card.rect.maxX - DeckTuck.dockInset, accuracy: 0.5, "dock inset trailing")
        }
    }

    // MARK: Helpers

    private func assertJoined(radius: CGFloat, cardHeight: CGFloat, join: DeckJoin,
                              file: StaticString = #filePath, line: UInt = #line) {
        let probes = layout(radius: radius, cardHeight: cardHeight, join: join)
        guard let card = probes[.card] else {
            return XCTFail("no card probe", file: file, line: line)
        }
        XCTAssertEqual(card.rect.height, cardHeight, accuracy: 0.5, "card height", file: file, line: line)
        XCTAssertEqual(card.radius, radius, "card radius", file: file, line: line)
        XCTAssertEqual(card.shadowOpacity, 0, "no card shadow across the join", file: file, line: line)

        if join.contains(.bottom) {
            guard let tray = probes[.bottomTray] else {
                return XCTFail("no bottom tray probe", file: file, line: line)
            }
            XCTAssertLessThanOrEqual(tray.rect.minY, card.rect.maxY - radius + 0.5,
                                     "bottom tray tucks under the card's corner", file: file, line: line)
            XCTAssertGreaterThan(tray.rect.maxY, card.rect.maxY, "bottom tray shows below the card", file: file, line: line)
            assertSameSides(tray.rect, card.rect, file: file, line: line)
        }
        if join.contains(.top) {
            guard let tray = probes[.topTray] else {
                return XCTFail("no top tray probe", file: file, line: line)
            }
            XCTAssertGreaterThanOrEqual(tray.rect.maxY, card.rect.minY + min(radius, cardHeight / 2) - 0.5,
                                        "top tray tucks under the card's corner", file: file, line: line)
            XCTAssertLessThan(tray.rect.minY, card.rect.minY, "top tray shows above the card", file: file, line: line)
            assertSameSides(tray.rect, card.rect, file: file, line: line)
        }
    }

    private func assertSameSides(_ tray: CGRect, _ card: CGRect, file: StaticString, line: UInt) {
        XCTAssertEqual(tray.minX, card.minX, accuracy: 0.5, "tray leading = card leading", file: file, line: line)
        XCTAssertEqual(tray.maxX, card.maxX, accuracy: 0.5, "tray trailing = card trailing", file: file, line: line)
    }

    private struct Resolved {
        let rect: CGRect
        let radius: CGFloat
        let shadowOpacity: Double
    }

    private final class Box {
        var probes: [DeckJoinPart: Resolved] = [:]
        func record(_ values: [DeckJoinPart: DeckJoinProbe], _ proxy: GeometryProxy) -> Bool {
            probes = values.mapValues { Resolved(rect: proxy[$0.bounds], radius: $0.radius, shadowOpacity: $0.shadowOpacity) }
            return true
        }
    }

    /// Stacks the card and its trays as ComposerView does (top tray, card
    /// with its chip room, bottom deck; spacing 0, card drawn over the
    /// trays), hosts it in a window and returns the drawn rects.
    private func layout(radius: CGFloat, cardHeight: CGFloat, join: DeckJoin, dock: Bool = false) -> [DeckJoinPart: Resolved] {
        let box = Box()
        let root = VStack(spacing: 0) {
            if join.contains(.top) {
                ComposerTopDeckTray(cardRadius: radius, cardHeight: cardHeight, cardInset: Self.chipRoom,
                                    chipClearance: 14) {
                    Text("Threads").frame(height: 34)
                }
                .zIndex(0)
            }
            Color.clear
                .frame(maxWidth: .infinity)
                .frame(height: cardHeight)
                .modifier(ComposerCardChrome(radius: radius, join: join, height: cardHeight))
                .padding(.top, Self.chipRoom)
                .zIndex(1)
            if join.contains(.bottom) || dock {
                HStack {
                    Text("Agent mode")
                    Spacer(minLength: 0)
                }
                .padding(.horizontal, 16)
                .deckTray(.bottom, cardRadius: radius, dock: dock, innerPadding: 8, outerPadding: 6, minVisibleHeight: 40)
                .zIndex(0)
            }
        }
        .padding(.horizontal, 14)
        .overlayPreferenceValue(DeckJoinProbeKey.self) { values in
            GeometryReader { proxy in
                let _ = box.record(values, proxy)
                Color.clear
            }
        }
        .frame(width: 390, height: 600)

        let controller = UIHostingController(rootView: root)
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 390, height: 600))
        window.rootViewController = controller
        window.makeKeyAndVisible()
        controller.view.setNeedsLayout()
        controller.view.layoutIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.1))
        controller.view.layoutIfNeeded()
        window.isHidden = true
        return box.probes
    }
}
