import CoreVideo
import Foundation
import VideoToolbox

/// The connection behind a `BotDesktopSession`: RFB or the H.264 stream.
protocol ScreenClient: Actor {
    func sendInput(_ action: ScreenAction) async throws
    /// User-initiated close: nothing is reported after it.
    func disconnect()
}

/// One decoded picture. The decoder never writes to a buffer it handed out.
struct ScreenPicture: @unchecked Sendable {
    let buffer: CVPixelBuffer

    func still() -> CGImage? {
        var image: CGImage?
        VTCreateCGImageFromCVPixelBuffer(buffer, options: nil, imageOut: &image)
        return image
    }
}

/// Annex-B access units to pictures, in order, one at a time.
final class ScreenStreamDecoder {
    enum Failure: Error { case waitingForKeyframe, decode(OSStatus) }

    private final class Output: @unchecked Sendable {
        var status: OSStatus = noErr
        var image: CVPixelBuffer?
    }

    private var session: VTDecompressionSession?
    private var format: CMVideoFormatDescription?
    private var sps: Data?
    private var pps: Data?

    deinit { close() }

    func decode(_ data: Data) throws -> ScreenPicture {
        let unit = AnnexBAccessUnit.parse(data)
        if let sps = unit.sps, let pps = unit.pps, session == nil || sps != self.sps || pps != self.pps {
            try open(sps: sps, pps: pps)
        }
        guard let session, let format,
              let sample = AnnexBDisplayView.makeSample(avcc: unit.avcc, format: format) else {
            throw Failure.waitingForKeyframe
        }
        // Without the asynchronous flag the handler runs before this returns.
        let output = Output()
        let status = VTDecompressionSessionDecodeFrame(session, sampleBuffer: sample, flags: [], infoFlagsOut: nil) { status, _, image, _, _ in
            output.status = status
            output.image = image
        }
        guard status == noErr, output.status == noErr, let image = output.image else {
            // A session iOS took away stays broken: the next keyframe opens a new one.
            close()
            throw Failure.decode(status == noErr ? output.status : status)
        }
        return ScreenPicture(buffer: image)
    }

    private func open(sps: Data, pps: Data) throws {
        close()
        guard let made = AnnexBDisplayView.makeFormat(sps: sps, pps: pps) else { throw Failure.waitingForKeyframe }
        let picture: [CFString: Any] = [
            kCVPixelBufferPixelFormatTypeKey: kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
            kCVPixelBufferIOSurfacePropertiesKey: [CFString: Any](),
        ]
        var opened: VTDecompressionSession?
        let status = VTDecompressionSessionCreate(
            allocator: kCFAllocatorDefault, formatDescription: made, decoderSpecification: nil,
            imageBufferAttributes: picture as CFDictionary, outputCallback: nil, decompressionSessionOut: &opened
        )
        guard status == noErr, let opened else { throw Failure.decode(status) }
        VTSessionSetProperty(opened, key: kVTDecompressionPropertyKey_RealTime, value: kCFBooleanTrue)
        session = opened
        format = made
        self.sps = sps
        self.pps = pps
    }

    private func close() {
        if let session { VTDecompressionSessionInvalidate(session) }
        session = nil
        format = nil
    }
}

/// `/ws/computers/:id/stream`: receives and decodes off the main actor, the same
/// shape as `RFBClient`. The caller (BotDesktopSession) owns retry and fallback.
actor ScreenStreamClient: ScreenClient {
    struct Handlers: Sendable {
        /// A socket is open, so the first picture is due.
        var opened: @Sendable () -> Void
        /// What the winning socket goes over. Nil: straight to the API, no relay (DEBUG).
        var connected: @Sendable (ScreenPath?) -> Void
        /// Size in encoded pixels, and whether this socket may only watch.
        var screen: @Sendable (CGSize, Bool) -> Void
        var picture: @Sendable (ScreenPicture) -> Void
        /// Any end not requested via `disconnect()`.
        var ended: @Sendable (Error) -> Void
    }

    /// The relay carries video as base64 and queues without a limit.
    private static let relayKbps = 6000

    private let handlers: Handlers
    private let decoder = ScreenStreamDecoder()
    private var socket: URLSessionWebSocketTask?
    private var gate = ScreenStreamGate()
    private var input = ScreenStreamInput()
    private var readOnly = true
    private var lastFrame: ContinuousClock.Instant?
    private var stalled = false
    private var closed = false

    private enum RaceEvent: Sendable {
        case relayDue, directLate
        case heard(ScreenPath, ScreenStreamMessage)
        case failed(ScreenPath, any Error)
    }
    /// Sockets still without a winner. Nothing is sent on them.
    private var racing: [ScreenPath: URLSessionWebSocketTask] = [:]
    private var raceEvents: AsyncStream<RaceEvent>.Continuation?

    init(handlers: Handlers) {
        self.handlers = handlers
    }

    /// Returns once a socket has said `hello`; `run()` reads on from there.
    /// `direct` is dialed first. Without `relay` it is the only one.
    func connect(wsPath: String, route: ComputerScreenRoute, direct: ScreenDirectAddress?, relay: Bool = true) async throws {
        guard !closed else { throw CancellationError() }

        let (events, sink) = AsyncStream<RaceEvent>.makeStream()
        raceEvents = sink
        var tasks: [Task<Void, Never>] = []
        defer {
            // The winner has left `racing` by now. Closing the loser is all: it never held anything.
            raceEvents = nil
            sink.finish()
            for task in tasks { task.cancel() }
            for loser in racing.values { loser.cancel(with: .goingAway, reason: nil) }
            racing = [:]
        }

        var race = ScreenStreamRace(direct: direct != nil, relay: relay)
        if let direct {
            tasks.append(dial(.direct, sink) { try await self.openDirect(direct, wsPath: wsPath, route: route, sink) })
            if relay { tasks.append(after(ScreenStreamRace.relayDelay, .relayDue, sink)) }
            tasks.append(after(ScreenStreamRace.directLimit, .directLate, sink))
        }
        func dialRelay() {
            tasks.append(dial(.relay, sink) { try await self.openRelay(wsPath: wsPath, route: route, sink) })
        }
        if direct == nil { dialRelay() }

        for await event in events {
            guard !closed else { break }
            let step = switch event {
            case .relayDue: race.relayDue()
            case .directLate: race.directLate()
            case .heard(let path, let message): race.heard(message, on: path)
            case .failed(let path, let error): race.failed(path, error)
            }
            switch step {
            case .wait: break
            case .dialRelay: dialRelay()
            case .end(let error): throw error
            case .won(let path, let size, let readOnly):
                socket = racing.removeValue(forKey: path)
                self.readOnly = readOnly
                let relayed = path == .relay && route.runtimeId != nil
                if relayed { post(#"{"type":"quality","maxKbps":\#(Self.relayKbps)}"#) }
                if path == .direct { handlers.opened() }
                handlers.connected(path == .direct ? .direct : relayed ? .relay : nil)
                handlers.screen(size, readOnly)
                return
            }
        }
        throw CancellationError()
    }

    private func dial(_ path: ScreenPath, _ sink: AsyncStream<RaceEvent>.Continuation,
                      _ open: @escaping @Sendable () async throws -> Void) -> Task<Void, Never> {
        Task {
            do { try await open() } catch { sink.yield(.failed(path, error)) }
        }
    }

    private func after(_ delay: Duration, _ event: RaceEvent, _ sink: AsyncStream<RaceEvent>.Continuation) -> Task<Void, Never> {
        Task {
            try? await Task.sleep(for: delay)
            if !Task.isCancelled { sink.yield(event) }
        }
    }

    private func openRelay(wsPath: String, route: ComputerScreenRoute, _ sink: AsyncStream<RaceEvent>.Continuation) async throws {
        let task = try await RFBClient.openSocket(wsPath: wsPath, route: route,
                                                  maximumMessageSize: ScreenStreamFrame.maxLength)
        if !Task.isCancelled { handlers.opened() }
        try await awaitHello(.relay, task, sink)
    }

    /// The same path and token, to the Mac itself, through the loopback proxy of
    /// the phone's mesh node. The token is the whole credential.
    private func openDirect(_ address: ScreenDirectAddress, wsPath: String, route: ComputerScreenRoute,
                            _ sink: AsyncStream<RaceEvent>.Continuation) async throws {
        try await route.check()
        let port = try await MeshClient.shared.proxyPort(for: address)
        // Only dialing needs the proxy: once there is a hello the socket is through it.
        defer { Task { @MainActor in MeshClient.shared.releaseProxy(for: address) } }
        guard let url = URL(string: "ws://127.0.0.1:\(port)\(wsPath)") else { throw RFBError.invalidURL("screen") }
        let task = URLSession.shared.webSocketTask(with: url)
        task.maximumMessageSize = ScreenStreamFrame.maxLength
        task.resume()
        try await awaitHello(.direct, task, sink)
    }

    /// Reads up to `hello` or `bye` and no further, so what follows a hello is
    /// still in the socket for `run()`.
    private func awaitHello(_ path: ScreenPath, _ task: URLSessionWebSocketTask,
                            _ sink: AsyncStream<RaceEvent>.Continuation) async throws {
        guard !Task.isCancelled else {
            task.cancel(with: .goingAway, reason: nil)
            throw CancellationError()
        }
        racing[path] = task
        while true {
            guard case .string(let text) = try await task.receive(),
                  let message = ScreenStreamMessage.read(text) else { continue }
            switch message {
            case .hello, .unsupported, .bye:
                sink.yield(.heard(path, message))
                return
            case .screen, .ack: continue
            }
        }
    }

    func run() async {
        // A still screen repeats its picture about once a second.
        let watchdog = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(1))
                guard !Task.isCancelled, let self else { return }
                await self.checkStall()
            }
        }
        defer { watchdog.cancel() }
        do {
            while true {
                guard let socket else { throw ScreenStreamEnd.closed }
                switch try await socket.receive() {
                case .data(let data): receive(data)
                case .string(let text): try receive(text)
                @unknown default: continue
                }
            }
        } catch {
            socket?.cancel(with: .normalClosure, reason: nil)
            socket = nil
            if !closed { handlers.ended(stalled ? ScreenStreamEnd.stalled : error) }
        }
    }

    func sendInput(_ action: ScreenAction) async throws {
        try Task.checkCancellation()
        guard !readOnly else { return }
        for text in input.messages(for: action) {
            guard let socket else { throw ScreenStreamEnd.closed }
            try await socket.send(.string(text))
        }
    }

    func disconnect() {
        closed = true
        raceEvents?.finish()
        // The server lets go too when the socket closes; this is sooner.
        if !readOnly { for text in input.releaseAll() { post(text) } }
        socket?.cancel(with: .normalClosure, reason: nil)
        socket = nil
    }

    private func receive(_ text: String) throws {
        switch ScreenStreamMessage.read(text) {
        case .hello(let size, let readOnly):
            self.readOnly = readOnly
            handlers.screen(size, readOnly)
        case .screen(let size):
            handlers.screen(size, readOnly)
        case .unsupported: throw ScreenStreamEnd.unavailable
        case .bye(let end): throw end
        case .ack, nil: break
        }
    }

    private func receive(_ data: Data) {
        guard let frame = ScreenStreamFrame.read(data) else { return }
        let now = ContinuousClock.now
        lastFrame = now
        // Before decoding: this is how the sender knows how far behind we are.
        post(#"{"type":"got","frame":\#(frame.number)}"#)
        var step = gate.receive(frame.number, keyframe: frame.keyframe, at: now)
        if step == .show {
            do { handlers.picture(try decoder.decode(frame.unit)) } catch { step = gate.broken(at: now) }
        }
        if step == .ask { post(#"{"type":"keyframe"}"#) }
    }

    private func checkStall() {
        guard let lastFrame, lastFrame.duration(to: .now) > .seconds(10) else { return }
        stalled = true
        socket?.cancel(with: .goingAway, reason: nil)
    }

    /// Sent in order without waiting, so a slow uplink never holds up the picture.
    private func post(_ text: String) {
        socket?.send(.string(text)) { _ in }
    }
}
