import Foundation
import UIKit
import WebKit

// -----------------------------------------------------------------------------
// The host side of an MCP App inside an answer card (OpenUI channels step 20).
//
// The web host is `McpAppFrame.tsx` (ext-apps `AppBridge` over postMessage in a
// sandbox-proxy iframe). On iPhone the View runs in one `WKWebView`, top level,
// opaque origin (`loadHTMLString(_, baseURL: nil)`), under the same CSP the
// runtime's sandbox page builds (`mcp_apps.rs` `build_csp`). A document-start
// shim makes `window.parent.postMessage` (parent === window at top level) post
// JSON-RPC to native, and native answers by dispatching a `message` event whose
// `source` is `window`, which the View's PostMessageTransport accepts.
//
// Supported View -> host messages:
//   requests       ui/initialize, tools/call (Allow first unless readOnlyHint),
//                  tools/list, resources/read, ui/message (next chat turn),
//                  ui/open-link (Allow first, https only), ui/request-display-mode,
//                  ui/update-model-context (forwarded to the next turn), ping
//   notifications  ui/notifications/initialized, ui/notifications/size-changed,
//                  ui/notifications/request-teardown, notifications/message
// First-party apps (the runtime card and `allternit-board`) skip the Allow strip
// for their own buttons, except `runtime_session_respond`: an approval is answered
// by a person only, so the host draws its own confirm from the server's approval
// item (never the card's words) and sends nothing without it. Their `ui/open-link`
// may also use two in-app links, `allternit://connect/<pack>` and
// `allternit://runtime-card/<id>`; every other app's `allternit://` link stays blocked.
// Live window frames are fetched only while the card is in view.
// Host -> View: ui/notifications/tool-input, tool-result (read-only tools only),
// host-context-changed (display mode + size), ui/resource-teardown.
// Every other request gets JSON-RPC -32601.
//
// Runtime calls go through `POST /api/mcp/apps` on the user's computer, the
// route the web `requestMcpAppBridge` and `ACIMcpAppsModel.tools` use.
// -----------------------------------------------------------------------------

// MARK: - Runtime calls

/// `POST /api/mcp/apps` (allternit-api `mcp_apps.rs` `app_bridge`).
enum McpAppRuntime {
    struct Failure: LocalizedError {
        let message: String
        var errorDescription: String? { message }
    }

    struct Resource: Sendable {
        let html: String
        /// `_meta.ui.csp` of the resource, when it declared one.
        let csp: JSONValue?
    }

    static func call(action: String, connectorId: String, params: JSONValue? = nil) async throws -> JSONValue {
        if connectorId == AnswerAppRegion.deliveryConnectorId { return try await DeliveryMCP.call(method: action, params: params) }
        struct Body: Encodable {
            let action: String
            let connectorId: String
            let params: JSONValue?
        }
        let client = APIClient.shared
        let base = client.baseURL.lastPathComponent == "v1" ? client.baseURL.deletingLastPathComponent() : client.baseURL
        var request = try await client.authorizedRequest(url: base.appendingPathComponent("mcp/apps"), method: "POST")
        request.httpBody = try JSONEncoder().encode(Body(action: action, connectorId: connectorId, params: params))
        let (data, response) = try await InstanceConnection.runtimeAPIData(for: request, session: client.session)
        try client.validate(response, data: data)
        return try JSONDecoder().decode(JSONValue.self, from: data)
    }

    /// `resources/read` for a `ui://` resource: its HTML (text, or a base64 blob).
    static func readResource(connectorId: String, uri: String) async throws -> Resource {
        let result = try await call(action: "resources/read", connectorId: connectorId, params: .object(["uri": .string(uri)]))
        for content in result.at("contents")?.jArray ?? [] {
            let html: String?
            if let text = content.at("text")?.jString {
                html = text
            } else if let blob = content.at("blob")?.jString, let data = Data(base64Encoded: blob) {
                html = String(data: data, encoding: .utf8)
            } else {
                html = nil
            }
            guard let html, !html.isEmpty else { continue }
            let meta = content.at("_meta")
            let csp = meta?.at("ui")?.at("csp") ?? meta?.at("ui/csp")
            return Resource(html: html, csp: csp)
        }
        throw Failure(message: "This app sent nothing to show.")
    }

    /// `tools/call` on the connector.
    static func callTool(connectorId: String, name: String, arguments: [String: JSONValue]?) async throws -> JSONValue {
        var params: [String: JSONValue] = ["name": .string(name)]
        if let arguments { params["arguments"] = .object(arguments) }
        return try await call(action: "tools/call", connectorId: connectorId, params: .object(params))
    }

    /// `tools/list`: tool name -> `annotations.readOnlyHint == true`.
    static func readOnlyTools(connectorId: String) async throws -> [String: Bool] {
        let result = try await call(action: "tools/list", connectorId: connectorId)
        var out: [String: Bool] = [:]
        for tool in result.at("tools")?.jArray ?? [] {
            guard let name = tool.at("name")?.jString else { continue }
            out[name] = tool.at("annotations")?.at("readOnlyHint")?.jBool == true
        }
        return out
    }
}

// MARK: - CSP (mirror of mcp_apps.rs build_csp / app_document)

enum McpAppCSP {
    /// Nothing beyond what the resource declared in `_meta.ui.csp`.
    static func build(_ csp: JSONValue?) -> String {
        func list(_ camel: String, _ snake: String) -> [String] {
            let raw = (csp?.at(camel) ?? csp?.at(snake))?.jArray ?? []
            return Array(raw.compactMap { $0.jString?.trimmingCharacters(in: .whitespaces) }.filter(isPlainOrigin).prefix(50))
        }
        let connect = list("connectDomains", "connect_domains")
        let resources = list("resourceDomains", "resource_domains")
        let frames = list("frameDomains", "frame_domains")
        let bases = list("baseUriDomains", "base_uri_domains")
        func with(_ base: String, _ extra: [String]) -> String { extra.isEmpty ? base : "\(base) \(extra.joined(separator: " "))" }
        func orNone(_ items: [String]) -> String { items.isEmpty ? "'none'" : items.joined(separator: " ") }
        return [
            "default-src 'none'",
            "script-src \(with("'unsafe-inline'", resources))",
            "style-src \(with("'unsafe-inline'", resources))",
            "img-src \(with("data:", resources))",
            "font-src \(orNone(resources))",
            "media-src \(with("data:", resources))",
            "connect-src \(orNone(connect))",
            "frame-src \(orNone(frames))",
            "base-uri \(orNone(bases))",
            "object-src 'none'",
            "form-action 'none'",
        ].joined(separator: "; ")
    }

    /// The app document with the CSP meta as its very first element, so no
    /// app markup runs before the policy is in force.
    static func document(html: String, csp: String) -> String {
        let escaped = csp.replacingOccurrences(of: "&", with: "&amp;").replacingOccurrences(of: "\"", with: "&quot;")
        return "<!doctype html><meta http-equiv=\"Content-Security-Policy\" content=\"\(escaped)\">\(html)"
    }

    /// `is_plain_origin`: scheme://host[:port][/path], host may start with `*.`.
    static func isPlainOrigin(_ entry: String) -> Bool {
        guard !entry.isEmpty, entry.count <= 255 else { return false }
        var rest = Substring(entry)
        for scheme in ["https://", "http://", "wss://", "ws://"] where rest.hasPrefix(scheme) {
            rest = rest.dropFirst(scheme.count)
            break
        }
        let allowed = CharacterSet.alphanumerics.union(CharacterSet(charactersIn: ".-_:/*"))
        guard rest.unicodeScalars.allSatisfy({ $0.isASCII && allowed.contains($0) }) else { return false }
        let hostPort = rest.split(separator: "/", maxSplits: 1, omittingEmptySubsequences: false).first ?? ""
        let parts = hostPort.split(separator: ":", maxSplits: 1, omittingEmptySubsequences: false)
        var host = parts.first.map(String.init) ?? ""
        if parts.count == 2 {
            let port = parts[1]
            if port != "*", port.isEmpty || !port.allSatisfy(\.isNumber) { return false }
        }
        if host.hasPrefix("*.") { host.removeFirst(2) }
        return !host.isEmpty
    }
}

// MARK: - Bridge

enum McpAppDisplayMode: String, Sendable {
    case inline
    case fullscreen
}

/// What the bridge asks the person before it acts (a write or a link).
struct McpAppAsk: Equatable, Sendable {
    /// "Allow Linear to run update_issue?"
    let question: String
    var detail: String? = nil
    var allowLabel: String = "Allow"
    /// A vendor bot's approval: the detail reads in full, in plain text.
    var isApproval: Bool = false
}

// MARK: - First-party apps and their in-app links

extension AnswerAppRegion {
    /// The Team board connector (contract 4e): answered in-process, first-party like the runtimes card.
    static let boardConnectorId = "allternit-board"

    /// The runtime card and the Team board. Never clamped or labelled as a vendor app; the only
    /// apps whose buttons skip Allow and whose `ui/open-link` may use `allternit://connect` and `allternit://runtime-card`.
    var isFirstPartyApp: Bool { serverId == Self.runtimesConnectorId || serverId == Self.boardConnectorId || isDeliveryApp }

    /// The Delivery crew app (contract §16): the connector id and resource the web host also checks.
    static let deliveryConnectorId = "allternit-delivery"
    static let deliveryResourceUri = "ui://allternit/delivery"
    var isDeliveryApp: Bool { serverId == Self.deliveryConnectorId && resourceUri == Self.deliveryResourceUri }

    /// Geolocation is allowed for the first-party Delivery app only. Vendor and user apps never get it.
    var allowsGeolocation: Bool { isDeliveryApp }
}

/// The two `allternit://` links a first-party card may open (GAP 2). Both stay inside Allternit.
enum McpInAppLink: Equatable, Sendable {
    /// Connect kit / connections, at that vendor pack's sign-in.
    case connect(pack: String)
    /// The chat that holds that runtime card.
    case runtimeCard(id: String)

    /// `allternit://connect/<pack>` or `allternit://runtime-card/<id>`; nil for anything else, a pack the vendor
    /// catalog does not carry (`isKnownPack`), or an id with characters outside `[A-Za-z0-9_-]`.
    static func parse(_ raw: String, isKnownPack: (String) -> Bool) -> McpInAppLink? {
        guard let parts = URLComponents(string: raw), parts.scheme?.lowercased() == "allternit",
              parts.user == nil, parts.password == nil, parts.port == nil,
              parts.query == nil, parts.fragment == nil,
              let kind = parts.host?.lowercased(), kind == "connect" || kind == "runtime-card" else { return nil }
        let id = parts.percentEncodedPath.trimmingCharacters(in: CharacterSet(charactersIn: "/"))
        guard !id.isEmpty, id.count <= 128, parts.percentEncodedPath.hasPrefix("/"),
              id.unicodeScalars.allSatisfy({ $0.isASCII && (CharacterSet.alphanumerics.contains($0) || $0 == "_" || $0 == "-") }) else { return nil }
        if kind == "connect" { return isKnownPack(id) ? .connect(pack: id) : nil }
        return .runtimeCard(id: id)
    }
}

/// What a card's `runtime_session_respond` call asks the person. Built from the server's approval item,
/// so a card cannot dress up what the tap answers.
enum McpRespondConfirm {
    static let tool = "runtime_session_respond"

    /// Nil when the approval is gone, not pending, a handoff (never answered in the card), or the option is unknown:
    /// then nothing is sent.
    static func ask(arguments: [String: JSONValue]?, approval: RuntimeSessionApproval?, botName: String) -> McpAppAsk? {
        let optionId = arguments?["optionId"]?.jString ?? ""
        guard let approval, approval.status == "pending", approval.variant != "handoff", !optionId.isEmpty,
              let option = approval.options.first(where: { $0.id == optionId }) else { return nil }
        let what = approval.what ?? approval.detail ?? ""
        let verb = option.kind == "deny" ? "Deny" : option.kind == "approve_always" ? "Always allow" : "Allow"
        let title = approval.title.flatMap { $0.isEmpty ? nil : $0 } ?? "this request"
        let asked = what.isEmpty ? "\(botName) asked." : "\(botName) asked:\n\(what)"
        return McpAppAsk(
            question: "\(verb): \(title)?",
            detail: "\(asked)\n\nYou chose “\(option.label)”. Nothing is sent until you confirm.",
            allowLabel: option.label,
            isApproval: true
        )
    }
}

/// The card that owns the bridge: size, display mode, Allow, the next turn.
@MainActor
protocol McpAppBridgeHost: AnyObject {
    var bridgeDisplayMode: McpAppDisplayMode { get }
    var bridgeContainerSize: CGSize { get }
    func bridgeDidInitialize()
    func bridgeDidFail(_ message: String)
    func bridgeSizeChanged(height: Double)
    /// Returns the mode now in effect.
    func bridgeRequestDisplayMode(_ mode: McpAppDisplayMode) -> McpAppDisplayMode
    /// `ui/message`: send `text` as the next user turn. False when it can't.
    func bridgeSendToModel(_ text: String) -> Bool
    /// `ui/open-link` with `allternit://code/terminal/<id>` from the built-in runtime card:
    /// attach that terminal in Code. False when the host can't.
    func bridgeOpenTerminal(_ terminalId: String) -> Bool
    /// Shows Allow / Not now; true only when the person pressed Allow.
    func bridgeConfirm(_ ask: McpAppAsk) async -> Bool
    /// `allternit://connect/<pack>` from a first-party card: Connections at that pack's sign-in. False when it can't.
    func bridgeOpenConnect(pack: String) -> Bool
    /// `allternit://runtime-card/<id>` from a first-party card: open or focus that card's chat. False when it can't.
    func bridgeOpenRuntimeCard(id: String) async -> Bool
    /// True while the card is on screen and the app is active; Live window frames are fetched only then.
    var bridgeIsVisible: Bool { get }
}

/// One MCP App View in one `WKWebView`. The web view is created once and only
/// ever moves (card slot <-> sheet); it is never recreated or scaled.
@MainActor
final class McpAppBridge: NSObject, WKNavigationDelegate, WKUIDelegate {
    static let handlerName = "allternitMcpApp"
    static let latestProtocolVersion = "2026-01-26"
    // Keep live intake off until the carrier runtime and written DAT approval are verified.
    private static let freightDatEnabled = false

    static let supportedProtocolVersions: Set<String> = ["2026-01-26", "2025-11-21"]
    /// The View must finish ui/initialize within this window (web: 20 s).
    static let initTimeoutSeconds: Double = 20
    /// Largest message accepted from the View.
    static let maxMessageBytes = 4 * 1024 * 1024

    let app: AnswerAppRegion
    weak var host: McpAppBridgeHost?
    let webView: WKWebView

    private(set) var isInitialized = false
    private var readOnly: [String: Bool]? = nil
    private var loadTask: Task<Void, Never>? = nil
    private var initTimeout: Task<Void, Never>? = nil
    private var nextRequestId = 1
    private let proxy: McpAppMessageProxy

    init(app: AnswerAppRegion) {
        self.app = app
        let proxy = McpAppMessageProxy()
        self.proxy = proxy

        let configuration = WKWebViewConfiguration()
        // No cookies, storage or cache shared with anything else.
        configuration.websiteDataStore = .nonPersistent()
        configuration.allowsInlineMediaPlayback = true
        configuration.preferences.javaScriptCanOpenWindowsAutomatically = false
        configuration.dataDetectorTypes = []
        let controller = WKUserContentController()
        controller.addUserScript(WKUserScript(source: Self.shim, injectionTime: .atDocumentStart, forMainFrameOnly: true))
        controller.add(proxy, name: Self.handlerName)
        if !app.allowsGeolocation {
            // Without the grant, the page's geolocation answers "denied" and never asks the person.
            controller.addUserScript(WKUserScript(source: Self.noGeolocation, injectionTime: .atDocumentStart, forMainFrameOnly: false))
        }
        configuration.userContentController = controller

        let webView = WKWebView(frame: .zero, configuration: configuration)
        webView.isOpaque = false
        webView.backgroundColor = .clear
        webView.scrollView.backgroundColor = .clear
        webView.scrollView.contentInsetAdjustmentBehavior = .never
        webView.scrollView.bounces = false
        webView.allowsLinkPreview = false
        #if DEBUG
        if #available(iOS 16.4, *) { webView.isInspectable = true }
        #endif
        self.webView = webView
        super.init()
        proxy.bridge = self
        webView.navigationDelegate = self
        webView.uiDelegate = self
    }

    // MARK: Load / teardown

    /// Reads the `ui://` resource through the runtime and loads it.
    func load() {
        loadTask?.cancel()
        initTimeout?.cancel()
        isInitialized = false
        let app = app
        #if DEBUG
        // Fixture preview (-RuntimeCardFixture): the bundled card page with its dev fixture, no server.
        if let fixture = RuntimeCardGallery.load(for: app) {
            RuntimeCardGallery.installConsoleForwarder(webView.configuration.userContentController)
            webView.configuration.userContentController.addUserScript(
                WKUserScript(source: fixture.script, injectionTime: .atDocumentStart, forMainFrameOnly: true))
            webView.loadFileURL(fixture.url, allowingReadAccessTo: fixture.directory)
            loadTask = Task { [weak self] in
                try? await Task.sleep(nanoseconds: 400_000_000)
                guard !Task.isCancelled, let self else { return }
                self.isInitialized = true
                self.host?.bridgeDidInitialize()
            }
            return
        }
        #endif
        loadTask = Task { [weak self] in
            do {
                let resource = try await McpAppRuntime.readResource(connectorId: app.serverId, uri: app.resourceUri)
                guard !Task.isCancelled, let self else { return }
                let document = McpAppCSP.document(html: resource.html, csp: McpAppCSP.build(resource.csp) + (app.isDeliveryApp ? "; worker-src blob:" : ""))
                // Geolocation needs a secure origin. Only the first-party Delivery app gets one; others stay opaque.
                let base = app.allowsGeolocation ? URL(string: "https://delivery.allternitusercontent.com") : nil
                self.webView.loadHTMLString(document, baseURL: base)
                if app.isDeliveryApp { Task { await DeliveryLocationService.shared.refresh() } }
                self.startInitTimeout()
            } catch is CancellationError {
            } catch {
                guard !Task.isCancelled, let self else { return }
                self.host?.bridgeDidFail(Self.friendly(error, "This app didn’t load. Check that its connector is still connected."))
            }
        }
    }

    /// Asks the View to tear down, then cuts the message channel. Call once,
    /// when the card goes away for good.
    private var deliveryLocationGeneration = 0
    private var contextKey: String { "\(app.serverId)|\(app.resourceUri)|\(ObjectIdentifier(self).hashValue)" }

    func teardown() {
        deliveryLocationGeneration += 1
        if app.isDeliveryApp { DeliveryLocationService.shared.stop() }
        let key = contextKey
        Task { @MainActor in AppModelContextStore.shared.clear(key: key) }
        loadTask?.cancel()
        initTimeout?.cancel()
        if isInitialized {
            sendRequest("ui/resource-teardown", params: .object([:]))
        }
        isInitialized = false
        webView.configuration.userContentController.removeScriptMessageHandler(forName: Self.handlerName)
        webView.stopLoading()
    }

    private func startInitTimeout() {
        initTimeout?.cancel()
        initTimeout = Task { [weak self] in
            try? await Task.sleep(nanoseconds: UInt64(Self.initTimeoutSeconds * 1_000_000_000))
            guard !Task.isCancelled, let self, !self.isInitialized else { return }
            self.host?.bridgeDidFail("This app didn’t start. Try again.")
        }
    }

    // MARK: Host -> View

    /// The display mode or the container size changed.
    func hostContextChanged() {
        guard isInitialized else { return }
        sendNotification("ui/notifications/host-context-changed", params: .object([
            "displayMode": .string(host?.bridgeDisplayMode.rawValue ?? McpAppDisplayMode.inline.rawValue),
            "containerDimensions": containerDimensions(),
            "visible": .bool(host?.bridgeIsVisible ?? true),
        ]))
    }

    private func sendNotification(_ method: String, params: JSONValue) {
        send(.object(["jsonrpc": .string("2.0"), "method": .string(method), "params": params]))
    }

    private func sendRequest(_ method: String, params: JSONValue) {
        let id = nextRequestId
        nextRequestId += 1
        send(.object(["jsonrpc": .string("2.0"), "id": .number(Double(id)), "method": .string(method), "params": params]))
    }

    private func send(_ message: JSONValue) {
        guard let data = try? JSONEncoder().encode(message), let json = String(data: data, encoding: .utf8) else { return }
        webView.callAsyncJavaScript(
            "window.__allternitMcpHost && window.__allternitMcpHost.deliver(m)",
            arguments: ["m": json],
            in: nil,
            in: .page,
            completionHandler: nil
        )
    }

    // MARK: View -> host

    fileprivate func receive(_ body: String) {
        guard body.utf8.count <= Self.maxMessageBytes,
              let data = body.data(using: .utf8),
              let message = try? JSONDecoder().decode(JSONValue.self, from: data),
              message.at("jsonrpc")?.jString == "2.0",
              let method = message.at("method")?.jString
        else { return } // A response to our own request: nothing waits on it.
        let params = message.at("params")
        if let id = message.at("id"), id != .null {
            Task { [weak self] in await self?.respond(id: id, method: method, params: params) }
        } else {
            notification(method, params: params)
        }
    }

    private struct RPCError: Error {
        let code: Int
        let message: String
        static func notFound(_ method: String) -> RPCError { RPCError(code: -32601, message: "Method not found: \(method)") }
        static func invalid(_ message: String) -> RPCError { RPCError(code: -32602, message: message) }
        static let declined = RPCError(code: -32000, message: "The person didn’t allow this.")
    }

    private func respond(id: JSONValue, method: String, params: JSONValue?) async {
        var reply: [String: JSONValue] = ["jsonrpc": .string("2.0"), "id": id]
        do {
            reply["result"] = try await request(method, params: params)
        } catch let error as RPCError {
            reply["error"] = .object(["code": .number(Double(error.code)), "message": .string(error.message)])
        } catch {
            reply["error"] = .object(["code": .number(-32603), "message": .string(Self.friendly(error, "That didn’t work."))])
        }
        send(.object(reply))
    }

    private func request(_ method: String, params: JSONValue?) async throws -> JSONValue {
        switch method {
        case "ui/initialize":
            let asked = params?.at("protocolVersion")?.jString ?? ""
            let version = Self.supportedProtocolVersions.contains(asked) ? asked : Self.latestProtocolVersion
            return .object([
                "protocolVersion": .string(version),
                "hostInfo": .object(["name": .string("allternit"), "version": .string("1.0.0")]),
                "hostCapabilities": .object([
                    "experimental": .object(Self.freightDatEnabled ? ["allternit.freightDat": .object(["version": .number(1)])] : [:]),
                    "openLinks": .object([:]),
                    "message": .object(["text": .object([:])]),
                    "updateModelContext": .object(["text": .object([:])]),
                    "serverTools": .object([:]),
                    "serverResources": .object([:]),
                    "logging": .object([:]),
                ]),
                "hostContext": hostContext(),
            ])

        case "ping":
            return .object([:])

        case "tools/call":
            guard let name = params?.at("name")?.jString, !name.isEmpty else { throw RPCError.invalid("tools/call needs a name.") }
            if app.isDeliveryApp, name == "delivery_location_sharing" {
                let arguments = params?.at("arguments")
                deliveryLocationGeneration += 1
                let generation = deliveryLocationGeneration
                let enabled = arguments?.at("enabled") == .bool(true)
                if !enabled { DeliveryLocationService.shared.stop() }
                else {
                    guard let ws = arguments?.at("workspace_id")?.jString,
                          let route = arguments?.at("route_id")?.jString,
                          let stop = arguments?.at("stop_id")?.jString else { throw RPCError.invalid("Choose an en-route stop.") }
                    let allowed = await host?.bridgeConfirm(McpAppAsk(question: "Share this stop's live location?", detail: "The customer can see your position until this stop ends or you turn sharing off. Tracking may continue with the screen locked.", allowLabel: "Share location")) ?? false
                    guard allowed else { throw RPCError.declined }
                    guard generation == deliveryLocationGeneration else { throw RPCError.declined }
                    try await DeliveryLocationService.shared.enable(workspaceId: ws, routeId: route, stopId: stop)
                }
                return .object(["content": .array([]), "structuredContent": .object(["enabled": .bool(enabled)])])
            }
            // A vendor bot's approval: the host's own confirm, drawn from the server's item; no first-party skip.
            if app.serverId == AnswerAppRegion.runtimesConnectorId, name == McpRespondConfirm.tool {
                return try await respondWithConfirm(params?.at("arguments")?.jObject)
            }
            // Live window: frames only while the card is in view; input only while it is, and only the owner's own card.
            if app.serverId == AnswerAppRegion.runtimesConnectorId, Self.windowTools.contains(name), host?.bridgeIsVisible != true {
                if name == "runtime_session_window_input" { throw RPCError(code: -32000, message: "The card isn’t in view.") }
                return .object(["content": .array([]), "structuredContent": .object(["paused": .bool(true)])])
            }
            // Every write asks first; only a tool the server marks read-only runs straight away.
            // The runtime card and the Team board are Allternit's own: their buttons are the owner's click.
            if !app.isFirstPartyApp, !(await isReadOnly(name)) {
                let allowed = await host?.bridgeConfirm(McpAppAsk(question: "Allow \(app.title) to run \(Self.toolLabel(name))?")) ?? false
                guard allowed else { throw RPCError.declined }
            }
            let result: JSONValue
            if app.isDeliveryApp {
                var arguments = params?.at("arguments")?.jObject ?? [:]
                if name == "delivery_bootstrap", ["sender_phone_save", "sender_phone_remove"].contains(arguments["op"]?.jString ?? "") {
                    throw RPCError.invalid("Connect or remove the business phone in Android Delivery setup.")
                }
                let approval = name == "delivery_approve_texts"
                if approval {
                    let exact = try await DeliveryMCP.exactReview(arguments["approvals"]?.jArray ?? [])
                    let allowed = await host?.bridgeConfirm(McpAppAsk(question: "Send these exact delivery texts?", detail: exact, allowLabel: "Send", isApproval: true)) ?? false
                    guard allowed else { throw RPCError.declined }
                    arguments["surface"] = .string("ios_sheet")
                }
                result = try await DeliveryMCP.call(method: "tools/call", params: .object(["name": .string(name), "arguments": .object(arguments)]), humanReview: approval)
            } else {
                result = try await McpAppRuntime.callTool(connectorId: app.serverId, name: name, arguments: params?.at("arguments")?.jObject)
            }
            // A stop action may have set a stop en_route (or finished one): start or stop location to match.
            if app.isDeliveryApp { Task { await DeliveryLocationService.shared.refresh() } }
            return result

        case "tools/list":
            var forward: [String: JSONValue] = [:]
            if let cursor = params?.at("cursor")?.jString { forward["cursor"] = .string(cursor) }
            return try await McpAppRuntime.call(action: "tools/list", connectorId: app.serverId, params: forward.isEmpty ? nil : .object(forward))

        case "resources/read":
            guard let uri = params?.at("uri")?.jString else { throw RPCError.invalid("resources/read needs a uri.") }
            return try await McpAppRuntime.call(action: "resources/read", connectorId: app.serverId, params: .object(["uri": .string(uri)]))

        case "ui/message":
            let text = Self.text(of: params?.at("content"))
            guard !text.isEmpty, host?.bridgeSendToModel(text) == true else { return .object(["isError": .bool(true)]) }
            return .object([:])

        case "ui/freight-dat/open", "ui/freight-dat/capture":
            guard Self.freightDatEnabled, app.resourceUri == "ui://freight/dispatch" else { throw RPCError.notFound(method) }
            let opening = method == "ui/freight-dat/open"
            let ask = McpAppAsk(
                question: opening ? "Open DAT One inside Allternit?" : "Send visible DAT load rows to \(app.title)?",
                detail: opening
                    ? "Sign in yourself in Allternit's Browser. Your DAT password and cookies stay on this iPhone. Return to Freight after opening your search."
                    : "Visible load IDs, routes, quoted rates, brokers and equipment go to this app's Freight service (connector \(app.serverId)). No password, cookies, screenshot or page HTML is sent. Written DAT automation approval is required.",
                allowLabel: opening ? "Open DAT" : "Capture visible rows")
            guard await host?.bridgeConfirm(ask) == true else { throw RPCError.declined }
            if opening {
                try await ACIBrowserBridge.shared.openFreightLogin()
                return .object(["state": .string("awaiting_sign_in")])
            }
            let snapshot = try await ACIBrowserBridge.shared.freightSnapshot()
            // Direct app-only call; do not insert source data in chat/model context.
            return try await McpAppRuntime.callTool(connectorId: app.serverId,
                name: "freight_dat_ingest_snapshot", arguments: ["snapshot": snapshot])

        case "ui/open-link":
            // GAP 2: only the runtime card and the board may open allternit://connect and allternit://runtime-card.
            // Any other allternit:// link, from any app, is blocked below (not https).
            if let raw = params?.at("url")?.jString, raw.lowercased().hasPrefix("allternit:") {
                guard app.isFirstPartyApp,
                      let link = McpInAppLink.parse(raw, isKnownPack: Self.isKnownVendorPack) else {
                    // The built-in runtime card's terminal link is handled in-app: no Allow, no Safari.
                    if app.serverId == AnswerAppRegion.runtimesConnectorId, let id = Self.terminalLinkId(raw) {
                        DeepLinkRouter.shared.pendingLiveTitle = Self.terminalLinkTitle(raw)
                        guard host?.bridgeOpenTerminal(id) == true else { return .object(["isError": .bool(true)]) }
                        return .object([:])
                    }
                    return .object(["isError": .bool(true)])
                }
                switch link {
                case .connect(let pack):
                    guard host?.bridgeOpenConnect(pack: pack) == true else { return .object(["isError": .bool(true)]) }
                case .runtimeCard(let id):
                    guard await host?.bridgeOpenRuntimeCard(id: id) == true else { return .object(["isError": .bool(true)]) }
                }
                return .object([:])
            }
            guard let raw = params?.at("url")?.jString, let url = AnswerLinks.https(raw) else {
                return .object(["isError": .bool(true)])
            }
            let ask = McpAppAsk(question: "Open \(url.host ?? raw)?", detail: String(raw.prefix(1000)), allowLabel: "Open link")
            guard await host?.bridgeConfirm(ask) == true else { return .object(["isError": .bool(true)]) }
            _ = await UIApplication.shared.open(url)
            return .object([:])

        case "ui/request-display-mode":
            let asked = McpAppDisplayMode(rawValue: params?.at("mode")?.jString ?? "") ?? .inline
            let mode = host?.bridgeRequestDisplayMode(asked) ?? .inline
            return .object(["mode": .string(mode.rawValue)])

        case "ui/update-model-context":
            // Replaces this app's context; the next chat turn carries it
            // (ChatViewModel.sendMessage wraps the stream text). Web: setAppModelContext.
            let key = contextKey
            let name = app.title
            let text = AppModelContextStore.format(params)
            await MainActor.run { AppModelContextStore.shared.set(key: key, appName: name, text: text) }
            return .object([:])

        default:
            throw RPCError.notFound(method)
        }
    }

    private func notification(_ method: String, params: JSONValue?) {
        switch method {
        case "ui/notifications/initialized":
            guard !isInitialized else { return }
            isInitialized = true
            initTimeout?.cancel()
            host?.bridgeDidInitialize()
            sendNotification("ui/notifications/tool-input", params: .object(["arguments": .object(app.toolInput ?? [:])]))
            sendToolResultIfReadOnly()
        case "ui/notifications/size-changed":
            if case .number(let height)? = params?.at("height"), height.isFinite, height > 0 {
                host?.bridgeSizeChanged(height: height)
            }
        case "ui/notifications/request-teardown":
            // The card keeps its app; the View can be closed with the card.
            break
        default:
            break
        }
    }

    /// The View shows `toolName`'s result. The host fetches it only when the
    /// server marks the tool read-only, so opening a card never writes.
    private func sendToolResultIfReadOnly() {
        guard let toolName = app.toolName else { return }
        let app = app
        Task { [weak self] in
            guard let self, await self.isReadOnly(toolName) else { return }
            guard let result = try? await McpAppRuntime.callTool(connectorId: app.serverId, name: toolName, arguments: app.toolInput) else {
                self.sendNotification("ui/notifications/tool-cancelled", params: .object(["reason": .string("The tool result couldn’t be loaded.")]))
                return
            }
            self.sendNotification("ui/notifications/tool-result", params: result)
        }
    }

    /// The Live window tools of the runtimes connector (contract 4c).
    private static let windowTools: Set<String> = ["runtime_session_window", "runtime_session_window_input"]

    /// A pack the vendor catalog carries: a gateway runtime of the registry names it.
    @MainActor
    static func isKnownVendorPack(_ pack: String) -> Bool {
        RuntimeRegistryStore.shared.runtimes.contains { $0.adapter.kind == "gateway" && $0.gateway?.pack == pack }
    }

    /// Reads the approval from the server, shows the host confirm, and only then sends the answer.
    private func respondWithConfirm(_ arguments: [String: JSONValue]?) async throws -> JSONValue {
        let sessionId = arguments?["runtimeSessionId"]?.jString ?? app.toolInput?["runtimeSessionId"]?.jString ?? ""
        let approvalId = arguments?["approvalId"]?.jString ?? ""
        guard !sessionId.isEmpty, !approvalId.isEmpty else { throw RPCError.invalid("respond needs a session and an approval.") }
        let approval = try? await RuntimeSessionsClient().approval(sessionId: sessionId, approvalId: approvalId)
        guard let ask = McpRespondConfirm.ask(arguments: arguments, approval: approval, botName: app.title) else {
            throw RPCError(code: -32000, message: "That approval is no longer pending.")
        }
        guard await host?.bridgeConfirm(ask) == true else { throw RPCError.declined }
        return try await McpAppRuntime.callTool(connectorId: app.serverId, name: McpRespondConfirm.tool, arguments: arguments)
    }

    private func isReadOnly(_ tool: String) async -> Bool {
        if readOnly == nil {
            readOnly = (try? await McpAppRuntime.readOnlyTools(connectorId: app.serverId)) ?? [:]
        }
        return readOnly?[tool] == true
    }

    // MARK: Host context

    private func hostContext() -> JSONValue {
        var context: [String: JSONValue] = [
            "theme": .string(webView.traitCollection.userInterfaceStyle == .dark ? "dark" : "light"),
            "displayMode": .string(host?.bridgeDisplayMode.rawValue ?? McpAppDisplayMode.inline.rawValue),
            "availableDisplayModes": .array([.string("inline"), .string("fullscreen")]),
            "containerDimensions": containerDimensions(),
            "locale": .string(Locale.current.identifier(.bcp47)),
            "timeZone": .string(TimeZone.current.identifier),
            "visible": .bool(host?.bridgeIsVisible ?? true),
            "platform": .string("mobile"),
            "userAgent": .string("allternit-ios"),
            "deviceCapabilities": .object(["touch": .bool(true), "hover": .bool(false)]),
        ]
        if app.isDeliveryApp { context["nativeDeliveryLocation"] = .bool(true); context["deliveryLaunch"] = .object(app.toolInput ?? [:]) }
        if let toolName = app.toolName {
            context["toolInfo"] = .object(["tool": .object([
                "name": .string(toolName),
                "inputSchema": .object(["type": .string("object")]),
            ])])
        }
        return .object(context)
    }

    private func containerDimensions() -> JSONValue {
        let size = host?.bridgeContainerSize ?? .zero
        return .object([
            "width": .number(Double(size.width.rounded())),
            "height": .number(Double(size.height.rounded())),
        ])
    }

    // MARK: Navigation (the View never navigates the main frame away)

    func webView(_ webView: WKWebView, decidePolicyFor navigationAction: WKNavigationAction) async -> WKNavigationActionPolicy {
        let url = navigationAction.request.url
        if navigationAction.targetFrame?.isMainFrame == false {
            // Sub-frames are limited by the CSP's frame-src.
            return .allow
        }
        if url == nil || url?.scheme == "about" { return .allow }
        #if DEBUG
        // The DEBUG fixture preview loads the card page with loadFileURL; that one navigation is ours.
        if let url, url.isFileURL, url.lastPathComponent == "runtime-card.v1.html", navigationAction.navigationType == .other,
           RuntimeCardGallery.isEnabled { return .allow }
        #endif
        if navigationAction.navigationType == .linkActivated, let link = AnswerLinks.https(url?.absoluteString) {
            let ask = McpAppAsk(question: "Open \(link.host ?? link.absoluteString)?", detail: String(link.absoluteString.prefix(1000)), allowLabel: "Open link")
            if await host?.bridgeConfirm(ask) == true { _ = await UIApplication.shared.open(link) }
        }
        return .cancel
    }

    func webView(_ webView: WKWebView, createWebViewWith configuration: WKWebViewConfiguration, for navigationAction: WKNavigationAction, windowFeatures: WKWindowFeatures) -> WKWebView? {
        nil
    }

    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        isInitialized = false
        host?.bridgeDidFail("This app stopped. Try again.")
    }

    // MARK: Helpers

    /// "update_issue" -> "update issue".
    /// The terminal id in `allternit://code/terminal/<id>[?rs=<runtimeSessionId>]`; nil for any other link.
    static func terminalLinkId(_ raw: String) -> String? {
        guard let parts = URLComponents(string: raw), parts.scheme?.lowercased() == "allternit", parts.host == "code" else { return nil }
        let path = parts.path
        guard path.hasPrefix("/terminal/") else { return nil }
        let id = String(path.dropFirst("/terminal/".count)).trimmingCharacters(in: CharacterSet(charactersIn: "/"))
        return id.isEmpty || id.contains("/") ? nil : id
    }

    /// The optional `title` query of a terminal link; nil when absent or blank.
    static func terminalLinkTitle(_ raw: String) -> String? {
        guard let items = URLComponents(string: raw)?.queryItems,
              let title = items.first(where: { $0.name == "title" })?.value?
                .trimmingCharacters(in: .whitespacesAndNewlines), !title.isEmpty else { return nil }
        return String(title.prefix(40))
    }

    static func toolLabel(_ name: String) -> String {
        let last = name.split(separator: "/").last.map(String.init) ?? name
        return last.replacingOccurrences(of: "_", with: " ")
    }

    /// Text blocks of an MCP content array (`ui/message`); other blocks are not sent.
    static func text(of content: JSONValue?) -> String {
        (content?.jArray ?? [])
            .compactMap { block -> String? in
                if let text = block.jString { return text }
                guard block.at("type")?.jString == "text" else { return nil }
                return block.at("text")?.jString
            }
            .filter { !$0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
            .joined(separator: "\n\n")
    }

    static func friendly(_ error: Error, _ fallback: String) -> String {
        let message = error.localizedDescription
        return message.isEmpty ? fallback : FriendlyErrorMessage.from(message)
    }

    /// Document-start shim. At top level `window.parent === window`, so the
    /// View's `window.parent.postMessage(rpc, "*")` lands here: JSON-RPC goes
    /// to native, anything else keeps the browser's own postMessage.
    /// Makes `navigator.geolocation` refuse. Used for every app except the first-party Delivery app.
    static let noGeolocation = """
    (function () {
      var denied = { code: 1, message: "Location is not allowed for this app.", PERMISSION_DENIED: 1, POSITION_UNAVAILABLE: 2, TIMEOUT: 3 };
      var geo = {
        getCurrentPosition: function (ok, fail) { if (fail) setTimeout(function () { fail(denied); }, 0); },
        watchPosition: function (ok, fail) { if (fail) setTimeout(function () { fail(denied); }, 0); return 0; },
        clearWatch: function () {}
      };
      try { Object.defineProperty(navigator, "geolocation", { value: geo, configurable: false }); } catch (e) {}
    })();
    """

    static let shim = """
    (function () {
      if (window.__allternitMcpHost) return;
      var handlers = window.webkit && window.webkit.messageHandlers;
      var handler = handlers && handlers.\(handlerName);
      if (!handler) return;
      var nativePost = window.postMessage.bind(window);
      window.postMessage = function (message, targetOrigin, transfer) {
        if (message && typeof message === "object" && message.jsonrpc === "2.0") {
          try { handler.postMessage(JSON.stringify(message)); } catch (e) {}
          return;
        }
        return nativePost(message, targetOrigin === undefined ? "*" : targetOrigin, transfer);
      };
      Object.defineProperty(window, "__allternitMcpHost", {
        value: Object.freeze({
          deliver: function (json) {
            var data;
            try { data = JSON.parse(json); } catch (e) { return; }
            window.dispatchEvent(new MessageEvent("message", { data: data, source: window, origin: "null" }));
          }
        }),
        configurable: false,
        writable: false
      });
    })();
    """
}

/// Holds the bridge weakly: `WKUserContentController` retains its handlers.
@MainActor
private final class McpAppMessageProxy: NSObject, WKScriptMessageHandler {
    weak var bridge: McpAppBridge?

    func userContentController(_ userContentController: WKUserContentController, didReceive message: WKScriptMessage) {
        guard message.frameInfo.isMainFrame, let body = message.body as? String else { return }
        bridge?.receive(body)
    }
}
