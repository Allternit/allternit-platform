import CoreGraphics
import Foundation

// -----------------------------------------------------------------------------
// The live screen as H.264, on the wire
// (docs/contracts/CONTRACT-computer-stream-2026-12-27.md, sections 4-7):
// JSON text both ways, video as binary messages. Pure values, so bad data and
// the gap rule can be tested. `ScreenStreamClient` owns the socket.
// -----------------------------------------------------------------------------

/// One binary message: a 12-byte header, then one Annex-B access unit.
struct ScreenStreamFrame: Equatable {
    let keyframe: Bool
    let number: UInt32
    let unit: Data

    static let headerLength = 12
    /// The server refuses anything larger too. URLSession's own limit is 1 MB,
    /// which a keyframe of a large display can pass.
    static let maxLength = 16 * 1024 * 1024

    static func read(_ data: Data) -> ScreenStreamFrame? {
        guard data.count > headerLength, data.count <= maxLength else { return nil }
        let header = [UInt8](data.prefix(headerLength))
        guard header[0] == 1 else { return nil }
        // Bytes 8-11 are the sender's clock; nothing here needs it.
        return ScreenStreamFrame(keyframe: header[1] & 1 == 1,
                                 number: header[4..<8].reduce(UInt32(0)) { $0 << 8 | UInt32($1) },
                                 unit: Data(data.dropFirst(headerLength)))
    }
}

/// Why a stream ended, when the server said so or the video stopped coming.
enum ScreenStreamEnd: Error, Equatable {
    case controlChanged, permissionNeeded, unavailable, gone
    /// Someone switched live screen off on the Mac while it was being watched.
    case turnedOff
    /// Any other close: worth another try.
    case closed, stalled
}

/// One JSON message from the server. Unknown types and bad fields read as nil.
enum ScreenStreamMessage: Equatable {
    case hello(size: CGSize, readOnly: Bool)
    /// A hello for a version, codec or size this app can't show.
    case unsupported
    case screen(CGSize)
    case ack(Int)
    case bye(ScreenStreamEnd)

    private struct Wire: Decodable {
        let type: String
        let v: Int?
        let codec: String?
        let width: Int?
        let height: Int?
        let readOnly: Bool?
        let seq: Int?
        let reason: String?

        var size: CGSize? {
            guard let width, let height, (1...16384).contains(width), (1...16384).contains(height) else { return nil }
            return CGSize(width: width, height: height)
        }
    }

    static func read(_ text: String) -> ScreenStreamMessage? {
        guard text.utf8.count <= 4096,
              let wire = try? JSONDecoder().decode(Wire.self, from: Data(text.utf8)) else { return nil }
        switch wire.type {
        case "hello":
            guard wire.v == 1, wire.codec == "h264", let size = wire.size else { return .unsupported }
            return .hello(size: size, readOnly: wire.readOnly ?? true)
        case "screen": return wire.size.map(ScreenStreamMessage.screen)
        case "ack": return wire.seq.map(ScreenStreamMessage.ack)
        case "bye":
            switch wire.reason {
            case "control_changed": return .bye(.controlChanged)
            case "permission_needed": return .bye(.permissionNeeded)
            case "sender_unavailable": return .bye(.unavailable)
            case "computer_gone": return .bye(.gone)
            case "turned_off": return .bye(.turnedOff)
            default: return .bye(.closed)
            }
        default: return nil
        }
    }
}

// MARK: - Which way to connect (section 9)

/// Which socket carries the picture. `direct` is the person's own private network.
enum ScreenPath: Equatable, Sendable {
    case direct, relay

    /// Eoj's words, 2026-12-27. Never "directly": the private network may use a relay of its own.
    var line: String {
        switch self {
        case .direct: return "Over your private network"
        case .relay: return "Through Allternit"
        }
    }
}

/// `ws.direct` once checked: an IPv4 address in 100.64.0.0/10 and a real port.
struct ScreenDirectAddress: Hashable, Sendable {
    let host: String
    let port: Int

    init?(host: String, port: Int) {
        let parts = host.split(separator: ".", omittingEmptySubsequences: false)
        let numbers = parts.compactMap { part -> UInt8? in
            // Digits only, no leading zero: "0144" is 100 to some parsers and 144 to others.
            guard part.utf8.allSatisfy({ (48...57).contains($0) }), part.count == 1 || part.first != "0" else { return nil }
            return UInt8(part)
        }
        guard parts.count == 4, numbers.count == 4, numbers[0] == 100, (64...127).contains(numbers[1]),
              (1...65535).contains(port) else { return nil }
        self.host = host
        self.port = port
    }
}

/// Decides between the direct socket and the relay. `ScreenStreamClient` owns
/// the sockets and the clock and tells this what happened.
struct ScreenStreamRace {
    enum Step {
        case wait, dialRelay
        case won(ScreenPath, size: CGSize, readOnly: Bool)
        case end(any Error)
    }

    /// The relay is dialed this long after direct, or as soon as direct fails.
    static let relayDelay: Duration = .milliseconds(1500)
    /// How long direct may still take, from when it was dialed, once the relay has failed.
    static let directLimit: Duration = .seconds(5)

    private enum Entry { case waiting, running, out }
    private var direct: Entry
    private var relay: Entry
    private var directIsLate = false
    private var reason: (any Error)?

    /// `direct`: it is dialed now and the relay waits. Else only the relay is.
    /// Without `relay` there is only direct: the relay already carries the screen.
    init(direct: Bool, relay: Bool = true) {
        self.direct = direct ? .running : .out
        self.relay = !relay ? .out : direct ? .waiting : .running
    }

    /// `relayDelay` has passed.
    mutating func relayDue() -> Step {
        guard relay == .waiting else { return .wait }
        relay = .running
        return .dialRelay
    }

    /// `directLimit` has passed.
    mutating func directLate() -> Step {
        directIsLate = true
        return settle()
    }

    mutating func heard(_ message: ScreenStreamMessage, on path: ScreenPath) -> Step {
        switch message {
        case .hello(let size, let readOnly): return .won(path, size: size, readOnly: readOnly)
        case .unsupported: return failed(path, ScreenStreamEnd.unavailable)
        case .bye(let end):
            switch end {
            // The Mac's answer, whichever way it was asked.
            case .turnedOff, .permissionNeeded, .controlChanged, .gone: return .end(end)
            case .unavailable, .closed, .stalled: return failed(path, end)
            }
        case .screen, .ack: return .wait
        }
    }

    mutating func failed(_ path: ScreenPath, _ error: any Error) -> Step {
        if path == .direct { direct = .out } else { relay = .out }
        // "No sender" leads to RFB, so it outlasts a lost connection. Else the relay's own error counts.
        let unavailable = error as? ScreenStreamEnd == .unavailable
        if unavailable || (path == .relay && reason == nil) { reason = error }
        if relay == .waiting { return relayDue() }
        return settle()
    }

    private func settle() -> Step {
        guard relay == .out, direct == .out || directIsLate else { return .wait }
        return .end(reason ?? ScreenStreamEnd.closed)
    }
}

/// What the person is in the middle of. Input moves to another stream only between
/// two actions, so no press ends on a socket that never saw it begin.
struct ScreenInputHold {
    /// Two taps closer than this are a double click, and that belongs on one stream.
    static let pause: Duration = .milliseconds(500)

    private var touching = false
    private var buttons: UInt8 = 0
    private var keys: Set<UInt32> = []
    private var last: ContinuousClock.Instant?

    mutating func note(_ action: ScreenAction, at now: ContinuousClock.Instant) {
        last = now
        switch action {
        case .pointer(_, _, let mask): buttons = mask
        case .click: break
        case .key(let keysym, let down):
            if down { keys.insert(keysym) } else { keys.remove(keysym) }
        }
    }

    /// A finger on the glass, whether or not it sends anything.
    mutating func touch(down: Bool, at now: ContinuousClock.Instant) {
        touching = down
        last = now
    }

    func isFree(at now: ContinuousClock.Instant) -> Bool {
        !touching && buttons == 0 && keys.isEmpty && (last.map { $0.duration(to: now) >= Self.pause } ?? true)
    }
}

/// Which frames may be decoded. After a gap or a decoder error nothing is, until
/// the next keyframe, which may be the very frame that shows the gap.
struct ScreenStreamGate {
    enum Step: Equatable {
        case show, skip
        /// Skip, and ask the server for a keyframe (at most once per 500 ms).
        case ask
    }

    private var last: UInt32?
    private var waiting = true
    private var asked: ContinuousClock.Instant?

    mutating func receive(_ number: UInt32, keyframe: Bool, at now: ContinuousClock.Instant) -> Step {
        let gap = last.map { number != $0 &+ 1 } ?? false
        last = number
        if keyframe {
            waiting = false
            return .show
        }
        if gap { waiting = true }
        return waiting ? ask(now) : .show
    }

    /// The decoder refused a frame.
    mutating func broken(at now: ContinuousClock.Instant) -> Step {
        waiting = true
        return ask(now)
    }

    private mutating func ask(_ now: ContinuousClock.Instant) -> Step {
        if let asked, asked.duration(to: now) < .milliseconds(500) { return .skip }
        asked = now
        return .ask
    }
}

// MARK: - Input

/// What the views ask for, whichever stream carries it. `mask` is the RFB button
/// mask: 1 left, 4 right, 8/16 one line up/down, 32/64 one line left/right.
enum ScreenAction: Equatable, Sendable {
    case pointer(x: Int, y: Int, mask: UInt8)
    /// Press and release at one point; a wheel line for the wheel bits.
    case click(x: Int, y: Int, mask: UInt8)
    case key(keysym: UInt32, down: Bool)

    var rfb: Data {
        switch self {
        case .pointer(let x, let y, let mask):
            return RFBClientMessage.pointerEvent(buttonMask: mask, x: UInt16(clamping: x), y: UInt16(clamping: y))
        case .click(let x, let y, let mask):
            return ScreenInput.click(x: UInt16(clamping: x), y: UInt16(clamping: y), mask: mask)
        case .key(let keysym, let down):
            return RFBClientMessage.keyEvent(keysym: keysym, down: down)
        }
    }
}

/// `ScreenAction` as stream messages. RFB sends the state of the buttons, the
/// stream sends each change, so this remembers what is held. One per socket.
struct ScreenStreamInput {
    private var seq = 0
    private var held: UInt8 = 0
    private var at = (x: 0, y: 0)
    private var keys: Set<UInt32> = []

    mutating func messages(for action: ScreenAction) -> [String] {
        switch action {
        case .pointer(let x, let y, let mask):
            at = (x, y)
            let changes = buttons(mask) + wheel(mask)
            return changes.isEmpty ? [message("move", #""x":\#(x),"y":\#(y)"#)] : changes
        case .click(let x, let y, let mask):
            at = (x, y)
            let before = held
            return wheel(mask) + buttons(before | mask) + buttons(before & ~mask)
        case .key(let keysym, let down):
            if down { keys.insert(keysym) } else { keys.remove(keysym) }
            return [key(keysym, down)]
        }
    }

    /// Lets go of everything this socket holds.
    mutating func releaseAll() -> [String] {
        let down = keys
        keys = []
        var up = buttons(0)
        for keysym in down { up.append(key(keysym, false)) }
        return up
    }

    private mutating func buttons(_ mask: UInt8) -> [String] {
        let next = mask & 5
        defer { held = next }
        return [(UInt8(1), "left"), (4, "right")].compactMap { bit, name in
            guard (held ^ next) & bit != 0 else { return nil }
            return message("button", #""button":"\#(name)","down":\#(next & bit != 0),"x":\#(at.x),"y":\#(at.y)"#)
        }
    }

    /// Down and right are positive: input_helper.py `do_scroll` negates both for macOS.
    private mutating func wheel(_ mask: UInt8) -> [String] {
        let dy = (mask & 16 != 0 ? 1 : 0) - (mask & 8 != 0 ? 1 : 0)
        let dx = (mask & 64 != 0 ? 1 : 0) - (mask & 32 != 0 ? 1 : 0)
        guard dx != 0 || dy != 0 else { return [] }
        return [message("scroll", #""dx":\#(dx),"dy":\#(dy),"x":\#(at.x),"y":\#(at.y)"#)]
    }

    private mutating func key(_ keysym: UInt32, _ down: Bool) -> String {
        message("key", #""keysym":\#(keysym),"down":\#(down)"#)
    }

    private mutating func message(_ type: String, _ fields: String) -> String {
        seq += 1
        return #"{"type":"\#(type)","seq":\#(seq),\#(fields)}"#
    }
}
