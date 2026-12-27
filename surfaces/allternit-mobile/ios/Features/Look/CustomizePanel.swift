import SwiftUI

// The one Customize sheet (web components/customize/CustomizePanel.tsx): Look, Sidebar, and the
// thing on screen. Settings and the ⋯ menus of a bot, a group chat and a project open it.

/// The same names as the web contract (`CustomizeTab`).
enum CustomizeTab: Hashable { case look, sidebar, this }

/// What the third tab edits (web `CustomizeTarget`).
enum CustomizeTarget {
    case screen(LookScreen, title: String)
    case bot(id: String, screen: LookScreen)
    case group(LookScreen, title: String)
    case project(CustomizeProject)
    case aci

    @MainActor
    var title: String {
        switch self {
        case .screen(_, let title), .group(_, let title): return title
        case .bot(let id, _): return AgentHubStore.shared.agent(withId: id)?.botDisplayName ?? "Bot"
        case .project: return "Project"
        case .aci: return "ACI"
        }
    }

    /// The page behind Settings. nil: that page has nothing of its own, so there is no third tab.
    @MainActor
    static func front(_ mode: ShellMode) -> CustomizeTarget? {
        let screen = LookShell.shared.screen
        let raw = screen.scope?.raw ?? ""
        func id(_ kind: String) -> String? { raw.hasPrefix(kind + ":") ? String(raw.dropFirst(kind.count + 1)) : nil }
        if let bot = id("bot") { return .bot(id: bot, screen: screen) }
        if let group = id("group") { return .group(screen, title: BotModeStore.shared.group(group)?.name ?? "Group") }
        if let project = id("project") {
            return CustomizeProject.open(project, screen: screen).map { .project($0) } ?? .screen(screen, title: "Project")
        }
        if screen.solid || screen.scope == nil { return mode == .aci ? .aci : nil }
        if id("code") != nil { return .screen(screen, title: "Code") }
        return .screen(screen, title: raw == LookScreen.home.scope?.raw ? "Home" : "This screen")
    }
}

/// What the open sheet shares with its tabs.
@MainActor
final class CustomizeSession: ObservableObject {
    @Published var undo: LookUndo?
    let saver = LookBotSaver()
    /// Reset for the third tab, set by the part of it that shows.
    var reset: (() -> Void)?

    func offer(_ next: LookUndo) { if undo?.key != next.key { undo = next } }

    /// Takes back the choice that turned Look on.
    func undoTurnOn() {
        guard let last = undo else { return }
        undo = nil
        // A drawn look still waiting to be saved is dropped.
        saver.cancel()
        last.restore()
        guard let bot = last.bot else { return }
        Task {
            await saver.idle()
            let fresh = AgentHubStore.shared.agent(withId: bot.id) ?? bot
            guard BotLookStore.shared.stage(for: fresh) != last.stage else { return }
            await saver.restore(fresh, last.stage)
            // Saving a bot's look also edits its screen entry, so that is put back again.
            last.restore()
        }
    }
}

struct CustomizePanel: View {
    @EnvironmentObject private var modeStore: AppModeStore
    @ObservedObject private var hub = AgentHubStore.shared
    @StateObject private var session = CustomizeSession()
    @Environment(\.dismiss) private var dismiss
    @State private var target: CustomizeTarget?
    @State private var tab: CustomizeTab
    @State private var sidebar: ShellMode?
    @State private var detent = PresentationDetent.large

    init(target: CustomizeTarget?, tab: CustomizeTab = .look) {
        _target = State(initialValue: target)
        _tab = State(initialValue: target == nil && tab == .this ? .look : tab)
    }

    private var tabs: [(CustomizeTab, String)] {
        [(.look, "Look"), (.sidebar, "Sidebar")] + (target.map { [(CustomizeTab.this, $0.title)] } ?? [])
    }

    var body: some View {
        NavigationStack {
            VStack(spacing: 0) {
                tabBar
                switch tab {
                case .look:
                    CustomizeLookTab(session: session, colors: LookShell.shared.screen.colors)
                case .sidebar:
                    SidebarEditor(mode: Binding(get: { sidebar ?? modeStore.shellMode }, set: { sidebar = $0 }), onArrange: {
                        dismiss()
                        NotificationCenter.default.post(name: .shellArrangeSections, object: nil)
                    }, onOpenAci: {
                        target = .aci
                        tab = .this
                    })
                case .this:
                    this
                }
            }
            .background(Color("BgPrimary").ignoresSafeArea())
            .safeAreaInset(edge: .bottom) {
                if let undo = session.undo { undoBar(undo) }
            }
            .navigationTitle("Customize")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .topBarLeading) {
                    Button("Reset", action: reset)
                        .accessibilityLabel("Reset \(tabs.first { $0.0 == tab }?.1 ?? "")")
                }
                ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } }
            }
        }
        .lookSolid()
        // Medium leaves the page in view, so a wallpaper can be judged on it.
        .presentationDetents([.medium, .large], selection: $detent)
        .presentationDragIndicator(.visible)
        .presentationBackgroundInteraction(.enabled(upThrough: .medium))
        .onDisappear { session.saver.flush() }
    }

    @ViewBuilder
    private var this: some View {
        switch target {
        case .screen(let screen, _)?, .group(let screen, _)?:
            CustomizeScreenTab(session: session, screen: screen)
        case .bot(let id, let screen)?:
            CustomizeBotTab(botId: id, screen: screen, session: session)
        case .project(let project)?:
            CustomizeProjectTab(project: project, session: session)
        case .aci?:
            CustomizeAciTab(session: session)
        case nil:
            EmptyView()
        }
    }

    private var tabBar: some View {
        HStack(spacing: 0) {
            ForEach(tabs, id: \.0) { item, title in
                let on = tab == item
                Button {
                    Haptics.selection()
                    tab = item
                } label: {
                    Text(title)
                        .font(.subheadline.weight(on ? .semibold : .regular))
                        .foregroundColor(Color(on ? "TextPrimary" : "TextSecondary"))
                        .lineLimit(1)
                        .minimumScaleFactor(0.7)
                        .padding(.horizontal, 8)
                        .frame(maxWidth: .infinity, minHeight: 44)
                        .overlay(alignment: .bottom) {
                            Rectangle().fill(Color("TextPrimary")).frame(height: 2).opacity(on ? 1 : 0)
                        }
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(on ? .isSelected : [])
            }
        }
        .padding(.horizontal, 16)
        .overlay(alignment: .bottom) { Rectangle().fill(Color("BorderSubtle")).frame(height: 1) }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Customize")
        .accessibilityIdentifier("customizeTabs")
    }

    private func reset() {
        Haptics.light()
        switch tab {
        case .look: CustomizeLookTab.reset()
        case .sidebar: SidebarEditor.reset(sidebar ?? modeStore.shellMode)
        case .this: session.reset?()
        }
    }

    /// Offered after the choice that turned Look on.
    private func undoBar(_ undo: LookUndo) -> some View {
        let message = Text(undo.key == "all" ? "Look is now on for every screen." : "Look is now on for that screen only.")
            .font(.footnote)
            .fixedSize(horizontal: false, vertical: true)
        let button = Button("Undo") { session.undoTurnOn() }
            .buttonStyle(.bordered)
        return ViewThatFits(in: .horizontal) {
            HStack(spacing: 12) {
                message.lineLimit(1)
                Spacer(minLength: 0)
                button
            }
            VStack(alignment: .leading, spacing: 8) {
                message
                button
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
        .background(.bar)
    }
}

// MARK: - Shared parts

/// A titled block that opens in place.
struct CustomizeFold<Content: View>: View {
    let title: String
    let note: String
    @Binding var open: Bool
    @ViewBuilder var content: () -> Content
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        Section {
            Button {
                withAnimation(reduceMotion ? nil : .easeOut(duration: 0.2)) { open.toggle() }
            } label: {
                HStack(spacing: 10) {
                    Text(title).foregroundColor(Color("TextPrimary"))
                    Spacer(minLength: 0)
                    Text(note).font(.footnote).foregroundColor(Color("TextSecondary"))
                    Image(systemName: "chevron.right")
                        .font(.system(size: 12, weight: .semibold))
                        .foregroundColor(Color("TextSecondary"))
                        .rotationEffect(.degrees(open ? 90 : 0))
                }
                .frame(minHeight: 44)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(title)
            .accessibilityValue(open ? "Open" : "Closed, \(note)")
            .accessibilityAddTraits(.isButton)
            .accessibilityAction { open.toggle() }
            if open { content() }
        }
    }
}

/// The last line of every tab that edits a look: where it is saved.
struct CustomizeLookStatus: View {
    @ObservedObject var saver: LookBotSaver
    @ObservedObject private var sync = LookSync.shared

    var body: some View {
        Section {} footer: {
            VStack(alignment: .leading, spacing: 4) {
                if saver.deviceOnly { Text("Saved on this device. It syncs once your account keeps it.") }
                Text(sync.state.note ?? "Saved")
            }
        }
    }
}

// MARK: - Look

/// Every screen's look. One screen's own is in the third tab.
struct CustomizeLookTab: View {
    @ObservedObject var session: CustomizeSession
    /// The open screen's colours, for the tiles.
    let colors: [String]

    private enum Part: Hashable { case wallpaper, glass, logo }

    @ObservedObject private var store = LookStore.shared
    @State private var part = Part.wallpaper

    /// The switch, the chosen wallpaper, "Show on" and the greeting (Home) stay.
    @MainActor
    static func reset() {
        var json = Look().json.filter { ["tune", "art", "glass", "text", "readable", "logo"].contains($0.key) }
        json["wallpaper"] = .object(["baseColor": .null])
        LookStore.shared.setAll(LookPatch(json: json))
    }

    var body: some View {
        let editor = LookEditor.reading(nil, colors: colors, saver: session.saver) { session.offer($0) }
        List {
            Group {
                Section {
                    Toggle("Look on every screen", isOn: Binding(get: { editor.showing }, set: { on in
                        session.undo = nil
                        store.setAll(.on(on))
                    }))
                    LookSegments(label: "Look settings", value: part,
                                 options: [(Part.wallpaper, "Wallpaper"), (.glass, "Glass"), (.logo, "Logo")]) { part = $0 }
                } footer: {
                    if !editor.showing { Text("Pick anything to turn Look on.") }
                }
                switch part {
                case .wallpaper: LookWallpaperSections(editor: editor)
                case .glass: LookGlassSections(editor: editor)
                case .logo: LookLogoSections(editor: editor)
                }
                CustomizeLookStatus(saver: session.saver)
            }
            .customizeRows()
        }
        .customizeList()
    }
}
