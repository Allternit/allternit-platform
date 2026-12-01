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

// MARK: - Deck band

/// The composer's bottom deck (web ComposerDeck + DeckSelectors), drawn like
/// the Desktop dock (item 61): one strip tucked under the card in the card's
/// fill with a 1 pt border and no top line, 18 pt bottom corners, about 34 pt
/// showing. One line: "◆ Agent mode ⌃" (opens the mode menu upward), 12 pt,
/// the mode's description, then the tag for what it makes. Plugins and
/// Artifacts live in the + sheet (F2, 11-29).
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
    /// The card's live corner radius (open 22, rest 26): the tray tucks
    /// under it far enough to pass its continuous corner (DeckTuck).
    var cardRadius: CGFloat = 22
    /// The card's drawn height: under the short rest pill the strip tucks
    /// only to its middle, where its side is widest (DeckTuck).
    var cardHeight: CGFloat = .infinity
    /// The card's border colour, so the tray's walls continue the card's.
    var border: Color = Color("BorderSubtle")

    @EnvironmentObject private var modeStore: AppModeStore
    @EnvironmentObject private var agentModeStore: AgentModeStore
    @Environment(\.chatBot) private var chatBot

    private var surface: AppMode { modeStore.mode }
    /// The chat's deck shows what a send will use: a mode only once agent
    /// mode is on.
    private var current: ChatDeckMode? {
        guard agentModeStore.isAgentEnabled(for: surface) else { return nil }
        return ChatDeckMode.picked(tile: agentModeStore.selectedTile(for: surface), surface: surface,
                                   in: chatBot == nil ? ChatDeckMode.chat : ChatDeckMode.bot)
    }

    var body: some View {
        // Just the row: the current mode, its one-line detail and the tag for
        // what it makes. Plugins and Artifacts live in + and @.
        HStack(spacing: 8) {
            if let sessionKind {
                sessionKindLabel(sessionKind)
            } else {
                modeMenu
            }
            Spacer(minLength: 0)
        }
        .padding(.horizontal, variant == .full ? 16 : 12)
        // Full width and tucked under the card past its round bottom
        // corners, so the strip fills them and its side walls run on from the
        // card's sides. Only the part below the card shows (~34 pt).
        .deckTray(.bottom, cardRadius: cardRadius, cardHeight: cardHeight, border: border,
                  innerPadding: 3, outerPadding: 5,
                  minVisibleHeight: 34, radius: 18)
    }

    private func sessionKindLabel(_ kind: ArtifactStudioKind) -> some View {
        HStack(spacing: 6) {
            Image(kind.iconAsset)
                .resizable()
                .frame(width: 14, height: 14)
            Text(kind.label)
                .font(.system(size: 13, weight: .medium))
        }
        .foregroundColor(Color("TextSecondary"))
        .frame(minHeight: 26)
        .accessibilityElement(children: .combine)
    }

    // MARK: Agent mode ▾

    private var modeMenu: some View {
        let list = chatBot == nil ? ChatDeckMode.chat : ChatDeckMode.bot
        // With no mode picked the deck shows Agent (auto), what a send uses.
        let shown = current ?? list.first { $0.id == "agent" } ?? list.first
        return Menu {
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
                let line = shown.deckLine
                let isAgent = shown.id == "agent"
                HStack(spacing: 12) {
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
                            .font(.system(size: 13, weight: .medium))
                            .lineLimit(1)
                        Image(systemName: "chevron.up")
                            .font(.system(size: 8, weight: .bold))
                            .opacity(0.6)
                    }
                    .foregroundColor(current == nil || isAgent ? Color("TextSecondary") : shown.color)
                    .fixedSize()
                    HStack(spacing: 8) {
                        Text(line.detail)
                            .font(.system(size: 13))
                            .foregroundColor(Color("TextSecondary"))
                            .lineLimit(1)
                            .truncationMode(.tail)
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
                .frame(minHeight: 26)
                .contentShape(Rectangle())
                .accessibilityElement(children: .combine)
                .accessibilityLabel("Agent mode: \(shown.label), \(line.detail)\(line.tag.map { ", makes \($0)" } ?? ""). Change mode")
            }
        }
        .buttonStyle(.plain)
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

// MARK: - Card and tray join

/// The card's edges a tray is joined to.
struct DeckJoin: OptionSet, Hashable {
    let rawValue: Int
    static let top = DeckJoin(rawValue: 1)
    static let bottom = DeckJoin(rawValue: 2)
}

/// How far a tray runs in under the composer card, worked out from the card's
/// live corner radius so it holds for the open card (22) and the rest pill
/// (26) alike. A continuous (squircle) corner of radius r leaves the straight
/// side about 1.528 r from the edge; the tray tucks past that point so its
/// walls start behind the card's straight sides and meet them with no notch.
/// A card too short for two full corners (the rest pill) is all curve, so the
/// reach stops at half its height, where its side is widest.
enum DeckTuck {
    /// Where a continuous corner leaves the straight side, in radii.
    static let continuousReach: CGFloat = 1.528
    /// Past the curve's start, so the tray's walls begin on a straight side.
    static let margin: CGFloat = 2

    /// Distance from the card's edge to where its corner curve ends, rounded
    /// up to a whole point.
    static func cornerReach(cardRadius: CGFloat, cardHeight: CGFloat = .infinity) -> CGFloat {
        guard cardRadius > 0 else { return 0 }
        return min((cardRadius * continuousReach).rounded(.up), halfHeight(cardHeight))
    }

    /// How far the tray runs in under the card: the corner's reach plus the
    /// margin, never past the middle of a short card.
    static func underCard(cardRadius: CGFloat, cardHeight: CGFloat = .infinity) -> CGFloat {
        guard cardRadius > 0 else { return 0 }
        return min(cornerReach(cardRadius: cardRadius) + margin, halfHeight(cardHeight))
    }

    private static func halfHeight(_ height: CGFloat) -> CGFloat {
        height.isFinite && height > 0 ? height / 2 : .infinity
    }
}

/// Which part of the join a probe rect belongs to (ComposerDeckJoinTests).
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

/// The composer card's chrome: fill, continuous corners, border and shadow.
/// On an edge a tray is joined to, the border has no line (the corner and
/// the edge are cut from it) and runs straight down the corner's reach,
/// where the tray's walls take over; the shadow is off while any tray shows
/// so it never falls across the join.
struct ComposerCardChrome: ViewModifier {
    var radius: CGFloat
    var join: DeckJoin = []
    /// The card's height, for the rest pill's shorter reach (nil = tall).
    var height: CGFloat = .infinity
    var border: Color = Color("BorderSubtle")
    var lineWidth: CGFloat = 1
    var dash: [CGFloat] = []
    /// The chip on the top border: the line stops either side of it.
    var gapWidth: CGFloat = 0
    var gapTrailingInset: CGFloat = 0

    private var reach: CGFloat {
        join.isEmpty ? 0 : DeckTuck.cornerReach(cardRadius: radius, cardHeight: height)
    }
    private var shadowOpacity: Double { join.isEmpty ? 0.04 : 0 }

    func body(content: Content) -> some View {
        let style = StrokeStyle(lineWidth: lineWidth, dash: dash)
        content
            .background(Color("BgPanel"))
            .clipShape(RoundedRectangle(cornerRadius: radius, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: radius, style: .continuous)
                    .stroke(border, style: style)
                    .mask { borderMask }
            )
            .overlay(DeckJoinSides(reach: reach, join: join).stroke(border, style: style))
            .shadow(color: .black.opacity(shadowOpacity), radius: join.isEmpty ? 1 : 0, y: join.isEmpty ? 1 : 0)
            .shadow(color: .black.opacity(join.isEmpty ? 0.03 : 0), radius: join.isEmpty ? 4 : 0, y: join.isEmpty ? 2 : 0)
            .anchorPreference(key: DeckJoinProbeKey.self, value: .bounds) {
                [.card: DeckJoinProbe(bounds: $0, radius: radius, shadowOpacity: shadowOpacity)]
            }
    }

    /// Everything but the chip gap and the joined edges. Padded out so the
    /// stroke's outer half stays.
    private var borderMask: some View {
        Rectangle()
            .padding(-2)
            .overlay(alignment: .topTrailing) {
                Rectangle()
                    .frame(width: gapWidth, height: 6)
                    .alignmentGuide(VerticalAlignment.top) { d in d[VerticalAlignment.center] }
                    .padding(.trailing, gapTrailingInset)
                    .blendMode(.destinationOut)
            }
            .overlay(alignment: .top) {
                if join.contains(.top) {
                    Rectangle().frame(height: reach + 2).blendMode(.destinationOut)
                }
            }
            .overlay(alignment: .bottom) {
                if join.contains(.bottom) {
                    Rectangle().frame(height: reach + 2).blendMode(.destinationOut)
                }
            }
            .compositingGroup()
    }
}

/// The card's straight sides through the cut corners of a joined edge.
private struct DeckJoinSides: Shape {
    var reach: CGFloat
    var join: DeckJoin
    func path(in rect: CGRect) -> Path {
        var path = Path()
        guard reach > 0 else { return path }
        for x in [rect.minX, rect.maxX] {
            if join.contains(.top) {
                path.move(to: CGPoint(x: x, y: rect.minY))
                path.addLine(to: CGPoint(x: x, y: rect.minY + reach))
            }
            if join.contains(.bottom) {
                path.move(to: CGPoint(x: x, y: rect.maxY - reach))
                path.addLine(to: CGPoint(x: x, y: rect.maxY))
            }
        }
        return path
    }
}

/// A tray joined to one edge of the card: the card's fill and border, round
/// corners on its open side, and its card side running `DeckTuck.underCard`
/// in under the card (drawn below it) so its walls continue the card's.
struct DeckTrayChrome: ViewModifier {
    /// The card edge the tray hangs from: .bottom = under the card.
    let edge: VerticalEdge
    let cardRadius: CGFloat
    var cardHeight: CGFloat = .infinity
    /// Room inside the card's frame before its drawn edge on this side (the
    /// chip's room above the card).
    var cardInset: CGFloat = 0
    var border: Color = Color("BorderSubtle")
    /// Visible padding between the card's edge and the content.
    var innerPadding: CGFloat
    /// Padding on the open side.
    var outerPadding: CGFloat
    /// Visible height at least (the part outside the card).
    var minVisibleHeight: CGFloat
    /// The tray's own corners on its open side.
    var radius: CGFloat = 16

    func body(content: Content) -> some View {
        let tuck = DeckTuck.underCard(cardRadius: cardRadius, cardHeight: cardHeight)
        let under = edge == .bottom
        content
            .padding(under ? .top : .bottom, innerPadding + tuck)
            .padding(under ? .bottom : .top, outerPadding)
            .frame(minHeight: minVisibleHeight + tuck)
            .background(
                UnevenRoundedRectangle(topLeadingRadius: under ? 0 : radius, bottomLeadingRadius: under ? radius : 0,
                                       bottomTrailingRadius: under ? radius : 0, topTrailingRadius: under ? 0 : radius)
                    .fill(Color("BgPanel"))
            )
            .overlay(
                DeckOutline(radius: radius)
                    .rotation(.degrees(under ? 0 : 180))
                    .stroke(border, lineWidth: 1)
            )
            .anchorPreference(key: DeckJoinProbeKey.self, value: .bounds) {
                [under ? .bottomTray : .topTray: DeckJoinProbe(bounds: $0)]
            }
            .padding(under ? .top : .bottom, -(tuck + cardInset))
    }
}

extension View {
    func deckTray(_ edge: VerticalEdge, cardRadius: CGFloat, cardHeight: CGFloat = .infinity, cardInset: CGFloat = 0,
                  border: Color = Color("BorderSubtle"), innerPadding: CGFloat, outerPadding: CGFloat,
                  minVisibleHeight: CGFloat, radius: CGFloat = 16) -> some View {
        modifier(DeckTrayChrome(edge: edge, cardRadius: cardRadius, cardHeight: cardHeight, cardInset: cardInset,
                                border: border, innerPadding: innerPadding, outerPadding: outerPadding,
                                minVisibleHeight: minVisibleHeight, radius: radius))
    }
}

/// Sides and bottom of the deck tray — its top edge hides under the card.
private struct DeckOutline: Shape {
    var radius: CGFloat = 16
    func path(in rect: CGRect) -> Path {
        let r: CGFloat = radius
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

/// The tray above the composer card (ThreadComposer `thread-top-deck`): the
/// bottom deck mirrored, sitting right on the card and tucked under its top
/// edge past the corners; one line that scrolls sideways.
struct ComposerTopDeckTray<Content: View>: View {
    /// The card's live corner radius and height (DeckTuck).
    var cardRadius: CGFloat = 22
    var cardHeight: CGFloat = .infinity
    /// Room inside the card's frame above its drawn top edge (chip room).
    var cardInset: CGFloat = 0
    /// Extra visible room under the row so it clears the chip on the card's
    /// top border.
    var chipClearance: CGFloat = 0
    var border: Color = Color("BorderSubtle")
    @ViewBuilder let content: () -> Content

    var body: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            content().padding(.horizontal, 8)
        }
        .deckTray(.top, cardRadius: cardRadius, cardHeight: cardHeight, cardInset: cardInset, border: border,
                  innerPadding: max(6, chipClearance), outerPadding: 6,
                  minVisibleHeight: 46 + max(0, chipClearance - 6))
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
