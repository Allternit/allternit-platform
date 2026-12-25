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
    @State private var undo: LookUndo?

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
        var showing = look.on
        var photo = look.wallpaper.photoId.flatMap { id in doc.photos.first { $0.id == id } }
        if let own, let screen {
            let resolved = store.resolved(own, surface: screen.surface, botStage: bot.flatMap { bots.stage(for: $0) })
            look = resolved.look
            photo = resolved.photo
            showing = resolved.show
        }
        return LookEditor(scope: own, bot: bot, look: look, photo: look.wallpaper.kind == .photo ? photo : nil,
                          photos: doc.photos, colors: screen?.colors ?? [], saver: botSaver, showing: showing,
                          offer: { next in if undo?.key != next.key { undo = next } })
    }

    var body: some View {
        let editor = self.editor
        NavigationStack {
            Form {
                Section {
                    Toggle(editor.scope == nil ? "Look on all screens" : "Look on this screen",
                           isOn: Binding(get: { editor.showing }, set: { turn($0, editor) }))
                    LookSegments(label: "Apply to", value: scope == nil ? .all : target,
                                 options: [(Target.all, "All screens"), (.screen, "This screen")]) { target = $0 }
                        .disabled(scope == nil)
                    LookSegments(label: "Look settings", value: tab,
                                 options: [(Tab.wallpaper, "Wallpaper"), (.glass, "Glass"), (.logo, "Logo")]) { tab = $0 }
                } footer: {
                    VStack(alignment: .leading, spacing: 4) {
                        if !editor.showing { Text("Pick anything to turn Look on.") }
                        if scope == nil { Text("This screen has no look of its own. It follows All screens.") }
                    }
                }
                switch tab {
                case .wallpaper: LookWallpaperSections(editor: editor).id(editor.scope?.raw)
                case .glass: LookGlassSections(editor: editor)
                case .logo: LookLogoSections(editor: editor)
                }
                Section {
                    Button("Reset") { reset(editor) }
                } footer: {
                    VStack(alignment: .leading, spacing: 4) {
                        if botSaver.deviceOnly { Text("Saved on this device. It syncs once your account keeps it.") }
                        Text(sync.state.note ?? "Saved")
                    }
                }
            }
            .safeAreaInset(edge: .bottom) {
                if let undo { undoBar(undo) }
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

    /// The switch acts on the chosen target.
    private func turn(_ on: Bool, _ editor: LookEditor) {
        undo = nil
        if let scope = editor.scope {
            store.setScreenOn(scope, on)
        } else {
            store.setAll(.on(on))
        }
    }

    /// Offered after the choice that turned Look on.
    private func undoBar(_ undo: LookUndo) -> some View {
        let message = Text(undo.key == "all" ? "Look is now on for all screens." : "Look is now on for that screen only.")
            .font(.footnote)
            .fixedSize(horizontal: false, vertical: true)
        let button = Button("Undo") { undoTurnOn(undo) }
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

    private func undoTurnOn(_ last: LookUndo) {
        undo = nil
        // A drawn look still waiting to be saved is dropped.
        botSaver.cancel()
        last.restore()
        guard let bot = last.bot else { return }
        Task {
            await botSaver.idle()
            let fresh = AgentHubStore.shared.agent(withId: bot.id) ?? bot
            guard bots.stage(for: fresh) != last.stage else { return }
            await botSaver.restore(fresh, last.stage)
            // Saving a bot's look also edits its screen entry, so that is put back again.
            last.restore()
        }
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

/// The way back from the choice that turned Look on.
struct LookUndo {
    /// "all", or the screen's id.
    let key: String
    let restore: @MainActor () -> Void
    /// A bot screen: its drawn look and colour as they were.
    let bot: AgentRecord?
    let stage: BotStage?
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
    /// Look is on for what is edited. No control waits for it.
    let showing: Bool
    let offer: (LookUndo) -> Void

    private func offerUndo() {
        offer(LookUndo(key: scope?.raw ?? "all", restore: LookStore.shared.snapshot(scope), bot: bot,
                       stage: bot.flatMap { BotLookStore.shared.stage(for: $0) }))
    }

    /// A choice: applied at once, and turns Look on where it was off.
    func patch(_ change: LookPatch) {
        var change = change
        if !showing {
            offerUndo()
            change.json["on"] = .bool(true)
        }
        if let scope { LookStore.shared.setScreen(scope, change) } else { LookStore.shared.setAll(change) }
    }

    /// A bot's drawn look and colour live on the bot, not in the Look document.
    private func saveDrawn(_ bot: AgentRecord, _ drawn: BotLook, after delay: Duration = .zero) {
        guard !showing else { return saver.save(bot, drawn, after: delay) }
        offerUndo()
        saver.save(bot, drawn, after: delay)
        LookStore.shared.setScreenOn(.bot(bot.id), true)
    }

    func pickDrawn(_ variant: String) {
        if let bot {
            saveDrawn(bot, BotLook(variant: variant, color: look.wallpaper.baseColor))
        } else {
            patch(.drawn(variant))
        }
    }

    func pickColor(_ hex: String?) {
        if let bot {
            saveDrawn(bot, BotLook(variant: look.wallpaper.variant, color: hex), after: .milliseconds(600))
            return
        }
        var change = LookPatch.baseColor(hex)
        // Picked while looking through Classic over a photo: the colour has to show.
        if look.wallpaper.kind == .photo {
            change.json = LookRules.merge(LookPatch.drawn(look.wallpaper.variant).json, change.json)
        }
        patch(change)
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
    /// Every save already on its way.
    private var running: Task<Void, Never>?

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

    /// Drops a save that has not left yet.
    func cancel() {
        timer?.cancel()
        if let next = pending { BotLookStore.shared.clearDraft(botId: next.bot.id) }
        pending = nil
    }

    /// Waits for the saves already on their way.
    func idle() async { await running?.value }

    /// Puts a bot's earlier look back.
    func restore(_ bot: AgentRecord, _ stage: BotStage?) async {
        let look = stage.flatMap { stage in stage.variant.map { BotLook(variant: $0, color: stage.color) } }
        send(bot, look)
        await idle()
    }

    func reset(_ bot: AgentRecord) {
        timer?.cancel()
        pending = nil
        BotLookStore.shared.clearDraft(botId: bot.id)
        send(bot, nil)
    }

    private func send(_ bot: AgentRecord, _ look: BotLook?) {
        let fresh = AgentHubStore.shared.agent(withId: bot.id) ?? bot
        let save = Task {
            deviceOnly = await BotLookStore.shared.save(bot: fresh, look: look) == .deviceOnly && look != nil
        }
        let earlier = running
        running = Task {
            await earlier?.value
            await save.value
        }
    }
}
