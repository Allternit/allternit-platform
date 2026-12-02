import SwiftUI

// MARK: - Deck modes

/// The modes the chat deck's Agent mode ▾ offers: the generated registry
/// (Core/AgentModes/AgentModes.gen.swift, from contracts/agent-modes) filtered
/// to this surface, in the registry's order with its labels and badges. Each
/// entry maps onto the app's AgentModeTile (which stamps
/// `metadata.agentModeId`) through its wire id; kinds with no wire id
/// (Dashboard, Ops sheet, Motion, PDF) keep the Artifact tile only as stored
/// state: Send starts their own artifact session (DeckLaunch), and PDF opens
/// the library's file picker.
struct ChatDeckMode: Identifiable, Equatable {
    let entry: AgentModeEntry

    var id: String { entry.id }
    var label: String { entry.label }
    var tile: AgentModeTile { entry.agentMode.flatMap { AgentModeTile(rawValue: $0) } ?? .artifact }
    var color: Color {
        switch tile {
        case .website, .image, .artifact: return Color("TextPrimary")
        default: return tile.color
        }
    }
    /// The Allternit icon family tile (deck-<kind> in Assets.xcassets).
    var icon: String {
        switch entry.icon {
        case "app": return "deck-build"
        default: return "deck-\(entry.icon)"
        }
    }
    /// Placeholder the composer shows once this mode is picked (step 5.2 reads it).
    var placeholder: String { entry.placeholder }

    /// The menu's second line: the Agent row's hint, else the Beta / New badge.
    var detail: String? {
        if entry.id == "agent" { return "Let Allternit pick the format" }
        if entry.beta { return "Beta" }
        if entry.isNew { return "New" }
        return nil
    }

    /// The deck's one-line detail and the tag for the artifact the mode makes
    /// (nil = no tag). The Desktop dock's copy (allternit-ai
    /// src/components/composer-deck/mode-deck-info.ts), so the phone strip
    /// reads the same (item 61).
    var deckLine: (detail: String, tag: String?) {
        switch entry.id {
        case "agent": return ("Picks the right tools for the job", nil)
        case "swarms": return ("A team of agents, one owner per task", "Swarm run")
        case "docs": return ("Reports, letters and proposals you can edit", "Doc")
        case "sheets": return ("Tables, formulas and charts", "Sheet")
        case "slides": return ("A deck with layouts and speaker notes", "Slides")
        case "pdf": return ("A finished PDF to share or sign", "PDF")
        case "page": return ("A web page you can preview and publish", "Page")
        case "dashboard": return ("Live numbers on one screen", "Dashboard")
        case "ops": return ("A tracker the team fills in", "Ops sheet")
        case "design": return ("Layouts and visuals on a canvas", "Design")
        case "image": return ("Generate or edit pictures", "Image")
        case "video": return ("Cut or generate a short clip", "Video")
        case "motion": return ("Animated graphics and titles", "Motion")
        case "app": return ("A small working app", "App")
        case "build": return ("Write and run code in a project", "Page")
        case "research": return ("Reads many sources, cites them", "Report")
        default:
            var detail = entry.placeholder
            for suffix in ["...", "\u{2026}"] where detail.hasSuffix(suffix) { detail.removeLast(suffix.count) }
            return (detail, nil)
        }
    }

    static func == (a: ChatDeckMode, b: ChatDeckMode) -> Bool { a.id == b.id }

    private static func modes(_ surface: String) -> [ChatDeckMode] {
        AgentModes.modes(for: surface).map(ChatDeckMode.init(entry:))
    }

    /// The chat's modes (registry surface `chat`).
    static var chat: [ChatDeckMode] { modes("chat") }
    /// A bot's chat (registry surface `bot`): no Docs/Sheets/Slides, since bot
    /// threads have no editor pane.
    static var bot: [ChatDeckMode] { modes("bot") }

    /// The mode a stored tile stands for (Sites is "Build", not "Page").
    static func forTile(_ tile: AgentModeTile) -> ChatDeckMode? {
        let all = chat
        let wire = tile.rawValue
        let preferred = tile == .website ? "build" : tile == .artifact ? "agent" : wire
        return all.first { $0.id == preferred && $0.entry.agentMode == wire }
            ?? all.first { $0.entry.agentMode == wire }
    }

    /// The picked mode when Send should start an artifact session for it
    /// (nil for Agent, Swarm and a PDF, which opens a file picker instead).
    static func pendingLaunch(tile: AgentModeTile, surface: AppMode, bot: Bool) -> ChatDeckMode? {
        guard let m = picked(tile: tile, surface: surface, in: bot ? Self.bot : Self.chat),
              DeckLaunch.kind(for: m.entry) != nil else { return nil }
        return m
    }

    /// The mode the deck shows as picked: the remembered registry id when it
    /// still matches the stored tile (several kinds share the `website` tile),
    /// else the tile's own mode.
    static func picked(tile: AgentModeTile, surface: AppMode, in list: [ChatDeckMode]) -> ChatDeckMode? {
        if let id = DeckModePick.id(for: surface),
           let m = list.first(where: { $0.id == id }), m.tile == tile { return m }
        return list.first { $0.tile == tile && $0.entry.agentMode != nil } ?? forTile(tile)
    }
}

// MARK: - Deck geometry

/// The Desktop deck's numbers (allternit-ai src/design/theme.css:204-205 and
/// components/composer-deck/ComposerDeck.tsx, item 64): the card and both
/// trays share one radius, and each tray runs in under the card by 1.5 radii
/// so the card's rounded corners sit on the tray's straight walls.
enum DeckGeometry {
    /// --composer-card-radius: the card's corners wherever a deck shows, and
    /// the trays' open corners.
    static let radius: CGFloat = 18
    /// --composer-deck-tuck: how far a tray runs in under the card.
    static let tuck: CGFloat = radius * 1.5
    /// The part of a tray that shows past the card's drawn edge, for BOTH
    /// trays: the bottom deck under the card and the tabs tray above it
    /// (12-01 feedback: "bottom deck should open up the same size as top
    /// deck", then "top deck is opened a little too high"). One value so the
    /// two can't drift apart. Each tray's layout height is built from it
    /// exactly; the tuck under the card is drawn outside the layout.
    static let visible: CGFloat = 40
}

// MARK: - Deck band

/// The composer's bottom deck (Desktop ComposerDeck + DeckSelectors): the
/// tray hanging under the card, card-width, in the card's fill and border with
/// no top line and 18 pt bottom corners, tucked 27 pt in under the card. One
/// line: "◆ Agent mode ⌃" (opens the mode menu upward), the mode's
/// description, its artifact tag, "|", then "⊞ Templates ⌃".
///
/// Its layout height is exactly `DeckGeometry.visible` (40 pt), the row
/// centred in it. Folded, the composer does not render it at all: there is
/// no handle (the tools button beside + and a swipe up on the card open it).
struct ComposerDeckBand: View {
    let variant: ComposerDeckVariant
    @Binding var inputText: String
    /// An artifact session's own kind: a fixed label in place of the mode menu,
    /// since the session makes what it was started for.
    var sessionKind: ArtifactStudioKind? = nil
    /// Artifacts ▾ → All artifacts, where leaving means more than switching
    /// the section underneath (an artifact session is a full-screen cover).
    var onAllArtifacts: (() -> Void)? = nil
    /// True while one of the band's sheets is up, so the folded band does not
    /// close under it when the keyboard focus moves (contract C1).
    var onSheetActive: ((Bool) -> Void)? = nil
    /// Templates ⌃ on a host with its own gallery (Bots home). Nil = the
    /// mode's templates in a sheet.
    var onTemplates: (() -> Void)? = nil
    /// The card's border colour, so the tray's walls continue the card's.
    var border: Color = Color("BorderSubtle")

    @EnvironmentObject private var modeStore: AppModeStore
    @EnvironmentObject private var agentModeStore: AgentModeStore
    @Environment(\.chatBot) private var chatBot
    @State private var templatesOpen = false

    private var surface: AppMode { modeStore.mode }
    /// The chat's deck shows what a send will use: a mode only once agent
    /// mode is on.
    private var current: ChatDeckMode? {
        guard agentModeStore.isAgentEnabled(for: surface) else { return nil }
        return ChatDeckMode.picked(tile: agentModeStore.selectedTile(for: surface), surface: surface,
                                   in: chatBot == nil ? ChatDeckMode.chat : ChatDeckMode.bot)
    }

    var body: some View {
        openRow
            // The tray chrome (tuck under the card, fill, join probe), as on
            // J1 (#3456); the t3 merge had dropped it.
            .deckTray(.bottom, border: border)
        .sheet(isPresented: $templatesOpen) {
            DeckTemplatesSheet(preferredMode: current?.tile) { template in
                pickTemplate(template)
            }
        }
        .onChange(of: templatesOpen) { _, open in onSheetActive?(open) }
    }

    private var openRow: some View {
        HStack(spacing: 10) {
            if let sessionKind {
                sessionKindLabel(sessionKind)
            } else {
                modeLine
            }
            Text("|")
                .font(.system(size: 11))
                .foregroundColor(Color("TextSecondary"))
                .opacity(0.4)
                .accessibilityHidden(true)
            templatesButton
            Spacer(minLength: 0)
        }
        .padding(.horizontal, variant == .full ? 16 : 12)
        // Exactly the visible strip under the card, row centred. No tuck
        // padding: the tuck is drawn by DeckTrayChrome outside the layout.
        .frame(height: DeckGeometry.visible)
    }

    private func sessionKindLabel(_ kind: ArtifactStudioKind) -> some View {
        HStack(spacing: 6) {
            Image(kind.iconAsset)
                .resizable()
                .frame(width: 14, height: 14)
            Text(kind.label)
                .font(.system(size: 13, weight: .semibold))
        }
        .foregroundColor(Color("TextSecondary"))
        .fixedSize()
        .accessibilityElement(children: .combine)
    }

    // MARK: Agent mode ⌃ · details · tag

    private var modeLine: some View {
        let list = chatBot == nil ? ChatDeckMode.chat : ChatDeckMode.bot
        // With no mode picked the deck shows Agent (auto), what a send uses.
        let shown = current ?? list.first { $0.id == "agent" } ?? list.first
        let line = shown?.deckLine
        return HStack(spacing: 10) {
            modeMenu(list: list, shown: shown)
            if let line {
                // The details give way first: full size if they fit, else
                // shrunk to 85% (11 pt), else dropped. Never a "Picks the
                // rig…" stub on a narrow phone, and the tag is never clipped.
                ViewThatFits(in: .horizontal) {
                    detailText(line.detail, size: 13)
                    detailText(line.detail, size: 13 * 0.85)
                    Color.clear.frame(width: 0, height: 0)
                }
                .layoutPriority(-1)
                if let tag = line.tag {
                    Text(tag)
                        .font(.system(size: 11, weight: .semibold))
                        .foregroundColor(Color("TextSecondary"))
                        .padding(.horizontal, 6)
                        .padding(.vertical, 1)
                        .background(Color("FillNeutral"), in: RoundedRectangle(cornerRadius: 6, style: .continuous))
                        .lineLimit(1)
                        .fixedSize()
                }
            }
        }
    }

    /// The mode's one-line details at an exact size: unscaled and on one line,
    /// so ViewThatFits can tell whether it fits whole.
    private func detailText(_ detail: String, size: CGFloat) -> some View {
        Text(detail)
            .font(.system(size: size))
            .foregroundColor(Color("TextSecondary"))
            .lineLimit(1)
            .fixedSize()
    }

    private func modeMenu(list: [ChatDeckMode], shown: ChatDeckMode?) -> some View {
        Menu {
            ForEach(list) { mode in
                Button(action: { select(mode) }) {
                    Label {
                        Text(mode.label)
                        Text(mode.deckLine.tag.map { "\(mode.deckLine.detail) · \($0)" } ?? mode.deckLine.detail)
                    } icon: {
                        if current == mode { Image(systemName: "checkmark") } else { Image(mode.icon) }
                    }
                }
            }
            if current != nil {
                Divider()
                Button(action: clearMode) {
                    Label("Clear mode", systemImage: "xmark")
                }
            }
        } label: {
            if let shown {
                let isAgent = shown.id == "agent"
                // "◆ Agent mode ⌃", or the picked mode's icon and name.
                HStack(spacing: 6) {
                    if isAgent {
                        Image(systemName: "diamond.fill")
                            .font(.system(size: 10))
                    } else {
                        Image(shown.icon)
                            .resizable()
                            .frame(width: 14, height: 14)
                    }
                    Text(isAgent ? "Agent mode" : shown.label)
                        .font(.system(size: 13, weight: .semibold))
                        .lineLimit(1)
                    Image(systemName: "chevron.up")
                        .font(.system(size: 8, weight: .bold))
                        .opacity(0.6)
                }
                .foregroundColor(current == nil || isAgent ? Color("TextPrimary") : shown.color)
                .fixedSize()
                .frame(minHeight: 28)
                .contentShape(Rectangle())
                .accessibilityElement(children: .combine)
                .accessibilityLabel("Agent mode: \(shown.label), \(shown.deckLine.detail)\(shown.deckLine.tag.map { ", makes \($0)" } ?? ""). Change mode")
            }
        }
        .buttonStyle(.plain)
    }

    // MARK: Templates ⌃

    private var templatesButton: some View {
        Button {
            Haptics.light()
            if let onTemplates { onTemplates() } else { templatesOpen = true }
        } label: {
            HStack(spacing: 5) {
                Image(systemName: "square.grid.2x2")
                    .font(.system(size: 10.5, weight: .medium))
                Text("Templates")
                    .font(.system(size: 13, weight: .semibold))
                    .lineLimit(1)
                Image(systemName: "chevron.up")
                    .font(.system(size: 8, weight: .bold))
                    .opacity(0.6)
            }
            .foregroundColor(Color("TextPrimary"))
            .fixedSize()
            .frame(minHeight: 28)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Templates")
    }

    /// A template fills the composer; in the chat it also arms its mode, as
    /// the Home gallery does (ChatView).
    private func pickTemplate(_ template: ArtifactTemplate) {
        if sessionKind == nil, chatBot == nil {
            DeckModePick.set(nil, for: surface)
            agentModeStore.selectTile(template.mode, for: surface)
            if !agentModeStore.isAgentEnabled(for: surface) {
                agentModeStore.setAgentEnabled(true, for: surface)
            }
        }
        inputText = template.prompt
        templatesOpen = false
    }

    private func select(_ mode: ChatDeckMode) {
        Haptics.light()
        // PDF has nothing to describe: it opens the Artifacts library's file
        // picker (open a PDF to edit, fill in and sign).
        if mode.entry.launchType == .pick {
            ItCanStore.shared.wantsPDFPick = true
            modeStore.selectBarItem(.artifacts)
            return
        }
        DeckModePick.set(mode.id, for: surface)
        agentModeStore.selectTile(mode.tile, for: surface)
        // Picking a mode in the chat's deck turns that mode on for the next send.
        if !agentModeStore.isAgentEnabled(for: surface) {
            agentModeStore.setAgentEnabled(true, for: surface)
        }
    }

    private func clearMode() {
        DeckModePick.set(nil, for: surface)
        agentModeStore.setAgentEnabled(false, for: surface)
    }
}

/// Templates ⌃ off Bots home: the mode's templates (Docs · Slides · Sites ·
/// Sheets), on the tab of the picked mode.
private struct DeckTemplatesSheet: View {
    let preferredMode: AgentModeTile?
    let onSelect: (ArtifactTemplate) -> Void

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                Text("Templates")
                    .font(.system(size: 17, weight: .semibold))
                    .foregroundColor(Color("TextPrimary"))
                ArtifactModeGallery(preferredMode: preferredMode, onSelectTemplate: onSelect)
            }
            .padding(.horizontal, 16)
            .padding(.top, 20)
            .padding(.bottom, 24)
        }
        .background(Color("BgPrimary"))
        .presentationDetents([.medium, .large])
        .presentationDragIndicator(.visible)
    }
}

// MARK: - Card and trays

/// Which part of the deck a probe rect belongs to (ComposerDeckJoinTests).
enum DeckJoinPart: Hashable { case card, topTray, bottomTray }

/// The drawn rect of the card and its trays, plus the card's radius and
/// shadow. Read only by the join tests; nothing in the app reads it.
struct DeckJoinProbe {
    let bounds: Anchor<CGRect>
    var radius: CGFloat = 0
    var shadowOpacity: Double = 0
}

struct DeckJoinProbeKey: PreferenceKey {
    static let defaultValue: [DeckJoinPart: DeckJoinProbe] = [:]
    static func reduce(value: inout [DeckJoinPart: DeckJoinProbe], nextValue: () -> [DeckJoinPart: DeckJoinProbe]) {
        value.merge(nextValue()) { $1 }
    }
}

/// The composer card's chrome: fill, continuous corners, a full border on
/// every side (screenshot 14) and a shadow. While a deck shows the card keeps
/// its whole border and drops the shadow, so nothing falls across the trays.
struct ComposerCardChrome: ViewModifier {
    var radius: CGFloat
    /// A tray shows above or below the card.
    var decked: Bool = false
    var border: Color = Color("BorderSubtle")
    var lineWidth: CGFloat = 1
    var dash: [CGFloat] = []
    /// The chip on the top border: the line stops either side of it.
    var gapWidth: CGFloat = 0
    var gapTrailingInset: CGFloat = 0

    private var shadowOpacity: Double { decked ? 0 : 0.04 }

    func body(content: Content) -> some View {
        let style = StrokeStyle(lineWidth: lineWidth, dash: dash)
        // Decked: Desktop's plain round corner, so it meets the trays' walls
        // exactly; otherwise the iOS continuous corner.
        let corner: RoundedCornerStyle = decked ? .circular : .continuous
        content
            .background(Color("BgPanel"))
            .clipShape(RoundedRectangle(cornerRadius: radius, style: corner))
            .overlay(
                RoundedRectangle(cornerRadius: radius, style: corner)
                    .stroke(border, style: style)
                    .mask { chipGapMask }
            )
            .shadow(color: .black.opacity(shadowOpacity), radius: decked ? 0 : 1, y: decked ? 0 : 1)
            .shadow(color: .black.opacity(decked ? 0 : 0.03), radius: decked ? 0 : 4, y: decked ? 0 : 2)
            .anchorPreference(key: DeckJoinProbeKey.self, value: .bounds) {
                [.card: DeckJoinProbe(bounds: $0, radius: radius, shadowOpacity: shadowOpacity)]
            }
    }

    /// Everything but the chip's gap. Padded out so the stroke's outer half stays.
    private var chipGapMask: some View {
        Rectangle()
            .padding(-2)
            .overlay(alignment: .topTrailing) {
                Rectangle()
                    .frame(width: gapWidth, height: 6)
                    .alignmentGuide(VerticalAlignment.top) { d in d[VerticalAlignment.center] }
                    .padding(.trailing, gapTrailingInset)
                    .blendMode(.destinationOut)
            }
            .compositingGroup()
    }
}

/// A tray on one edge of the card: card-width, the card's fill and border,
/// 18 pt corners on its open side and no line on its card side, running
/// `DeckGeometry.tuck` in under the card (drawn below it).
///
/// The tray's layout height is the content's own: only the part that shows
/// past the card's drawn edge (12-01: no negative layout padding, which left
/// the bottom tray ~70 pt instead of 34 for a reason never found). The tuck
/// is drawn as an extension of the tray's background toward the card, and the
/// join probe sits on that extended shape, so the tests still see the tuck.
struct DeckTrayChrome: ViewModifier {
    /// The card edge the tray hangs from: .bottom = under the card.
    let edge: VerticalEdge
    /// Room inside the card's frame before its drawn edge on this side (the
    /// chip's room above the card).
    var cardInset: CGFloat = 0
    var border: Color = Color("BorderSubtle")
    /// The composer draws one DeckShell behind the trays and the card, so the
    /// tray draws no fill or walls of its own (they were lost past the card's
    /// corners, so the tray looked cut off from the card).
    @Environment(\.deckShellDrawn) private var shellDrawn

    func body(content: Content) -> some View {
        let under = edge == .bottom
        content
            .frame(maxWidth: .infinity, alignment: .leading)
            // A background never changes the content's size, so the negative
            // padding here only grows the drawn tray toward the card.
            .background(alignment: under ? .bottom : .top) {
                trayShape(under: under)
                    .anchorPreference(key: DeckJoinProbeKey.self, value: .bounds) {
                        [under ? .bottomTray : .topTray: DeckJoinProbe(bounds: $0)]
                    }
                    .padding(under ? .top : .bottom, -(DeckGeometry.tuck + cardInset))
            }
    }

    /// The tray's fill and walls (none inside a composer's one DeckShell).
    private func trayShape(under: Bool) -> some View {
        let r = DeckGeometry.radius
        return ZStack {
            Color.clear
            if !shellDrawn {
                UnevenRoundedRectangle(topLeadingRadius: under ? 0 : r, bottomLeadingRadius: under ? r : 0,
                                       bottomTrailingRadius: under ? r : 0, topTrailingRadius: under ? 0 : r)
                    .fill(Color("BgPanel"))
                DeckOutline(radius: r)
                    .rotation(.degrees(under ? 0 : 180))
                    .stroke(border, lineWidth: 1)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .accessibilityHidden(true)
    }
}

/// The composer's one outer tray (Desktop DECK_TRAY_SURFACE + TOP_DECK_JOIN as
/// one shape): card-width, the card's fill and border, 18 pt corners, drawn
/// behind the top row, the card and the bottom row. The card's own full border
/// sits on top of it, so the shell's walls run straight past the card's
/// corners like Desktop screenshot 14.
struct DeckShell: View {
    /// Room in the frame above the drawn top (the chip's room over the card).
    var topInset: CGFloat = 0
    var border: Color = Color("BorderSubtle")

    var body: some View {
        RoundedRectangle(cornerRadius: DeckGeometry.radius, style: .circular)
            .fill(Color("BgPanel"))
            .overlay(
                RoundedRectangle(cornerRadius: DeckGeometry.radius, style: .circular)
                    .stroke(border, lineWidth: 1)
            )
            .padding(.top, topInset)
            .accessibilityHidden(true)
    }
}

private struct DeckShellDrawnKey: EnvironmentKey {
    static let defaultValue = false
}

extension EnvironmentValues {
    /// True inside a composer that draws one DeckShell behind its trays.
    var deckShellDrawn: Bool {
        get { self[DeckShellDrawnKey.self] }
        set { self[DeckShellDrawnKey.self] = newValue }
    }
}

extension View {
    func deckTray(_ edge: VerticalEdge, cardInset: CGFloat = 0, border: Color = Color("BorderSubtle")) -> some View {
        modifier(DeckTrayChrome(edge: edge, cardInset: cardInset, border: border))
    }
}

/// A tray's two walls and its rounded open edge (drawn for a tray under the
/// card, rotated for one above); the card side has no line.
private struct DeckOutline: Shape {
    var radius: CGFloat
    func path(in rect: CGRect) -> Path {
        let r = min(radius, rect.width / 2, rect.height)
        var path = Path()
        path.move(to: CGPoint(x: rect.minX, y: rect.minY))
        path.addLine(to: CGPoint(x: rect.minX, y: rect.maxY - r))
        path.addArc(center: CGPoint(x: rect.minX + r, y: rect.maxY - r), radius: r,
                    startAngle: .degrees(180), endAngle: .degrees(90), clockwise: true)
        path.addLine(to: CGPoint(x: rect.maxX - r, y: rect.maxY))
        path.addArc(center: CGPoint(x: rect.maxX - r, y: rect.maxY - r), radius: r,
                    startAngle: .degrees(90), endAngle: .degrees(0), clockwise: true)
        path.addLine(to: CGPoint(x: rect.maxX, y: rect.minY))
        return path
    }
}

// MARK: - Top deck tray

/// The tray above the composer card (Desktop TOP_DECK_JOIN, ChatComposer
/// `composer-top-deck`): the bottom deck mirrored. Card-width, rounded on top,
/// no bottom line, tucked 27 pt in behind the card's top edge.
///
/// It shows exactly `DeckGeometry.visible` (40 pt) above the card's drawn top
/// edge, the same as the bottom deck under it. Its layout height is that less
/// `cardInset` (the card's own chip room above its edge). The row sits in the
/// top part, clear of the chip: 2 pt top pad, then a 26 pt row, then the
/// chip's rise (12 pt) down to the card's edge.
struct ComposerTopDeckTray<Content: View>: View {
    /// Room inside the card's frame above its drawn top edge (chip room).
    var cardInset: CGFloat = 0
    /// How far the chip on the card's top border rises above it; the row
    /// stays above it. At least `cardInset` for the 40 pt to hold.
    var chipClearance: CGFloat = 0
    /// Sideways scroll, for a row that can outgrow the card (the "It can"
    /// toggles; it may also grow a second line, its tool logos). Off for the
    /// bot thread's tabs, which always fit the card's width at a fixed height.
    var scrolls: Bool = true
    var border: Color = Color("BorderSubtle")
    @ViewBuilder let content: () -> Content

    private static var topPadding: CGFloat { 2 }

    /// The row's height: the visible part above the chip, less the top pad.
    private var rowHeight: CGFloat {
        max(0, DeckGeometry.visible - chipClearance - Self.topPadding)
    }

    var body: some View {
        row
            .padding(.top, Self.topPadding)
            .padding(.bottom, max(0, chipClearance - cardInset))
            .deckTray(.top, cardInset: cardInset, border: border)
    }

    @ViewBuilder private var row: some View {
        if scrolls {
            ScrollView(.horizontal, showsIndicators: false) {
                content()
                    .padding(.horizontal, 8)
                    .frame(minHeight: rowHeight)
            }
        } else {
            // Laid out in the card's width, so the tabs shrink and truncate
            // to fit instead of running off the side.
            content()
                .padding(.horizontal, 8)
                .frame(maxWidth: .infinity, alignment: .leading)
                .frame(height: rowHeight)
        }
    }
}


// MARK: - Artifacts ▾

/// Artifacts ▾ in the deck (web DeckArtifactsMenu): pinned artifacts, the
/// three most recent, and a way into the Artifacts library.
struct DeckArtifactsSheet: View {
    var onAllArtifacts: (() -> Void)? = nil
    /// Attach on a Recent card puts the artifact in the message.
    var onAttach: ((ArtifactV2Summary) -> Void)? = nil

    @EnvironmentObject private var modeStore: AppModeStore
    @Environment(\.dismiss) private var dismiss

    private enum LoadState { case loading, loaded([ArtifactV2Summary]), failed }
    @State private var state: LoadState = .loading
    @State private var openArtifact: ArtifactV2Summary? = nil
    @State private var openPin: DeckPin? = nil
    @ObservedObject private var pinsStore = DeckPinsStore.shared

    private let columns = [GridItem(.flexible(), spacing: 10), GridItem(.flexible(), spacing: 10)]

    var body: some View {
        VStack(spacing: 0) {
            Capsule()
                .fill(Color("BorderStrong"))
                .frame(width: 36, height: 5)
                .padding(.top, 8)
                .padding(.bottom, 12)

            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    heading("Pinned")
                    // Pins live per user on the runtime (DeckPinsStore, web deck-pins);
                    // Pin / Unpin is on the artifact card's ⋯ menu.
                    if pinsStore.pins.isEmpty {
                        VStack(spacing: 8) {
                            EmptyArt(kind: .sheets, size: .panel)
                            (Text("Nothing pinned yet. Open an artifact and choose ")
                                + Text("Pin to deck").fontWeight(.semibold).foregroundColor(Color("TextPrimary"))
                                + Text("."))
                                .font(.system(size: 12.5))
                                .foregroundColor(Color("TextSecondary"))
                                .multilineTextAlignment(.center)
                        }
                        .frame(maxWidth: .infinity)
                        .padding(.horizontal, 16)
                        .padding(.vertical, 20)
                        .overlay(
                            RoundedRectangle(cornerRadius: 12)
                                .strokeBorder(Color("BorderStrong"), style: StrokeStyle(lineWidth: 1, dash: [4, 3]))
                        )
                    } else {
                        LazyVGrid(columns: columns, spacing: 10) {
                            ForEach(pinsStore.pins) { pin in
                                Button(action: { openPin = pin }) { pinCard(pin) }
                                    .buttonStyle(.plain)
                                    .accessibilityLabel("Open \(pin.title)")
                            }
                        }
                    }

                    heading("Recent")
                        .padding(.top, 16)
                    recent

                    Button(action: {
                        dismiss()
                        if let onAllArtifacts {
                            onAllArtifacts()
                        } else {
                            modeStore.selectBarItem(.artifacts)
                        }
                    }) {
                        HStack(spacing: 6) {
                            Text("Open Artifacts")
                            Image(systemName: "arrow.right")
                                .font(.system(size: 12))
                        }
                        .font(.system(size: 13, weight: .medium))
                        .foregroundColor(Color("TextSecondary"))
                        .padding(.horizontal, 4)
                        .padding(.vertical, 8)
                    }
                    .buttonStyle(.plain)
                    .padding(.top, 8)
                }
                .padding(.horizontal, 16)
                .padding(.bottom, 20)
            }
        }
        .background(Color("BgPrimary"))
        .presentationDetents([.medium, .large])
        .presentationCornerRadius(28)
        .presentationDragIndicator(.hidden)
        .task { await load() }
        .task { await pinsStore.load() }
        .fullScreenCover(item: $openArtifact) { summary in
            V2ArtifactView(artifactId: summary.id, initialTitle: summary.title)
        }
        .fullScreenCover(item: $openPin) { pin in
            V2ArtifactView(artifactId: pin.id, initialTitle: pin.title)
        }
    }

    private func pinCard(_ pin: DeckPin) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            ZStack {
                Color("FillNeutral")
                Image(ArtifactV2Kind.iconAsset(for: pin.kind))
                    .resizable()
                    .frame(width: 16, height: 16)
            }
            .aspectRatio(16 / 9, contentMode: .fit)
            VStack(alignment: .leading, spacing: 2) {
                Text(pin.title)
                    .font(.system(size: 13.5, weight: .medium))
                    .foregroundColor(Color("TextPrimary"))
                    .lineLimit(1)
                Text(ArtifactV2Kind(rawValue: pin.kind)?.noun ?? pin.kind.capitalized)
                    .font(.system(size: 12))
                    .foregroundColor(Color("TextTertiary"))
                    .lineLimit(1)
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 10)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color("BgPanel"))
        .clipShape(RoundedRectangle(cornerRadius: 12))
        .overlay(RoundedRectangle(cornerRadius: 12).stroke(Color("BorderSubtle"), lineWidth: 1))
    }

    private func heading(_ label: String) -> some View {
        Text(label.uppercased())
            .font(.system(size: 11, weight: .semibold))
            .tracking(0.5)
            .foregroundColor(Color("TextTertiary"))
            .padding(.horizontal, 4)
            .padding(.bottom, 8)
    }

    @ViewBuilder
    private var recent: some View {
        switch state {
        case .loading:
            statusLine("Loading…")
        case .failed:
            statusLine("Couldn’t load artifacts")
        case .loaded(let items) where items.isEmpty:
            FriendlyStateView(title: "No artifacts yet", art: .sheets, size: .panel)
        case .loaded(let items):
            LazyVGrid(columns: columns, spacing: 10) {
                ForEach(items) { artifact in
                    VStack(spacing: 0) {
                        Button(action: { openArtifact = artifact }) {
                            card(artifact)
                        }
                        .buttonStyle(.plain)
                        HStack(spacing: 8) {
                            if onAttach != nil {
                                actionButton("Attach", icon: "paperclip") {
                                    onAttach?(artifact)
                                    dismiss()
                                }
                            }
                            actionButton("Open", icon: "arrow.up.right") { openArtifact = artifact }
                        }
                        .padding(.top, 6)
                    }
                }
            }
        }
    }

    private func actionButton(_ label: String, icon: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 4) {
                Image(systemName: icon).font(.system(size: 11))
                Text(label)
            }
            .font(.system(size: 12.5, weight: .medium))
            .foregroundColor(Color("TextSecondary"))
            .frame(maxWidth: .infinity, minHeight: 32)
            .background(Color("FillNeutral"))
            .clipShape(RoundedRectangle(cornerRadius: 8))
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
    }

    private func statusLine(_ text: String) -> some View {
        Text(text)
            .font(.system(size: 12.5))
            .foregroundColor(Color("TextTertiary"))
            .padding(.horizontal, 4)
    }

    private func card(_ artifact: ArtifactV2Summary) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            ZStack {
                Color("FillNeutral")
                Image(ArtifactV2Kind.iconAsset(for: artifact.kind))
                    .resizable()
                    .frame(width: 16, height: 16)
            }
            .aspectRatio(16 / 9, contentMode: .fit)

            VStack(alignment: .leading, spacing: 2) {
                Text(artifact.title)
                    .font(.system(size: 13.5, weight: .medium))
                    .foregroundColor(Color("TextPrimary"))
                    .lineLimit(1)
                Text(meta(artifact))
                    .font(.system(size: 12))
                    .foregroundColor(Color("TextTertiary"))
                    .lineLimit(1)
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 10)
        }
        .background(Color("BgPanel"))
        .clipShape(RoundedRectangle(cornerRadius: 12))
        .overlay(RoundedRectangle(cornerRadius: 12).stroke(Color("BorderSubtle"), lineWidth: 1))
    }

    /// "Doc · updated 3 h ago" (web deckRelativeTime).
    private func meta(_ artifact: ArtifactV2Summary) -> String {
        let label = artifact.knownKind?.noun ?? artifact.kind.capitalized
        guard let date = artifact.updatedDate else { return label }
        let s = Int(Date().timeIntervalSince(date))
        let when: String
        if s < 60 { when = "just now" }
        else if s < 3600 { when = "\(Int((Double(s) / 60).rounded())) min ago" }
        else if s < 86_400 { when = "\(Int((Double(s) / 3600).rounded())) h ago" }
        else if s < 86_400 * 7 { when = "\(Int((Double(s) / 86_400).rounded())) d ago" }
        else { when = date.formatted(date: .numeric, time: .omitted) }
        return "\(label) · updated \(when)"
    }

    private func load() async {
        do {
            let page = try await ArtifactsV2Client.shared.list(ArtifactV2ListQuery(limit: 20))
            // Plans are listed in Plans, never in the deck.
            let latest = page.items
                .filter { $0.kind != "plan" }
                .sorted { ($0.updatedDate ?? .distantPast) > ($1.updatedDate ?? .distantPast) }
                .prefix(3)
            state = .loaded(Array(latest))
        } catch {
            state = .failed
        }
    }
}
