import XCTest
import SwiftUI
@testable import Allternit

/// The computer chip above the composer (phone calm pass step 20, contract
/// C4): which line shows for which computer state, in the contract's order,
/// and the ✕ dismissal keyed to the state (web `computerChipState` /
/// `chipShowsAsDot`).
final class ComputerChipTests: XCTestCase {
    private func state(_ input: ComputerChipInput) -> ComputerChipState { computerChipState(input) }

    // MARK: - States and copy

    func testNothingWhenAComputerAnswers() {
        XCTAssertEqual(state(ComputerChipInput(runtimeAvailable: true, paired: true)), ComputerChipState.hidden)
    }

    func testSignedOutShowsNothingEvenWithoutAComputer() {
        let input = ComputerChipInput(signedOut: true, gate: true, runtimeAvailable: false, readRefused: true)
        XCTAssertEqual(state(input).kind, ComputerChipKind.none)
    }

    func testNoComputerPairedReadsConnect() {
        let s = state(ComputerChipInput(runtimeAvailable: false, paired: false))
        XCTAssertEqual(s.kind, .connect)
        XCTAssertEqual(s.text, "No computer connected")
        XCTAssertEqual(s.actionLabel, "Connect")
        XCTAssertEqual(s.action, .connect)
    }

    func testPairedButSilentReadsFix() {
        let s = state(ComputerChipInput(runtimeAvailable: false, paired: true))
        XCTAssertEqual(s.kind, .fix)
        XCTAssertEqual(s.text, "Can't reach your computer")
        XCTAssertEqual(s.actionLabel, "Fix")
        XCTAssertEqual(s.action, .fix)
    }

    func testWakingHasProgressAndNoButton() {
        let s = state(ComputerChipInput(runtimeAvailable: false, waking: true, paired: true))
        XCTAssertEqual(s.kind, .waking)
        XCTAssertEqual(s.text, "Waking your computer…")
        XCTAssertNil(s.actionLabel)
        XCTAssertNil(s.action)
        XCTAssertTrue(s.showsProgress)
    }

    func testGateOpensTheGateSheet() {
        let s = state(ComputerChipInput(gate: true, runtimeAvailable: false))
        XCTAssertEqual(s.kind, .gate)
        XCTAssertEqual(s.text, "No computer connected")
        XCTAssertEqual(s.action, .gate)
    }

    func testReadRefusalWithNoComputerReadsConnectWhileRelayStillUnknown() {
        // Relay not fetched yet (counts as available) but a read was refused.
        let s = state(ComputerChipInput(runtimeAvailable: true, paired: false, readRefused: true))
        XCTAssertEqual(s.kind, .connect)
    }

    func testReadRefusalIgnoredOnceAComputerIsPaired() {
        XCTAssertEqual(state(ComputerChipInput(runtimeAvailable: true, paired: true, readRefused: true)), ComputerChipState.hidden)
    }

    func testRunwayOnlyWhenNothingElseIsWrong() {
        let runway = ComputeGateCopy.lowRunway2
        XCTAssertEqual(state(ComputerChipInput(runway: runway, runtimeAvailable: true, paired: true)).kind, .runway)
        XCTAssertEqual(state(ComputerChipInput(runway: runway, runtimeAvailable: false, paired: true)).kind, .fix)
    }

    // MARK: - Order (most urgent first)

    func testOrderSuspendedBeatsGateBeatsStartingBeatsWaking() {
        var input = ComputerChipInput(gate: true, suspended: true, starting: true, runtimeAvailable: false, waking: true)
        XCTAssertEqual(state(input).kind, .suspended)
        input.suspended = false
        XCTAssertEqual(state(input).kind, .gate)
        input.gate = false
        XCTAssertEqual(state(input).kind, .starting)
        input.starting = false
        XCTAssertEqual(state(input).kind, .waking)
        input.waking = false
        XCTAssertEqual(state(input).kind, .connect)
    }

    // MARK: - Calm copy

    func testNoChipTextCarriesAStatusOrCode() {
        let inputs = [
            ComputerChipInput(runtimeAvailable: false),
            ComputerChipInput(runtimeAvailable: false, paired: true),
            ComputerChipInput(waking: true),
            ComputerChipInput(gate: true),
            ComputerChipInput(suspended: true),
            ComputerChipInput(starting: true),
        ]
        for input in inputs {
            let text = state(input).text
            XCTAssertFalse(text.isEmpty)
            XCTAssertNil(text.range(of: #"\b[1-5]\d\d\b"#, options: .regularExpression), text)
            XCTAssertFalse(text.lowercased().contains("compute_required"), text)
        }
    }

    // MARK: - ✕ to a dot, keyed to the state

    func testDotOnlyForTheDismissedState() {
        let noComputer = state(ComputerChipInput(runtimeAvailable: false))
        let cantReach = state(ComputerChipInput(runtimeAvailable: false, paired: true))
        XCTAssertTrue(chipShowsAsDot(key: noComputer.key, dismissed: noComputer.key))
        // A different state brings the chip back.
        XCTAssertFalse(chipShowsAsDot(key: cantReach.key, dismissed: noComputer.key))
        XCTAssertFalse(chipShowsAsDot(key: noComputer.key, dismissed: nil))
        // Nothing to say: no dot.
        XCTAssertFalse(chipShowsAsDot(key: ComputerChipState.hidden.key, dismissed: "none"))
    }

    // MARK: - -calm-chip fixtures

    func testLaunchArgumentFixtures() {
        XCTAssertEqual(computerChipFixture("none"), ComputerChipState.hidden)
        XCTAssertEqual(computerChipFixture("noComputer")?.kind, .connect)
        XCTAssertEqual(computerChipFixture("cantReach")?.kind, .fix)
        XCTAssertEqual(computerChipFixture("waking")?.kind, .waking)
        XCTAssertEqual(computerChipFixture("gate")?.kind, .gate)
        XCTAssertNil(computerChipFixture("bogus"))
    }
}

/// The paired screen must use the same runtime as the successful REST calls.
final class ComputerScreenRoutingTests: XCTestCase {
    func testShortcutRequiresOneUnambiguousOnlineComputer() {
        XCTAssertEqual(ComputerScreenRoute.shortcut(online: ["work"], selected: nil), "work")
        XCTAssertEqual(ComputerScreenRoute.shortcut(online: ["work"], selected: "work"), "work")
        XCTAssertNil(ComputerScreenRoute.shortcut(online: ["work"], selected: "offline"))
        XCTAssertNil(ComputerScreenRoute.shortcut(online: ["work", "home"], selected: nil))
        XCTAssertNil(ComputerScreenRoute.shortcut(online: [], selected: nil))
    }

    func testBlackScreenIgnoresPaddingAndRecoversFromSmallDelta() throws {
        let buffer = try RFBFramebuffer(width: 2, height: 2)
        let black = RFBRectangle(x: 0, y: 0, width: 2, height: 2, encoding: RFBEncoding.raw,
                                 payload: Data(Array(repeating: [UInt8(0), 0, 0, 255], count: 4).flatMap { $0 }))
        try buffer.apply(black)
        XCTAssertFalse(buffer.hasVisiblePixels(in: black))
        let delta = RFBRectangle(x: 1, y: 1, width: 1, height: 1, encoding: RFBEncoding.raw,
                                 payload: Data([0, 1, 0, 0]))
        try buffer.apply(delta)
        XCTAssertTrue(buffer.hasVisiblePixels(in: delta))
        XCTAssertTrue(buffer.hasVisiblePixels(in: black))
    }

    func testCodeSelectionWorksWithoutLegacyPairing() throws {
        XCTAssertEqual(try ComputerScreenRoute.resolve(explicit: nil, selected: "rt_Mac-1",
                                                       paired: nil, cloud: true), "rt_Mac-1")
        XCTAssertEqual(try ComputerScreenRoute.resolve(explicit: nil, selected: "new",
                                                       paired: "old", cloud: true), "new")
        XCTAssertEqual(try ComputerScreenRoute.resolve(explicit: nil, selected: nil,
                                                       paired: "legacy", cloud: true), "legacy")
    }

    func testTappedMacWinsRegardlessOfCodeEnvironment() throws {
        for cloud in [true, false] {
            XCTAssertEqual(try ComputerScreenRoute.resolve(explicit: "work", selected: "personal",
                                                           paired: "old", cloud: cloud), "work")
        }
        XCTAssertNil(try ComputerScreenRoute.resolve(explicit: nil, selected: "work", paired: nil, cloud: false))
        XCTAssertThrowsError(try ComputerScreenRoute.resolve(explicit: nil, selected: nil, paired: nil, cloud: true))
        for invalid in ["", "..", "/other", "mac?token=invalid", "mac%2fother"] {
            XCTAssertThrowsError(try ComputerScreenRoute.resolve(explicit: invalid, selected: "other",
                                                                 paired: "legacy", cloud: true))
        }
    }

    func testDesktopUsesHostRecordOnlyAndIgnoresRemoteRouteFields() throws {
        let json = #"[{"id":"runtime","name":"Mac","provider":"vm"},{"id":"local-id","kind":"local","provider":"host","name":"Desktop","screenRoute":{"runtimeId":"wrong"}}]"#
        let records = try JSONDecoder().decode([ComputerRecord].self, from: Data(json.utf8))
        XCTAssertEqual(ComputerScreenRoute.host(in: records)?.id, "local-id")
        XCTAssertNil(records.last?.screenRoute)
        XCTAssertNil(ComputerScreenRoute.host(in: [records[0]]))
        XCTAssertNil(ComputerScreenRoute.host(in: records + records))
    }

    func testTheRelaysPickIsAskedFirstAndOnce() {
        XCTAssertEqual(ComputerScreenRoute.candidates(active: "work", online: ["home", "work"]), ["work", "home"])
        XCTAssertEqual(ComputerScreenRoute.candidates(active: nil, online: ["home"]), ["home"])
        XCTAssertEqual(ComputerScreenRoute.candidates(active: nil, online: []), [])
    }

    func testBotDesktopPathMustBeThatBotsOwn() {
        let path = "/ws/bots/b1/desktop/vnc?sandbox_id=s&token=a%2Bb"
        XCTAssertEqual(BotDesktopTarget.path(path, botId: "b1"), path)
        for other in [nil, "", "/ws/bots/b2/desktop/vnc?token=t", "https://x.test/ws/bots/b1/desktop/vnc?token=t"] {
            XCTAssertNil(BotDesktopTarget.path(other, botId: "b1"))
        }
    }

    func testTicketPathIsComputerBoundAndEscapedExactlyOnce() throws {
        let status = ComputerViewStatus(id: "c1", status: "running", name: nil, ws: .init(vnc: "/ws/computers/c1/vnc"))
        let path = try ComputerScreenTarget.path(status: status, id: "c1", token: "ab+c&d=?")
        XCTAssertEqual(path, "/ws/computers/c1/vnc?token=ab%2Bc%26d%3D%3F")
        XCTAssertThrowsError(try ComputerScreenTarget.path(status: status, id: "c2", token: "test"))
        let other = ComputerViewStatus(id: "c1", status: "running", name: nil, ws: .init(vnc: "/ws/computers/c2/vnc"))
        XCTAssertThrowsError(try ComputerScreenTarget.path(status: other, id: "c1", token: "test"))
    }
}

final class ComputerScreenInteractionTests: XCTestCase {
    func testRecoveryAllowsOnlyTransientControlChecks() {
        for error in [URLError(.networkConnectionLost), URLError(.timedOut)] {
            XCTAssertTrue(ScreenControlRecovery.isTransient(error))
            XCTAssertTrue(ScreenControlRecovery.isTransient(APIError.transport(error)))
        }
        XCTAssertTrue(ScreenControlRecovery.isTransient(RuntimeRelayError.unreachable))
        XCTAssertTrue(ScreenControlRecovery.isTransient(APIError.httpError(statusCode: 503, message: nil)))
        for status in [401, 403, 404, 409, 429] {
            XCTAssertFalse(ScreenControlRecovery.isTransient(APIError.httpError(statusCode: status, message: nil)))
        }
        XCTAssertFalse(ScreenControlRecovery.isTransient(URLError(.cancelled)))
        XCTAssertFalse(ScreenControlRecovery.isTransient(URLError(.serverCertificateUntrusted)))
        XCTAssertFalse(ScreenControlRecovery.isTransient(CancellationError()))
        XCTAssertFalse(ScreenControlRecovery.isTransient(RuntimeRelayError.noComputer))
    }

    func testRecoveryRequiresTheSameUserDeviceComputerAndAcquisition() {
        func lease(_ id: String = "mac", kind: String = "user", user: String = "owner",
                   device: String = "phone", acquired: String? = "first") -> ComputerControlLease {
            .init(computerId: id, holder: .init(kind: kind, id: user, label: nil, deviceId: device),
                  expiresAt: nil, acquiredAt: acquired)
        }
        func matches(_ current: ComputerControlLease?) -> Bool {
            ScreenControlRecovery.matches(current, previous: lease(), computer: "mac",
                                          device: "phone", acquisition: "first")
        }
        XCTAssertTrue(matches(lease()))
        XCTAssertFalse(matches(nil))
        for changed in [lease("other"), lease(kind: "agent"), lease(user: "other"),
                        lease(device: "other"), lease(acquired: "second"), lease(acquired: nil)] {
            XCTAssertFalse(matches(changed))
        }
        XCTAssertFalse(ScreenControlRecovery.matches(lease(), previous: nil, computer: "mac",
                                                     device: "phone", acquisition: "first"))
    }

    private let desktop = CGSize(width: 1920, height: 1080)

    func testFitPreservesAspectAndIgnoresLetterboxTaps() throws {
        for size in [CGSize(width: 402, height: 720), CGSize(width: 830, height: 300), CGSize(width: 375, height: 210)] {
            let map = ComputerViewportTransform(framebuffer: desktop, viewport: size, zoom: 1, pan: CGSize(width: 500, height: 500))
            XCTAssertEqual(map.offset.width, 0, accuracy: 0.001)
            XCTAssertEqual(map.offset.height, 0, accuracy: 0.001)
            XCTAssertEqual(map.rect.width / map.rect.height, 16.0 / 9.0, accuracy: 0.0001)
            XCTAssertLessThanOrEqual(map.rect.width, size.width + 0.001)
            XCTAssertLessThanOrEqual(map.rect.height, size.height + 0.001)
            let center = try XCTUnwrap(map.pixel(CGPoint(x: size.width / 2, y: size.height / 2)))
            XCTAssertEqual(center.x, 960, accuracy: 1)
            XCTAssertEqual(center.y, 540, accuracy: 1)
            XCTAssertNil(map.pixel(.zero))
        }
    }

    func testZoomCannotLoseDesktopAndDragReleasesAtLastPixel() {
        let size = CGSize(width: 360, height: 200)
        let map = ComputerViewportTransform(framebuffer: desktop, viewport: size, zoom: 4, pan: CGSize(width: -9000, height: -9000))
        XCTAssertEqual(map.rect.maxX, size.width, accuracy: 0.001)
        XCTAssertEqual(map.rect.maxY, size.height, accuracy: 0.001)
        let outside = CGPoint(x: 800, y: 600)
        XCTAssertNil(map.pixel(outside))
        XCTAssertEqual(map.pixel(outside, clamp: true), CGPoint(x: 1919, y: 1079))
        XCTAssertNil(ComputerViewportTransform(framebuffer: .zero, viewport: size, zoom: 1, pan: .zero).pixel(.zero))
    }

    func testClickEncodesPressThenReleaseAtExactlyTheSamePixel() {
        for mask in [UInt8(1), 4, 8, 16] {
            XCTAssertEqual(Array(ScreenInput.click(x: 513, y: 258, mask: mask)),
                           [5, mask, 2, 1, 1, 2, 5, 0, 2, 1, 1, 2])
        }
    }

    func testFillCoversBothAxesAndPreservesTheDesktopCenter() throws {
        for size in [CGSize(width: 390, height: 700), CGSize(width: 780, height: 350)] {
            let zoom = ComputerViewportTransform.fillZoom(framebuffer: desktop, viewport: size)
            let map = ComputerViewportTransform(framebuffer: desktop, viewport: size, zoom: zoom, pan: .zero)
            XCTAssertGreaterThanOrEqual(map.rect.width, size.width - 0.001)
            XCTAssertGreaterThanOrEqual(map.rect.height, size.height - 0.001)
            let pixel = try XCTUnwrap(map.pixel(CGPoint(x: size.width / 2, y: size.height / 2)))
            XCTAssertEqual(pixel.x, 960, accuracy: 1)
            XCTAssertEqual(pixel.y, 540, accuracy: 1)
        }
    }

    func testPinchAnchorKeepsTheSamePixelUnderTheFinger() {
        let size = CGSize(width: 320, height: 180)
        let anchor = UnitPoint(x: 0.25, y: 0.75)
        let pan = ComputerViewportTransform.anchoredPan(.zero, viewport: size, anchor: anchor, ratio: 2)
        let map = ComputerViewportTransform(framebuffer: desktop, viewport: size, zoom: 2, pan: pan)
        XCTAssertEqual(map.pixel(CGPoint(x: 80, y: 135)), CGPoint(x: 480, y: 810))
    }

    func testBriefPictureCannotResetTheRetryBudget() {
        XCTAssertFalse(BotDesktopSession.sustainedPicture(.milliseconds(500)))
        XCTAssertTrue(BotDesktopSession.sustainedPicture(.seconds(10)))
    }

    func testOldRuntimeDoesNotAdvertiseGuardedRenewal() throws {
        let data = Data(#"{"control":null,"handoffs":[]}"#.utf8)
        let state = try JSONDecoder().decode(ComputerControlState.self, from: data)
        XCTAssertNil(state.guarded_renewal)
        XCTAssertNil(state.guarded_release)
    }

    // MARK: Phone trackpad

    private let phone = CGSize(width: 402, height: 874)
    private let phoneInsets = EdgeInsets(top: 59, leading: 0, bottom: 140, trailing: 0)

    private func phoneMap(_ zoom: CGFloat, _ pan: CGSize = .zero) -> ComputerViewportTransform {
        ComputerViewportTransform(framebuffer: CGSize(width: 1440, height: 900), viewport: phone, zoom: zoom, pan: pan, insets: phoneInsets)
    }

    /// The same finger travel moves the pointer the same distance on the glass at every zoom.
    func testTrackpadTravelDoesNotChangeWithZoom() {
        let start = CGPoint(x: 700, y: 450)
        for zoom in [1, 2, 3.5, 8] as [CGFloat] {
            let map = phoneMap(zoom)
            let end = ComputerTrackpad.moved(start, by: CGSize(width: 10, height: -6), map: map)
            let a = ComputerTrackpad.position(start, map: map), b = ComputerTrackpad.position(end, map: map)
            XCTAssertEqual(b.x - a.x, 15, accuracy: 0.01)
            XCTAssertEqual(b.y - a.y, -9, accuracy: 0.01)
        }
    }

    /// At Fill the Dock and the menu bar can both be reached: the pointer never ends up under the keys or the island.
    func testFilledPictureSlidesClearOfKeysAndIsland() {
        let zoom = ComputerViewportTransform.fillZoom(framebuffer: CGSize(width: 1440, height: 900), viewport: phone)
        for corner in [CGPoint(x: 0, y: 899), CGPoint(x: 1439, y: 899), CGPoint(x: 0, y: 0), CGPoint(x: 1439, y: 0)] {
            let from = phoneMap(zoom)
            let map = phoneMap(zoom, ComputerTrackpad.follow(corner, map: from, viewport: phone, insets: phoneInsets))
            let p = ComputerTrackpad.position(corner, map: map)
            XCTAssertGreaterThanOrEqual(p.y, phoneInsets.top - 0.01)
            XCTAssertLessThanOrEqual(p.y, phone.height - phoneInsets.bottom + 0.01)
            XCTAssertTrue((-0.01...402.01).contains(p.x))
        }
    }

    // MARK: Hardware

    func testHardwareMatch() {
        func art(_ model: String?, _ name: String = "Work", _ os: String = "macos", cloud: Bool = false) -> ComputerArt {
            .match(model: model, name: name, os: os, cloud: cloud)
        }
        XCTAssertEqual(art("MacBookPro18,3"), .laptop)
        XCTAssertEqual(art("Mac16,11"), .mini)
        XCTAssertEqual(art("Mac13,1"), .studio)
        XCTAssertEqual(art(nil, "Office iMac"), .imac)
        XCTAssertEqual(art(nil), .laptop)
        XCTAssertEqual(art("LENOVO ThinkPad X1 laptop", "FRONT-DESK", "windows"), .winlaptop)
        XCTAssertEqual(art(nil, "FRONT-DESK", "windows"), .pc)
        XCTAssertEqual(art(nil, "nas", "linux"), .server)
        XCTAssertEqual(art(nil, "zgx1", "linux"), .box)
        XCTAssertEqual(art("Beelink SER8", "WORK", "windows"), .box)
        XCTAssertEqual(art("MacBook Pro", cloud: true), .cloud)
    }
}
