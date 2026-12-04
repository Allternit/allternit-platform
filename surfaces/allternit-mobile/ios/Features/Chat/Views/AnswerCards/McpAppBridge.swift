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
}

/// One MCP App View in one `WKWebView`. The web view is created once and only
/// ever moves (card slot <-> sheet); it is never recreated or scaled.
@MainActor
final class McpAppBridge: NSObject, WKNavigationDelegate, WKUIDelegate {
    static let handlerName = "allternitMcpApp"
    static let latestProtocolVersion = "2026-01-26"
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
        loadTask = Task { [weak self] in
            do {
                let resource = try await McpAppRuntime.readResource(connectorId: app.serverId, uri: app.resourceUri)
                guard !Task.isCancelled, let self else { return }
                let document = McpAppCSP.document(html: resource.html, csp: McpAppCSP.build(resource.csp))
                self.webView.loadHTMLString(document, baseURL: nil)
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
    private var contextKey: String { "\(app.serverId)|\(app.resourceUri)|\(ObjectIdentifier(self).hashValue)" }

    func teardown() {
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
            // Every write asks first; only a tool the server marks read-only runs straight away.
            if !(await isReadOnly(name)) {
                let allowed = await host?.bridgeConfirm(McpAppAsk(question: "Allow \(app.title) to run \(Self.toolLabel(name))?")) ?? false
                guard allowed else { throw RPCError.declined }
            }
            return try await McpAppRuntime.callTool(connectorId: app.serverId, name: name, arguments: params?.at("arguments")?.jObject)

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

        case "ui/open-link":
            // The built-in runtime card's terminal link is handled in-app: no Allow, no Safari.
            if app.isFirstParty, let raw = params?.at("url")?.jString, let id = Self.terminalLinkId(raw) {
                // Optional `?title=Claude%20Code` names the Code tab; old links have none.
                DeepLinkRouter.shared.pendingLiveTitle = Self.terminalLinkTitle(raw)
                guard host?.bridgeOpenTerminal(id) == true else { return .object(["isError": .bool(true)]) }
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
            "platform": .string("mobile"),
            "userAgent": .string("allternit-ios"),
            "deviceCapabilities": .object(["touch": .bool(true), "hover": .bool(false)]),
        ]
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
