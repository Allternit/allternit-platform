#if DEBUG
import SwiftUI
import WebKit

/// DEBUG preview of the vendor bot cards, with no signed-in session. Compiled out of Release.
///
///   -RuntimeCardFixture grok-bot:paused      one card (vendor[:state]); vendors: grok-bot, claude-duet, chatgpt-dots, meta-muse.
///                                            No state = the main card (a pending approval). States are the fixture's
///                                            `stateExamples` keys (connect_not_connected, paused, blocked_adapter_drift, ...).
///   -RuntimeCardFixture at-picker            the @ picker on its Runtimes tab, seeded with the four vendor bot runtimes.
///   -RuntimeCardConfirm 1                    also open the native confirm for the pending approval.
///   -RuntimeCardAvatar grok-carry/orbik      override the avatar choice (official | fighter | <packId>/<spriteId>).
///   -RuntimeCardTheme dark                   light (default) or dark.
///   -TasksFixture board|needs|bybot          the Tasks screen on `team-board.json`.
enum RuntimeCardGallery {
    enum Mode {
        case card(vendor: String, state: String?)
        case atPicker
        case tasks(TasksBoardView)
    }

    static var mode: Mode? {
        if let tasks = launchArgumentValue("TasksFixture") {
            switch tasks {
            case "needs": return .tasks(.needsYou)
            case "bybot": return .tasks(.byBot)
            default: return .tasks(.board)
            }
        }
        guard let spec = launchArgumentValue("RuntimeCardFixture"), !spec.isEmpty else { return nil }
        if spec == "at-picker" { return .atPicker }
        let parts = spec.split(separator: ":", maxSplits: 1).map(String.init)
        return .card(vendor: parts[0], state: parts.count > 1 ? parts[1] : nil)
    }

    static var isEnabled: Bool { mode != nil }
    static var theme: String { launchArgumentValue("RuntimeCardTheme") == "dark" ? "dark" : "light" }

    /// The board fixture's `board` object, as the route would return it.
    static var teamBoardData: Data? {
        guard let root = object(RuntimeCardGalleryData.teamBoard), let board = root["board"] else { return nil }
        return try? JSONSerialization.data(withJSONObject: board)
    }

    /// Set when the Tasks screen is previewed, so it starts on the asked view.
    static var tasksView: TasksBoardView? {
        if case .tasks(let view)? = mode { return view }
        return nil
    }

    private static func object(_ json: String) -> [String: Any]? {
        (try? JSONSerialization.jsonObject(with: Data(json.utf8))) as? [String: Any]
    }

    private static func vendorJSON(_ vendor: String) -> String {
        switch vendor {
        case "claude-duet": return RuntimeCardGalleryData.claudeDuet
        case "chatgpt-dots": return RuntimeCardGalleryData.chatgptDots
        case "meta-muse": return RuntimeCardGalleryData.metaMuse
        default: return RuntimeCardGalleryData.grokBot
        }
    }

    /// `{ session, runtime, events }` for one vendor and state, the shape the card's dev hook reads.
    static func fixture(vendor: String, state: String?) -> [String: Any] {
        guard var root = object(vendorJSON(vendor)) else { return [:] }
        var session = root["session"] as? [String: Any] ?? [:]
        var events = root["events"] as? [String: Any] ?? [:]
        if let state, let example = (root["stateExamples"] as? [String: Any])?[state] as? [String: Any] {
            session = example
            events["state"] = example["state"] ?? events["state"]
            for key in ["connect", "pause", "block", "window"] { events[key] = example[key] ?? NSNull() }
            if example["state"] as? String != "needs_approval" && example["state"] as? String != "live" {
                // Connect, paused, blocked and connecting cards read the session object, not an old transcript.
                if example["state"] as? String == "connect" || example["state"] as? String == "connecting" { events["items"] = [] }
            }
        }
        if let avatar = launchArgumentValue("RuntimeCardAvatar") {
            session["avatar"] = ["choice": avatar, "badge": avatar != "official"]
        }
        root["session"] = session
        root["events"] = events
        var out: [String: Any] = ["session": session, "runtime": root["runtime"] ?? [:], "events": events]
        if let anchor = session["anchorSeq"] { out["anchorSeq"] = anchor }
        return out
    }

    // MARK: Web view loading (used by McpAppBridge in DEBUG)

    struct Load {
        let url: URL
        let directory: URL
        let script: String
    }

    /// The bundled card page and its fixture, when this card is the previewed one.
    static func load(for app: AnswerAppRegion) -> Load? {
        guard case .card(let vendor, let state)? = mode, app.resourceUri.hasSuffix("runtime-card.v1.html") else { return nil }
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent("runtime-card-fixture", isDirectory: true)
        let file = directory.appendingPathComponent("runtime-card.v1.html")
        try? FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        try? RuntimeCardGalleryData.html.write(to: file, atomically: true, encoding: .utf8)
        // loadFileURL drops a query string, so the page's ?fixture=1 is set by the script before it runs.
        guard let data = try? JSONSerialization.data(withJSONObject: fixture(vendor: vendor, state: state)),
              let json = String(data: data, encoding: .utf8) else { return nil }
        let script = "history.replaceState(null, '', '?fixture=1&theme=\(theme)'); window.__RUNTIME_CARD_FIXTURE__ = \(json);"
        return Load(url: file, directory: directory, script: script)
    }

    // MARK: Console forwarding (DEBUG)

    private final class ConsoleHandler: NSObject, WKScriptMessageHandler {
        nonisolated func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage) {
            print("[card-js] \(message.body)")
        }
    }
    @MainActor private static let consoleHandler = ConsoleHandler()

    /// Forwards the page's console output, window.onerror and unhandled rejections to `print`.
    @MainActor static func installConsoleForwarder(_ controller: WKUserContentController) {
        controller.removeScriptMessageHandler(forName: "allternitDbg")
        controller.add(consoleHandler, name: "allternitDbg")
        let source = """
        (function(){function p(k,a){try{webkit.messageHandlers.allternitDbg.postMessage(k+': '+Array.prototype.map.call(a,function(x){return x&&x.stack?x.stack:String(x)}).join(' '))}catch(e){}}
        ['log','warn','error'].forEach(function(k){var o=console[k];console[k]=function(){p(k,arguments);o.apply(console,arguments)}});
        window.addEventListener('error',function(e){p('onerror',[e.message+' @'+e.lineno+':'+e.colno])});
        window.addEventListener('unhandledrejection',function(e){p('rejection',[e.reason])});})();
        """
        controller.addUserScript(WKUserScript(source: source, injectionTime: .atDocumentStart, forMainFrameOnly: true))
    }

    // MARK: Registry for the @ picker

    /// The four vendor bot runtimes (from the fixtures) plus one CLI runtime, as the registry returns them.
    static func registryBody() -> RuntimesBody? {
        var runtimes: [[String: Any]] = []
        for json in [RuntimeCardGalleryData.grokBot, RuntimeCardGalleryData.claudeDuet, RuntimeCardGalleryData.chatgptDots, RuntimeCardGalleryData.metaMuse] {
            if let runtime = object(json)?["runtime"] as? [String: Any] { runtimes.append(runtime) }
        }
        let body: [String: Any] = ["version": 1, "runtimes": runtimes]
        guard let data = try? JSONSerialization.data(withJSONObject: body) else { return nil }
        return try? JSONDecoder().decode(RuntimesBody.self, from: data)
    }
}

/// The root view while a fixture is previewed.
struct RuntimeCardGalleryView: View {
    @StateObject private var modeStore = AppModeStore()

    var body: some View {
        Group {
            switch RuntimeCardGallery.mode {
            case .card(let vendor, let state)?:
                RuntimeCardFixtureScreen(vendor: vendor, state: state)
            case .atPicker?:
                AtPickerFixtureScreen()
            case .tasks?:
                TasksBoardScreen(isSidebarOpen: .constant(false))
                    .environmentObject(modeStore)
            case nil:
                EmptyView()
            }
        }
        .preferredColorScheme(RuntimeCardGallery.theme == "dark" ? .dark : .light)
    }
}

private struct RuntimeCardFixtureScreen: View {
    @StateObject private var state: AnswerCardState
    private let avatarChoice: String?
    private let runtimeId: String
    private let ask: McpAppAsk?

    init(vendor: String, state fixtureState: String?) {
        let fixture = RuntimeCardGallery.fixture(vendor: vendor, state: fixtureState)
        let session = fixture["session"] as? [String: Any] ?? [:]
        let runtimeId = session["runtimeId"] as? String ?? vendor
        let pack = (session["gateway"] as? [String: Any])?["pack"] as? String
        let name = session["name"] as? String ?? "Bot"
        let app = AnswerAppRegion(
            serverId: AnswerAppRegion.runtimesConnectorId,
            resourceUri: "ui://allternit/runtime-card.v1.html",
            title: name,
            toolName: "open_runtime_session",
            toolInput: [:],
            height: 360,
            runtimeId: VendorBotIdentity.logoId(runtimeId: runtimeId, pack: pack)
        )
        let card = AnswerCardEnvelope(template: "runtime-card", title: name, payload: .other, app: app)
        _state = StateObject(wrappedValue: AnswerCardState(card: card))
        self.runtimeId = runtimeId
        self.avatarChoice = (session["avatar"] as? [String: Any])?["choice"] as? String
        // The confirm the card's approval button raises: built from the pending approval item, like the real one.
        let items = (fixture["events"] as? [String: Any])?["items"] as? [[String: Any]] ?? []
        if launchArgumentEnabled("RuntimeCardConfirm"),
           let item = items.first(where: { $0["kind"] as? String == "approval" && $0["status"] as? String == "pending" }),
           let data = try? JSONSerialization.data(withJSONObject: item),
           let decoded = try? JSONDecoder().decode(DebugApproval.self, from: data) {
            self.ask = McpRespondConfirm.ask(
                arguments: ["optionId": .string(decoded.options.first?.id ?? "")],
                approval: RuntimeSessionApproval(
                    approvalId: decoded.approvalId, variant: decoded.variant, title: decoded.title,
                    detail: decoded.detail, what: decoded.what, options: decoded.options, status: decoded.status),
                botName: name)
        } else {
            self.ask = nil
        }
    }

    private struct DebugApproval: Decodable {
        var approvalId: String
        var variant: String?
        var title: String?
        var detail: String?
        var what: String?
        var options: [RuntimeSessionApproval.Option]
        var status: String?
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 8) {
                if let app = state.app {
                    McpAppRegionView(controller: app)
                }
                AnswerCardFoot(state: state)
            }
            .padding(.horizontal, 16)
            .padding(.top, 12)
            .frame(maxWidth: 640)
            .frame(maxWidth: .infinity)
        }
        .background(Color("BgPrimary").ignoresSafeArea())
        .onAppear { state.app?.setAvatarChoice(avatarChoice, runtimeId: runtimeId) }
        .task {
            guard let ask else { return }
            try? await Task.sleep(nanoseconds: 1_500_000_000)
            _ = await state.confirm(ask)
        }
    }
}

private struct AtPickerFixtureScreen: View {
    init() {
        if let body = RuntimeCardGallery.registryBody() { RuntimeRegistryStore.shared.debugSeed(body) }
    }

    var body: some View {
        VStack {
            Spacer()
            AtMentionPicker(query: "", onPick: { _ in }, initialTab: .runtimes)
                .padding(.horizontal, 12)
                .frame(maxWidth: 560)
            Text("@")
                .font(.system(size: 16))
                .foregroundColor(Color("TextSecondary"))
                .frame(maxWidth: .infinity, minHeight: 52, alignment: .leading)
                .padding(.horizontal, 20)
                .background(Color("BgPanel"), in: RoundedRectangle(cornerRadius: 26, style: .continuous))
                .padding(.horizontal, 12)
                .padding(.bottom, 12)
        }
        .background(Color("BgPrimary").ignoresSafeArea())
    }
}
#endif
