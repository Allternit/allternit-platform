import Foundation

/// ACI's own screens: ACI home (Shell IA 12-04: the start page and console
/// with every view), the computer agent's browser, the paired computers and
/// ACI extensions (MCP Apps lives in Catalog). The drawer's ACI list and ACI
/// home pick one; the screen itself shows no tab strip.
enum ACITab: String, CaseIterable, Sendable {
    case home
    case agent
    case computers
    case extensions
}

/// Which ACI view is showing, shared by the drawer rail and `ACITabView`
/// (phone-nav.ts `aciTab` / `setAciTab` / `openTeach`).
@MainActor
final class ACINavStore: ObservableObject {
    static let shared = ACINavStore()

    @Published var tab: ACITab = .home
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

    /// Teach full screen over the ACI screen on show (ACI home from the home
    /// card or the drawer list).
    func openTeach() {
        isTeachOpen = true
    }

    /// ACI home, nothing over it. Picking ACI on the mode switcher lands here,
    /// from another ACI page too (item 60).
    func goHome() {
        if tab != .home { tab = .home }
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
