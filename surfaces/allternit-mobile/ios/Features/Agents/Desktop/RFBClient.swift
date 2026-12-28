import CoreGraphics
import Foundation

// -----------------------------------------------------------------------------
// Native RFB (VNC) client + UI-facing session for the bot desktop viewer.
//
// Server side: `GET /ws/bots/:bot_id/desktop/vnc?sandbox_id=…&user_id=…` on
// the allternit-api origin blindly proxies raw RFB 3.8 bytes over BINARY
// WebSocket frames to a sandbox `x11vnc -nopw`
// (cmd/allternit-api/src/bot_desktop_stream.rs). The web reference client is
// noVNC in surfaces/ai.allternit.com/src/views/bots/BotDesktopView.tsx.
//
// VIEW-ONLY ENFORCEMENT: the server forwards client input to the sandbox
// regardless of control_state (bot_desktop_stream.rs's ws→tcp task has no
// gating), so PointerEvent/KeyEvent are only sent while the store reports
// `human_controls` — enforced in `BotDesktopSession` (the view-model layer),
// which owns the latest BotDesktopStatus.ControlState.
// -----------------------------------------------------------------------------

/// A registry ID is local to a runtime. Keep its route with the record even
/// when the viewer is pushed later, or another Mac is the account default.
struct ComputerScreenRoute: Hashable, Sendable {
    let account: NativeAccountSessionIdentity
    private(set) var runtimeId: String?
    let selected: String?
    let paired: String?
    let cloud: Bool

    static func resolve(explicit: String?, selected: String?, paired: String?, cloud: Bool) throws -> String? {
        guard let id = explicit ?? (cloud ? selected ?? paired : nil) else {
            if cloud { throw RuntimeRelayError.noComputer }
            return nil
        }
        guard !id.isEmpty, id != ".", id != "..",
              id.utf8.allSatisfy({ (48...57).contains($0) || (65...90).contains($0) ||
                  (97...122).contains($0) || [45, 46, 95, 126].contains($0) }) else {
            throw RuntimeRelayError.noComputer
        }
        return id
    }

    @MainActor init(explicit: String? = nil, useCodeSelection: Bool = true) throws {
        let env = EnvironmentStore.shared
        account = .current
        selected = RuntimeRelayStore.shared.selectedRuntimeId
        paired = env.pairedRuntimeId
        cloud = env.environment == .cloud
        runtimeId = try Self.resolve(explicit: explicit, selected: useCodeSelection ? selected : nil,
                                     paired: paired, cloud: cloud)
    }

    @MainActor func check() throws {
        try Task.checkCancellation()
        let env = EnvironmentStore.shared
        guard account == .current, selected == RuntimeRelayStore.shared.selectedRuntimeId,
              paired == env.pairedRuntimeId, cloud == (env.environment == .cloud) else {
            throw RuntimeRelayError.socketUnavailable("Account or computer changed. Reopen Computers.")
        }
    }

    @MainActor func client() async throws -> BotModeClient {
        BotModeClient(client: try await api())
    }

    @MainActor private func api() async throws -> APIClient {
        try check()
        let id = runtimeId
        let api = APIClient(tokenProvider: { try await AuthManager.shared.apiToken() }, routeProvider: {
            guard let id else { return .direct }
            return .relay(proxyURL: AppConfig.runtimeProxyURL(runtimeId: id))
        }, authIdentity: account)
        let pinned = await api.pinned()
        try check()
        return pinned
    }

    /// The computer that has an answer to `question`, and the answer. Nil: every one that replied had none.
    ///
    /// With no runtime id a call goes to the API origin. In a release build that is the cloud, which passes
    /// plain requests on to one of the user's computers but has no screen sockets, so the computer is looked
    /// for here and the route stays on it. A token and a control lease are only good where they were made.
    @MainActor func ask<T: Sendable>(_ question: (APIClient) async throws -> T?) async throws -> (route: Self, answer: T)? {
        var routes = [self]
        if runtimeId == nil, AppConfig.apiBaseURL.host == AppConfig.cloudAPIBaseURL.host {
            let relay = RuntimeRelayStore.shared
            let active = await relay.resolveActiveRuntimeId()
            routes = Self.candidates(active: active, online: relay.devices.filter(\.isOnline).map(\.id)).map {
                var route = self
                route.runtimeId = $0
                return route
            }
            guard !routes.isEmpty else { throw RuntimeRelayError.noComputer }
        }
        var refused: Error?
        var silent: Error?
        for route in routes {
            do {
                if let answer = try await question(route.api()) {
                    try route.check()
                    return (route, answer)
                }
            } catch let error as APIError {
                // 403 and 404: that computer doesn't have it. Anything else is no answer.
                if case .httpError(let status, _) = error, status == 403 || status == 404 { refused = refused ?? error }
                else { silent = silent ?? error }
            } catch is CancellationError {
                throw CancellationError()
            } catch {
                silent = silent ?? error
            }
            try check()
        }
        if let error = silent ?? refused { throw error }
        return nil
    }

    /// The computer relayed calls go to first, then the others that are online.
    static func candidates(active: String?, online: [String]) -> [String] {
        var seen = Set<String>()
        return ([active].compactMap { $0 } + online).filter { !$0.isEmpty && seen.insert($0).inserted }
    }

    @MainActor static func list(on runtimeId: String? = nil) async throws -> [ComputerRecord] {
        let route = try ComputerScreenRoute(explicit: runtimeId)
        let client = try await route.client()
        let records = try await client.listComputers()
        try route.check()
        return records.map { record in
            var bound = record
            bound.screenRoute = route
            return bound
        }
    }

    // Don't pick another computer on behalf of someone whose target is offline.
    static func shortcut(online: [String], selected: String?) -> String? {
        guard online.count == 1, let id = online.first, !id.isEmpty,
              selected == nil || selected == id else { return nil }
        return id
    }

    static func host(in records: [ComputerRecord]) -> ComputerRecord? {
        let hosts = records.filter { $0.kind == "local" && $0.provider == "host" }
        return hosts.count == 1 ? hosts.first : nil
    }
}

/// Freeze the computer and account, never a signed URL. Both presentations
/// use the same session and each reconnect obtains a new grant.
struct ComputerScreenTarget: Sendable {
    let id: String
    let readOnly: Bool
    let route: ComputerScreenRoute
    var account: NativeAccountSessionIdentity { route.account }
    var runtimeId: String? { route.runtimeId }

    @MainActor init(id: String, readOnly: Bool, route: ComputerScreenRoute? = nil) throws {
        self.id = id
        self.readOnly = readOnly
        // Older bot and setup flows list via APIClient.shared, which uses the
        // environment pairing. Never move those records to Code's runtime.
        self.route = try route ?? ComputerScreenRoute(useCodeSelection: false)
        try self.route.check()
    }

    @MainActor func checkSelection() throws {
        try route.check()
    }

    static func path(status: ComputerViewStatus, id: String, token: String) throws -> String {
        let expected = "/ws/computers/\(BotModeClient.escape(id))/vnc"
        guard status.id == id, status.ws.vnc == expected, !id.contains("/"), !id.isEmpty else {
            throw APIError.invalidResponse
        }
        return expected + "?token=" + BotModeClient.query(token)
    }

    @MainActor func boundClient() async throws -> BotModeClient {
        try await route.client()
    }

    /// The same screen, on the computer that has it. Its lease, token and socket then all go there.
    @MainActor func located() async throws -> ComputerScreenTarget {
        guard runtimeId == nil else { return self }
        let id = self.id
        guard let found = try await route.ask({ try await BotModeClient(client: $0).viewStatus(computerId: id) }) else {
            throw RuntimeRelayError.noComputer
        }
        return try ComputerScreenTarget(id: id, readOnly: readOnly, route: found.route)
    }

    /// The H.264 path, or nil when this computer doesn't offer it.
    static func streamPath(status: ComputerViewStatus, id: String, token: String) throws -> String? {
        guard let stream = status.ws.stream else { return nil }
        let expected = "/ws/computers/\(BotModeClient.escape(id))/stream"
        guard status.id == id, stream == expected, !id.contains("/"), !id.isEmpty else {
            throw APIError.invalidResponse
        }
        return expected + "?token=" + BotModeClient.query(token)
    }

    /// `direct` comes only with a video path: RFB always takes the relay.
    @MainActor func freshPath(allowVideo: Bool, watchOnly: Bool, progress: (String) -> Void) async throws
        -> (path: String, video: Bool, direct: ScreenDirectAddress?, streamOff: String?) {
        let client = try await boundClient()
        progress("Checking the computer…")
        let status = try await client.viewStatus(computerId: id)
        try checkSelection()
        progress("Requesting screen access…")
        let token = try await client.vncToken(computerId: id, readOnly: readOnly || watchOnly)
        try checkSelection()
        if allowVideo, let path = try Self.streamPath(status: status, id: id, token: token) {
            return (path, true, status.ws.direct?.address, nil)
        }
        return (try Self.path(status: status, id: id, token: token), false, nil, status.ws.streamOff)
    }
}

/// A bot's desktop. Its status carries the socket path with a token that lasts five minutes,
/// so every connection reads the status again, on the computer that has the desktop.
struct BotDesktopTarget: Sendable {
    let botId: String
    let sandboxId: String
    private(set) var route: ComputerScreenRoute

    /// The desktop was listed through `APIClient.shared`, which follows the environment pairing, not Code's pick.
    @MainActor init(botId: String, sandboxId: String) throws {
        self.botId = botId
        self.sandboxId = sandboxId
        route = try ComputerScreenRoute(useCodeSelection: false)
    }

    static func path(_ wsURL: String?, botId: String) -> String? {
        guard let wsURL, !botId.isEmpty, !botId.contains("/"),
              wsURL.hasPrefix("/ws/bots/\(BotModeClient.escape(botId))/desktop/vnc?") else { return nil }
        return wsURL
    }

    @MainActor mutating func freshPath() async throws -> String {
        let (bot, sandbox) = (botId, sandboxId)
        guard let found = try await route.ask({
            Self.path(try await BotDesktopClient(client: $0).status(botId: bot, sandboxId: sandbox).wsURL, botId: bot)
        }) else {
            throw RuntimeRelayError.socketUnavailable("This desktop isn't showing its screen. Check that it is running, then retry.")
        }
        route = found.route
        return found.answer
    }
}

/// A click travels in one ordered binary message, even if the user taps rapidly.
enum ScreenInput {
    static func click(x: UInt16, y: UInt16, mask: UInt8) -> Data {
        var data = RFBClientMessage.pointerEvent(buttonMask: mask, x: x, y: y)
        data.append(RFBClientMessage.pointerEvent(buttonMask: 0, x: x, y: y))
        return data
    }
}

/// The protocol client: an actor owning the WebSocket, the incremental
/// parser and the framebuffer. The receive loop suspends the actor at
/// `socket.receive()`, so `sendPointer`/`sendKey` interleave with parsing
/// without extra locking (repo concurrency idiom: one async receive loop,
/// cf. PtySession).
actor RFBClient: ScreenClient {
    /// One published frame per processed FramebufferUpdate batch, plus the
    /// ServerInit geometry/name. Invoked on the client's actor context —
    /// handlers hop to the main actor themselves.
    struct Handlers: Sendable {
        var frame: @Sendable (CGImage, Bool) -> Void
        var serverInit: @Sendable (String, Int, Int) -> Void
        /// Any stream termination not requested via `disconnect()` — clean
        /// close, transport error, or protocol failure (`Error` nil on a
        /// clean peer close).
        var disconnected: @Sendable (Error?) -> Void
        var progress: @Sendable (String) -> Void = { _ in }
    }

    private let handlers: Handlers
    private let parser = RFBStreamParser()
    private var socket: URLSessionWebSocketTask?
    private var framebuffer: RFBFramebuffer?
    private var isIntentionallyClosed = false

    init(handlers: Handlers) {
        self.handlers = handlers
    }

    /// Absolutizes the PATH-ONLY `ws_url` from the desktop status response
    /// (`/ws/bots/...?sandbox_id=…&user_id=…`, bot_desktop_routes.rs:100-107)
    /// against the `AppConfig.apiBaseURL` origin, http→ws / https→wss —
    /// the same mapping the web's `wsUrlFromPath()` does against
    /// window.location (BotDesktopView.tsx:40-45). The query (including
    /// `user_id`, which the server checks against the Bearer identity,
    /// bot_desktop_stream.rs:42-44) is carried over verbatim.
    static func webSocketURL(wsPath: String) -> URL? {
        guard let base = URLComponents(url: AppConfig.apiBaseURL, resolvingAgainstBaseURL: false),
              let path = URLComponents(string: wsPath) else {
            return nil
        }
        var components = URLComponents()
        components.scheme = base.scheme == "https" ? "wss" : "ws"
        components.host = base.host
        components.port = base.port
        components.path = path.path
        // Keep the query percent-encoded verbatim so tokens with "+" or "/" survive.
        components.percentEncodedQuery = path.percentEncodedQuery
        return components.url
    }

    /// Connects and completes the RFB handshake: version (3.8), security
    /// (None for the sandbox's x11vnc `-nopw`; VNC password or Apple sign-in
    /// for a computer's own screen sharing, see `authenticate`), ClientInit(shared), ServerInit, then
    /// SetPixelFormat / SetEncodings / the initial full-screen
    /// FramebufferUpdateRequest. Throws a typed `RFBError` on any protocol
    /// violation; the caller (BotDesktopSession) owns retry.
    func connect(wsPath: String, credentials: RFBCredentials? = nil, route: ComputerScreenRoute) async throws {
        socket = try await Self.openSocket(wsPath: wsPath, route: route)
        try await performHandshake(credentials: credentials)
    }

    /// A resumed socket to `wsPath` on the computer's own route: the relay when it
    /// has a runtime, else the API directly. The H.264 stream opens the same way.
    static func openSocket(wsPath: String, route: ComputerScreenRoute,
                           maximumMessageSize: Int? = nil) async throws -> URLSessionWebSocketTask {
        if let runtimeId = route.runtimeId {
            try await route.check()
            let task = try await RuntimeRelayClient.shared.webSocket(path: wsPath, runtimeId: runtimeId,
                                                                     maximumMessageSize: maximumMessageSize)
            do { try await route.check() } catch {
                task.cancel(with: .goingAway, reason: nil)
                throw error
            }
            // The relay already consumed its readiness frame and resumed the task.
            return task
        }
        guard let url = webSocketURL(wsPath: wsPath) else {
            throw RFBError.invalidURL("screen")
        }
        var request = URLRequest(url: url)
        // The upgrade goes through the same auth middleware as REST — the
        // Bearer header is exactly why this is a native client and not a
        // WKWebView.
        if let token = try await AuthManager.shared.apiToken(), !token.isEmpty {
            request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        }
        #if DEBUG
        // `-skip-auth` dev headers, mirroring APIClient:118-125 / PtyClient.
        if launchArgumentEnabled("skip-auth") {
            request.setValue("dev-ios-tester", forHTTPHeaderField: "x-allternit-user-id")
            request.setValue("dev", forHTTPHeaderField: "x-allternit-desktop-access-token")
            if request.value(forHTTPHeaderField: "Authorization") == nil {
                request.setValue("Bearer dev-api-token", forHTTPHeaderField: "Authorization")
            }
        }
        #endif
        try await route.check()
        try Task.checkCancellation()
        let task = URLSession.shared.webSocketTask(with: request)
        if let maximumMessageSize { task.maximumMessageSize = maximumMessageSize }
        task.resume()
        return task
    }

    /// The message loop: FramebufferUpdate → apply each rectangle → publish
    /// one CGImage per batch → request the next incremental update. Bell and
    /// ServerCutText carry nothing the viewer needs; SetColourMapEntries can
    /// never apply (true color is negotiated). Runs until the stream ends;
    /// any non-intentional termination is reported via `handlers.disconnected`.
    func run(checkFirstPicture: Bool) async {
        var visible = !checkFirstPicture
        do {
            while true {
                let message = try await nextMessage()
                switch message {
                case .framebufferUpdate(let rects):
                    guard let framebuffer else {
                        throw RFBError.unexpectedMessage("FramebufferUpdate before ServerInit")
                    }
                    for rect in rects {
                        try framebuffer.apply(rect)
                    }
                    if rects.contains(where: { $0.width > 0 && $0.height > 0 }),
                       let image = framebuffer.makeImage() {
                        if !visible { visible = rects.contains { framebuffer.hasVisiblePixels(in: $0) } }
                        handlers.frame(image, visible)
                    }
                    let request = RFBClientMessage.framebufferUpdateRequest(
                        incremental: true,
                        width: UInt16(framebuffer.width),
                        height: UInt16(framebuffer.height)
                    )
                    try await send(request)
                case .setColourMapEntries, .bell, .serverCutText:
                    continue
                case .protocolVersion, .securityTypes, .securityFailure, .serverInit:
                    throw RFBError.unexpectedMessage("handshake message after ServerInit")
                }
            }
        } catch {
            socket?.cancel(with: .normalClosure, reason: nil)
            socket = nil
            if !isIntentionallyClosed {
                handlers.disconnected(error)
            }
        }
    }

    func sendInput(_ action: ScreenAction) async throws {
        try Task.checkCancellation()
        try await send(action.rfb)
    }

    /// User-initiated close: no reconnect, no `disconnected` callback.
    func disconnect() {
        isIntentionallyClosed = true
        socket?.cancel(with: .normalClosure, reason: nil)
        socket = nil
    }

    // MARK: - Handshake

    private func performHandshake(credentials: RFBCredentials?) async throws {
        handlers.progress("Waiting for Screen Sharing…")
        let versionMessage = try await nextMessage()
        guard case .protocolVersion(let line) = versionMessage else {
            throw RFBError.unexpectedMessage("expected ProtocolVersion, got \(versionMessage)")
        }
        try validateProtocolVersion(line)
        try await send(RFBClientMessage.protocolVersion())

        handlers.progress("Checking screen sign-in…")
        let securityMessage = try await nextMessage()
        switch securityMessage {
        case .securityFailure(let reason):
            throw RFBError.securityHandshakeFailed(reason)
        case .securityTypes(let types):
            guard let type = RFBAuth.supportedTypes.first(where: types.contains) else {
                throw RFBError.noSupportedSecurityType(types)
            }
            try await authenticate(type: type, credentials: credentials)
        default:
            throw RFBError.unexpectedMessage("expected Security, got \(securityMessage)")
        }
        try await send(RFBClientMessage.clientInit())

        handlers.progress("Reading display size…")
        let initMessage = try await nextMessage()
        guard case .serverInit(let info) = initMessage else {
            throw RFBError.unexpectedMessage("expected ServerInit, got \(initMessage)")
        }
        framebuffer = try RFBFramebuffer(width: info.width, height: info.height)
        handlers.serverInit(info.name, info.width, info.height)
        try await send(RFBClientMessage.setPixelFormat())
        try await send(RFBClientMessage.setEncodings())
        try await send(RFBClientMessage.framebufferUpdateRequest(
            incremental: false,
            width: UInt16(info.width),
            height: UInt16(info.height)
        ))
    }

    /// Answers the chosen security type, then reads SecurityResult (sent for
    /// every type in 3.8, None included). Without credentials for a type that
    /// needs them this throws `credentialsRequired` before selecting it, so
    /// the server never counts a failed attempt.
    private func authenticate(type: UInt8, credentials: RFBCredentials?) async throws {
        switch type {
        case 30:
            guard let credentials, !credentials.username.isEmpty else {
                throw RFBError.credentialsRequired(needsUsername: true)
            }
            try await send(RFBClientMessage.securitySelection(30))
            let header = try await nextBytes(4)
            let generator = Array(header[0..<2])
            let keyLength = Int(header[2]) << 8 | Int(header[3])
            let prime = try await nextBytes(keyLength)
            let serverKey = try await nextBytes(keyLength)
            guard let response = RFBAuth.ardResponse(
                generator: generator, prime: prime, serverPublicKey: serverKey, credentials: credentials
            ) else {
                throw RFBError.securityHandshakeFailed("the computer sent an unusable key")
            }
            try await send(Data(response))
        case 2:
            guard let credentials, !credentials.password.isEmpty else {
                throw RFBError.credentialsRequired(needsUsername: false)
            }
            try await send(RFBClientMessage.securitySelection(2))
            let challenge = try await nextBytes(16)
            guard let response = RFBAuth.vncResponse(challenge: challenge, password: credentials.password) else {
                throw RFBError.securityHandshakeFailed("couldn't answer the password challenge")
            }
            try await send(Data(response))
        default:
            try await send(RFBClientMessage.securitySelectionNone())
        }

        let result = try await nextBytes(4)
        guard result != [0, 0, 0, 0] else { return }
        // Failure carries a reason string in 3.8 (some servers close instead).
        var reason = type == 1 ? "The computer refused the connection." : "Wrong user name or password."
        if let lengthBytes = try? await nextBytes(4) {
            let length = lengthBytes.reduce(0) { $0 << 8 | Int($1) }
            if length > 0, length < 4096, let text = try? await nextBytes(length),
               let message = String(bytes: text, encoding: .utf8), !message.isEmpty {
                reason = message
            }
        }
        if type == 1 { throw RFBError.securityHandshakeFailed(reason) }
        throw RFBError.authenticationFailed(reason)
    }

    /// "RFB 003.008\n" — the sandbox's x11vnc always greets with 3.8; we
    /// answer 3.8 and refuse anything older rather than silently degrading.
    private func validateProtocolVersion(_ line: String) throws {
        let digits = line.dropFirst(4).dropLast(1) // "003.008"
        let parts = digits.split(separator: ".")
        guard parts.count == 2,
              let major = Int(parts[0]), let minor = Int(parts[1]) else {
            throw RFBError.invalidProtocolVersion(line)
        }
        guard major == 3, minor >= 8 else {
            throw RFBError.unsupportedProtocolVersion(line)
        }
    }

    // MARK: - Transport

    /// The next complete server message, receiving WebSocket frames until
    /// the parser has enough bytes (frame boundaries are arbitrary — the
    /// proxy forwards 16 KB TCP reads, bot_desktop_stream.rs:173).
    private func nextMessage() async throws -> RFBServerMessage {
        guard let socket else { throw RFBError.notConnected }
        while true {
            if let message = try parser.nextMessage() {
                return message
            }
            let wsMessage = try await socket.receive()
            switch wsMessage {
            case .data(let data):
                parser.append(data)
            case .string(let text):
                // The proxy only ever sends binary frames; a text frame is
                // still RFB bytes on the wire, so parse it rather than drop.
                parser.append(Data(text.utf8))
            @unknown default:
                continue
            }
        }
    }

    /// Exactly `count` raw handshake bytes (see `RFBStreamParser.takeBytes`).
    private func nextBytes(_ count: Int) async throws -> [UInt8] {
        guard let socket else { throw RFBError.notConnected }
        while true {
            if let bytes = parser.takeBytes(count) { return bytes }
            switch try await socket.receive() {
            case .data(let data): parser.append(data)
            case .string(let text): parser.append(Data(text.utf8))
            @unknown default: continue
            }
        }
    }

    /// One RFB client message per binary WebSocket frame — the proxy writes
    /// each frame to the TCP socket verbatim, preserving boundaries.
    private func send(_ data: Data) async throws {
        guard let socket else { throw RFBError.notConnected }
        try await socket.send(.data(data))
    }
}

// MARK: - UI-facing session

/// Main-actor owner of one `RFBClient` or, for a computer that offers it, one
/// `ScreenStreamClient` (H.264), in the PtySession idiom: published
/// state for the SwiftUI view, reconnect with capped exponential backoff,
/// and the VIEW-ONLY input gate (see the file header — the server forwards
/// input regardless of control_state, so nothing goes out unless the store
/// says `human_controls`).
@MainActor
final class BotDesktopSession: ObservableObject {
    enum State: Equatable {
        case connecting
        case live
        /// Mid-backoff; the attempt number drives the overlay copy.
        case reconnecting(attempt: Int)
        /// Backoff exhausted (or a handshake-level failure) — the view
        /// shows the error plus a manual Retry.
        case failed(String)
        /// The computer's screen sharing wants a sign-in: the view shows the
        /// form (`message` is set after a wrong attempt) and calls
        /// `submitCredentials`.
        case needsCredentials(needsUsername: Bool, message: String?)
    }

    @Published private(set) var state: State = .connecting
    @Published private(set) var connectionStep = "Connecting…"
    @Published private(set) var blankScreenHelp = false
    private var firstPicture: ContinuousClock.Instant?
    nonisolated static func sustainedPicture(_ duration: Duration) -> Bool { duration >= .seconds(10) }
    enum Transport { case rfb, video }
    /// What carries the picture; nil until the first connect knows.
    @Published private(set) var transport: Transport?
    /// Why this Mac offers no H.264, in the server's words: `turned_off` or
    /// `permission_needed`. Not shown anywhere yet.
    @Published private(set) var streamOff: String?
    /// What the live H.264 socket goes over; nil over RFB and while connecting.
    @Published private var path: ScreenPath?
    /// The one line that says so, while there is a live picture.
    var connectionLine: String? { state == .live && frame != nil ? path?.line : nil }
    /// The whole picture over RFB. Over H.264 a still taken every 1.5 s, for the glow, the
    /// mini map and the card; the live picture goes to the views from `attach`.
    /// Nil until the first picture either way.
    @Published private(set) var frame: CGImage? = nil
    /// ServerInit desktop name (x11vnc's X display name) for the toolbar.
    @Published private(set) var desktopName: String = ""
    @Published private(set) var framebufferSize: CGSize = .zero

    /// Latest control state, pushed in by the view from BotDesktopStore.
    /// THE input gate: pointer/keyboard events leave the device only while
    /// this is `.humanControls`.
    var controlState: BotDesktopStatus.ControlState

    var allowsInput: Bool { controlState == .humanControls }

    /// Backoff: 1s → 2s → 4s → … capped at 30s, at most this many attempts
    /// before the session gives up and shows the error.
    static let maxReconnectAttempts = 8

    /// Set for a bot's desktop, `screenTarget` for a computer; neither in the gallery.
    private var botTarget: BotDesktopTarget?
    private let screenTarget: ComputerScreenTarget?
    var retryLimit: Int {
        if transport == .video { return Self.videoRetries.count }
        return screenTarget == nil ? Self.maxReconnectAttempts : 2
    }
    /// Seconds before each new try of a broken H.264 stream (contract section 7).
    private static let videoRetries = [0.5, 1, 2, 4]
    private var client: (any ScreenClient)?
    /// Connecting or connected: `start()` has nothing to do.
    private var active = false
    /// H.264 was given up for this viewing session. Never tried again in it.
    private var rfbOnly = false
    /// The Mac ended the H.264 stream for good. Only the person starts it again (Retry).
    private(set) var endedByComputer = false
    /// The server took control away: later tokens only ask to watch.
    private var watchOnly = false
    /// What the person is holding, so the stream doesn't change under it.
    private var hold = ScreenInputHold()
    /// One H.264 connection. The one on screen has the `generation` it belongs to; one that
    /// is still to replace the relay has none and only remembers what it hears.
    @MainActor private final class Lane {
        var attempt: Int?
        var size = CGSize.zero
        var readOnly = true
        var decoded = false
        init(attempt: Int?) { self.attempt = attempt }
    }
    private struct Next {
        let lane: Lane
        let client: ScreenStreamClient
        let pictures: Task<Void, Never>
        var run: Task<Void, Never>?
    }
    /// The stream over direct that waits to replace the relay's.
    private var next: Next?
    private var moveTask: Task<Void, Never>?
    /// The one try of this viewing to move to direct is used up.
    private var triedDirect = false
    private let displays = NSHashTable<AnnexBDisplayView>.weakObjects()
    private var lastPicture: ScreenPicture?
    private var lastStill = ContinuousClock.now
    private var takingStill = false
    private var generation = 0
    private var handshakeTask: Task<Void, Never>?
    private var firstFrameTask: Task<Void, Never>?
    private var displayTask: Task<Void, Never>?
    private var inputTask: Task<Void, Never>?
    /// `move` is set on pointer moves only: the held buttons, so a newer move can replace a waiting one.
    private var pendingInput: [(action: ScreenAction, sentAt: ContinuousClock.Instant, move: UInt8?)] = []
    private var runTask: Task<Void, Never>?
    private var reconnectTask: Task<Void, Never>?
    private var reconnectAttempt = 0
    private var intentionalClose = false
    /// The last sign-in that worked (or is being tried), reused for
    /// reconnects; memory only.
    private var credentials: RFBCredentials?

    init(controlState: BotDesktopStatus.ControlState) {
        self.screenTarget = nil
        self.controlState = controlState
    }

    init(botId: String, sandboxId: String, controlState: BotDesktopStatus.ControlState) {
        self.screenTarget = nil
        self.controlState = controlState
        botTarget = try? BotDesktopTarget(botId: botId, sandboxId: sandboxId)
    }

    init(screenTarget: ComputerScreenTarget) {
        self.screenTarget = screenTarget
        self.controlState = screenTarget.readOnly ? .humanObserving : .humanControls
        self.watchOnly = screenTarget.readOnly
    }

    /// A change of control needs a new socket, but it is still the same
    /// visible computer. Never transfer credentials across routes or accounts.
    /// A fallback to RFB lasts across the change too.
    func inheritScreenSignIn(from previous: BotDesktopSession) {
        guard let screenTarget, let other = previous.screenTarget,
              screenTarget.id == other.id, screenTarget.account == other.account,
              screenTarget.runtimeId == other.runtimeId else { return }
        credentials = previous.credentials
        rfbOnly = previous.rfbOnly
        triedDirect = previous.triedDirect
    }

    #if DEBUG
    /// ComputersGallery: a still picture instead of a stream. Input goes nowhere.
    func showGallery(_ picture: CGImage?, driving: Bool, path: ScreenPath = .relay) {
        frame = picture
        framebufferSize = CGSize(width: picture?.width ?? 0, height: picture?.height ?? 0)
        controlState = driving ? .humanControls : .humanObserving
        self.path = path
        state = .live
    }
    #endif

    /// Connects (idempotent while a client exists). Called from the view's
    /// `.task`.
    func start() {
        guard !active else { return }
        intentionalClose = false
        reconnectAttempt = 0
        connect()
    }

    /// Tears down without reconnecting (sheet dismissed).
    func stop() {
        intentionalClose = true
        active = false
        dropNext()
        hold = ScreenInputHold()
        credentials = nil
        path = nil
        frame = nil
        lastPicture = nil
        takingStill = false
        generation += 1
        handshakeTask?.cancel()
        handshakeTask = nil
        reconnectTask?.cancel()
        reconnectTask = nil
        displayTask?.cancel()
        displayTask = nil
        firstFrameTask?.cancel()
        firstFrameTask = nil
        inputTask?.cancel()
        inputTask = nil
        pendingInput.removeAll()
        runTask?.cancel()
        runTask = nil
        let client = self.client
        self.client = nil
        if let client {
            Task { await client.disconnect() }
        }
    }

    /// Manual retry from the failed overlay: full reset + reconnect.
    func retry() {
        let currentCredentials = credentials
        stop()
        credentials = currentCredentials
        intentionalClose = false
        reconnectAttempt = 0
        state = .connecting
        connect()
    }

    /// Connects again with the sign-in from the credentials form.
    func submitCredentials(username: String, password: String) {
        credentials = RFBCredentials(username: username, password: password)
        retry()
    }

    // MARK: - Input (gated — see file header)

    private func enqueue(_ action: ScreenAction, move: UInt8? = nil) {
        guard allowsInput, state == .live, frame != nil, let client else { return }
        hold.note(action, at: .now)
        // A trackpad sends far more moves than a slow network takes. Only the newest
        // position matters, so it replaces a waiting move with the same buttons and never
        // passes a click or a key.
        if let move, let last = pendingInput.last, last.move == move {
            pendingInput[pendingInput.count - 1].action = action
            return
        }
        // Never replay a backlog of stale actions after a network stall.
        guard pendingInput.count < 128 else {
            stop()
            state = .failed("Input stopped responding. Check the computer before retrying.")
            return
        }
        pendingInput.append((action, .now, move))
        guard inputTask == nil else { return }
        inputTask = Task { [weak self] in
            guard let self else { return }
            defer {
                if self.client === client {
                    self.inputTask = nil
                    self.pendingInput.removeAll()
                }
            }
            while !Task.isCancelled, self.client === client, self.allowsInput,
                  self.state == .live, !self.pendingInput.isEmpty {
                let next = self.pendingInput.removeFirst()
                do {
                    guard self.screenTarget == nil || next.sentAt.duration(to: .now) < .milliseconds(500) else {
                        self.stop()
                        self.state = .failed("Input fell behind. Check the last action before retrying.")
                        return
                    }
                    try self.screenTarget?.checkSelection()
                    try await client.sendInput(next.action)
                } catch {
                    guard self.client === client, !Task.isCancelled else { return }
                    self.handleStreamFailure(error)
                    return
                }
            }
        }
    }

    /// The views tell when a finger is on the glass, whatever it does there.
    func touch(down: Bool) { hold.touch(down: down, at: .now) }

    func sendPointer(x: Int, y: Int, buttonMask: UInt8) {
        enqueue(.pointer(x: x, y: y, mask: buttonMask))
    }

    /// A step of a longer move; see `enqueue`. Presses and releases use `sendPointer`.
    func movePointer(x: Int, y: Int, buttonMask: UInt8) {
        enqueue(.pointer(x: x, y: y, mask: buttonMask), move: buttonMask)
    }

    func sendKey(keysym: UInt32, down: Bool) {
        enqueue(.key(keysym: keysym, down: down))
    }

    func tap(x: Int, y: Int, buttonMask: UInt8) {
        enqueue(.click(x: x, y: y, mask: buttonMask))
    }

    // MARK: - H.264 picture

    /// A view that shows the live H.264 picture. Held weakly; the full screen
    /// and the inline viewer can both be attached.
    func attach(_ view: AnnexBDisplayView) {
        guard !displays.contains(view) else { return }
        displays.add(view)
        if let lastPicture { view.show(lastPicture.buffer) }
    }

    private func show(_ picture: ScreenPicture, attempt: Int) {
        lastPicture = picture
        for view in displays.allObjects { view.show(picture.buffer) }
        guard !takingStill, frame == nil || lastStill.duration(to: .now) >= .milliseconds(1500) else { return }
        takingStill = true
        lastStill = .now
        Task { [weak self] in
            let still = await Task.detached(priority: .userInitiated) { picture.still() }.value
            guard let self, self.generation == attempt else { return }
            self.takingStill = false
            guard let still else { return }
            if self.framebufferSize == .zero { self.framebufferSize = CGSize(width: still.width, height: still.height) }
            self.frame = still
            guard self.firstPicture == nil else { return }
            self.firstPicture = .now
            self.firstFrameTask?.cancel()
            self.firstFrameTask = nil
            self.state = .live
        }
    }

    // MARK: - Connection lifecycle

    private func connect() {
        guard screenTarget != nil || botTarget != nil else {
            state = .failed(RuntimeRelayError.noComputer.localizedDescription)
            return
        }
        state = reconnectAttempt > 0 ? .reconnecting(attempt: reconnectAttempt) : .connecting
        generation += 1
        active = true
        endedByComputer = false
        let attempt = generation
        firstPicture = nil
        blankScreenHelp = false
        connectionStep = "Connecting…"
        let target = screenTarget
        let botTarget = self.botTarget
        let credentials = self.credentials
        let watchOnly = self.watchOnly
        // A retry stays on RFB once it is there: the picture never goes back and forth.
        let allowVideo = !rfbOnly && !(transport == .rfb && reconnectAttempt > 0)
        handshakeTask = Task { [weak self] in
            let deadline = Task { @MainActor [weak self] in
                try? await Task.sleep(for: .seconds(15))
                guard !Task.isCancelled, let self, self.generation == attempt else { return }
                self.stop()
                self.state = .failed("Timed out at: \(self.connectionStep) Check that the computer is awake and retry.")
            }
            defer { deadline.cancel() }
            do {
                let path: String
                let route: ComputerScreenRoute
                var video = false
                var direct: ScreenDirectAddress?
                if let target {
                    let offer = try await target.freshPath(allowVideo: allowVideo, watchOnly: watchOnly) { [weak self] step in
                        guard self?.generation == attempt else { return }
                        self?.connectionStep = step
                    }
                    guard self?.generation == attempt, !Task.isCancelled else { return }
                    (path, route, video, direct) = (offer.path, target.route, offer.video, offer.direct)
                    let mesh = MeshClient.shared
                    if direct != nil, !mesh.screensGoDirect {
                        // Nobody waits for the mesh: the relay starts, and hands over once it is up.
                        direct = nil
                        mesh.joinInBackground()
                        if mesh.screensMayGoDirect { self?.moveToDirect(attempt, target) }
                    }
                    self?.streamOff = offer.streamOff
                    self?.connectionStep = target.runtimeId == nil || direct != nil ? "Opening the screen…" : "Connecting through the relay…"
                } else if var bot = botTarget {
                    path = try await bot.freshPath()
                    guard let self, self.generation == attempt, !Task.isCancelled else { return }
                    route = bot.route
                    self.botTarget = bot
                } else {
                    return
                }
                if video {
                    // Once a socket is open the first picture has its own limit, below.
                    guard let client = self?.openVideo(attempt, opened: { deadline.cancel() }) else { return }
                    try await client.connect(wsPath: path, route: route, direct: direct)
                    guard let self, !Task.isCancelled, self.generation == attempt else { return }
                    self.runTask = Task { await client.run() }
                    return
                }
                guard let client = self?.openRFB(attempt) else { return }
                try await client.connect(wsPath: path, credentials: credentials, route: route)
                try route.check()
                guard let self, !Task.isCancelled, self.generation == attempt else { return }
                if target == nil {
                    self.reconnectAttempt = 0
                    self.state = .live
                } else {
                    self.connectionStep = "Waiting for the first picture…"
                    self.firstFrameTask = Task { [weak self] in
                        try? await Task.sleep(for: .seconds(8))
                        guard !Task.isCancelled, let self, self.generation == attempt, self.firstPicture == nil else { return }
                        if self.frame != nil {
                            self.blankScreenHelp = true
                            return
                        }
                        self.stop()
                        self.state = .failed("Connected, but no picture arrived. Check Screen Sharing and retry.")
                    }
                }
                self.runTask = Task { await client.run(checkFirstPicture: target != nil) }
            } catch is CancellationError {
                guard self?.generation == attempt, !Task.isCancelled else { return }
                self?.handleStreamFailure(RuntimeRelayError.socketUnavailable("Screen connection cancelled. Reopen Computers."))
            } catch {
                guard self?.generation == attempt, !Task.isCancelled else { return }
                self?.handleStreamFailure(error)
            }
        }
    }

    private func openRFB(_ attempt: Int) -> RFBClient {
        // The stream was offered before and no longer is: that is the one change allowed.
        if transport == .video { rfbOnly = true }
        transport = .rfb
        // Each snapshot already contains every applied RFB rectangle. Keep
        // decoding deltas in order, but don't queue obsolete images behind UI work.
        let (pictures, sink) = AsyncStream<(CGImage, Bool)>.makeStream(bufferingPolicy: .bufferingNewest(1))
        displayTask = Task { @MainActor [weak self] in
            for await (image, visible) in pictures {
                guard !Task.isCancelled, let self, self.generation == attempt else { return }
                self.frame = image
                if self.screenTarget != nil && !visible {
                    // Keep watching for the display to wake. A black image
                    // alone cannot establish a permissions failure.
                    continue
                }
                self.firstFrameTask?.cancel()
                self.firstFrameTask = nil
                self.blankScreenHelp = false
                if self.firstPicture == nil {
                    self.firstPicture = .now
                    if self.screenTarget != nil { self.state = .live }
                }
            }
        }
        let client = RFBClient(handlers: RFBClient.Handlers(
            frame: { image, visible in sink.yield((image, visible)) },
            serverInit: { [weak self] name, width, height in
                Task { @MainActor in
                    guard self?.generation == attempt else { return }
                    self?.desktopName = name
                    self?.framebufferSize = CGSize(width: width, height: height)
                }
            },
            disconnected: { [weak self] error in
                Task { @MainActor in
                    guard self?.generation == attempt else { return }
                    self?.handleStreamFailure(error ?? RFBError.notConnected)
                }
            },
            progress: { [weak self] step in
                Task { @MainActor in
                    guard self?.generation == attempt else { return }
                    self?.connectionStep = step
                }
            }
        ))
        self.client = client
        return client
    }

    /// An open socket has 5 s to show a picture (contract section 7).
    private func expectPicture(_ attempt: Int) {
        guard generation == attempt, firstPicture == nil else { return }
        connectionStep = "Waiting for the first picture…"
        firstFrameTask?.cancel()
        firstFrameTask = Task { [weak self] in
            try? await Task.sleep(for: .seconds(5))
            guard !Task.isCancelled, let self, self.generation == attempt, self.firstPicture == nil else { return }
            self.fallBackToRFB()
        }
    }

    private func openVideo(_ attempt: Int, opened: @escaping @Sendable () -> Void) -> ScreenStreamClient {
        transport = .video
        let (client, pictures) = videoClient(Lane(attempt: attempt)) { [weak self] in
            opened()
            Task { @MainActor in self?.expectPicture(attempt) }
        }
        displayTask = pictures
        self.client = client
        return client
    }

    private func videoClient(_ lane: Lane, opened: @escaping @Sendable () -> Void) -> (ScreenStreamClient, Task<Void, Never>) {
        // Every picture is whole once decoded, so only the newest one matters here.
        let (pictures, sink) = AsyncStream<ScreenPicture>.makeStream(bufferingPolicy: .bufferingNewest(1))
        let showing = Task { @MainActor [weak self] in
            for await picture in pictures {
                guard !Task.isCancelled, let self else { return }
                guard let attempt = lane.attempt else { self.moveIfFree(lane, showing: picture); continue }
                guard self.generation == attempt else { return }
                self.show(picture, attempt: attempt)
            }
        }
        let client = ScreenStreamClient(handlers: ScreenStreamClient.Handlers(
            opened: opened,
            connected: { [weak self] path in
                Task { @MainActor in
                    guard let self, self.generation == lane.attempt else { return }
                    self.path = path
                }
            },
            screen: { [weak self] size, readOnly in
                Task { @MainActor in
                    lane.size = size
                    lane.readOnly = readOnly
                    guard let self, self.generation == lane.attempt else { return }
                    self.framebufferSize = size
                    if readOnly { self.watch() }
                }
            },
            picture: { sink.yield($0) },
            ended: { [weak self] error in
                Task { @MainActor in
                    guard let self else { return }
                    if self.generation == lane.attempt { self.handleStreamFailure(error) }
                    else if self.next?.lane === lane { self.dropNext() }
                }
            }
        ))
        return (client, showing)
    }

    // MARK: - From the relay to direct (contract section 9, item 8)

    /// The relay has the screen only because the phone's mesh was down. Once the mesh is up,
    /// a second stream opens over direct with its own token and `moveIfFree` puts it in place.
    /// One try per viewing. A failed one changes nothing and says nothing.
    private func moveToDirect(_ attempt: Int, _ target: ComputerScreenTarget) {
        guard !triedDirect else { return }
        moveTask = Task { [weak self] in
            while true {
                try? await Task.sleep(for: .seconds(1))
                guard !Task.isCancelled, let self, self.generation == attempt else { return }
                if self.state == .live, self.path == .relay, MeshClient.shared.screensGoDirect { break }
            }
            guard let self else { return }
            self.triedDirect = true
            do {
                let offer = try await target.freshPath(allowVideo: true, watchOnly: self.watchOnly) { _ in }
                guard !Task.isCancelled, self.generation == attempt, let direct = offer.direct else { return }
                let lane = Lane(attempt: nil)
                let (client, pictures) = self.videoClient(lane, opened: {})
                self.next = Next(lane: lane, client: client, pictures: pictures)
                try await client.connect(wsPath: offer.path, route: target.route, direct: direct, relay: false)
                guard self.next?.lane === lane else { return }
                self.next?.run = Task { await client.run() }
                try await Task.sleep(for: .seconds(5))
                if self.next?.lane === lane, !lane.decoded { self.dropNext() }
            } catch {
                // Cancelled: whoever did that has already cleared up, and `next` may be another's.
                if !Task.isCancelled { self.dropNext() }
            }
        }
    }

    /// Every picture the waiting stream decodes comes here. The first one that finds nothing
    /// held takes over picture and input together; until then the relay keeps both.
    private func moveIfFree(_ lane: Lane, showing picture: ScreenPicture) {
        guard let next, next.lane === lane, lane.size != .zero else { return }
        lane.decoded = true
        // It must allow exactly what the person has now, or control would change with it.
        guard lane.readOnly != allowsInput else { dropNext(); return }
        guard state == .live, inputTask == nil, hold.isFree(at: .now) else { return }
        self.next = nil
        moveTask?.cancel()
        moveTask = nil
        let relay = client
        runTask?.cancel()
        displayTask?.cancel()
        generation += 1
        lane.attempt = generation
        client = next.client
        runTask = next.run
        displayTask = next.pictures
        takingStill = false
        path = .direct
        if framebufferSize != lane.size { framebufferSize = lane.size }
        show(picture, attempt: generation)
        if let relay { Task { await relay.disconnect() } }
    }

    private func dropNext() {
        moveTask?.cancel()
        moveTask = nil
        guard let next else { return }
        self.next = nil
        next.pictures.cancel()
        next.run?.cancel()
        Task { await next.client.disconnect() }
    }

    /// The server lets this viewer only watch, whatever was asked for.
    private func watch() {
        watchOnly = true
        controlState = .humanObserving
        hold = ScreenInputHold()
    }

    /// Once per viewing session: the H.264 stream isn't coming, so use Screen Sharing.
    private func fallBackToRFB() {
        rfbOnly = true
        tearDown()
        reconnectAttempt = 0
        connect()
    }

    /// Ends the current connection and leaves what comes next to the caller.
    private func tearDown() {
        generation += 1
        active = false
        dropNext()
        hold = ScreenInputHold()
        blankScreenHelp = false
        displayTask?.cancel()
        displayTask = nil
        firstFrameTask?.cancel()
        firstFrameTask = nil
        inputTask?.cancel()
        inputTask = nil
        pendingInput.removeAll()
        runTask?.cancel()
        runTask = nil
        path = nil
        lastPicture = nil
        takingStill = false
        if screenTarget != nil {
            if let firstPicture, Self.sustainedPicture(firstPicture.duration(to: .now)) { reconnectAttempt = 0 }
            if frame != nil { connectionStep = "Streaming the desktop" }
            frame = nil
        }
        let oldClient = client
        client = nil
        if let oldClient {
            Task { await oldClient.disconnect() }
        }
    }

    /// Any unexpected stream end: reconnect with capped exponential backoff
    /// (1s→2s→…→30s, `maxReconnectAttempts` tries; `videoRetries` for H.264) or
    /// surface the failure with a manual Retry. Intentional closes (sheet
    /// dismissed) never reach here — `disconnect()` suppresses the client's callback.
    private func handleStreamFailure(_ error: Error) {
        guard !intentionalClose else { return }
        tearDown()
        switch error as? ScreenStreamEnd {
        case .controlChanged where !watchOnly:
            watch()
            connect()
            return
        case .unavailable:
            fallBackToRFB()
            return
        case .permissionNeeded:
            endedByComputer = true
            state = .failed("Screen Recording is off on that Mac. Allow it for Allternit in System Settings → Privacy & Security, then retry.")
            return
        case .turnedOff:
            endedByComputer = true
            state = .failed("Live screen was turned off on that Mac.")
            return
        case .gone:
            endedByComputer = true
            state = .failed("This computer is no longer available. Reopen Computers.")
            return
        case .controlChanged, .closed, .stalled, nil:
            break
        }
        // A sign-in problem doesn't get better by retrying: ask the person.
        switch error as? RFBError {
        case .credentialsRequired(let needsUsername):
            state = .needsCredentials(needsUsername: needsUsername, message: nil)
            return
        case .authenticationFailed(let reason):
            let needsUsername = !(credentials?.username.isEmpty ?? true)
            credentials = nil
            state = .needsCredentials(needsUsername: needsUsername, message: reason)
            return
        default:
            break
        }
        let video = transport == .video
        if screenTarget != nil {
            if let api = error as? APIError, case .httpError(let status, _) = api, [401, 403, 404].contains(status) {
                state = .failed("Screen access changed. Reopen Computers and check the selected account.")
                return
            }
            // The relay reports every lost socket as unreachable, so H.264 tries again first.
            if let relay = error as? RuntimeRelayError, !(video && relay == .unreachable && reconnectAttempt < retryLimit) {
                state = .failed(relay.localizedDescription)
                return
            }
        }
        // Asking again doesn't change these. A computer that didn't answer is tried again.
        if botTarget != nil, let relay = error as? RuntimeRelayError, relay != .unreachable {
            state = .failed(relay.localizedDescription)
            return
        }
        guard reconnectAttempt < retryLimit else {
            if screenTarget == nil { state = .failed(error.localizedDescription) }
            else if video { state = .failed("The screen stopped. Check that the computer is awake and online, then retry.") }
            else { state = .failed("Stopped at: \(connectionStep) Check Screen Sharing on the computer and retry.") }
            return
        }
        reconnectAttempt += 1
        state = .reconnecting(attempt: reconnectAttempt)
        let delay = video ? Self.videoRetries[reconnectAttempt - 1] : min(30, pow(2.0, Double(reconnectAttempt - 1)))
        reconnectTask = Task { [weak self] in
            try? await Task.sleep(for: .seconds(delay))
            guard let self, !Task.isCancelled, !self.intentionalClose else { return }
            self.connect()
        }
    }
}
