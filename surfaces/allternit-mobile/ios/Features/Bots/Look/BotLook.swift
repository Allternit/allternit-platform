import SwiftUI

/// A bot's screen look: a Classic backdrop and an optional background colour.
struct BotLook: Equatable {
    var variant: String
    var color: String?
}

/// The three groups in the Look sheet (allternit-ai LOOK_GROUPS): all 22 Classic looks.
enum BotLookGroups {
    static let groups: [(label: String, ids: [String])] = [
        ("Soft", ["plain", "dusk", "aurora", "mesh", "spotlight", "horizon", "sunrise", "silk", "prism", "lava"]),
        ("Pattern", ["paper", "grid", "dots", "contours", "stripes", "linen", "checker"]),
        ("Scene", ["night", "constellation", "fireflies", "bokeh", "rain"]),
    ]

    /// Background colours offered in the colour block; the first, Theme, is no colour of its own.
    static let colours: [(hex: String?, name: String)] = [
        (nil, "Theme"), ("#F3F4F6", "Mist"), ("#E8EEF9", "Sky"), ("#E6F2EC", "Mint"), ("#F6EAE4", "Blush"),
        ("#EFE8F5", "Lilac"), ("#F7F1D8", "Butter"), ("#DCE9F7", "Ice"), ("#1F1F1E", "Graphite"),
        ("#23283A", "Midnight"), ("#1D2A24", "Pine"),
    ]
}

/// Reads and saves a bot's look. Precedence (same as web): the open sheet's draft, a save the
/// account has not taken yet, the synced `botProfile.stage`, then the device-local copy kept
/// before the profile carried it (read only; a saved Look for the bot switches it off).
@MainActor
final class BotLookStore: ObservableObject {
    static let shared = BotLookStore()

    /// The Look sheet's unsaved choice, shown live on the bot's own screen.
    @Published private(set) var drafts: [String: BotLook] = [:]

    /// Saves the account does not have yet, by bot id. An empty `BotStage` is a Reset.
    /// Kept until the server confirms, so a failed save never loses the look.
    @Published private var pending: [String: BotStage] = [:]
    private struct Kept: Codable { var owner: String?; var looks: [String: BotStage] }
    private static let pendingKey = StageBackdropStore.prefix + "appearance.look.bots"
    private var owner: String?
    /// The server answered but does not keep `stage`: not asked again until the next launch.
    private var declined: Set<String> = []

    func setDraft(_ look: BotLook, botId: String) { drafts[botId] = look }
    func clearDraft(botId: String) { drafts.removeValue(forKey: botId) }

    /// LookStore says whose device this is now. Another person's saves are dropped; ones made
    /// while signed out pass to whoever signs in.
    func ownerChanged(to next: String?) {
        owner = next
        if !drafts.isEmpty { drafts = [:] }
        declined = []
        let kept = UserDefaults.standard.data(forKey: Self.pendingKey).flatMap { try? JSONDecoder().decode(Kept.self, from: $0) }
        var looks: [String: BotStage] = [:]
        if let kept, kept.owner == next || kept.owner == nil { looks = kept.looks }
        if pending != looks { pending = looks }
        keep()
    }

    private func keep() {
        if pending.isEmpty {
            UserDefaults.standard.removeObject(forKey: Self.pendingKey)
        } else if let data = try? JSONEncoder().encode(Kept(owner: owner, looks: pending)) {
            UserDefaults.standard.set(data, forKey: Self.pendingKey)
        }
    }

    /// The bot's own drawn look for `LookScreen.botStage`; nil while it follows All screens.
    func stage(for bot: AgentRecord) -> BotStage? {
        if let draft = drafts[bot.id] { return BotStage(variant: draft.variant, color: draft.color) }
        let stage = pending[bot.id] ?? bot.botProfile?.stage
        return StageBackdrops.isVariant(stage?.variant) ? stage : nil
    }

    /// The old device colour, unless the bot's screen has a saved Look.
    private func localColor(_ botId: String) -> String? {
        if LookStore.shared.storedDoc?.wallpaper(oldRaw: "bot:" + botId) != nil { return nil }
        return LookStore.shared.oldLook(.bot(botId)).color
    }

    func resolve(bot: AgentRecord, backdrops: StageBackdropStore) -> BotLook {
        if let stage = stage(for: bot), let variant = stage.variant {
            return BotLook(variant: variant, color: stage.color.flatMap(BotAccentPalette.normalize))
        }
        return BotLook(variant: backdrops.variant(for: .bot, scope: .bot(bot.id)), color: localColor(bot.id))
    }

    /// True when the bot's look is kept on this device only (the account may not have it).
    func hasDeviceLook(botId: String) -> Bool { pending[botId] != nil || localColor(botId) != nil }

    enum SaveResult { case synced, deviceOnly }

    /// Saves this bot's drawn look, or with nil makes its screen follow All screens again.
    /// `.deviceOnly`: the account does not have it yet; it stays on this device and is sent again
    /// with the next Look sync. The old device keys are never written.
    func save(bot: AgentRecord, look: BotLook?) async -> SaveResult {
        let stage = BotStage(variant: look?.variant, color: look?.color)
        // Take the bot's own photo off, or on Reset everything the screen kept for itself.
        if look == nil {
            LookStore.shared.resetScreen(.bot(bot.id))
        } else if LookStore.shared.storedDoc?.screen(.bot(bot.id))?["wallpaper"] != nil {
            LookStore.shared.setScreen(.bot(bot.id), .followWallpaper)
        }
        pending[bot.id] = stage
        declined.remove(bot.id)
        keep()
        clearDraft(botId: bot.id)
        return await send(bot: bot, stage: stage)
    }

    private func send(bot: AgentRecord, stage: BotStage) async -> SaveResult {
        let sender = owner
        var profile = bot.config?["botProfile"]?.jObject ?? [:]
        if profile["displayName"] == nil { profile["displayName"] = .string(bot.botDisplayName) }
        if let variant = stage.variant {
            profile["stage"] = .object(["variant": .string(variant), "color": stage.color.map(JSONValue.string) ?? .null])
        } else {
            profile["stage"] = .null
        }
        var config = bot.config ?? [:]
        config["botProfile"] = .object(profile)
        do {
            try await MeetAgentsAPI.update(id: bot.id, body: ["bot_profile": .object(profile), "config": .object(config)])
            let fresh = try await AgentHubStore.shared.refreshAgent(id: bot.id)
            // Another person signed in, or a newer choice was made meanwhile.
            guard owner == sender, pending[bot.id] == stage else { return .synced }
            guard fresh.botProfile?.stage?.variant == stage.variant else {
                declined.insert(bot.id)
                return .deviceOnly
            }
            pending.removeValue(forKey: bot.id)
            keep()
            return .synced
        } catch {
            return .deviceOnly
        }
    }

    /// Sends what the account does not have yet (LookSync, after each run).
    func retryPending() async {
        guard owner != nil else { return }
        for (botId, stage) in pending where !declined.contains(botId) {
            guard let bot = AgentHubStore.shared.agent(withId: botId) else { continue }
            _ = await send(bot: bot, stage: stage)
        }
    }
}
