import SwiftUI

/// Platform modes, mirroring the web shell's `AppMode`
/// (surfaces/ai.allternit.com/src/shell/ModeSwitcher.tsx:24-70).
///
/// `design` is skipped on iOS — on the web it opens an external window.
/// This is the session-stamping / theme mode. The visible switcher is the
/// mode orb over `ShellMode.pickable` (Home · Code · ACI), which maps onto
/// these. Cowork is a composer-level toggle inside Chats
/// (BottomDock.tsx ChatCoworkToggle), not a dial mode.
enum AppMode: String, CaseIterable, Sendable {
    case chat
    case cowork
    case code
    case browser

    /// `origin_surface` value sent on session create — matches the raw
    /// value the web's mode-session-store uses (mode-session-store.ts:738).
    var originSurface: String { rawValue }

    var label: String {
        switch self {
        case .chat: return "Chat"
        case .cowork: return "Cowork"
        case .code: return "Code"
        case .browser: return "ACI"
        }
    }

    /// Mode-aware theme (accent / soft / glow / icon) — see ModeTheme.swift.
    var theme: ModeTheme { ModeTheme(mode: self) }
}

/// The phone shell's scopes. Each picks the drawer's rail, wordmark and
/// recents and opens its root surface. `AppMode` stays the session-stamping /
/// theme enum underneath (Bots stamps no surface of its own).
///
/// Shell IA 2026-12-04 (handoffs/shell-ia-2026-12-04/DECISIONS.md "Modes"):
/// the orb and hub pick only Home · Code · ACI (`pickable`, = ShellIA.shellModes).
/// `bots` stays as the scope of the Bots rail (opened from the A://BOTS row,
/// `AppModeStore.botsRail`); it is never a mode the user picks.
enum ShellMode: String, CaseIterable, Sendable {
    case home, bots, code, aci

    /// The shell modes, in order (contract `SHELL_MODES`). The switcher lists `switcherModes`.
    static let pickable: [ShellMode] = ShellIA.shellModes.compactMap { ShellMode(rawValue: $0.rawValue) }

    /// False for `bots`: the Bots rail is not a mode.
    var isPickable: Bool { self != .bots }

    /// What the mode switcher (orb pill, hub bar) lists: Home · Code (Eoj 12-05,
    /// Desktop SWITCHER_MODES). Bots and ACI stay modes; reach them from the
    /// drawer's Bots and ACI rows. The collapsed orb still shows the current
    /// mode's glyph, ACI and Bots included.
    static let switcherModes: [ShellMode] = [.home, .code, .bots, .aci]

    var label: String {
        switch self {
        case .home: return "Home"
        case .bots: return "Bots"
        case .code: return "Code"
        case .aci: return "ACI"
        }
    }

    /// The custom glyph this mode draws (ModeGlyphView in AnimatedGlyph.swift,
    /// from glyphs-mode.json). No SF Symbol: Home, Bots, Code and ACI are
    /// Allternit's own marks, same as web ModeGlyph.tsx.
    var glyph: ModeGlyphKind {
        switch self {
        case .home: return .home
        case .bots: return .bots
        case .code: return .code
        case .aci: return .aci
        }
    }

    /// Glyph id ("glyph.home"), not an SF Symbol name. Draw with `ModeGlyphView(kind: glyph)`.
    var icon: String { "glyph.\(rawValue)" }

    /// The root section a mode opens on (phone-nav.ts MODE_SECTION).
    var rootTab: ModeBarItem {
        switch self {
        case .home: return .chats
        case .bots: return .agents
        case .code: return .code
        case .aci: return .aci
        }
    }

    /// The session-stamping mode underneath. Bots keeps chat (bot threads
    /// are chats with an `agent_id`).
    var appMode: AppMode {
        switch self {
        case .home, .bots: return .chat
        case .code: return .code
        case .aci: return .browser
        }
    }

    /// The mode's word, drawn alone in the pixel letters (PhoneDrawer WORDMARK_SUFFIX);
    /// Code shows the gizzi code mark instead.
    var wordmarkSuffix: String? {
        switch self {
        case .home, .code: return nil
        case .bots: return "BOTS"
        case .aci: return "ACI"
        }
    }

    /// Accent used for the active dial and highlights.
    var accent: Color {
        switch self {
        case .home: return Theme.accentChat
        case .bots: return Theme.accentCowork
        case .code: return Theme.accentCode
        case .aci: return Theme.accentBrowser
        }
    }

    /// The mode a section belongs to (phone-nav.ts SECTION_MODE); nil for
    /// shared sections (Projects, Artifacts, …) that keep the current mode.
    static func owner(of tab: ModeBarItem) -> ShellMode? {
        switch tab {
        case .chats, .tasks: return .home
        case .agents: return .bots
        case .code: return .code
        case .aci: return .aci
        case .projects, .artifacts, .automation, .customize, .models: return nil
        }
    }
}

/// App-wide mode state, injected from AllternitApp as an @EnvironmentObject.
///
/// Persists to UserDefaults under the same key the web uses in localStorage
/// ("allternit-platform-mode", ModeSwitcher.tsx:73), so the contract stays
/// recognizable across surfaces.
///
/// Shell state is `{ pickedMode: home|code|aci, botsRail }` (Shell IA PLAN.md
/// decision 1). `shellMode` is the scope everything else reads: `.bots` while
/// the Bots rail is open, else the picked mode.
@MainActor
final class AppModeStore: ObservableObject {
    static let storageKey = "allternit-platform-mode"
    static let shellStorageKey = "allternit-phone-mode"
    /// Bots rail open (contract SHELL_KEYS bots-open).
    static let botsRailStorageKey = ShellIA.Keys.botsOpen

    /// Where the store reads and writes (`.standard` in the app).
    private let defaults: UserDefaults

    @Published var mode: AppMode {
        didSet {
            defaults.set(mode.rawValue, forKey: Self.storageKey)
        }
    }

    /// The mode the orb picked (Home · Code · ACI, never `.bots`). The Bots
    /// rail opens over it; closing the rail comes back to it.
    @Published private(set) var pickedMode: ShellMode {
        didSet {
            defaults.set(pickedMode.rawValue, forKey: Self.shellStorageKey)
        }
    }

    /// The Bots rail is open: the drawer shows BotsDrawerRail, the content
    /// pane the Bots root, and the orb lights no mode.
    @Published private(set) var botsRail: Bool {
        didSet {
            defaults.set(botsRail, forKey: Self.botsRailStorageKey)
        }
    }

    /// The scope the drawer, wordmark, recents and New pill follow: `.bots`
    /// while the Bots rail is open, else the picked mode.
    var shellMode: ShellMode { botsRail ? .bots : pickedMode }

    /// The section whose surface fills the content pane. Mode roots
    /// (Chats / Bots / Code / ACI) track `shellMode`; Projects, Artifacts,
    /// Automation Tasks and Models are shared drawer sections layered on
    /// top (the mode — and so recents, accent and session stamping — stays
    /// wherever it was).
    @Published var activeTab: ModeBarItem

    /// Which sub-surface the Automation Tasks tab shows: cron jobs
    /// (`/v1/cron`, Phase 1), routines (`/v1/automations/routines`, Phase 2),
    /// or loops (`/v1/automations/loops`, Phase 3). All three list views
    /// read/write this via a shared segmented control so any one is
    /// reachable from the same tab rather than needing a separate nav item.
    @Published var automationKind: AutomationKind = .overview

    // An embedded Code screen starts in Code without changing the saved shell mode.
    // Its own defaults suite, so mode changes inside the embedded screen never
    // overwrite the saved shell mode the app opens with.
    init(embeddedMode: ShellMode) {
        self.defaults = UserDefaults(suiteName: "com.allternit.embedded-shell") ?? UserDefaults()
        self.pickedMode = embeddedMode == .bots ? .home : embeddedMode
        self.botsRail = embeddedMode == .bots
        self.mode = embeddedMode.appMode
        self.activeTab = embeddedMode.rootTab
    }

    init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        let picked: ShellMode
        let rail: Bool
        if launchArgumentEnabled("chat") {
            picked = .home; rail = false
        } else if launchArgumentEnabled("code") {
            picked = .code; rail = false
        } else if launchArgumentEnabled("browser") || launchArgumentEnabled("open-aci") {
            picked = .aci; rail = false
        } else if launchArgumentEnabled("bots") || launchArgumentEnabled("open-bots") || launchArgumentEnabled("open-bot-detail") {
            // Shell IA decision 2: what used to open Bots mode opens Home with the Bots rail.
            picked = .home; rail = true
        } else if let raw = defaults.string(forKey: Self.shellStorageKey), let saved = Self.migratedShellMode(raw) {
            picked = saved.picked
            rail = saved.botsRail || defaults.bool(forKey: Self.botsRailStorageKey)
            if saved.migrated {
                // Write the migrated value back once; the next launch reads it plainly.
                defaults.set(picked.rawValue, forKey: Self.shellStorageKey)
                defaults.set(true, forKey: Self.botsRailStorageKey)
            }
        } else {
            // Pre-shell installs saved only the AppMode; map it across.
            switch defaults.string(forKey: Self.storageKey).flatMap(AppMode.init(rawValue:)) {
            case .code: picked = .code
            case .browser: picked = .aci
            default: picked = .home
            }
            rail = false
        }
        self.pickedMode = picked
        self.botsRail = rail
        let scope: ShellMode = rail ? .bots : picked
        self.mode = scope.appMode
        self.activeTab = scope.rootTab
        #if DEBUG
        // `-open-tab models` (DEBUG): open a section at launch, for screenshots and
        // Maestro flow 07. launchArgumentValue also covers `-open-tab=models`.
        if let raw = launchArgumentValue("open-tab") ?? defaults.string(forKey: "open-tab"),
           let item = ModeBarItem(rawValue: raw) { self.activeTab = item }
        #endif
    }

    /// A saved shell mode, migrated (Shell IA decision 2): a stored
    /// `bots`/`Bots`/`bot` becomes Home with the Bots rail. nil = unreadable.
    nonisolated static func migratedShellMode(_ raw: String) -> (picked: ShellMode, botsRail: Bool, migrated: Bool)? {
        switch raw.lowercased() {
        case "bots", "bot": return (.home, true, true)
        default:
            guard let mode = ShellMode(rawValue: raw), mode.isPickable else { return nil }
            return (mode, false, false)
        }
    }

    /// Orb / hub: pick a mode and open its root section. Leaves the Bots rail.
    /// Picking any mode, the current one included, lands on that mode's root:
    /// the shell clears its open session, artifact and overview on `.shellModeReset`.
    /// A legacy `.bots` pick (`-shell-mode bots`) opens Home with the Bots rail.
    func setShellMode(_ next: ShellMode) {
        guard next.isPickable else {
            openBotsRail(over: .home)
            return
        }
        pickedMode = next
        if botsRail { botsRail = false }
        activeTab = next.rootTab
        if mode != next.appMode { mode = next.appMode }
        NotificationCenter.default.post(name: .shellModeReset, object: nil)
    }

    /// The A://BOTS row: open the Bots rail and the Bots root, over the
    /// picked mode (or `over`, for links that used to open Bots mode). The orb
    /// lights no mode while it is open.
    func openBotsRail(over base: ShellMode? = nil) {
        if let base, base.isPickable { pickedMode = base }
        botsRail = true
        activeTab = ShellMode.bots.rootTab
        if mode != ShellMode.bots.appMode { mode = ShellMode.bots.appMode }
        NotificationCenter.default.post(name: .shellModeReset, object: nil)
    }

    /// Close the Bots rail and go back to the picked mode's root.
    func closeBotsRail() {
        guard botsRail else { return }
        setShellMode(pickedMode)
    }

    /// Open a section. A mode's own section (Chats, Code, ACI) moves the
    /// orb to that mode and leaves the Bots rail; the Bots root (`.agents`,
    /// used by links, settings and the old Bots entries) opens the Bots rail
    /// over Home (Shell IA decision 2); shared sections keep the current
    /// scope. Chats always lands on plain chat (cowork is a composer toggle).
    func selectBarItem(_ item: ModeBarItem) {
        activeTab = item
        guard let owner = ShellMode.owner(of: item) else { return }
        if owner.isPickable {
            pickedMode = owner
            if botsRail { botsRail = false }
        } else if !botsRail {
            pickedMode = .home
            botsRail = true
        }
        if mode != owner.appMode { mode = owner.appMode }
    }
}

/// The sections the content pane can show: the four mode roots plus the
/// drawer's shared sections. `agents` is the Bots root (the case name stays
/// for existing callers).
enum ModeBarItem: String, CaseIterable {
    case chats, projects, artifacts, agents, automation, customize, tasks, models, code, aci

    var label: String {
        switch self {
        case .chats: return "Chats"
        case .projects: return "Projects"
        case .artifacts: return "Artifacts"
        case .agents: return "Bots"
        case .automation: return "Automation Tasks"
        case .customize: return "Catalog"
        case .tasks: return "Tasks"
        case .models: return "Models"
        case .code: return "Code"
        case .aci: return "ACI"
        }
    }

    /// SF Symbols standing in for the web's Phosphor icons.
    var icon: String {
        switch self {
        case .chats: return "bubble.left"
        case .projects: return "folder"
        case .artifacts: return "archivebox"
        case .agents: return "cpu"
        case .automation: return "clock.arrow.circlepath"
        case .customize: return "slider.horizontal.3"
        case .tasks: return "checklist"
        case .models: return "brain.head.profile"
        case .code: return "terminal"
        case .aci: return "globe"
        }
    }

    /// The section a launch-time `AppMode` lands on: cowork lives inside
    /// Chats; code/ACI map to themselves.
    static func tab(for mode: AppMode) -> ModeBarItem {
        switch mode {
        case .chat, .cowork: return .chats
        case .code: return .code
        case .browser: return .aci
        }
    }
}

/// The sub-surfaces of the Automation Tasks tab (`ModeBarItem.automation`).
enum AutomationKind: String, CaseIterable {
    case overview = "Overview"
    case cron = "Cron"
    case routines = "Routines"
    case loops = "Loops"
}

extension Notification.Name {
    /// Posted by `AppModeStore.setShellMode`; WorkspaceShell clears pushed pages.
    static let shellModeReset = Notification.Name("com.allternit.shellModeReset")
}
