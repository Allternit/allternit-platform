import SwiftUI

// Mode hub spec, iOS port of the frozen contract:
//   /Users/joe/Desktop/allternit-workspace/handoffs/composer-cleanup-2026-11-21/CONTRACT.md
//   (web source: allternit-ai src/shell/mode-hub/contract.ts). Changes after the
//   freeze need a main-session OK; edit CONTRACT.md first, then this file.
//
// I0 inventory: contract section -> existing iOS screen it opens.
// A section with "none" is hidden on iOS (no new screens). Today none is hidden.
//
// | Mode  | id            | Opens on iOS                                                    |
// |-------|---------------|-----------------------------------------------------------------|
// | Home  | recents       | ChatView (ModeBarItem.chats; recents are the drawer list)        |
// | Home  | projects      | ProjectsListView (.projects)                                    |
// | Home  | artifacts     | ArtifactsLibraryView (.artifacts)                               |
// | Home  | automation    | AutomationTasksPhoneView (.automation)                          |
// | Home  | meetings      | MeetingsView (sheet, as the drawer opens it); flag-gated         |
// | Home  | customize     | CustomizeScreen (.customize)                                    |
// | Home  | freeweights   | ModelsTabView + FreeweightsBrowseView (.models)                  |
// | Bots  | main-bot      | BotsModeRootView -> BotRoute.chat(botId, nil) / .page           |
// | Bots  | bots          | BotsModeRootView / BotLaunchpadView (.agents)                   |
// | Bots  | groups        | BotRoute.groups -> GroupChatView                                |
// | Bots  | office        | OfficeFloorView (Features/Office/Floor)                         |
// | Bots  | bot-projects  | BotRoute.project -> BotProjectPage                              |
// | Code  | sessions      | CodeModeView (.code)                                            |
// | Code  | code-projects | ProjectsListView (.projects)                                    |
// | Code  | code-artifacts| ArtifactsLibraryView (.artifacts)                               |
// | Code  | code-automation| AutomationTasksPhoneView (.automation)                         |
// | ACI   | computers     | ACIComputersPane (inside ACITabView, .aci)                      |
// | ACI   | extensions    | ACIExtensionsView (inside ACITabView)                           |
// | ACI   | teach         | TeachView (inside ACITabView)                                   |
//
// Sub-screens inside Bots and ACI are reached by the host (later step) through
// BotRoute / ACITabView's own destination; if a host cannot route to one, it
// falls back to the mode's root tab, never a new screen.
//
// The shell hosts Shelves. Only a hold on the mode orb opens it: the composer's
// orb, or ACI's floating orb (ACI has no composer). The drawer's orb is tap-only
// and opens the four-mode pill.
// Header New is removed; overview lists keep their bottom New action.

// MARK: - Modes

extension ShellMode {
    /// Contract id (web MODE_BUTTONS ids): chat, bot, code, browser.
    var hubId: String {
        switch self {
        case .home: return "chat"
        case .bots: return "bot"
        case .code: return "code"
        case .aci: return "browser"
        }
    }

    /// Label in the hub (contract "Modes": Home, Bots, Code, ACI).
    var hubLabel: String { label }

    /// Main item of the New orb (contract "New orb").
    var newMainLabel: String {
        switch self {
        case .home: return "New chat"
        case .code, .aci: return "New session"
        case .bots: return "New thread"
        }
    }
}

// MARK: - Sections

/// Where a hub section lands on iOS. `nil` target = hidden on iOS.
enum ModeHubTarget: Equatable, Sendable {
    case tab(ModeBarItem)
    case meetingsSheet
    case bots(BotsPart)
    case aci(ACIPart)

    enum BotsPart: String, Sendable { case mainBot, launchpad, groups, office, projects }
    enum ACIPart: String, Sendable { case computers, extensions, teach }

    /// The tab the host switches to first.
    var rootTab: ModeBarItem? {
        switch self {
        case .tab(let t): return t
        case .meetingsSheet: return nil
        case .bots: return .agents
        case .aci: return .aci
        }
    }
}

struct ModeHubSection: Identifiable, Equatable, Sendable {
    let id: String
    let mode: ShellMode
    let label: String
    let short: String
    /// Phosphor icon name from the contract.
    let phosphor: String
    /// SF Symbol used on iOS.
    let symbol: String
    /// "More" row text.
    let more: String
    /// Contract "Requires" (a feature flag name), nil when always available.
    let requires: String?
    /// nil = no existing iOS screen, section hidden.
    let target: ModeHubTarget?

    var isAvailableOnIOS: Bool { target != nil }
}

enum ModeHubSpec {
    static let sections: [ModeHubSection] = [
        // Home
        .init(id: "recents", mode: .home, label: "Recents", short: "Recents", phosphor: "ClockCounterClockwise", symbol: "clock.arrow.circlepath", more: "All chats", requires: nil, target: .tab(.chats)),
        .init(id: "projects", mode: .home, label: "Projects", short: "Projects", phosphor: "Folder", symbol: "folder", more: "All projects", requires: nil, target: .tab(.projects)),
        .init(id: "artifacts", mode: .home, label: "Artifacts", short: "Artifacts", phosphor: "Shapes", symbol: "square.on.circle", more: "All artifacts", requires: nil, target: .tab(.artifacts)),
        .init(id: "automation", mode: .home, label: "Automation Tasks", short: "Automations", phosphor: "Timer", symbol: "timer", more: "All tasks", requires: nil, target: .tab(.automation)),
        .init(id: "meetings", mode: .home, label: "Meetings", short: "Meetings", phosphor: "VideoCamera", symbol: "video", more: "Open Meetings", requires: "meetings", target: .meetingsSheet),
        .init(id: "customize", mode: .home, label: "Catalog", short: "Catalog", phosphor: "SlidersHorizontal", symbol: "slider.horizontal.3", more: "Open Catalog", requires: nil, target: .tab(.customize)),
        .init(id: "freeweights", mode: .home, label: "Freeweights Studio", short: "Freeweights", phosphor: "Barbell", symbol: "dumbbell", more: "Open Freeweights", requires: nil, target: .tab(.models)),
        // Bots
        .init(id: "main-bot", mode: .bots, label: "Main bot", short: "Main bot", phosphor: "Star", symbol: "star", more: "Open main bot", requires: nil, target: .bots(.mainBot)),
        .init(id: "bots", mode: .bots, label: "Bots", short: "Bots", phosphor: "Robot", symbol: "cpu", more: "All bots", requires: nil, target: .bots(.launchpad)),
        .init(id: "groups", mode: .bots, label: "Group chats", short: "Groups", phosphor: "UsersThree", symbol: "person.3", more: "All group chats", requires: nil, target: .bots(.groups)),
        .init(id: "office", mode: .bots, label: "Office", short: "Office", phosphor: "Buildings", symbol: "building.2", more: "Open Office", requires: nil, target: .bots(.office)),
        .init(id: "bot-projects", mode: .bots, label: "Projects", short: "Projects", phosphor: "Folder", symbol: "folder", more: "All projects", requires: nil, target: .bots(.projects)),
        // Code
        .init(id: "sessions", mode: .code, label: "Sessions", short: "Sessions", phosphor: "TerminalWindow", symbol: "terminal", more: "All sessions", requires: nil, target: .tab(.code)),
        .init(id: "code-projects", mode: .code, label: "Projects", short: "Projects", phosphor: "Folder", symbol: "folder", more: "All projects", requires: nil, target: .tab(.projects)),
        .init(id: "code-artifacts", mode: .code, label: "Artifacts", short: "Artifacts", phosphor: "Shapes", symbol: "square.on.circle", more: "All artifacts", requires: nil, target: .tab(.artifacts)),
        .init(id: "code-automation", mode: .code, label: "Automation Tasks", short: "Automations", phosphor: "Timer", symbol: "timer", more: "All tasks", requires: nil, target: .tab(.automation)),
        // ACI
        .init(id: "computers", mode: .aci, label: "Computers", short: "Computers", phosphor: "Desktop", symbol: "desktopcomputer", more: "All computers", requires: nil, target: .aci(.computers)),
        .init(id: "extensions", mode: .aci, label: "ACI Extensions", short: "Extensions", phosphor: "PuzzlePiece", symbol: "puzzlepiece.extension", more: "All extensions", requires: nil, target: .aci(.extensions)),
        .init(id: "teach", mode: .aci, label: "Teach", short: "Teach", phosphor: "Record", symbol: "record.circle", more: "Open Teach", requires: nil, target: .aci(.teach)),
    ]

    /// Sections shown for a mode on iOS (hidden ones dropped; `enabledFlags`
    /// gates `requires`).
    static func sections(for mode: ShellMode, enabledFlags: Set<String> = ["meetings"]) -> [ModeHubSection] {
        sections.filter {
            $0.mode == mode && $0.isAvailableOnIOS && ($0.requires.map(enabledFlags.contains) ?? true)
        }.map { section in
            // G6: "New" badge on the Projects entry until Projects is opened once on this device.
            guard section.id == "projects", !UserDefaults.standard.bool(forKey: projectsNewBadgeKey) else { return section }
            return ModeHubSection(id: section.id, mode: section.mode, label: section.label, short: "Projects \u{00B7} New",
                                  phosphor: section.phosphor, symbol: section.symbol, more: section.more,
                                  requires: section.requires, target: section.target)
        }
    }

    /// Set by the Projects screen on first open; clears the "New" badge.
    static let projectsNewBadgeKey = "projects.newBadge.seen"

    /// A card previews 1 item; an open section lists up to 4, then the More row.
    static let cardPreviewItems = 1
    static let openListItems = 4

    // MARK: Timings (contract "Timings and motion")

    static let holdDuration: Double = 0.450
    /// Orb press swell (was 0.94 before the liquid lens, 2026-11-26, Eoj OK).
    static let holdPressScale: CGFloat = 1.1
    static let hoverIntent: Double = 0.120
    /// Orb -> pill spring: stiffness 380, damping 30 (mass 1).
    static let pillSpring = Animation.interpolatingSpring(mass: 1, stiffness: 380, damping: 30)
    static let lensSpring = Animation.interpolatingSpring(mass: 0.7, stiffness: 520, damping: 26)
    static let tickSpring = Animation.interpolatingSpring(mass: 0.6, stiffness: 560, damping: 32)
    static let sheetSpring = Animation.interpolatingSpring(mass: 0.9, stiffness: 420, damping: 38)

    // MARK: Liquid lens (2026-11-26, Eoj picked Option B; web contract.ts has the same values)

    /// Travel in points before a press on the orb becomes a slide (and the hold is cancelled).
    static let slideStart: CGFloat = 6
    static let lensPressScale: CGFloat = 1.22
    static let lensMagnifyScale: CGFloat = 1.16
    /// How far the lens may travel past the first and last item.
    static let lensOvershoot: CGFloat = 8
    /// Stretch = 1 + min(speed / lensStretchVelocity, lensStretchMax); the height squashes by lensStretchSquash of it.
    static let lensStretchVelocity: CGFloat = 2400
    static let lensStretchMax: CGFloat = 0.3
    static let lensStretchSquash: CGFloat = 0.5
    /// Seconds the pill stays open after a lift so the snap and jelly are seen.
    static let pickSettle: Double = 0.26
    static let followSpring = Animation.interpolatingSpring(mass: 1, stiffness: 1400, damping: 70)
    static let swellSpring = Animation.interpolatingSpring(mass: 1, stiffness: 620, damping: 24)
    static let jellySpring = Animation.interpolatingSpring(mass: 0.8, stiffness: 430, damping: 13)
    static let stretchSpring = Animation.interpolatingSpring(mass: 1, stiffness: 700, damping: 32)
    /// Native Glass blurs what is behind it, so the lens is drawn clear by hand (2026-11-29).
    static let lensUsesNativeGlass = false
    /// Rest orb diameter (was 36) and open pill height.
    static let orbSize: CGFloat = 41
    static let pillHeight: CGFloat = 46
    /// The lens is a little taller than the items so it overhangs the pill slightly.
    static let lensExtraHeight: CGFloat = 8

    // MARK: Haptics (contract "Haptics")

    enum Haptic { case holdComplete, lensMove, openItem, orbTap, newPick, cardPick }

    @MainActor static func fire(_ h: Haptic) {
        switch h {
        case .holdComplete, .openItem, .newPick: Haptics.medium()
        case .lensMove: Haptics.selection()
        case .orbTap, .cardPick: Haptics.light()
        }
    }

    // MARK: Events

    /// Contract events; a hold on the composer (or ACI) mode orb posts `openModeHub`.
    static let openModeHub = Notification.Name("allternit:open-mode-hub")
    static let modeArrive = Notification.Name("allternit:mode-arrive")
}

// MARK: - Shell IA 2026-12-04 (additive; ModeHubSpec.modes keeps Bots until step I1)
//
// Mirrors CONTRACT.md section "2026-12-04 Shell IA" and allternit-ai
// src/shell/mode-hub/contract.ts (#1644). Same ids, order and strings on every surface.
// Storage keys use these exact names in UserDefaults (web: localStorage).

enum ShellIA {
    enum ShellMode: String, CaseIterable, Sendable { case home, code, aci }
    static let shellModes: [ShellMode] = [.home, .code, .aci]
    static let shellModeLabels: [ShellMode: String] = [.home: "Home", .code: "Code", .aci: "ACI"]

    /// The 12 ACI views in the default order O5.
    static let aciViewIds: [String] = [
        "browser", "computers", "projects", "artifacts", "automation", "catalog",
        "files", "freeweights", "extensions", "teach", "meetings", "phones",
    ]

    /// iOS screen per ACI view (CONTRACT.md "View target table"). Files has no standalone screen.
    static let aciViewTargets: [String: String] = [
        "browser": "ACIWebBrowserView",
        "computers": "ACIComputersPane",
        "projects": "ProjectsListView",
        "artifacts": "ArtifactsLibraryView",
        "automation": "AutomationTasksPhoneView",
        "catalog": "CustomizeScreen",
        "files": "ACIComputerDetailView Files",
        "freeweights": "FreeweightsBrowseView",
        "extensions": "ACIExtensionsView",
        "teach": "TeachView",
        "meetings": "MeetingsView",
        "phones": "PhonesSheet",
    ]

    enum AciLayout: String, Sendable { case list, grid, deck }
    static let aciDefaultBig: [String] = ["browser", "computers"]
    static let aciDefaultHidden: [String] = []
    static let aciDefaultLayout: AciLayout = .grid
    static let aciDefaultWidgets: [String] = ["computers", "needs-you", "next-task"]

    static let recentsOptions: [Int] = [3, 5, 10]
    static let recentsDefault = 10

    static let newMenuItems: [(id: String, label: String)] = [
        (id: "new-chat", label: "New chat"),
        (id: "new-code-session", label: "New Code session"),
        (id: "new-automation-task", label: "New automation task"),
        (id: "new-project", label: "New project"),
        (id: "new-section", label: "New section"),
    ]

    /// UserDefaults keys (the same strings as web SHELL_KEYS). Existing keys stay unchanged.
    enum Keys {
        static let botsOpen = "allternit:rail:bots-open"
        static let sections = "allternit:rail:sections"
        static let recentsCount = "allternit:rail:recents-count"
        static let aciViews = "allternit:aci:views"
        static let aciLayout = "allternit:aci:layout"
        static let aciWidgets = "allternit:aci:widgets"
        static let pinned = "allternit:rail:pinned"
    }

    struct ParsedHost: Equatable, Sendable {
        let user: String
        let host: String
        let port: Int
    }

    /// user@host:port. Host may be a bracketed IPv6. Defaults: user root, port 22.
    static let hostParsePattern = #"^(?:([^@\s]+)@)?(\[[^\]]+\]|[^:\s]+)(?::(\d+))?$"#

    static func parseHost(_ input: String) -> ParsedHost? {
        let text = input.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let re = try? NSRegularExpression(pattern: hostParsePattern),
              let m = re.firstMatch(in: text, range: NSRange(text.startIndex..., in: text))
        else { return nil }
        func group(_ i: Int) -> String? {
            let r = m.range(at: i)
            guard r.location != NSNotFound, let rr = Range(r, in: text) else { return nil }
            return String(text[rr])
        }
        guard let host = group(2) else { return nil }
        var port = 22
        if let p = group(3) {
            guard let n = Int(p), (1...65535).contains(n) else { return nil }
            port = n
        }
        return ParsedHost(user: group(1) ?? "root", host: host, port: port)
    }

    static let hostParseVectors: [(input: String, expected: ParsedHost?)] = [
        ("example.com", ParsedHost(user: "root", host: "example.com", port: 22)),
        ("eoj@10.0.0.5", ParsedHost(user: "eoj", host: "10.0.0.5", port: 22)),
        ("build.local:2222", ParsedHost(user: "root", host: "build.local", port: 2222)),
        ("deploy@box.example.com:2200", ParsedHost(user: "deploy", host: "box.example.com", port: 2200)),
        ("ops@[fe80::1]:2222", ParsedHost(user: "ops", host: "[fe80::1]", port: 2222)),
        ("not a host", nil),
    ]
}
