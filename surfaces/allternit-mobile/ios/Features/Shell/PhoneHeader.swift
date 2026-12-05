import SwiftUI
import UIKit

/// Phone top bar (allternit-ai src/fabric-session/phone/PhoneHeader.tsx):
/// menu on the left, a centered title (and optional subtitle), and the
/// trailing actions. No separators — content scrolls under it. 52pt tall,
/// 52pt sides (96pt when the trailing side holds two actions).
/// Detail views pass their own `leading:` (‹ back, `PhoneBackButton`)
/// through the memberwise init; the usual init below puts ☰ there.
struct PhoneHeader<Leading: View, Trailing: View>: View {
    var title: String?
    var subtitle: String?
    /// Two trailing actions widen both sides so the title stays centered.
    var wideSides: Bool = false
    /// Section screens (PhoneSectionHeader) use 17pt titles and 12pt insets.
    var sectionStyle: Bool = false
    /// A mode's landing: the mode's pixel wordmark (A://TERNIT, BOTS) sits
    /// centred in the bar in place of the text title.
    var wordmark: ShellMode? = nil
    /// An open chat: the title opens that chat's own menu (Share link, Pin, ...).
    var onTitleTap: (() -> Void)? = nil
    @ViewBuilder var leading: () -> Leading
    @ViewBuilder var trailing: () -> Trailing
    /// A bot's colour on the Bots home: the bar shows its slice of the wash.
    @Environment(\.botTint) private var botTint

    var body: some View {
        // G1: one row. Menu left, wordmark/title left-aligned, the view's own
        // plain icons right in the text colour. No pill or glass behind them.
        HStack(spacing: 0) {
            HStack(spacing: 0) { leading() }
                .fixedSize()
                .layoutPriority(1)
            VStack(alignment: .leading, spacing: 0) {
                if let wordmark {
                    // The mode's pixel wordmark, plain: pages live in the capsule's Pages icon.
                    ShellWordmark(mode: wordmark)
                        .accessibilityAddTraits(.isHeader)
                } else if let title, !title.isEmpty {
                    let text = Text(title)
                        .font(.system(size: sectionStyle ? 17 : 16, weight: .semibold))
                        .tracking(-0.2)
                        .foregroundColor(Color("TextPrimary"))
                        .lineLimit(1)
                        .truncationMode(.tail)
                    if let onTitleTap {
                        Button {
                            Haptics.light()
                            onTitleTap()
                        } label: {
                            HStack(spacing: 5) {
                                text
                                Image(systemName: "chevron.down")
                                    .font(.system(size: 9, weight: .bold))
                                    .foregroundColor(Color("TextSecondary"))
                            }
                            .frame(minHeight: 44)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel("\(title), chat options")
                        .accessibilityIdentifier("phoneChatTitleMenu")
                    } else {
                        text.accessibilityAddTraits(.isHeader)
                    }
                }
                if let subtitle, !subtitle.isEmpty, wordmark == nil {
                    Text(subtitle)
                        .font(.system(size: 12))
                        .foregroundColor(Color("TextSecondary"))
                        .lineLimit(1)
                }
            }
            .padding(.leading, 10)   // G1: 8-12 pt between the ☰ and the wordmark/title
            .frame(maxWidth: .infinity, alignment: .leading)
            HStack(spacing: 0) { trailing() }
        }
        .frame(height: PhoneHeaderMetrics.barHeight)
        .padding(.horizontal, sectionStyle ? 12 : 6)
        .background {
            if botTint != nil {
                BotWashedBackground().ignoresSafeArea(edges: .top)
            } else {
                Color("BgPrimary").ignoresSafeArea(edges: .top)
            }
        }
        // Drawn above the page so the glass buttons' soft shadow fades over it
        // instead of being cut off in a hard line at the bar's bottom edge.
        .zIndex(1)
    }
}

// MARK: - Standard header pieces (batch 2, SPEC section 1-2)
//
// Every phone view's top row: ☰ (or ‹ back on a detail view) in a round glass
// button on the left, and ONE white capsule on the right holding that view's
// icons (at most 3). Mode homes: Sessions · Pages (Code adds Code⇄Terminal,
// ACI has Computers · Pages). Lists and sessions views: Search · Filter · View.

/// The white capsule on the right of every phone header (max 3 icons). Its
/// width is `PhoneHeaderMetrics.capsuleWidth(icons:)`, which docked block
/// titles keep clear of.
struct PhoneHeaderCapsule<Content: View>: View {
    /// Code's terminal look: the capsule on the dark surface.
    var dark: Bool = false
    @ViewBuilder var content: () -> Content

    var body: some View {
        let row = HStack(spacing: 0) { content() }
            .padding(.horizontal, PhoneHeaderMetrics.capsulePad)
            .frame(height: PhoneHeaderMetrics.barHeight)
        if dark {
            row
                .background(Capsule().fill(Color.white.opacity(0.08)))
                .overlay(Capsule().stroke(Color.white.opacity(0.14), lineWidth: 0.5))
        } else {
            row.polishGlass(cornerRadius: PhoneHeaderMetrics.barHeight / 2)
        }
    }
}

/// ‹ back in the same round glass button as ☰ (detail views: Sessions,
/// Bot sessions, Code sessions).
struct PhoneBackButton: View {
    var label: String = "Back"
    var tint: Color? = nil
    let action: () -> Void

    var body: some View {
        Button {
            Haptics.light()
            action()
        } label: {
            Image(systemName: "chevron.left")
                .font(.system(size: 17, weight: .semibold))
                .foregroundStyle(tint ?? PolishTokens.ink)
                .frame(width: 40, height: 40)
                .polishGlass(cornerRadius: 20)
                .frame(width: 44, height: 44)
                .contentShape(Circle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
        .accessibilityIdentifier("phoneBackButton")
    }
}

/// A plain icon inside the capsule (Search, Computers, ...).
struct PhoneCapsuleIcon: View {
    let systemName: String
    let label: String
    var tint: Color = Color("TextPrimary")
    var showsDot = false
    let action: () -> Void

    var body: some View {
        Button {
            Haptics.light()
            action()
        } label: {
            Image(systemName: systemName)
                .font(.system(size: 17))
                .foregroundColor(tint)
                .frame(width: PhoneHeaderMetrics.capsuleIcon, height: PhoneHeaderMetrics.barHeight)
                .overlay(alignment: .topTrailing) {
                    if showsDot { PhoneRoundDot().offset(x: -7, y: 9) }
                }
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
    }
}

/// View: one button that cycles the layout (List → Grid → Deck). The icon
/// shows the layout the next tap gives. Bound to the screen's stored layout.
struct PhoneViewButton: View {
    @Binding var raw: String
    var fallback: OverviewLayout
    var options: [OverviewLayout] = OverviewLayout.allCases
    var tint: Color = Color("TextPrimary")

    private var current: OverviewLayout { OverviewLayout(stored: raw) ?? fallback }
    private var next: OverviewLayout {
        guard let i = options.firstIndex(of: current) else { return options.first ?? current }
        return options[(i + 1) % options.count]
    }

    var body: some View {
        PhoneCapsuleIcon(systemName: next.icon, label: "Show as \(next.label.lowercased())", tint: tint) {
            withAnimation(.easeOut(duration: 0.16)) { raw = next.rawValue }
        }
        .accessibilityValue(current.label)
        .accessibilityIdentifier("phoneViewButton")
    }
}

/// A mode's pages (SPEC section 2). The Pages menu lists them with the page
/// on screen highlighted.
enum PhonePage: String, CaseIterable {
    case chat, botsHome, codeHome, aciHome
    case projects, artifacts, automation, catalog, phones, meetings
    case extensions, computers, teach

    var label: String {
        switch self {
        case .chat: return "Chat"
        case .botsHome: return "Bots home"
        case .codeHome: return "Code home"
        case .aciHome: return "ACI home"
        case .projects: return "Projects"
        case .artifacts: return "Artifacts"
        case .automation: return "Automation Tasks"
        case .catalog: return "Catalog"
        case .phones: return "Phones"
        case .meetings: return "Meetings"
        case .extensions: return "Extensions"
        case .computers: return "Computers"
        case .teach: return "Teach"
        }
    }

    var icon: String {
        switch self {
        case .chat: return "bubble.left"
        case .botsHome: return "cpu"
        case .codeHome: return "terminal"
        case .aciHome: return "globe"
        case .projects: return "folder"
        case .artifacts: return "doc.text"
        case .automation: return "clock"
        case .catalog: return "slider.horizontal.3"
        case .phones: return "iphone"
        case .meetings: return "person.2.wave.2"
        case .extensions: return "puzzlepiece.extension"
        case .computers: return "desktopcomputer"
        case .teach: return "record.circle"
        }
    }

    static func home(of mode: ShellMode) -> PhonePage {
        switch mode {
        case .home: return .chat
        case .bots: return .botsHome
        case .code: return .codeHome
        case .aci: return .aciHome
        }
    }

    /// The pages of a picked mode. The Bots rail is not a mode (Shell IA 12-04)
    /// and has no pages: its menu is the actions only (Projects and Group chats
    /// are actions there; R75 Q4 D).
    static func pages(for mode: ShellMode) -> [PhonePage] {
        switch mode {
        // Home and Code list only their own home row, then More (ACI holds every
        // view; Shell IA 12-04 "Pages menu"). The ACI-view cases stay for ACI's own pages.
        case .home: return [.chat]
        case .code: return [.codeHome]
        // ACI home first, as on the phone web (Shell IA 12-04, P3).
        case .aci: return [.aciHome, .computers, .extensions, .teach]
        case .bots: return [] // the Bots rail's scope, not a mode
        }
    }
}

/// An extra row under the pages (an open chat's Share / Pin / Archive, the
/// Bots home's Office and Connections). Like every row, it closes the menu
/// first, then runs.
struct PhonePageAction: Identifiable {
    let id: String
    let label: String
    let icon: String
    var destructive = false
    var disabled = false
    let run: () -> Void

    init(_ label: String, icon: String, destructive: Bool = false, disabled: Bool = false, run: @escaping () -> Void) {
        self.id = label
        self.label = label
        self.icon = icon
        self.destructive = destructive
        self.disabled = disabled
        self.run = run
    }
}

/// The Pages icon (stacked pages, not ⋯): a menu of the mode's pages with the
/// current one highlighted. A pick slides the highlight to it, the menu
/// closes, then the app goes there (the drawer's rail destinations; Meetings
/// and Phones open their sheets). Replaces the old wordmark ⌄ menu.
struct PhonePagesButton: View {
    let mode: ShellMode
    var current: PhonePage? = nil
    var actionsTitle: String? = nil
    var actions: [PhonePageAction] = []
    var tint: Color = Color("TextPrimary")

    @EnvironmentObject private var modeStore: AppModeStore
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Namespace private var highlightSpace
    @State private var open = false
    @State private var highlight: PhonePage?
    @State private var isMeetingsPresented = false
    @State private var isPhonesPresented = false

    /// The page on screen. ACI reads its open view: the browser is not a page,
    /// so there no row is marked and every row (ACI home too) navigates.
    private var here: PhonePage? {
        if let current { return current }
        guard mode == .aci else { return PhonePage.home(of: mode) }
        switch ACINavStore.shared.tab {
        case .home: return .aciHome
        case .computers: return .computers
        case .extensions: return .extensions
        case .agent: return nil
        }
    }
    /// The highlighted row: a pick's target while the popover closes, else the
    /// page on screen. Read at render time, so the popover never opens with
    /// no row marked (the @State write and the popover's first render raced).
    private var shown: PhonePage? { highlight ?? here }

    var body: some View {
        PhoneCapsuleIcon(systemName: "square.on.square", label: "\(mode.label) pages", tint: tint) {
            highlight = here
            open = true
        }
        .accessibilityIdentifier("phonePagesButton")
        .popover(isPresented: $open, arrowEdge: .top) {
            menu.presentationCompactAdaptation(.popover)
        }
        .sheet(isPresented: $isMeetingsPresented) { MeetingsView() }
        .sheet(isPresented: $isPhonesPresented) {
            PhonesSheet { botId in
                BotModeStore.shared.pendingOpenPhoneBotId = botId
                modeStore.openBotsRail()
            }
        }
    }

    private var menu: some View {
        VStack(alignment: .leading, spacing: 2) {
            if !PhonePage.pages(for: mode).isEmpty { groupTitle("PAGES") }
            ForEach(PhonePage.pages(for: mode), id: \.self) { page in
                Button { pick(page) } label: { pageRow(page) }
                    .buttonStyle(.plain)
                    .accessibilityAddTraits(shown == page ? .isSelected : [])
            }
            if mode == .home || mode == .code {
                Button { pickMore() } label: {
                    HStack(spacing: 10) {
                        Image(systemName: "ellipsis").font(.system(size: 15)).frame(width: 22)
                        Text("More").font(.system(size: 15))
                        Spacer(minLength: 0)
                    }
                    .foregroundColor(Color("TextPrimary"))
                    .padding(.horizontal, 10)
                    .frame(minHeight: 40)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityHint("Opens ACI, where every view lives")
                .accessibilityIdentifier("pagesMore")
            }
            if !actions.isEmpty {
                if !PhonePage.pages(for: mode).isEmpty { Divider().padding(.vertical, 4) }
                if let actionsTitle { groupTitle(actionsTitle) }
                ForEach(actions) { action in
                    Button { run(action) } label: {
                        HStack(spacing: 10) {
                            Image(systemName: action.icon).font(.system(size: 15)).frame(width: 22)
                            Text(action.label).font(.system(size: 15))
                            Spacer(minLength: 0)
                        }
                        .foregroundColor(action.destructive ? Color.red : Color("TextPrimary"))
                        .padding(.horizontal, 10)
                        .frame(minHeight: 40)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .disabled(action.disabled)
                    .opacity(action.disabled ? 0.4 : 1)
                }
            }
        }
        .padding(6)
        .frame(width: 230)
    }

    private func groupTitle(_ text: String) -> some View {
        Text(text)
            .font(.system(size: 11, weight: .bold))
            .tracking(0.5)
            .foregroundColor(Color("TextTertiary"))
            .padding(.horizontal, 10)
            .padding(.top, 6)
            .padding(.bottom, 2)
            .accessibilityAddTraits(.isHeader)
    }

    private func pageRow(_ page: PhonePage) -> some View {
        let on = shown == page
        return HStack(spacing: 10) {
            Image(systemName: page.icon).font(.system(size: 15)).frame(width: 22)
            Text(page.label).font(.system(size: 15, weight: on ? .semibold : .regular))
            Spacer(minLength: 0)
        }
        .foregroundColor(Color("TextPrimary"))
        .padding(.horizontal, 10)
        .frame(minHeight: 40)
        // The selected row wears the mode switcher's glass lens (item 56),
        // not a black fill. It slides between rows on the orb's lens spring;
        // under Reduce Motion it cross-fades instead.
        .background {
            if on {
                if reduceMotion {
                    ModeLens()
                        .padding(.horizontal, 4)
                        .padding(.vertical, 3)
                        .transition(.opacity)
                } else {
                    ModeLens()
                        .padding(.horizontal, 4)
                        .padding(.vertical, 3)
                        .matchedGeometryEffect(id: "pagesHighlight", in: highlightSpace)
                }
            }
        }
        .contentShape(Rectangle())
    }

    /// Slide the highlight, close, then go (after the popover is gone, so a
    /// sheet or a section change never lands on a closing popover).
    private func pick(_ page: PhonePage) {
        Haptics.selection()
        withAnimation(reduceMotion ? .easeOut(duration: 0.12) : ModeHubSpec.lensSpring) {
            highlight = page
        }
        let store = modeStore
        let stay = page == here
        Task { @MainActor in
            try? await Task.sleep(for: .milliseconds(reduceMotion ? 120 : 230))
            open = false
            guard !stay else { return }
            try? await Task.sleep(for: .milliseconds(320))
            switch page {
            case .meetings: isMeetingsPresented = true
            case .phones: isPhonesPresented = true
            default: Self.go(page, store: store)
            }
        }
    }

    /// More: the same action as the drawer's More row, opens ACI.
    private func pickMore() {
        Haptics.light()
        open = false
        let store = modeStore
        Task { @MainActor in
            try? await Task.sleep(for: .milliseconds(320))
            ACINavStore.shared.goHome()
            store.selectBarItem(.aci)
        }
    }

    private func run(_ action: PhonePageAction) {
        Haptics.light()
        open = false
        Task { @MainActor in
            try? await Task.sleep(for: .milliseconds(320))
            action.run()
        }
    }

    /// The navigation the drawer's rail rows (and the old wordmark menu) use.
    @MainActor
    static func go(_ page: PhonePage, store: AppModeStore) {
        func aci(_ tab: ACITab) {
            ACINavStore.shared.open(tab)
            store.selectBarItem(.aci)
        }
        switch page {
        case .chat: store.selectBarItem(.chats)
        case .botsHome: store.openBotsRail()
        case .codeHome: store.selectBarItem(.code)
        case .aciHome: aci(.home)
        case .projects: store.selectBarItem(.projects)
        case .artifacts: store.selectBarItem(.artifacts)
        case .automation: store.selectBarItem(.automation)
        case .catalog: store.selectBarItem(.customize)
        case .extensions: aci(.extensions)
        case .computers: aci(.computers)
        case .teach:
            ACINavStore.shared.openTeach()
            store.selectBarItem(.aci)
        case .meetings, .phones:
            break   // sheets, opened by the button itself
        }
    }
}

extension PhoneHeader where Leading == PhoneMenuButton {
    /// The usual header: ☰ leads (tap opens the drawer).
    init(
        title: String?,
        subtitle: String? = nil,
        wideSides: Bool = false,
        sectionStyle: Bool = false,
        wordmark: ShellMode? = nil,
        onTitleTap: (() -> Void)? = nil,
        onMenu: @escaping () -> Void,
        @ViewBuilder trailing: @escaping () -> Trailing
    ) {
        self.title = title
        self.subtitle = subtitle
        self.wideSides = wideSides
        self.sectionStyle = sectionStyle
        self.wordmark = wordmark
        self.onTitleTap = onTitleTap
        self.leading = { PhoneMenuButton(onOpen: onMenu) }
        self.trailing = trailing
    }
}

/// A 44pt round header button (`phone-icon-btn`): 22pt glyph, no fill at
/// rest. `round` gives it the section header's neutral fill (`phone-round-btn`).
struct PhoneIconButton: View {
    let systemName: String
    let label: String
    var round: Bool = false
    var showsDot: Bool = false
    let action: () -> Void

    var body: some View {
        Button {
            Haptics.light()
            action()
        } label: {
            Image(systemName: systemName)
                .font(.system(size: round ? 18 : 20, weight: .regular))
                .foregroundColor(Color("TextPrimary"))
                .frame(width: 44, height: 44)
                .background(Circle().fill(round ? Color("FillNeutral") : Color.clear))
                .overlay(alignment: .topTrailing) {
                    if showsDot { PhoneRoundDot().offset(x: -9, y: 9) }
                }
                .contentShape(Circle())
        }
        .buttonStyle(PhonePressStyle())
        .accessibilityLabel(label)
    }
}

/// The 7pt accent dot on a round button (`phone-round-btn-dot`).
struct PhoneRoundDot: View {
    var body: some View {
        Circle()
            .fill(Color("AccentPrimary"))
            .frame(width: 7, height: 7)
            .overlay(Circle().stroke(Color("BgPrimary"), lineWidth: 2))
            .accessibilityHidden(true)
    }
}

/// `:active` feedback for phone buttons: the neutral fill under the press.
struct PhonePressStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .background(Circle().fill(configuration.isPressed ? Color("FillNeutral") : Color.clear))
    }
}

/// The hamburger has one action: open the drawer, by touch or keyboard.
///
/// `round`: the button sits in a nav-bar `ToolbarItem` (Projects, Artifacts,
/// Automation, MCP Apps, Catalog, Extensions, Computers). On iOS 26 the system
/// already wraps toolbar items in a glass circle, so the button draws none of
/// its own there (night N3: the glass inside glass read as a double ring).
/// The glyph frame is 36 so the system circle is the same 44 pt as Home's
/// ☰, from 16 to 60 pt (`PhoneHeaderMetrics.toolbarLeadEnd`). Before iOS 26
/// the bar draws nothing behind items and the button draws its own glass.
struct PhoneMenuButton: View {
    var round: Bool = false
    var tint: Color? = nil
    var glyphSize: CGFloat? = nil
    let onOpen: () -> Void
    @EnvironmentObject private var modeStore: AppModeStore

    var body: some View {
        // Glass circle with no mode dot on its corner (D1). The mode stays
        // in the accessibility value.
        Button {
            Haptics.light()
            onOpen()
        } label: {
            if #available(iOS 26.0, *), round {
                // The system toolbar glass is the one ring.
                glyph
                    .frame(width: 36, height: 36)
                    .contentShape(Circle())
            } else {
                glyph
                    .frame(width: 40, height: 40)
                    .polishGlass(cornerRadius: 20)
                    .frame(width: 44, height: 44)
                    .contentShape(Circle())
            }
        }
        .buttonStyle(PhoneMenuPressStyle())
        .accessibilityLabel("Open menu")
        .accessibilityValue(modeStore.botsRail ? "Bots" : "\(modeStore.shellMode.label) mode")
        .accessibilityIdentifier("phoneMenuButton")
    }

    private var glyph: some View {
        Image(systemName: "line.3.horizontal")
            .font(.system(size: glyphSize ?? 17, weight: .semibold))
            .foregroundStyle(tint ?? PolishTokens.ink)
    }
}

/// Press scale for the glass ☰ (polish press spring, off under Reduce Motion).
private struct PhoneMenuPressStyle: ButtonStyle {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .scaleEffect(configuration.isPressed ? PolishTokens.pressButton : 1)
            .animation(reduceMotion ? nil : PolishTokens.press, value: configuration.isPressed)
    }
}

/// A bot's avatar with its live status dot, read from the bot stores
/// (QuickBotStrip BotStatusAvatar over the shared `BotStatusAvatar`).
struct LiveBotStatusAvatar: View {
    let bot: AgentRecord
    let size: CGFloat
    var tiled = false
    @ObservedObject private var botStore = BotModeStore.shared
    @ObservedObject private var botStatus = BotStatusStore.shared

    var body: some View {
        let waiting = botStore.waitingCount(for: bot.id) > 0 || botStatus.needsAttention(for: bot.id)
        let working = !waiting && (botStore.workingCount(for: bot.id) > 0 || botStatus.isWorking(for: bot.id))
        BotStatusAvatar(bot: bot, size: size, working: working, waiting: waiting, tiled: tiled)
            .frame(width: size, height: size)
    }

    @MainActor
    static func stateLabel(_ botId: String) -> String {
        let store = BotModeStore.shared
        let status = BotStatusStore.shared
        if store.waitingCount(for: botId) > 0 || status.needsAttention(for: botId) { return ", needs you" }
        if store.workingCount(for: botId) > 0 || status.isWorking(for: botId) { return ", working" }
        return ""
    }
}

/// The header's count button (PhoneOverviewButton): the mode's open
/// sessions in a rounded square, a dot while any is working. Opens the
/// mode's session overview.
struct PhoneOverviewButton: View {
    let mode: ShellMode
    var working: Bool = false
    let action: () -> Void
    @ObservedObject private var store = ShellSessionsStore.shared

    var body: some View {
        let count = store.openSessions(for: mode).count
        let noun = mode == .code ? "code threads" : (mode == .aci ? "agent runs" : "chats")
        Button {
            Haptics.light()
            action()
        } label: {
            Text(count > 99 ? "99+" : "\(count)")
                .font(.system(size: 11, weight: .bold))
                .monospacedDigit()
                .foregroundColor(Color("TextPrimary"))
                .padding(.horizontal, 4)
                .frame(minWidth: 22, minHeight: 22)
                .overlay(RoundedRectangle(cornerRadius: 6, style: .continuous).stroke(Color("TextPrimary"), lineWidth: 1.8))
                .overlay(alignment: .topTrailing) {
                    if working {
                        Circle()
                            .fill(Color("BrandAccent"))
                            .frame(width: 7, height: 7)
                            .overlay(Circle().stroke(Color("BgPrimary"), lineWidth: 2))
                            .offset(x: 4, y: -4)
                    }
                }
                .frame(width: 44, height: 44)
                .contentShape(Circle())
        }
        .buttonStyle(PhonePressStyle())
        .accessibilityLabel("All \(noun): \(count) open\(working ? ", some working" : "")")
        .accessibilityIdentifier("phoneOverviewButton")
    }
}

/// PhoneHeader's bar height without its generic parameters, for callers
/// that need to size around it.
enum PhoneHeaderMetrics {
    static let barHeight: CGFloat = 44
    /// One icon slot inside the header capsule.
    static let capsuleIcon: CGFloat = 42
    static let capsulePad: CGFloat = 3
    /// The capsule's width with `icons` icons, and its 16 pt screen inset:
    /// what a docked block title keeps clear of.
    static func capsuleWidth(icons: Int) -> CGFloat {
        CGFloat(icons) * capsuleIcon + capsulePad * 2
    }
    static func trailingReserve(icons: Int) -> CGFloat {
        capsuleWidth(icons: icons) + 16
    }

    /// Nav-bar toolbar pages (☰ ToolbarItem + a trailing HStack of 44 pt
    /// icons, 8 apart): the trailing edge of the ☰ circle, 16 inset + 44.
    static let toolbarLeadEnd: CGFloat = 16 + 44

    /// Nav-bar toolbar pages: from the screen's trailing edge to the capsule's
    /// leading edge. 16 inset, the icons, and on iOS 26 the 4 pt the system
    /// glass capsule adds on each side.
    static func toolbarTrailingReserve(icons: Int) -> CGFloat {
        let n = CGFloat(max(1, icons))
        let glassPad: CGFloat
        if #available(iOS 26.0, *) { glassPad = 8 } else { glassPad = 0 }
        return 16 + n * 44 + (n - 1) * 8 + glassPad
    }
}

extension View {
    /// Docked block title on a nav-bar toolbar page (night N1): it starts 12
    /// after the ☰ circle and stops 12 before the header capsule (shrinks to
    /// 0.6x, then truncates). Pages without system toolbar items (Code
    /// sessions) pass `.overlay(leading:)` and `dockTrailingReserve` instead.
    func phoneToolbarDock(icons: Int) -> some View {
        self
            .dockLeadingReserve(PhoneHeaderMetrics.toolbarLeadEnd)
            .dockTrailingReserve(PhoneHeaderMetrics.toolbarTrailingReserve(icons: icons))
    }
}
