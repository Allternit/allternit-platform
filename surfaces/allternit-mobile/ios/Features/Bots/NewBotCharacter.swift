import Foundation

/// The character a new bot gets when nobody picked one. The pool and the rule
/// are `contracts/new-bot-character.json` (NewBotCharacterTests compares them).
enum NewBotCharacter {
    /// "<pack>/<sprite>" in contract order.
    static let pool: [String] = [
        "gizzi-youtube/goldie", "gizzi-youtube/rimraf", "gizzi-youtube/yessir", "gizzi-youtube/modem",
        "gizzi-youtube/spicy", "gizzi-youtube/gem", "gizzi-youtube/host", "gizzi-youtube/moon",
        "gizzi-youtube/drop", "gizzi-youtube/acolyte", "gizzi-youtube/ini",
        "originals/cubo", "originals/drip", "originals/lozen", "originals/ova",
        "originals/pip", "originals/hex", "originals/nimbo", "originals/tri",
        "creatures/fern", "creatures/axi", "creatures/otis", "creatures/milo",
        "alloy-classic/bolt", "alloy-classic/dial", "alloy-classic/clank", "alloy-classic/fable",
        "alloy-classic/hertz", "alloy-classic/gasket", "alloy-classic/echo-unit", "alloy-classic/atlas",
        "magic/emberwhelp", "magic/moss-golem", "magic/wisp-lantern", "magic/runefox",
        "soft-vinyl/jun", "soft-vinyl/ama", "soft-vinyl/nova", "soft-vinyl/theo",
    ]

    static func sheet(_ id: String) -> String { "/avatar-packs/\(id)-sheet.webp" }

    /// The sheet worn by the fewest bots; ties go to the earliest in pool order.
    /// `preferred` (a template's own look) wins when it is among the least worn.
    /// Worn sheets compare by path ending, so absolute URLs count.
    static func pick(worn: [String], preferred: String? = nil) -> String {
        func count(_ sheet: String) -> Int { worn.filter { $0.hasSuffix(sheet) }.count }
        let sheets = pool.map(sheet)
        let counts = sheets.map(count)
        let least = counts.min() ?? 0
        if let preferred, count(preferred) <= least { return preferred }
        return sheets[counts.firstIndex(of: least) ?? 0]
    }

    /// The pick when the sheets come from a roster read: nil means it couldn't be
    /// read, so any pool character rather than always the first.
    static func pick(forRoster worn: [String]?, preferred: String) -> String {
        guard let worn else { return pool.randomElement().map(sheet) ?? preferred }
        return pick(worn: worn, preferred: preferred)
    }

    /// `pet.spriteUrl` of a bot's `config.avatar` (an object or a JSON string of one).
    static func wornSheet(_ config: [String: JSONValue]?) -> String? {
        guard let avatar = MeetAgentsAPI.object(config?["avatar"]),
              case .object(let pet)? = avatar["pet"],
              case .string(let sprite)? = pet["spriteUrl"] else { return nil }
        return sprite
    }

    /// A template's baked avatar, wearing `sheet` instead of its own look.
    static func assigned(_ baked: [String: JSONValue], sheet: String) -> [String: JSONValue] {
        var avatar = baked
        var pet = MeetAgentsAPI.object(avatar["pet"]) ?? [:]
        pet["spriteUrl"] = .string(sheet)
        avatar["pet"] = .object(pet)
        avatar["assigned"] = .bool(true)
        avatar.removeValue(forKey: "look")
        return avatar
    }
}
