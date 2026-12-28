import SwiftUI
import WebKit

/// The 3D office: one page from 3dfacility.allternit.com, kept while you go
/// back and forth between it and the company's pages, and let go after five
/// minutes out of sight (it holds a lot of memory).
///
/// The 3D page only talks to a page around it, so a small host page (served as
/// https://ai.allternit.com, an origin it accepts) frames it and passes
/// messages on. Both directions name the frame's own origin.
@MainActor
final class OfficeTower: NSObject, ObservableObject {
    static let shared = OfficeTower()
    #if DEBUG
    /// `-office-3d-origin http://127.0.0.1:5199`: a 3D page from this Mac, in the Simulator.
    static let origin = UserDefaults.standard.string(forKey: "office-3d-origin") ?? "https://3dfacility.allternit.com"
    private static let host = URL(string: origin.hasPrefix("https:") ? "https://ai.allternit.com/office-host" : "http://localhost/office-host")!
    #else
    static let origin = "https://3dfacility.allternit.com"
    private static let host = URL(string: "https://ai.allternit.com/office-host")!
    #endif
    /// How long it is kept out of sight.
    private static let keep: Duration = .seconds(5 * 60)

    enum State: Equatable {
        case off, loading, ready
        /// The 3D page that is live can't show the company yet.
        case updating
        case failed
    }

    @Published private(set) var state = State.off
    /// The page, while there is one. `OfficeTowerPage` puts it on screen.
    @Published private(set) var web: WKWebView?
    /// Opens a native screen 3D asked for.
    var open: (BotRoute) -> Void = { _ in }

    private var shown = false
    private var account: String?
    private var leaving: Task<Void, Never>?
    private var leftAt: Date?
    private var patience: Task<Void, Never>?
    private var feed: CompanyJSON?
    private var roster: CompanyJSON?
    /// What this page was sent last. An id 3D sends back has to be in it.
    private var sent: CompanyJSON?
    private var sentRoster: CompanyJSON?
    private var version = 0
    private var place = OfficePlace.lobby
    private var goes = 0
    private var went = false

    // MARK: On and off the screen

    func show(account: String, dark: Bool) {
        leaving?.cancel()
        // The phone may have slept through the wait.
        if self.account != account || leftAt.map({ Date().timeIntervalSince($0) > 5 * 60 }) == true { drop() }
        self.account = account
        leftAt = nil
        shown = true
        guard web != nil else { return load(dark: dark) }
        post(.make([("type", .string("company-show")), ("shown", .bool(true))]))
        flush()
    }

    func hide() {
        guard shown else { return }
        shown = false
        guard web != nil else { return }
        // Still loading, or the wrong page: nothing worth keeping.
        guard state == .ready else { return drop() }
        post(.make([("type", .string("company-show")), ("shown", .bool(false))]))
        leftAt = Date()
        leaving?.cancel()
        leaving = Task { [weak self] in
            try? await Task.sleep(for: Self.keep)
            guard !Task.isCancelled else { return }
            self?.drop()
        }
    }

    func retry(dark: Bool) {
        drop()
        if shown { load(dark: dark) }
    }

    /// Lets the page go, with everything it was told. Also when the person signs out.
    func drop() {
        leaving?.cancel()
        patience?.cancel()
        web?.stopLoading()
        web?.configuration.userContentController.removeScriptMessageHandler(forName: "office")
        web?.removeFromSuperview()
        (web, sent, sentRoster, leftAt, went) = (nil, nil, nil, nil, false)
        if state != .off { state = .off }
    }

    /// Sign-out or another person: nothing of this company stays, not even what was waiting to be sent.
    func forget() {
        drop()
        (feed, roster, place, account) = (nil, nil, .lobby, nil)
    }

    // MARK: To 3D

    /// Where to be in the 3D office. The newest one wins, also while it loads.
    func go(_ place: OfficePlace) {
        self.place = place
        went = false
        flush()
    }

    func send(feed: CompanyJSON, roster: CompanyJSON) {
        (self.feed, self.roster) = (feed, roster)
        flush()
    }

    /// Sends what changed, the company before the place in it.
    private func flush() {
        guard shown, state == .ready else { return }
        if let roster, roster != sentRoster {
            sentRoster = roster
            post(roster)
        }
        guard let feed else { return }
        if feed != sent {
            version += 1
            sent = feed
            var message = CompanyJSON.make([("type", .string("company")), ("version", .int(version))])
            for (key, value) in feed.fields.pairs { message[key] = value }
            post(message)
        }
        if !went {
            went = true
            goes += 1
            post(.make([("type", .string("company-go")), ("n", .int(goes)), ("place", place.json)]))
        }
    }

    private func post(_ message: CompanyJSON) {
        guard state == .ready else { return }
        // Two characters JSON allows and older JavaScript does not.
        let text = message.serialized.replacingOccurrences(of: "\u{2028}", with: "\\u2028").replacingOccurrences(of: "\u{2029}", with: "\\u2029")
        web?.evaluateJavaScript("window.feed(\(text))")
    }

    // MARK: The page

    private var visitorKey: String { "allternit.facility.visitor.\(account ?? "local")" }

    private func load(dark: Bool) {
        drop()
        let config = WKWebViewConfiguration()
        config.userContentController.add(self, name: "office")
        let web = WKWebView(frame: .zero, configuration: config)
        web.isOpaque = false
        web.backgroundColor = .clear
        web.scrollView.isScrollEnabled = false
        web.navigationDelegate = self
        // This app opens chats itself, so the page leaves hire and share off.
        let src = "\(Self.origin)/?embed=facility&look=next&actions=chat\(dark ? "&theme=dark" : "")"
        web.loadHTMLString(Self.page(src), baseURL: Self.host)
        self.web = web
        state = .loading
        patience = Task { [weak self] in
            // A cold 3D load on a slow phone can take a while (web: 25 s).
            try? await Task.sleep(for: .seconds(25))
            guard !Task.isCancelled, let self, self.state == .loading else { return }
            self.drop()
            self.state = .failed
        }
    }

    private static func page(_ src: String) -> String {
        """
        <!doctype html><html><head><meta name="viewport" content="width=device-width,initial-scale=1,maximum-scale=1">
        <style>html,body{margin:0;height:100%;background:transparent}iframe{border:0;width:100%;height:100%;display:block}</style></head>
        <body><iframe id="f" src="\(src)" allow="autoplay"></iframe><script>
        const f = document.getElementById('f'), O = '\(origin)', app = (m) => webkit.messageHandlers.office.postMessage(m);
        window.feed = (m) => f.contentWindow && f.contentWindow.postMessage(m, O);
        addEventListener('message', (e) => {
          if (e.origin !== O || e.source !== f.contentWindow || !e.data) return;
          const d = e.data;
          if ((d.type === 'allternit:facility:ready' && d.version === 1) || d.type === 'allternit:workspace:ready') app({ type: 'ready', caps: Array.isArray(d.caps) ? d.caps.filter((c) => typeof c === 'string').slice(0, 32) : [] });
          else if (d.type === 'allternit:facility:visitor' && d.version === 1) app({ type: 'visitor', visitor: d.visitor });
          else if (d.type === 'allternit:workspace:action' && typeof d.botId === 'string') app({ type: 'said', text: JSON.stringify({ type: 'company-action', action: 'open-bot', botId: d.botId }) });
          else if (d.type === 'company-action' || d.type === 'company-at') app({ type: 'said', text: JSON.stringify(d).slice(0, 20000) });
        });
        </script></body></html>
        """
    }

    fileprivate func ready(_ caps: [String]) {
        guard web != nil else { return }
        patience?.cancel()
        // Without these it could only show a sample company, so there is no page at all.
        guard caps.contains("company"), caps.contains("places") else {
            drop()
            state = .updating
            return
        }
        // A new ready message starts over: it was told nothing yet.
        (sent, sentRoster, went) = (nil, nil, false)
        state = .ready
        // Who walks around is kept by the app, never by the frame's own storage.
        let visitor = UserDefaults.standard.data(forKey: visitorKey).flatMap { String(data: $0, encoding: .utf8) } ?? "null"
        web?.evaluateJavaScript("window.feed({type:'allternit:facility:init',version:1,visitor:\(visitor)})")
        if !shown { post(.make([("type", .string("company-show")), ("shown", .bool(false))])) }
        flush()
    }

    fileprivate func heard(_ text: String) {
        guard state == .ready, shown, let data = try? CompanyJSON(parsing: text) else { return }
        switch OfficeWord(data, sent: sent) {
        case .open(let route)?: open(route)
        // A place that isn't there: a reload opens in the lobby, not on the same missing place again.
        case .arrived(let n, let ok)?: if n == goes, !ok { place = .lobby }
        case nil: break
        }
    }

    fileprivate func keepVisitor(_ visitor: [String: Any]) {
        guard state == .ready, let config = visitor["config"] as? [String: Any], config["name"] is String,
              let data = try? JSONSerialization.data(withJSONObject: visitor), data.count < 3_200_000 else { return }
        UserDefaults.standard.set(data, forKey: visitorKey)
    }
}

extension OfficeTower: WKScriptMessageHandler {
    func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage) {
        // Only the host page of the page we have now, which checked that the words came from our own 3D frame.
        guard message.webView === web, message.frameInfo.isMainFrame, message.frameInfo.securityOrigin.protocol == Self.host.scheme,
              message.frameInfo.securityOrigin.host == Self.host.host(), let body = message.body as? [String: Any] else { return }
        switch body["type"] as? String {
        case "ready": ready(body["caps"] as? [String] ?? [])
        case "visitor": if let visitor = body["visitor"] as? [String: Any] { keepVisitor(visitor) }
        case "said": if let text = body["text"] as? String { heard(text) }
        default: break
        }
    }
}

extension OfficeTower: WKNavigationDelegate {
    /// The host page never goes anywhere else, and its frame stays on our own 3D page.
    func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction) async -> WKNavigationActionPolicy {
        guard let url = action.request.url else { return .cancel }
        if action.targetFrame?.isMainFrame == true { return url == Self.host ? .allow : .cancel }
        return url.absoluteString.hasPrefix(Self.origin + "/") ? .allow : .cancel
    }

    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        guard webView === web else { return }
        drop()
        if shown { state = .failed }
    }
}

/// Puts the kept page on screen. The page belongs to `OfficeTower`, so taking this view away only takes it out of sight.
struct OfficeTowerPage: UIViewRepresentable {
    let web: WKWebView

    func makeUIView(context: Context) -> UIView { UIView() }

    func updateUIView(_ view: UIView, context: Context) {
        guard web.superview !== view else { return }
        web.frame = view.bounds
        web.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        view.addSubview(web)
    }
}
