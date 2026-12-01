import SwiftUI
import UIKit
import XCTest
@testable import Allternit

/// The composer's trays stay joined to the card the way Desktop draws them
/// (item 64; allternit-ai theme.css:204-205, ComposerDeck.tsx DECK_TRAY_SURFACE
/// and TOP_DECK_JOIN). The card and trays use the production chrome
/// (ComposerCardChrome, ComposerTopDeckTray, the bottom deck's `.deckTray`)
/// laid out the way ComposerView stacks them. The test reads their drawn
/// rects through DeckJoinProbeKey and checks, top and bottom, for the open
/// card and the one-line rest card:
/// - the card's radius is 18 while a deck shows;
/// - each tray runs exactly 27 pt (18 × 1.5) in under the card;
/// - the tray is exactly as wide as the card (no inset);
/// - the card has no shadow while a tray shows, and has one with none.
@MainActor
final class ComposerDeckJoinTests: XCTestCase {
    /// ComposerView's chip room above the card.
    private static let chipRoom: CGFloat = 10

    func testDesktopNumbers() {
        XCTAssertEqual(DeckGeometry.radius, 18)
        XCTAssertEqual(DeckGeometry.tuck, 27)
        XCTAssertEqual(DeckGeometry.bottomVisible(.compact), 34)
        XCTAssertEqual(DeckGeometry.bottomVisible(.full), 42)
        XCTAssertEqual(DeckGeometry.topVisible, 38)
    }

    // MARK: Layout probes

    func testBottomDeckJoinsTheOpenCard() {
        assertJoined(cardHeight: 120, top: false, bottom: true)
    }

    func testBottomDeckJoinsTheRestCard() {
        assertJoined(cardHeight: 52, top: false, bottom: true)
    }

    func testTopDeckJoinsTheOpenCard() {
        assertJoined(cardHeight: 120, top: true, bottom: false)
    }

    func testTopDeckJoinsTheRestCard() {
        assertJoined(cardHeight: 52, top: true, bottom: false)
    }

    func testBothDecksJoinTheOpenCard() {
        assertJoined(cardHeight: 120, top: true, bottom: true)
    }

    func testCardKeepsItsShadowWithNoDeck() throws {
        let probes = layout(radius: 22, cardHeight: 120, top: false, bottom: false)
        let card = try XCTUnwrap(probes[.card])
        XCTAssertGreaterThan(card.shadowOpacity, 0)
        XCTAssertNil(probes[.topTray])
        XCTAssertNil(probes[.bottomTray])
    }

    // MARK: Helpers

    private func assertJoined(cardHeight: CGFloat, top: Bool, bottom: Bool,
                              file: StaticString = #filePath, line: UInt = #line) {
        let radius = DeckGeometry.radius
        let tuck = DeckGeometry.tuck
        let probes = layout(radius: radius, cardHeight: cardHeight, top: top, bottom: bottom)
        guard let card = probes[.card] else {
            return XCTFail("no card probe", file: file, line: line)
        }
        XCTAssertEqual(card.rect.height, cardHeight, accuracy: 0.5, "card height", file: file, line: line)
        XCTAssertEqual(card.radius, radius, "card radius", file: file, line: line)
        XCTAssertEqual(card.shadowOpacity, 0, "no card shadow across the join", file: file, line: line)

        if bottom {
            guard let tray = probes[.bottomTray] else {
                return XCTFail("no bottom tray probe", file: file, line: line)
            }
            XCTAssertEqual(tray.rect.minY, card.rect.maxY - tuck, accuracy: 0.5,
                           "bottom tray tucks 27 under the card", file: file, line: line)
            XCTAssertGreaterThanOrEqual(tray.rect.maxY - card.rect.maxY, DeckGeometry.bottomVisible(.compact) - 0.5,
                                        "bottom tray shows at least 34 below the card", file: file, line: line)
            assertSameSides(tray.rect, card.rect, file: file, line: line)
        }
        if top {
            guard let tray = probes[.topTray] else {
                return XCTFail("no top tray probe", file: file, line: line)
            }
            XCTAssertEqual(tray.rect.maxY, card.rect.minY + tuck, accuracy: 0.5,
                           "top tray tucks 27 behind the card's top", file: file, line: line)
            XCTAssertGreaterThanOrEqual(card.rect.minY - tray.rect.minY, DeckGeometry.topVisible - 0.5,
                                        "top tray shows at least 38 above the card", file: file, line: line)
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
    private func layout(radius: CGFloat, cardHeight: CGFloat, top: Bool, bottom: Bool) -> [DeckJoinPart: Resolved] {
        let box = Box()
        let root = VStack(spacing: 0) {
            if top {
                ComposerTopDeckTray(cardInset: Self.chipRoom, chipClearance: 14) {
                    Text("Threads").frame(height: 28)
                }
                .zIndex(0)
            }
            Color.clear
                .frame(maxWidth: .infinity)
                .frame(height: cardHeight)
                .modifier(ComposerCardChrome(radius: radius, decked: top || bottom))
                .padding(.top, Self.chipRoom)
                .zIndex(1)
            if bottom {
                HStack {
                    Text("Agent mode")
                    Spacer(minLength: 0)
                }
                .frame(minHeight: 18)
                .padding(.horizontal, 12)
                .padding(.top, DeckGeometry.tuck + 8)
                .padding(.bottom, 8)
                .deckTray(.bottom)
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
