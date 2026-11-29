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

    /// The deck's one-line detail and the tag for the artifact the mode makes.
    var deckLine: (detail: String, tag: String) {
        switch entry.id {
        case "agent": return ("picks the format", "Any")
        case "swarms": return ("many agents, one job", "Report")
        case "docs": return ("a written document", "Doc")
        case "sheets": return ("a spreadsheet", "Sheet")
        case "slides": return ("a slide deck", "Slides")
        case "pdf": return ("edit, fill in and sign", "PDF")
        case "page": return ("a single web page", "Page")
        case "dashboard": return ("numbers you watch", "Dashboard")
        case "ops": return ("watch a deploy or server", "Ops")
        case "design": return ("a visual design", "Design")
        case "image": return ("an image", "Image")
        case "video": return ("a short clip", "Video")
        case "motion": return ("an animated explainer", "Motion")
        case "app": return ("an app", "App")
        case "build": return ("a website or app", "Site")
        case "research": return ("a cited report", "Report")
        default: return (entry.label, entry.artifact ? "Artifact" : "Any")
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

/// The composer's bottom deck (web ComposerDeck + DeckSelectors): a tray
/// tucked behind the card's bottom edge holding Agent mode ▾ | Plugins ▾ |
/// Artifacts ▾ on one line that scrolls sideways when it outgrows the phone.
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
    /// The tray's own bottom corners (the deck's size before the tray).
    private let radius: CGFloat = 16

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
        // corners, so the tray fills them and its side walls run on from the
        // card's sides. Only the part below the card shows.
        .padding(.top, (variant == .full ? 8 : 6) + DeckTuck.underCard)
        .padding(.bottom, variant == .full ? 6 : 4)
        .frame(minHeight: (variant == .full ? 40 : 34) + DeckTuck.underCard)
        .background(
            UnevenRoundedRectangle(bottomLeadingRadius: radius, bottomTrailingRadius: radius)
                .fill(Color("BgPanel"))
        )
        .overlay(
            DeckOutline(radius: radius)
                .stroke(Color("BorderSubtle"), lineWidth: 1)
        )
        .padding(.top, -DeckTuck.underCard)
    }

    private func sessionKindLabel(_ kind: ArtifactStudioKind) -> some View {
        HStack(spacing: 6) {
            Image(kind.iconAsset)
                .resizable()
                .frame(width: 14, height: 14)
            Text(kind.label)
                .font(.system(size: 12, weight: .bold))
        }
        .foregroundColor(Color("TextSecondary"))
        .padding(.horizontal, 6)
        .frame(minHeight: 28)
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
                        Text("\(mode.deckLine.detail) · \(mode.deckLine.tag)")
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
                HStack(spacing: 6) {
                    Image(shown.icon)
                        .resizable()
                        .frame(width: 14, height: 14)
                    Text(shown.id == "agent" ? "Agent mode" : shown.label)
                        .font(.system(size: 12, weight: .bold))
                        .foregroundColor(current == nil ? Color("TextSecondary") : shown.color)
                        .lineLimit(1)
                    Image(systemName: "chevron.up")
                        .font(.system(size: 8, weight: .bold))
                        .opacity(0.6)
                        .foregroundColor(Color("TextSecondary"))
                    Text("· \(line.detail)")
                        .font(.system(size: 12))
                        .foregroundColor(Color("TextSecondary"))
                        .lineLimit(1)
                        .truncationMode(.tail)
                    Text(line.tag)
                        .font(.system(size: 11, weight: .semibold))
                        .foregroundColor(Color("TextSecondary"))
                        .padding(.horizontal, 7)
                        .padding(.vertical, 2)
                        .background(Capsule().strokeBorder(Color("BorderSubtle"), lineWidth: 1))
                        .lineLimit(1)
                        .fixedSize()
                }
                .padding(.horizontal, 6)
                .frame(minHeight: 28)
                .contentShape(Rectangle())
                .accessibilityElement(children: .combine)
                .accessibilityLabel("Agent mode: \(shown.label), \(line.detail), makes \(line.tag). Change mode")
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

/// How far the bottom tray runs in under the composer card. The card is
/// open (continuous corners, radius 22) whenever the tray shows, and a
/// continuous corner starts curving about 1.53 radii from the edge, so 34
/// clears it: the tray's walls start behind the card's straight sides and
/// meet them with no notch at the corners.
enum DeckTuck {
    static let underCard: CGFloat = 34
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

/// The tray above the composer card (ThreadComposer `thread-top-deck`):
/// tucked 8pt under the card's top edge, one line that scrolls sideways.
struct ComposerTopDeckTray<Content: View>: View {
    @ViewBuilder let content: () -> Content

    var body: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            content().padding(.horizontal, 8)
        }
        .padding(.top, 6)
        .padding(.bottom, 6 + 8)
        .frame(minHeight: 46 + 8)
        .background(
            UnevenRoundedRectangle(topLeadingRadius: 16, topTrailingRadius: 16)
                .fill(Color("BgPanel"))
        )
        .overlay(
            DeckOutline()
                .rotation(.degrees(180))
                .stroke(Color("BorderSubtle"), lineWidth: 1)
        )
        .padding(.bottom, -8)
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
