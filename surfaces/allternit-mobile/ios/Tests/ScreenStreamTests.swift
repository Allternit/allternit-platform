import XCTest
@testable import Allternit

/// The H.264 screen stream: bad data never gets through, and a gap never shows a
/// broken picture (CONTRACT-computer-stream-2026-12-27.md, sections 4 and 5).
final class ScreenStreamTests: XCTestCase {
    private func packet(version: UInt8 = 1, flags: UInt8 = 0, number: [UInt8] = [0, 0, 0, 7], unit: [UInt8] = [0, 0, 1, 0x65]) -> Data {
        Data([version, flags, 0, 0] + number + [0, 0, 0, 0] + unit)
    }

    // MARK: Header

    func testHeaderReadsFlagsNumberAndUnit() throws {
        let frame = try XCTUnwrap(ScreenStreamFrame.read(packet(flags: 1, number: [0x01, 0x02, 0x03, 0x04])))
        XCTAssertTrue(frame.keyframe)
        XCTAssertEqual(frame.number, 0x0102_0304)
        XCTAssertEqual(frame.unit, Data([0, 0, 1, 0x65]))
        XCTAssertEqual(try XCTUnwrap(ScreenStreamFrame.read(packet())).keyframe, false)
    }

    func testHeaderRefusesShortEmptyAndUnknownVersions() {
        let whole = packet(unit: [])
        for length in 0...whole.count {
            XCTAssertNil(ScreenStreamFrame.read(whole.prefix(length)), "\(length) bytes")
        }
        XCTAssertNil(ScreenStreamFrame.read(packet(version: 0)))
        XCTAssertNil(ScreenStreamFrame.read(packet(version: 2)))
    }

    /// A slice of a larger buffer does not start at index 0.
    func testHeaderReadsASlice() throws {
        let slice = (Data([9, 9, 9]) + packet(number: [0, 0, 1, 0])).dropFirst(3)
        let frame = try XCTUnwrap(ScreenStreamFrame.read(slice))
        XCTAssertEqual(frame.number, 256)
        XCTAssertEqual(frame.unit, Data([0, 0, 1, 0x65]))
    }

    // MARK: JSON

    func testMessages() {
        XCTAssertEqual(ScreenStreamMessage.read(#"{"type":"hello","v":1,"codec":"h264","width":2560,"height":1440,"fps":60,"readOnly":false}"#),
                       .hello(size: CGSize(width: 2560, height: 1440), readOnly: false))
        XCTAssertEqual(ScreenStreamMessage.read(#"{"type":"screen","width":1920,"height":1080}"#), .screen(CGSize(width: 1920, height: 1080)))
        XCTAssertEqual(ScreenStreamMessage.read(#"{"type":"ack","seq":12}"#), .ack(12))
        XCTAssertEqual(ScreenStreamMessage.read(#"{"type":"bye","reason":"permission_needed"}"#), .bye(.permissionNeeded))
        XCTAssertEqual(ScreenStreamMessage.read(#"{"type":"bye","reason":"turned_off"}"#), .bye(.turnedOff))
        XCTAssertEqual(ScreenStreamMessage.read(#"{"type":"bye","reason":"something_new"}"#), .bye(.closed))
        XCTAssertEqual(ScreenStreamMessage.read(#"{"type":"bye"}"#), .bye(.closed))
    }

    func testAHelloWithoutReadOnlyOnlyWatches() {
        XCTAssertEqual(ScreenStreamMessage.read(#"{"type":"hello","v":1,"codec":"h264","width":10,"height":10}"#),
                       .hello(size: CGSize(width: 10, height: 10), readOnly: true))
    }

    func testBadMessagesAreIgnoredOrRefused() {
        let long = #"{"type":"ack","seq":1,"reason":""# + String(repeating: "x", count: 5000) + #""}"#
        for text in ["", "null", "[]", "{", "42", #"{"seq":1}"#, #"{"type":"later","width":1}"#, #"{"type":"screen"}"#,
                     #"{"type":"screen","width":0,"height":10}"#, #"{"type":"screen","width":-5,"height":10}"#,
                     #"{"type":"screen","width":1e30,"height":10}"#, #"{"type":"screen","width":"10","height":10}"#,
                     #"{"type":"screen","width":99999,"height":10}"#, #"{"type":"ack"}"#, long] {
            XCTAssertNil(ScreenStreamMessage.read(text), text.prefix(60).description)
        }
        for hello in [#"{"type":"hello","v":2,"codec":"h264","width":10,"height":10}"#,
                      #"{"type":"hello","v":1,"codec":"hevc","width":10,"height":10}"#,
                      #"{"type":"hello","v":1,"codec":"h264"}"#] {
            XCTAssertEqual(ScreenStreamMessage.read(hello), .unsupported, hello)
        }
    }

    // MARK: Moving to another stream

    func testInputMovesOnlyBetweenTwoActions() {
        let start = ContinuousClock.now, later = start + .seconds(5)
        XCTAssertTrue(ScreenInputHold().isFree(at: start))

        for (press, letGo) in [(ScreenAction.pointer(x: 1, y: 1, mask: 1), ScreenAction.pointer(x: 9, y: 9, mask: 0)),
                               (.key(keysym: 0xffe1, down: true), .key(keysym: 0xffe1, down: false))] {
            var hold = ScreenInputHold()
            hold.note(press, at: start)
            XCTAssertFalse(hold.isFree(at: later), "held, however long")
            hold.note(letGo, at: later)
            XCTAssertFalse(hold.isFree(at: later), "a second tap may follow")
            XCTAssertTrue(hold.isFree(at: later + ScreenInputHold.pause))
        }

        // A click on top of a held key leaves the key down.
        var hold = ScreenInputHold()
        hold.note(.key(keysym: 0xffe1, down: true), at: start)
        hold.note(.click(x: 1, y: 1, mask: 1), at: start)
        XCTAssertFalse(hold.isFree(at: later))

        // A finger that only looks around holds it too.
        var finger = ScreenInputHold()
        finger.touch(down: true, at: start)
        XCTAssertFalse(finger.isFree(at: later))
        finger.touch(down: false, at: later)
        XCTAssertTrue(finger.isFree(at: later + ScreenInputHold.pause))
    }

    // MARK: Gaps

    func testNothingShowsBeforeTheFirstKeyframe() {
        var gate = ScreenStreamGate()
        let now = ContinuousClock.now
        XCTAssertEqual(gate.receive(4, keyframe: false, at: now), .ask)
        XCTAssertEqual(gate.receive(5, keyframe: true, at: now), .show)
        XCTAssertEqual(gate.receive(6, keyframe: false, at: now), .show)
    }

    func testAGapHoldsDeltasUntilAKeyframeAndAsksAtMostTwiceASecond() {
        var gate = ScreenStreamGate()
        let now = ContinuousClock.now
        XCTAssertEqual(gate.receive(1, keyframe: true, at: now), .show)
        XCTAssertEqual(gate.receive(3, keyframe: false, at: now), .ask)
        // Consecutive again, but still built on the frame that was lost.
        XCTAssertEqual(gate.receive(4, keyframe: false, at: now + .milliseconds(499)), .skip)
        XCTAssertEqual(gate.receive(5, keyframe: false, at: now + .milliseconds(500)), .ask)
        XCTAssertEqual(gate.receive(6, keyframe: true, at: now + .milliseconds(510)), .show)
        XCTAssertEqual(gate.receive(7, keyframe: false, at: now + .milliseconds(520)), .show)
    }

    func testAKeyframeThatShowsTheGapIsShown() {
        var gate = ScreenStreamGate()
        let now = ContinuousClock.now
        XCTAssertEqual(gate.receive(1, keyframe: true, at: now), .show)
        XCTAssertEqual(gate.receive(90, keyframe: true, at: now), .show)
        XCTAssertEqual(gate.receive(91, keyframe: false, at: now), .show)
    }

    func testADecoderErrorWaitsForAKeyframe() {
        var gate = ScreenStreamGate()
        let now = ContinuousClock.now
        XCTAssertEqual(gate.receive(1, keyframe: true, at: now), .show)
        XCTAssertEqual(gate.broken(at: now), .ask)
        XCTAssertEqual(gate.receive(2, keyframe: false, at: now), .skip)
        XCTAssertEqual(gate.receive(3, keyframe: true, at: now), .show)
    }

    func testFrameNumbersWrap() {
        var gate = ScreenStreamGate()
        let now = ContinuousClock.now
        XCTAssertEqual(gate.receive(.max, keyframe: true, at: now), .show)
        XCTAssertEqual(gate.receive(0, keyframe: false, at: now), .show)
    }

    // MARK: Direct or relay (section 9)

    func testDirectAddressMustBeOnThePrivateNetwork() {
        for host in ["100.64.0.0", "100.100.1.2", "100.127.255.255"] {
            XCTAssertEqual(ScreenDirectAddress(host: host, port: 8478)?.host, host)
        }
        for host in ["", "100.63.255.255", "100.128.0.0", "127.0.0.1", "192.168.1.4", "100.64.0", "100.64.0.1.2", "100.64.0.256",
                     "100.64..1", "100.064.0.1", "+100.64.0.1", "100.64.0.1 ", "100.64.0.1:80", "100.64.0.1/x", "a@100.64.0.1",
                     "mac.example.com", "fd7a::1", "１00.64.0.1"] {
            XCTAssertNil(ScreenDirectAddress(host: host, port: 8478), host)
        }
        for port in [Int.min, -1, 0, 65536] { XCTAssertNil(ScreenDirectAddress(host: "100.64.0.1", port: port)) }
        XCTAssertNotNil(ScreenDirectAddress(host: "100.64.0.1", port: 65535))
    }

    /// The address is a hint: a bad one must not cost the person their screen.
    func testABadDirectAddressDoesNotBreakTheStatus() throws {
        func direct(_ json: String) throws -> ScreenDirectAddress? {
            let text = #"{"id":"c1","status":"running","ws":{"vnc":"/v","stream":"/s"\#(json)}}"#
            let status = try JSONDecoder().decode(ComputerViewStatus.self, from: Data(text.utf8))
            XCTAssertEqual(status.ws.stream, "/s")
            return status.ws.direct?.address
        }
        XCTAssertEqual(try direct(#","direct":{"host":"100.64.0.9","port":8478}"#), ScreenDirectAddress(host: "100.64.0.9", port: 8478))
        for bad in ["", #","direct":null"#, #","direct":"100.64.0.9:8478""#, #","direct":[]"#, #","direct":{}"#,
                    #","direct":{"host":"100.64.0.9","port":"8478"}"#, #","direct":{"host":"evil.test","port":8478}"#] {
            XCTAssertNil(try direct(bad), bad)
        }
    }

    private let hello = ScreenStreamMessage.hello(size: CGSize(width: 10, height: 10), readOnly: false)
    private struct Lost: Error {}

    private func name(_ step: ScreenStreamRace.Step) -> String {
        switch step {
        case .wait: return "wait"
        case .dialRelay: return "dial relay"
        case .won(let path, _, _): return "\(path) won"
        case .end(let error): return "end \(error)"
        }
    }

    func testRelayIsDialedOnceWhetherDirectIsSlowOrFails() {
        var slow = ScreenStreamRace(direct: true)
        XCTAssertEqual(name(slow.relayDue()), "dial relay")
        XCTAssertEqual(name(slow.failed(.direct, Lost())), "wait")
        XCTAssertEqual(name(slow.heard(hello, on: .relay)), "relay won")

        var refused = ScreenStreamRace(direct: true)
        XCTAssertEqual(name(refused.failed(.direct, Lost())), "dial relay")
        XCTAssertEqual(name(refused.relayDue()), "wait")
    }

    func testDirectKeepsItsTimeWhenTheRelayFails() {
        var race = ScreenStreamRace(direct: true)
        _ = race.relayDue()
        XCTAssertEqual(name(race.failed(.relay, RuntimeRelayError.unreachable)), "wait")
        var won = race
        XCTAssertEqual(name(won.heard(hello, on: .direct)), "direct won")
        XCTAssertEqual(name(race.directLate()), "end unreachable")

        // Late alone ends nothing while the relay is still trying.
        var late = ScreenStreamRace(direct: true)
        _ = late.relayDue()
        XCTAssertEqual(name(late.directLate()), "wait")
        XCTAssertEqual(name(late.failed(.relay, RuntimeRelayError.unreachable)), "end unreachable")
    }

    func testByeEndsTheRaceOnlyWhenItIsTheMacsAnswer() {
        for end in [ScreenStreamEnd.turnedOff, .permissionNeeded, .controlChanged, .gone] {
            var race = ScreenStreamRace(direct: true)
            XCTAssertEqual(name(race.heard(.bye(end), on: .direct)), "end \(end)")
        }
        // No sender on one: the other goes on, and RFB comes only after both.
        var race = ScreenStreamRace(direct: true)
        XCTAssertEqual(name(race.heard(.bye(.unavailable), on: .direct)), "dial relay")
        var other = race
        XCTAssertEqual(name(other.heard(hello, on: .relay)), "relay won")
        XCTAssertEqual(name(race.failed(.relay, RuntimeRelayError.unreachable)), "end unavailable")
    }

    /// Without direct it is what it was before: the relay's own error, at once.
    func testRelayAloneReportsItsOwnError() {
        var race = ScreenStreamRace(direct: false)
        XCTAssertEqual(name(race.failed(.relay, RuntimeRelayError.unreachable)), "end unreachable")
    }

    /// The stream that is to replace the relay's never dials the relay again.
    func testDirectAloneNeverDialsTheRelay() {
        var failed = ScreenStreamRace(direct: true, relay: false)
        XCTAssertEqual(name(failed.relayDue()), "wait")
        XCTAssertEqual(name(failed.failed(.direct, Lost())), "end closed")
        var late = ScreenStreamRace(direct: true, relay: false)
        XCTAssertEqual(name(late.directLate()), "end closed")
    }
}
