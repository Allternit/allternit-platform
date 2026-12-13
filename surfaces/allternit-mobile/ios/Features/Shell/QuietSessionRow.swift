import SwiftUI
import UIKit

/// The one quiet list row (Claude polish i5): a leading glyph or avatar, a
/// one-line title, an optional status mark, and the last-used time at the
/// right of the title line ("2m", "3h", "Nov 17"). Touch has no hover, so the
/// time is always visible. Used for recents, bot and group rows, and the
/// drawer's section rows, so every list reads the same.
///
/// The status mark is passed in by the caller from real data only (a running
/// spinner, an offline glyph, a warning). Remote-control state
/// (`rc.state` connected / reconnecting / offline / off) is not read by the
/// iOS client yet, so rows show their type glyph until it is.
/// Row sizing. Top level (not nested in the generic row) so every
/// `QuietSessionRow<Leading, Status>` and `QuietSessionGlyph` share one type.
enum QuietSessionRowMetrics {
    /// A session, bot or group row.
    case session
    /// A drawer section row (Projects, Artifacts, ...): larger, no time.
    case nav

    var height: CGFloat { self == .nav ? 50 : 44 }
    var titleSize: CGFloat { self == .nav ? 17 : 16.5 }
    var gap: CGFloat { self == .nav ? 14 : 12 }
}

struct QuietSessionRow<Leading: View, Status: View>: View {
    typealias Metrics = QuietSessionRowMetrics

    let title: String
    var time: String = ""
    var isSelected: Bool = false
    /// Unread / needs-attention rows read a little heavier.
    var emphasized: Bool = false
    var metrics: Metrics = .session
    @ViewBuilder var leading: () -> Leading
    @ViewBuilder var status: () -> Status

    var body: some View {
        HStack(spacing: metrics.gap) {
            leading()
            Text(title)
                .font(.system(size: metrics.titleSize, weight: emphasized ? .semibold : .regular))
                .foregroundColor(Color("TextPrimary"))
                .lineLimit(1)
                .frame(maxWidth: .infinity, alignment: .leading)
            status()
            if !time.isEmpty {
                Text(time)
                    .font(.system(size: 12))
                    .monospacedDigit()
                    .foregroundColor(Color("TextSecondary"))
                    .lineLimit(1)
            }
        }
        .padding(.horizontal, 12)
        .frame(minHeight: metrics.height)
        .background(
            RoundedRectangle(cornerRadius: 12, style: .continuous)
                .fill(isSelected ? Color("BorderStrong").opacity(0.65) : Color.clear)
        )
        .contentShape(Rectangle())
    }
}

extension QuietSessionRow where Leading == QuietSessionGlyph {
    /// Row with a type glyph (SF Symbol) as its leading mark.
    init(title: String, glyph: String, time: String = "", isSelected: Bool = false,
         emphasized: Bool = false, metrics: Metrics = .session,
         @ViewBuilder status: @escaping () -> Status) {
        self.init(title: title, time: time, isSelected: isSelected, emphasized: emphasized,
                  metrics: metrics, leading: { QuietSessionGlyph(name: glyph, metrics: metrics) },
                  status: status)
    }
}

/// The type glyph at the row's left.
struct QuietSessionGlyph: View {
    let name: String
    var metrics: QuietSessionRowMetrics = .session

    var body: some View {
        Image(systemName: name)
            .font(.system(size: metrics == .nav ? 19 : 16))
            .foregroundColor(metrics == .nav ? Color("TextPrimary") : Color("TextSecondary"))
            .frame(width: metrics == .nav ? 24 : 20)
    }
}

// MARK: - Session card (one card for List, Grid and Deck)

/// What a session card shows, whatever the session is (an app chat, a Code
/// thread, a Gizzi terminal, or a session running on your computer). Mirrors
/// the web SessionCard (allternit-ai #1502, Desktop BRIEF "Session cards").
struct SessionCardModel {
    /// Runtime key for the logo ("claude", "codex", "gizzi"...); nil = a plain chat.
    var runtime: String? = nil
    var title: String
    /// "Claude Code · This Mac".
    var subtitle: String
    var status: String? = nil
    var tone: OverviewCardItem.Tone = .idle
    /// Light output preview (last lines), never a black terminal tile.
    var preview: String? = nil
    /// Model, effort, permission.
    var chips: [String] = []
    /// "5m", "2h".
    var time: String? = nil
}

enum SessionCardChips {
    /// Model, effort and permission chips from carried CLI flags; any other
    /// flag becomes one "N flags" chip.
    static func from(flags: [String]) -> [String] {
        var model: String?, effort: String?, permission: String?
        var other = 0
        var i = 0
        while i < flags.count {
            let flag = flags[i]
            let value: String? = (i + 1 < flags.count && !flags[i + 1].hasPrefix("-")) ? flags[i + 1] : nil
            switch flag {
            case "--model", "-m": model = value; i += value == nil ? 0 : 1
            case "--effort", "--reasoning-effort", "--thinking": effort = value ?? "on"; i += value == nil ? 0 : 1
            case "--permission-mode": permission = value; i += value == nil ? 0 : 1
            case "--dangerously-skip-permissions", "--yolo": permission = "bypass"
            default: other += 1; i += value == nil ? 0 : 1
            }
            i += 1
        }
        var chips = [model, effort.map { "effort \($0)" }, permission.map { "\($0) permissions" }].compactMap { $0 }
        if other > 0 { chips.append("\(other) flag\(other == 1 ? "" : "s")") }
        return chips
    }
}

/// The runtime's official logo on a white tile, or a neutral glyph.
struct SessionRuntimeMark: View {
    let runtime: String?
    var size: CGFloat = 24

    var body: some View {
        ModelProviderMark(providerId: runtime ?? "", size: size)
    }
}

/// THE session card: the same content in List, Grid and Deck; only the size
/// adapts. The ⋯ (`menu`) is always visible; `footer` holds the card's actions
/// (On your computer adds Move here / Open a copy there).
struct SessionCardView<Title: View, Menu: View, Footer: View>: View {
    let model: SessionCardModel
    let layout: OverviewLayout
    var working: Bool = false
    var accent: Color = Theme.accentChat
    /// The title, or the rename field in its place.
    @ViewBuilder var title: () -> Title
    @ViewBuilder var menu: () -> Menu
    @ViewBuilder var footer: () -> Footer

    private var deck: Bool { layout == .deck }
    private var list: Bool { layout == .list }

    private var tint: Color {
        switch model.tone {
        case .working: return accent
        case .waiting: return Theme.statusWarning
        case .suggested: return Theme.statusInfo
        case .done, .idle: return Color("TextTertiary")
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .top, spacing: 10) {
                SessionRuntimeMark(runtime: model.runtime, size: deck ? 30 : 26)
                VStack(alignment: .leading, spacing: 2) {
                    title()
                    HStack(spacing: 6) {
                        Text(model.subtitle)
                            .font(.system(size: 12))
                            .foregroundColor(Color("TextSecondary"))
                            .lineLimit(1)
                        if let time = model.time {
                            Text(time)
                                .font(.system(size: 11).monospacedDigit())
                                .foregroundColor(Color("TextTertiary"))
                        }
                    }
                }
                Spacer(minLength: 0)
                menu()
            }
            if let status = model.status { statusPill(status) }
            if let preview = model.preview, !preview.isEmpty {
                // Light output preview, not a black terminal tile.
                Text(preview)
                    .font(.system(size: 11.5, design: .monospaced))
                    .foregroundColor(Color("TextSecondary"))
                    .lineLimit(deck ? 10 : (list ? 2 : 4))
                    .multilineTextAlignment(.leading)
                    .padding(8)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(RoundedRectangle(cornerRadius: 8, style: .continuous).fill(Color("BgTertiary")))
            }
            if !model.chips.isEmpty {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 4) {
                        ForEach(Array(model.chips.enumerated()), id: \.offset) { _, chip in
                            Text(chip)
                                .font(.system(size: 11, design: .monospaced))
                                .foregroundColor(Color("TextSecondary"))
                                .padding(.horizontal, 6)
                                .padding(.vertical, 2)
                                .background(Capsule().fill(Color("BgTertiary")))
                        }
                    }
                }
            }
            if deck { Spacer(minLength: 0) }
            footer()
        }
        .padding(12)
        .frame(maxWidth: .infinity, maxHeight: deck ? .infinity : nil, alignment: .topLeading)
        .background(RoundedRectangle(cornerRadius: 16, style: .continuous).fill(Color("BgPanel")))
        .overlay(
            RoundedRectangle(cornerRadius: 16, style: .continuous)
                .stroke(working ? accent : Color("BorderSubtle"), lineWidth: 1)
        )
        .shadow(color: .black.opacity(deck ? 0.10 : 0), radius: 15, y: 10)
        .contentShape(RoundedRectangle(cornerRadius: 16, style: .continuous))
    }

    private func statusPill(_ word: String) -> some View {
        HStack(spacing: 4) {
            if model.tone == .working {
                Circle().fill(tint).frame(width: 6, height: 6)
                    .phaseAnimator([1.0, 0.35]) { dot, phase in dot.opacity(phase) } animation: { _ in .easeInOut(duration: 0.9) }
            }
            if model.tone == .waiting { Image(systemName: "hand.raised").font(.system(size: 10)) }
            Text(word).lineLimit(1)
        }
        .font(.system(size: 10.5, weight: .semibold))
        .foregroundColor(tint)
        .padding(.horizontal, 6)
        .padding(.vertical, 2)
        .background(Capsule().fill(tint.opacity(0.13)))
    }
}

extension SessionCardView where Footer == EmptyView {
    init(model: SessionCardModel, layout: OverviewLayout, working: Bool = false, accent: Color = Theme.accentChat,
         @ViewBuilder title: @escaping () -> Title, @ViewBuilder menu: @escaping () -> Menu) {
        self.init(model: model, layout: layout, working: working, accent: accent,
                  title: title, menu: menu, footer: { EmptyView() })
    }
}

// MARK: - Hold preview (long-press a session: lifted preview + menu)

/// The last message lines of a session (`GET agent-sessions/:id/messages`),
/// kept for the app's run and saved to the Caches folder. The hold preview
/// shows the last 3; the overview's Grid and Deck cards show up to 3 and 6
/// as a mini chat (FEEDBACK 45).
///
/// When the computer that holds the messages is unreachable, the card still
/// shows a real preview, in this order: the lines saved from the last load,
/// the phone's own local thread (`ACILocalImageStore`), then the session's
/// own text (its name as the ask, its glance / description / waiting state as
/// the reply). "No messages yet" only shows when none of these has anything.
@MainActor
final class SessionHoldPreviewStore: ObservableObject {
    static let shared = SessionHoldPreviewStore()

    struct Line: Identifiable, Equatable, Codable {
        let id: String
        let isUser: Bool
        let text: String
    }

    enum Phase: Equatable { case loading, ready([Line]), empty }

    @Published private(set) var phases: [String: Phase] = [:]
    private let client = AgentChatClient()
    /// The session version each ready phase was loaded at (its updatedAt).
    private var loadedVersion: [String: String] = [:]
    private var inFlight: Set<String> = []
    /// Lines from the last successful load per session, saved across launches.
    private var saved: [String: [Line]] = [:]
    private var savedLoaded = false
    /// Saved sessions kept; the oldest written drop off first.
    private static let savedLimit = 300
    private var savedOrder: [String] = []

    private static var savedURL: URL? {
        FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first?
            .appendingPathComponent("session-preview-lines.json")
    }

    private struct SavedFile: Codable {
        var order: [String]
        var lines: [String: [Line]]
    }

    private func loadSavedIfNeeded() {
        guard !savedLoaded else { return }
        savedLoaded = true
        guard let url = Self.savedURL, let data = try? Data(contentsOf: url),
              let file = try? JSONDecoder().decode(SavedFile.self, from: data) else { return }
        saved = file.lines
        savedOrder = file.order.filter { file.lines[$0] != nil }
    }

    private func save(_ id: String, _ lines: [Line]) {
        loadSavedIfNeeded()
        guard saved[id] != lines else { return }
        saved[id] = lines
        savedOrder.removeAll { $0 == id }
        savedOrder.append(id)
        while savedOrder.count > Self.savedLimit {
            saved[savedOrder.removeFirst()] = nil
        }
        let file = SavedFile(order: savedOrder, lines: saved)
        guard let url = Self.savedURL, let data = try? JSONEncoder().encode(file) else { return }
        try? data.write(to: url, options: .atomic)
    }

    /// What the phone already has for a session without the computer.
    private func offlineLines(_ id: String) -> [Line] {
        loadSavedIfNeeded()
        if let lines = saved[id], !lines.isEmpty { return lines }
        let local = ACILocalImageStore.shared.messages(sessionId: id).compactMap { m -> Line? in
            let text = m.content.trimmingCharacters(in: .whitespacesAndNewlines)
            return text.isEmpty ? nil : Line(id: m.id, isUser: m.role == "user", text: text)
        }
        if !local.isEmpty { return Array(local.suffix(6)) }
        return sessionTextLines(id)
    }

    /// The session's own last known text: its name is the ask (the backend
    /// names a chat from its first prompt), the reply is its glance, its
    /// description, a waiting note or its mission label.
    private func sessionTextLines(_ id: String) -> [Line] {
        guard let session = ShellSessionsStore.shared.session(id: id) else { return [] }
        func clean(_ s: String?) -> String? {
            let t = (s ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            return t.isEmpty ? nil : t
        }
        var lines: [Line] = []
        if !AgentSession.isRawDefaultName(session.name), let ask = clean(session.name) {
            lines.append(Line(id: "\(id)-ask", isUser: true, text: ask))
        }
        let waiting: String? = session.needsInput
            ? (session.needsInputKind == "permission" ? "Waiting for you to approve a step." : "Waiting for your answer.")
            : nil
        let reply = clean(session.glanceText) ?? clean(session.description) ?? waiting ?? clean(session.missionLabel)
        if let reply, reply != lines.first?.text {
            lines.append(Line(id: "\(id)-reply", isUser: false, text: reply))
        }
        return lines
    }

    /// Loading shows the saved lines at once, while the new ones load.
    func phase(_ id: String) -> Phase {
        if let p = phases[id] { return p }
        loadSavedIfNeeded()
        if let lines = saved[id], !lines.isEmpty { return .ready(lines) }
        return .loading
    }

    /// Loads once per session version: a card whose session changed since
    /// (a new reply) loads again and keeps its old lines while it does. A
    /// failed load (the computer asleep or unreachable) falls back to what the
    /// phone already has, and shows the empty note only when that is nothing.
    func load(_ id: String, version: String? = nil) async {
        if case .ready = phases[id], version == nil || loadedVersion[id] == version { return }
        guard !inFlight.contains(id) else { return }
        inFlight.insert(id)
        defer { inFlight.remove(id) }
        do {
            let all = try await client.listMessages(sessionId: id)
            let lines = Array(all.suffix(10).compactMap { m -> Line? in
                let text = m.content.trimmingCharacters(in: .whitespacesAndNewlines)
                return text.isEmpty ? nil : Line(id: m.id, isUser: m.role == "user", text: text)
            }.suffix(6))
            if lines.isEmpty {
                let offline = offlineLines(id)
                phases[id] = offline.isEmpty ? .empty : .ready(offline)
            } else {
                phases[id] = .ready(lines)
                save(id, lines)
            }
            if let version { loadedVersion[id] = version }
        } catch {
            if case .ready = phases[id] { return }
            let offline = offlineLines(id)
            phases[id] = offline.isEmpty ? .empty : .ready(offline)
        }
    }
}

/// A session's latest lines as a mini chat (FEEDBACK 45, PLAN-1130 decision
/// 1): the user's line is a right bubble, the assistant's a left text line.
/// Loading is two still bars; a session with nothing yet says so.
///
/// `fills` (Deck): replies are not cut to a line count, so the lines grow to
/// fill the card instead of leaving a white block under them. When they run
/// past the card, the newest stay in view and the oldest fade out at the top.
struct SessionMiniChat: View {
    let phase: SessionHoldPreviewStore.Phase
    /// Grid 3, Deck 8.
    let maxLines: Int
    /// How many lines an assistant reply may wrap to (Grid 2); nil = no cut.
    let assistantLines: Int?
    var fills: Bool = false
    var fontSize: CGFloat = 12

    @State private var contentH: CGFloat = 0

    var body: some View {
        GeometryReader { geo in
            let overflow = fills ? contentH > geo.size.height + 0.5 : true
            ZStack(alignment: fills && overflow ? .top : .bottom) {
                content(width: geo.size.width, height: geo.size.height)
                    .fixedSize(horizontal: false, vertical: true)
                    .background(GeometryReader { g in
                        Color.clear.preference(key: MiniChatHeightKey.self, value: g.size.height)
                    })
                    .frame(width: geo.size.width, height: geo.size.height,
                           alignment: fills && overflow ? .bottomLeading : .topLeading)
                // 20 pt fade where the lines run past the card's edge.
                if overflow {
                    LinearGradient(colors: [Color("BgPanel").opacity(0), Color("BgPanel")],
                                   startPoint: fills ? .bottom : .top, endPoint: fills ? .top : .bottom)
                        .frame(height: 20)
                        .allowsHitTesting(false)
                }
            }
        }
        .onPreferenceChange(MiniChatHeightKey.self) { contentH = $0 }
        .clipped()
    }

    @ViewBuilder
    private func content(width: CGFloat, height: CGFloat) -> some View {
        switch phase {
        case .loading:
            VStack(alignment: .leading, spacing: 8) {
                Capsule().fill(Color("FillNeutral")).frame(width: width * 0.6, height: 8)
                Capsule().fill(Color("FillNeutral")).frame(width: width * 0.4, height: 8)
            }
            .padding(.top, 2)
            .frame(maxWidth: .infinity, alignment: .leading)
            .accessibilityLabel("Loading messages")
        case .empty:
            if fills {
                // Deck: the note sits in the middle of the card, not on top of a white block.
                VStack(spacing: 8) {
                    Image(systemName: "bubble.left")
                        .font(.system(size: 22, weight: .regular))
                    Text("No messages yet")
                        .font(.system(size: 13))
                }
                .foregroundColor(Color("TextTertiary"))
                .frame(maxWidth: .infinity)
                .frame(height: max(0, height))
            } else {
                Text("No messages yet")
                    .font(.system(size: fontSize))
                    .foregroundColor(Color("TextTertiary"))
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
        case .ready(let lines):
            VStack(alignment: .leading, spacing: fills ? 8 : 6) {
                ForEach(Array(lines.suffix(maxLines))) { line in
                    if line.isUser {
                        Text(line.text)
                            .font(.system(size: fontSize))
                            .foregroundColor(Color("TextPrimary"))
                            .lineLimit(fills ? 3 : 1)
                            .padding(.horizontal, 10)
                            .padding(.vertical, 5)
                            .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Color("FillNeutral")))
                            .frame(maxWidth: width * 0.8, alignment: .trailing)
                            .frame(maxWidth: .infinity, alignment: .trailing)
                    } else {
                        Text(line.text)
                            .font(.system(size: fontSize))
                            .foregroundColor(Color("TextSecondary"))
                            .lineLimit(assistantLines)
                            .multilineTextAlignment(.leading)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
            }
        }
    }
}

private struct MiniChatHeightKey: PreferenceKey {
    static let defaultValue: CGFloat = 0
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) { value = max(value, nextValue()) }
}

/// A Grid or Deck card on the Sessions overview (PLAN-1130 decision 1): a
/// 2-line title, a meta row (mode glyph · time ago · status dot), then the
/// session's latest lines as a mini chat. List rows stay `SessionCardView`.
struct SessionChatCard<Title: View, Menu: View>: View {
    let sessionId: String
    /// Reloads the lines when it changes (the session's updatedAt).
    var version: String? = nil
    let mode: ShellMode
    var time: String? = nil
    /// Working pulses in the accent; a new reply is a still dot.
    var dot: Color? = nil
    var working: Bool = false
    let deck: Bool
    var accent: Color = Theme.accentChat
    @ViewBuilder var title: () -> Title
    @ViewBuilder var menu: () -> Menu

    @ObservedObject private var store = SessionHoldPreviewStore.shared

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .top, spacing: 6) {
                title()
                menu()
            }
            HStack(spacing: 5) {
                ModeGlyphView(kind: mode.glyph, size: 12)
                if let time, !time.isEmpty {
                    Text("·")
                    Text(time).monospacedDigit()
                }
                if let dot {
                    if working {
                        Circle().fill(dot).frame(width: 6, height: 6)
                            .phaseAnimator([1.0, 0.35]) { d, phase in d.opacity(phase) } animation: { _ in .easeInOut(duration: 0.9) }
                    } else {
                        Circle().fill(dot).frame(width: 6, height: 6)
                    }
                }
            }
            .font(.system(size: 12))
            .foregroundStyle(Color("TextSecondary"))
            .lineLimit(1)
            .padding(.bottom, 2)
            SessionMiniChat(phase: store.phase(sessionId), maxLines: deck ? 8 : 3, assistantLines: deck ? nil : 2,
                            fills: deck, fontSize: deck ? 14 : 12)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .topLeading)
        .frame(height: deck ? nil : 200)
        .frame(maxHeight: deck ? .infinity : nil)
        .background(RoundedRectangle(cornerRadius: 16, style: .continuous).fill(Color("BgPanel")))
        .overlay(
            RoundedRectangle(cornerRadius: 16, style: .continuous)
                .stroke(working ? accent : Color("BorderSubtle"), lineWidth: 1)
        )
        .shadow(color: .black.opacity(deck ? 0.10 : 0), radius: 15, y: 10)
        .contentShape(RoundedRectangle(cornerRadius: 16, style: .continuous))
        // Inside the lazy grid / deck, so only cards on screen load.
        .task(id: "\(sessionId)@\(version ?? "")") { await store.load(sessionId, version: version) }
    }
}

/// The card the row lifts into: the title and the latest messages.
struct SessionHoldPreview: View {
    let sessionId: String
    let title: String
    @ObservedObject private var store = SessionHoldPreviewStore.shared

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(title)
                .font(.system(size: 16, weight: .semibold))
                .foregroundColor(Color("TextPrimary"))
                .lineLimit(2)
            switch store.phase(sessionId) {
            case .loading:
                ForEach(0..<3, id: \.self) { i in
                    RoundedRectangle(cornerRadius: 4, style: .continuous)
                        .fill(Color("BgTertiary"))
                        .frame(height: 12)
                        .frame(maxWidth: i == 2 ? 140 : .infinity)
                }
                .accessibilityLabel("Loading messages")
            case .empty:
                Text("No messages yet.")
                    .font(.system(size: 14))
                    .foregroundColor(Color("TextTertiary"))
            case .ready(let lines):
                ForEach(Array(lines.suffix(3))) { line in
                    Text(line.text)
                        .font(.system(size: 14))
                        .foregroundColor(Color(line.isUser ? "TextSecondary" : "TextPrimary"))
                        .lineLimit(line.isUser ? 1 : 3)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
        }
        .padding(16)
        .frame(width: 300, alignment: .topLeading)
        .background(Color("BgPanel"))
        .onAppear { Haptics.light() }
        .task { await store.load(sessionId) }
    }
}

/// What the hold menu can do for one session. A nil handler hides its item,
/// so a session type that cannot Rename or Archive never shows them.
struct SessionHoldActions {
    var isPinned: Bool = false
    var onPin: (() -> Void)? = nil
    var onRename: (() -> Void)? = nil
    var onShare: (() -> Void)? = nil
    var onMoveToProject: (() -> Void)? = nil
    var onArchive: (() -> Void)? = nil
    /// Destructive; the host asks for confirmation before deleting.
    var onDelete: (() -> Void)? = nil
}

extension View {
    /// Hold (the system long-press; light haptic as the card lifts) shows the
    /// session's preview card with Pin, Rename, Share, Move to project and
    /// Archive under it; the background blurs. A tap still runs the row's own action.
    func sessionHold(id: String, title: String, actions: SessionHoldActions) -> some View {
        contextMenu {
            if let onPin = actions.onPin {
                Button { onPin() } label: {
                    Label(actions.isPinned ? "Unpin" : "Pin", systemImage: actions.isPinned ? "pin.slash" : "pin")
                }
            }
            if let onRename = actions.onRename {
                Button { onRename() } label: { Label("Rename", systemImage: "pencil") }
            }
            if let onShare = actions.onShare {
                Button { onShare() } label: { Label("Share", systemImage: "square.and.arrow.up") }
            }
            if let onMove = actions.onMoveToProject {
                Button { onMove() } label: { Label("Move to project", systemImage: "folder") }
            }
            if let onArchive = actions.onArchive {
                Button { onArchive() } label: { Label("Archive", systemImage: "archivebox") }
            }
            if let onDelete = actions.onDelete {
                Button(holdRole: .destructive) { onDelete() } label: { Label("Delete", systemImage: "trash") }
            }
        } preview: {
            SessionHoldPreview(sessionId: id, title: title)
        }
    }
}
