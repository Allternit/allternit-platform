import SwiftUI

/// The way back from the choice that turned Look on.
struct LookUndo {
    /// "all", or the screen's id.
    let key: String
    let restore: @MainActor () -> Void
    /// A bot screen: its drawn look and colour as they were.
    let bot: AgentRecord?
    let stage: BotStage?
}

/// What the Look controls edit: All screens (`scope` nil), or one screen.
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

    /// Reads what is edited now: every screen's look, or with `own` that screen's.
    static func reading(_ own: LookScreen?, colors: [String], saver: LookBotSaver, offer: @escaping (LookUndo) -> Void) -> LookEditor {
        let store = LookStore.shared
        let doc = store.doc
        guard let own, let scope = own.scope else {
            let look = Look(json: doc.all)
            let photo = look.wallpaper.photoId.flatMap { id in doc.photos.first { $0.id == id } }
            return LookEditor(scope: nil, bot: nil, look: look, photo: look.wallpaper.kind == .photo ? photo : nil,
                              photos: doc.photos, colors: colors, saver: saver, showing: look.on, offer: offer)
        }
        let bot = scope.isBot ? AgentHubStore.shared.agent(withId: String(scope.raw.dropFirst("bot:".count))) : nil
        let resolved = store.resolved(scope, surface: own.surface, botStage: bot.flatMap { BotLookStore.shared.stage(for: $0) })
        return LookEditor(scope: scope, bot: bot, look: resolved.look,
                          photo: resolved.look.wallpaper.kind == .photo ? resolved.photo : nil,
                          photos: doc.photos, colors: colors, saver: saver, showing: resolved.show, offer: offer)
    }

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
    /// The last save of the bot's name or colours. A look is saved after it: both write the whole profile.
    private var profile: Task<Void, Never>?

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

    /// `onlyWallpaper` keeps the glass and logo the screen has of its own.
    func reset(_ bot: AgentRecord, onlyWallpaper: Bool = false) {
        timer?.cancel()
        pending = nil
        BotLookStore.shared.clearDraft(botId: bot.id)
        send(bot, nil, onlyWallpaper: onlyWallpaper)
    }

    /// Runs a save of the bot's name or colours after every save already on its way.
    func saveProfile(_ work: @escaping @MainActor () async -> Void) {
        let earlier = running
        let next = Task { @MainActor in
            await earlier?.value
            await work()
        }
        profile = next
        running = next
    }

    private func send(_ bot: AgentRecord, _ look: BotLook?, onlyWallpaper: Bool = false) {
        let before = profile
        let save = Task {
            await before?.value
            let fresh = AgentHubStore.shared.agent(withId: bot.id) ?? bot
            deviceOnly = await BotLookStore.shared.save(bot: fresh, look: look, onlyWallpaper: onlyWallpaper) == .deviceOnly && look != nil
        }
        let earlier = running
        running = Task {
            await earlier?.value
            await save.value
        }
    }
}
