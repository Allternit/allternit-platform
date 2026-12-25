import SwiftUI

/// The Look sheet (allternit-ai LookPanel.tsx): wallpaper, glass and logo for
/// all screens or for the one it was opened from. Every change applies at once.
struct LookSheet: View {
    /// The screen "This screen" edits; nil or no scope: All screens only.
    let screen: LookScreen?

    enum Target: Hashable { case all, screen }
    private enum Tab: Hashable { case wallpaper, glass, logo }

    @ObservedObject private var store = LookStore.shared
    @ObservedObject private var sync = LookSync.shared
    @ObservedObject private var bots = BotLookStore.shared
    @StateObject private var botSaver = LookBotSaver()
    @Environment(\.dismiss) private var dismiss
    @State private var target: Target
    @State private var tab = Tab.wallpaper

    init(screen: LookScreen?, startsOnScreen: Bool = false) {
        self.screen = screen
        _target = State(initialValue: startsOnScreen && screen?.scope != nil ? .screen : .all)
    }

    private var scope: LookScope? { screen?.scope }

    private var editor: LookEditor {
        let own = target == .screen ? scope : nil
        let bot: AgentRecord? = own.flatMap { own in
            own.isBot ? AgentHubStore.shared.agent(withId: String(own.raw.dropFirst("bot:".count))) : nil
        }
        let doc = store.doc
        var look = Look(json: doc.all)
        var photo = look.wallpaper.photoId.flatMap { id in doc.photos.first { $0.id == id } }
        if let own, let screen {
            let resolved = store.resolved(own, surface: screen.surface, botStage: bot.flatMap { bots.stage(for: $0) })
            look = resolved.look
            photo = resolved.photo
        }
        return LookEditor(scope: own, bot: bot, look: look, photo: look.wallpaper.kind == .photo ? photo : nil,
                          photos: doc.photos, colors: screen?.colors ?? [], saver: botSaver)
    }

    var body: some View {
        let editor = self.editor
        let on = Look(json: store.doc.all).on
        NavigationStack {
            Form {
                Section {
                    Toggle("Look", isOn: Binding(get: { on }, set: { store.setAll(.on($0)) }))
                    Picker("Apply to", selection: $target) {
                        Text("All screens").tag(Target.all)
                        Text("This screen").tag(Target.screen)
                    }
                    .pickerStyle(.segmented)
                    .disabled(scope == nil)
                    Picker("Look settings", selection: $tab) {
                        Text("Wallpaper").tag(Tab.wallpaper)
                        Text("Glass").tag(Tab.glass)
                        Text("Logo").tag(Tab.logo)
                    }
                    .pickerStyle(.segmented)
                } footer: {
                    VStack(alignment: .leading, spacing: 4) {
                        if !on { Text("Turn Look on to change it.") }
                        if scope == nil { Text("This screen has no look of its own. It follows All screens.") }
                    }
                }
                Group {
                    switch tab {
                    case .wallpaper: LookWallpaperSections(editor: editor).id(editor.scope?.raw)
                    case .glass: LookGlassSections(editor: editor)
                    case .logo: LookLogoSections(editor: editor)
                    }
                }
                .disabled(!on)
                .opacity(on ? 1 : 0.4)
                Section {
                    Button("Reset") { reset(editor) }
                        .disabled(!on)
                } footer: {
                    VStack(alignment: .leading, spacing: 4) {
                        if botSaver.deviceOnly { Text("Saved on this device. It syncs once your account keeps it.") }
                        Text(sync.state.note ?? "Saved")
                    }
                }
            }
            .navigationTitle("Look")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } }
            }
        }
        .lookSolid()
        .presentationDetents([.medium, .large])
        .presentationDragIndicator(.visible)
        .presentationBackgroundInteraction(.enabled(upThrough: .medium))
        .onDisappear { botSaver.flush() }
    }

    private func reset(_ editor: LookEditor) {
        if let scope = editor.scope {
            if let bot = editor.bot {
                botSaver.reset(bot)
            } else {
                store.resetScreen(scope)
            }
            return
        }
        // The switch, the chosen wallpaper and "Show on" stay.
        var json = Look().json.filter { ["tune", "art", "glass", "text", "readable", "logo", "greeting"].contains($0.key) }
        json["wallpaper"] = .object(["baseColor": .null])
        store.setAll(LookPatch(json: json))
    }
}

/// What the tabs edit: All screens (`scope` nil), or one screen.
@MainActor
struct LookEditor {
    let scope: LookScope?
    let bot: AgentRecord?
    let look: Look
    let photo: LookPhoto?
    let photos: [LookPhoto]
    /// The screen's own colours, for the tiles.
    let colors: [String]
    let saver: LookBotSaver

    func patch(_ patch: LookPatch) {
        if let scope { LookStore.shared.setScreen(scope, patch) } else { LookStore.shared.setAll(patch) }
    }

    /// A bot's drawn look and colour live on the bot, not in the Look document.
    func pickDrawn(_ variant: String) {
        if let bot {
            saver.save(bot, BotLook(variant: variant, color: look.wallpaper.baseColor))
        } else {
            patch(.drawn(variant))
        }
    }

    func pickColor(_ hex: String?) {
        if let bot {
            saver.save(bot, BotLook(variant: look.wallpaper.variant, color: hex), after: .milliseconds(600))
        } else {
            patch(.baseColor(hex))
        }
    }

    func pickPhoto(_ id: String) {
        // A drawn look still waiting to be saved would take the photo off again.
        saver.flush()
        patch(.photo(id))
    }
}

/// Saves a bot's look; a colour picker fires often, so that one waits until it rests.
@MainActor
final class LookBotSaver: ObservableObject {
    @Published private(set) var deviceOnly = false
    private var pending: (bot: AgentRecord, look: BotLook)?
    private var timer: Task<Void, Never>?

    func save(_ bot: AgentRecord, _ look: BotLook, after delay: Duration = .zero) {
        timer?.cancel()
        pending = (bot, look)
        // Shown at once, saved when it rests.
        BotLookStore.shared.setDraft(look, botId: bot.id)
        timer = Task { [weak self] in
            try? await Task.sleep(for: delay)
            guard !Task.isCancelled else { return }
            self?.flush()
        }
    }

    func flush() {
        timer?.cancel()
        guard let next = pending else { return }
        pending = nil
        send(next.bot, next.look)
    }

    func reset(_ bot: AgentRecord) {
        timer?.cancel()
        pending = nil
        BotLookStore.shared.clearDraft(botId: bot.id)
        send(bot, nil)
    }

    private func send(_ bot: AgentRecord, _ look: BotLook?) {
        let fresh = AgentHubStore.shared.agent(withId: bot.id) ?? bot
        Task {
            deviceOnly = await BotLookStore.shared.save(bot: fresh, look: look) == .deviceOnly && look != nil
        }
    }
}
