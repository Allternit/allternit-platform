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

/// The runtime's logo, or its initial on a soft tile.
struct SessionRuntimeMark: View {
    let runtime: String?
    var size: CGFloat = 24

    private var asset: String? {
        switch (runtime ?? "").lowercased() {
        case "claude": return "SetupLogoClaude"
        case "kimi": return "SetupLogoKimi"
        case "codex": return "SetupLogoChatGPT"
        case "gizzi": return "GizziMascot"
        case "grok": return "MeetVendorGrok"
        default: return nil
        }
    }

    var body: some View {
        Group {
            if let asset, UIImage(named: asset) != nil {
                Image(asset).resizable().scaledToFit().padding(size * 0.12)
            } else {
                Text(String((runtime ?? "chat").prefix(1)).uppercased())
                    .font(.system(size: size * 0.5, weight: .semibold))
                    .foregroundColor(Color("TextSecondary"))
            }
        }
        .frame(width: size, height: size)
        .background(RoundedRectangle(cornerRadius: size * 0.28, style: .continuous).fill(Color("BgTertiary")))
        .accessibilityHidden(true)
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

/// The last few message lines of a session, loaded once for the hold preview
/// (`GET agent-sessions/:id/messages`) and kept for the app's run.
@MainActor
final class SessionHoldPreviewStore: ObservableObject {
    static let shared = SessionHoldPreviewStore()

    struct Line: Identifiable, Equatable {
        let id: String
        let isUser: Bool
        let text: String
    }

    enum Phase: Equatable { case loading, ready([Line]), empty }

    @Published private(set) var phases: [String: Phase] = [:]
    private let client = AgentChatClient()

    func phase(_ id: String) -> Phase { phases[id] ?? .loading }

    /// Loads once per session; a failed load shows the empty note, not a spinner.
    func load(_ id: String) async {
        if case .ready = phase(id) { return }
        do {
            let all = try await client.listMessages(sessionId: id)
            let lines = all.suffix(8).compactMap { m -> Line? in
                let text = m.content.trimmingCharacters(in: .whitespacesAndNewlines)
                return text.isEmpty ? nil : Line(id: m.id, isUser: m.role == "user", text: text)
            }.suffix(3)
            phases[id] = lines.isEmpty ? .empty : .ready(Array(lines))
        } catch {
            phases[id] = .empty
        }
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
                ForEach(lines) { line in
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
                Button(role: .destructive) { onDelete() } label: { Label("Delete", systemImage: "trash") }
            }
        } preview: {
            SessionHoldPreview(sessionId: id, title: title)
        }
    }
}
