import Foundation

/// ACI's three views — the web phone's `AciTab` (phone-nav.ts): the computer
/// agent, the paired computers and ACI extensions (MCP Apps lives in Catalog). The
/// drawer's ACI rail picks one; the screen itself shows no tab strip.
enum ACITab: String, CaseIterable, Sendable {
    case agent
    case computers
    case extensions
}

/// Which ACI view is showing, shared by the drawer rail and `ACITabView`
/// (phone-nav.ts `aciTab` / `setAciTab` / `openTeach`).
@MainActor
final class ACINavStore: ObservableObject {
    static let shared = ACINavStore()

    @Published var tab: ACITab = .agent
    /// Teach open full screen over ACI.
    @Published var isTeachOpen = false

    /// An agent tile the Computers pane should scroll to (a chat line's Open).
    @Published var focusRunId: String? = nil

    func open(_ tab: ACITab) {
        self.tab = tab
    }

    /// Chat line "Open": Computers, scrolled to that agent's tile.
    func focusAgent(runId: String) {
        tab = .computers
        focusRunId = runId
        NotificationCenter.default.post(name: .openComputerAgent, object: nil)
    }

    /// The drawer's Teach row: the Agent view with Teach over it.
    func openTeach() {
        tab = .agent
        isTeachOpen = true
    }

    /// ACI's home: the Agent view, nothing over it. Picking ACI on the mode
    /// switcher lands here, from another ACI page too (item 60).
    func goHome() {
        if tab != .agent { tab = .agent }
        if isTeachOpen { isTeachOpen = false }
    }
}

/// A suggestion shown until it's dismissed once (useOnceNudge.ts): same
/// storage key names as the PWA's localStorage.
enum ACIOnceNudge {
    static func key(_ name: String) -> String { "allternit-phone:nudge:\(name)" }

    static func seen(_ name: String) -> Bool {
        UserDefaults.standard.string(forKey: key(name)) == "1"
    }

    static func remember(_ name: String) {
        UserDefaults.standard.set("1", forKey: key(name))
    }
}

extension Notification.Name {
    /// Posted by `ACINavStore.focusAgent`; the shell switches to ACI.
    static let openComputerAgent = Notification.Name("allternit.openComputerAgent")
}
