import SwiftUI
import UIKit

/// Phone top bar (allternit-ai src/fabric-session/phone/PhoneHeader.tsx):
/// menu on the left, a centered title (and optional subtitle), and the
/// trailing actions. No separators — content scrolls under it. 52pt tall,
/// 52pt sides (96pt when the trailing side holds two actions).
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
                    PhoneWordmarkPages(mode: wordmark)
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
    }
}

/// The mode wordmark with a small chevron. In Home, Code and ACI, tapping it
/// opens that mode's pages (the same destinations as the drawer's rail rows).
/// Bots has no pages, so it stays a plain wordmark.
struct PhoneWordmarkPages: View {
    let mode: ShellMode
    @EnvironmentObject private var modeStore: AppModeStore
    @State private var isMeetingsPresented = false
    @State private var isPhonesPresented = false

    var body: some View {
        if pages.isEmpty {
            ShellWordmark(mode: mode)
        } else {
            Menu {
                ForEach(pages, id: \.label) { page in
                    Button {
                        Haptics.selection()
                        page.open()
                    } label: {
                        Label(page.label, systemImage: page.icon)
                    }
                }
            } label: {
                HStack(spacing: 5) {
                    ShellWordmark(mode: mode)
                    Image(systemName: "chevron.down")
                        .font(.system(size: 9, weight: .bold))
                        .foregroundColor(Color("TextSecondary"))
                }
                .frame(minHeight: 44)
                .contentShape(Rectangle())
            }
            .accessibilityLabel("\(mode.label) pages")
            .accessibilityIdentifier("phoneWordmarkPages")
            // Meetings and Phones (Home) open the same sheets the rail footer buttons did.
            .sheet(isPresented: $isMeetingsPresented) { MeetingsView() }
            .sheet(isPresented: $isPhonesPresented) {
                PhonesSheet { botId in
                    BotModeStore.shared.pendingOpenPhoneBotId = botId
                    modeStore.selectBarItem(.agents)
                }
            }
        }
    }

    private struct Page {
        let label: String
        let icon: String
        let open: () -> Void
    }

    private var pages: [Page] {
        func bar(_ label: String, _ icon: String, _ item: ModeBarItem) -> Page {
            Page(label: label, icon: icon) { modeStore.selectBarItem(item) }
        }
        func aci(_ label: String, _ icon: String, _ tab: ACITab) -> Page {
            Page(label: label, icon: icon) {
                ACINavStore.shared.open(tab)
                modeStore.selectBarItem(.aci)
            }
        }
        switch mode {
        case .home:
            return [bar("Projects", "folder", .projects), bar("Artifacts", "doc.text", .artifacts),
                    bar("Automation Tasks", "clock", .automation), bar("Catalog", "slider.horizontal.3", .customize),
                    Page(label: "Meetings", icon: "person.2.wave.2") { isMeetingsPresented = true },
                    Page(label: "Phones", icon: "iphone") { isPhonesPresented = true }]
        case .code:
            return [bar("Projects", "folder", .projects), bar("Artifacts", "doc.text", .artifacts),
                    bar("Automation Tasks", "clock", .automation)]
        case .aci:
            return [aci("MCP Apps", "macwindow", .apps), aci("ACI Extensions", "puzzlepiece.extension", .extensions),
                    aci("Computers", "desktopcomputer", .computers),
                    Page(label: "Teach", icon: "record.circle") {
                        ACINavStore.shared.openTeach()
                        modeStore.selectBarItem(.aci)
                    }]
        case .bots:
            return [bar("Projects", "folder", .projects), bar("Artifacts", "doc.text", .artifacts)]
        }
    }
}

/// Plain header icons for screens that keep their own search and options
/// (the Bots home): a search button and a sliders button with a popover,
/// in the text colour, no glass behind them.
struct PhonePlainSearchOptions<Options: View>: View {
    @Binding var searching: Bool
    var optionsActive: Bool
    var searchLabel: String
    var dotColor: Color? = nil
    var optionsLabel: String
    @ViewBuilder var options: () -> Options
    @State private var optionsOpen = false

    var body: some View {
        HStack(spacing: 0) {
            PhoneIconButton(systemName: "magnifyingglass", label: searchLabel) {
                searching.toggle()
            }
            PhoneIconButton(systemName: "slider.horizontal.3", label: optionsLabel) {
                optionsOpen = true
            }
            .overlay(alignment: .topTrailing) {
                if optionsActive {
                    Circle().fill(dotColor ?? Color("AccentPrimary")).frame(width: 7, height: 7).offset(x: -9, y: 9)
                }
            }
            .popover(isPresented: $optionsOpen, arrowEdge: .top) {
                options().presentationCompactAdaptation(.popover)
            }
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
            Image(systemName: "line.3.horizontal")
                .font(.system(size: glyphSize ?? 17, weight: .semibold))
                .foregroundStyle(tint ?? PolishTokens.ink)
                .frame(width: 40, height: 40)
                .polishGlass(cornerRadius: 20)
                .frame(width: 44, height: 44)
                .contentShape(Circle())
        }
        .buttonStyle(PhoneMenuPressStyle())
        .accessibilityLabel("Open menu")
        .accessibilityValue("\(modeStore.shellMode.label) mode")
        .accessibilityIdentifier("phoneMenuButton")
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
}
