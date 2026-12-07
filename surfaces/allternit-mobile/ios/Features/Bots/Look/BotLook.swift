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

/// Reads and saves a bot's look. Precedence (same as web): the open sheet's draft, then
/// the synced `botProfile.stage`, then the device-local copy kept before the profile carried it.
@MainActor
final class BotLookStore: ObservableObject {
    static let shared = BotLookStore()

    /// The Look sheet's unsaved choice, shown live on the bot's own screen.
    @Published private(set) var drafts: [String: BotLook] = [:]
    private static let colorPrefix = "allternit.settings.v1.appearance.stageColor.for.bot:"

    func setDraft(_ look: BotLook, botId: String) { drafts[botId] = look }
    func clearDraft(botId: String) { drafts.removeValue(forKey: botId) }

    private func localColor(_ botId: String) -> String? {
        let raw = UserDefaults.standard.string(forKey: Self.colorPrefix + botId)
        return raw.flatMap(BotAccentPalette.normalize)
    }

    func resolve(bot: AgentRecord, backdrops: StageBackdropStore) -> BotLook {
        if let draft = drafts[bot.id] { return draft }
        if let stage = bot.botProfile?.stage, let variant = stage.variant, StageBackdrops.isVariant(variant) {
            return BotLook(variant: variant, color: stage.color.flatMap(BotAccentPalette.normalize))
        }
        return BotLook(variant: backdrops.variant(for: .bot, scope: .bot(bot.id)), color: localColor(bot.id))
    }

    /// True when a colour is kept on this device for the bot (the sync path may not have it).
    func hasDeviceLook(botId: String) -> Bool { localColor(botId) != nil }

    enum SaveResult { case synced, deviceOnly }

    /// Saves (or, with nil, resets to Settings) this bot's look: device-local first, then the
    /// synced profile. `.deviceOnly` when the server did not keep `stage` (older backend).
    func save(bot: AgentRecord, look: BotLook?) async -> SaveResult {
        let backdrops = StageBackdropStore.shared
        backdrops.setOwn(.bot(bot.id), look?.variant)
        if let color = look?.color {
            UserDefaults.standard.set(color, forKey: Self.colorPrefix + bot.id)
        } else {
            UserDefaults.standard.removeObject(forKey: Self.colorPrefix + bot.id)
        }
        defer { clearDraft(botId: bot.id) }
        var profile = bot.config?["botProfile"]?.jObject ?? [:]
        if profile["displayName"] == nil { profile["displayName"] = .string(bot.botDisplayName) }
        if let look {
            profile["stage"] = .object(["variant": .string(look.variant), "color": look.color.map(JSONValue.string) ?? .null])
        } else {
            profile["stage"] = .null
        }
        var config = bot.config ?? [:]
        config["botProfile"] = .object(profile)
        do {
            try await MeetAgentsAPI.update(id: bot.id, body: ["bot_profile": .object(profile), "config": .object(config)])
            let fresh = try? await AgentHubStore.shared.refreshAgent(id: bot.id)
            if look == nil { return .synced }
            return fresh?.botProfile?.stage?.variant != nil ? .synced : .deviceOnly
        } catch {
            return .deviceOnly
        }
    }
}
