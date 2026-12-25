import Foundation

/// The Look document: one wallpaper, glass and logo choice for the whole app,
/// with per-screen patches. Shared contract with cloud-api, web and Android
/// (cmd/allternit-cloud-api/contracts/look.example.json; web lib/look/look-model.ts).
/// Pure: no storage, network or views.
///
/// `LookDoc` keeps the JSON itself, so empty objects and fields or look ids
/// this app does not know go back to the account as they came. Values are only
/// checked when a look is read (`Look(json:)`, `LookDoc.resolve`).
typealias LookJSON = [String: JSONValue]

enum LookLimits {
    static let docBytes = 64 * 1024
    static let screens = 128
    static let photos = 12
    static let photoBytes = 2 * 1024 * 1024
    /// Long edge a photo is resized to before storing.
    static let photoEdge = 2560
    static let greeting = 80
}

/// A screen that can keep a look of its own, by the id every client shares:
/// `bot:<id>`, `group:<id>`, `code:<workspace>`, `project:<mode>:<id>`, `view:<name>`.
struct LookScope: Hashable, Sendable {
    let raw: String
    /// What this device's old per-screen setting was stored under.
    let oldRaw: String

    private init(_ raw: String, old: String? = nil) {
        self.raw = raw
        oldRaw = old ?? raw
    }

    static func bot(_ id: String) -> LookScope { LookScope("bot:\(id)") }
    static func group(_ id: String) -> LookScope { LookScope("group:\(id)") }
    /// Code keeps one look per workspace. `oldId` is the folder the old iOS
    /// setting was stored under.
    static func code(_ workspace: String?, oldId: String? = nil) -> LookScope {
        func key(_ id: String?) -> String { "code:\((id?.isEmpty == false ? id : nil) ?? "default")" }
        return LookScope(key(workspace), old: oldId.map { key($0) })
    }
    /// `mode` is chat, code, design, cowork or bot. The old iOS setting left the
    /// mode out, and Code and Design used another id for it (`oldId`).
    static func project(mode: String, id: String, oldId: String? = nil) -> LookScope {
        LookScope("project:\(mode):\(id)", old: "project:\(oldId ?? id)")
    }
    static func view(_ name: String) -> LookScope { LookScope("view:\(name)") }

    var isBot: Bool { raw.hasPrefix("bot:") }
}

enum LookSurface: String, CaseIterable, Identifiable, Sendable {
    case home, bot, group, project, code, other
    var id: String { rawValue }
}

enum LookGlassPart: String, CaseIterable, Identifiable, Sendable {
    case rail, main, side, composer, cards, menus
    var id: String { rawValue }
}

enum LookTextMode: String, CaseIterable, Sendable { case auto, dark, light }
enum LookLogoStyle: String, CaseIterable, Sendable { case original, ink, ghost, golden, terminal, coral }

enum LookGlassPreset: String, CaseIterable, Identifiable, Sendable {
    case subtle, balanced, glass, solid
    var id: String { rawValue }

    var values: [LookGlassPart: Double] {
        let v: [Double]
        switch self {
        case .subtle: v = [18, 12, 22, 10, 14, 8]
        case .balanced: v = [45, 34, 45, 30, 40, 14]
        case .glass: v = [78, 66, 70, 52, 62, 26]
        case .solid: v = [0, 0, 0, 0, 0, 0]
        }
        return Dictionary(uniqueKeysWithValues: zip(LookGlassPart.allCases, v))
    }

    /// The preset these values equal, or nil once a slider has been moved.
    static func matching(_ values: [LookGlassPart: Double]) -> LookGlassPreset? {
        allCases.first { $0.values == values }
    }
}

/// Everything one screen shows. The default is Off.
struct Look: Equatable, Sendable {
    enum WallpaperKind: String, Sendable { case photo, look }
    struct Wallpaper: Equatable, Sendable {
        var kind: WallpaperKind = .look
        var photoId: String?
        /// One of `StageBackdrops` (Classic or ASCII).
        var variant = "aurora"
        /// Page colour under a Classic look, `#rrggbb`.
        var baseColor: String?
    }
    /// 0–100. `light` is the moving light on a photo, movement on a drawn look.
    struct Tune: Equatable, Sendable { var blur = 0.0, dim = 12.0, light = 60.0 }
    struct Art: Equatable, Sendable {
        var motion = BackdropMotion.normal
        var colour = AsciiColourMode.scene
        var chars = AsciiCharMode.design
        var charSize = AsciiCharSize.medium
        /// 0.4–1.6.
        var density = 1.0
        /// 20–70.
        var veil = 35.0
    }
    struct Logo: Equatable, Sendable { var style = LookLogoStyle.original; var color: String?; var opacity = 100.0 }

    var on = false
    var wallpaper = Wallpaper()
    var tune = Tune()
    var art = Art()
    /// "Show on". All screens only.
    var surfaces: [LookSurface: Bool] = Dictionary(uniqueKeysWithValues: LookSurface.allCases.map { ($0, true) })
    /// 0–100 see-through.
    var glass = LookGlassPreset.balanced.values
    var text = LookTextMode.auto
    var readable = true
    var logo = Logo()
    /// All screens only.
    var greeting = ""

    init() {}

    /// Reads a full or partial look; anything missing or not valid keeps its default.
    init(json: LookJSON) {
        let clean = LookRules.clean(json, all: true) ?? [:]
        func group(_ key: String) -> LookJSON { clean[key]?.jObject ?? [:] }
        func number(_ g: LookJSON, _ key: String, _ value: inout Double) { if case .number(let n)? = g[key] { value = n } }
        func choice<T: RawRepresentable>(_ v: JSONValue?, _ value: inout T) where T.RawValue == String {
            if let next = v?.jString.flatMap(T.init(rawValue:)) { value = next }
        }
        on = clean["on"]?.jBool ?? on
        let w = group("wallpaper")
        choice(w["kind"], &wallpaper.kind)
        wallpaper.photoId = w["photoId"]?.jString
        wallpaper.variant = w["variant"]?.jString ?? wallpaper.variant
        wallpaper.baseColor = w["baseColor"]?.jString
        let t = group("tune")
        number(t, "blur", &tune.blur)
        number(t, "dim", &tune.dim)
        number(t, "light", &tune.light)
        let a = group("art")
        choice(a["motion"], &art.motion)
        choice(a["colour"], &art.colour)
        choice(a["chars"], &art.chars)
        choice(a["charSize"], &art.charSize)
        number(a, "density", &art.density)
        number(a, "veil", &art.veil)
        for (key, value) in group("surfaces") {
            if let surface = LookSurface(rawValue: key), let on = value.jBool { surfaces[surface] = on }
        }
        for (key, value) in group("glass") {
            if let part = LookGlassPart(rawValue: key), case .number(let n) = value { glass[part] = n }
        }
        choice(clean["text"], &text)
        readable = clean["readable"]?.jBool ?? readable
        let l = group("logo")
        choice(l["style"], &logo.style)
        logo.color = l["color"]?.jString
        number(l, "opacity", &logo.opacity)
        greeting = clean["greeting"]?.jString ?? greeting
    }

    var json: LookJSON {
        func hex(_ value: String?) -> JSONValue { value.map(JSONValue.string) ?? .null }
        let wall: LookJSON = [
            "kind": .string(wallpaper.kind.rawValue), "photoId": hex(wallpaper.photoId),
            "variant": .string(wallpaper.variant), "baseColor": hex(wallpaper.baseColor),
        ]
        let tunes: LookJSON = ["blur": .number(tune.blur), "dim": .number(tune.dim), "light": .number(tune.light)]
        let arts: LookJSON = [
            "motion": .string(art.motion.rawValue), "colour": .string(art.colour.rawValue),
            "chars": .string(art.chars.rawValue), "charSize": .string(art.charSize.rawValue),
            "density": .number(art.density), "veil": .number(art.veil),
        ]
        let logos: LookJSON = ["style": .string(logo.style.rawValue), "color": hex(logo.color), "opacity": .number(logo.opacity)]
        var shown: LookJSON = [:]
        for (surface, on) in surfaces { shown[surface.rawValue] = .bool(on) }
        var glasses: LookJSON = [:]
        for (part, value) in glass { glasses[part.rawValue] = .number(value) }
        return [
            "on": .bool(on), "wallpaper": .object(wall), "tune": .object(tunes), "art": .object(arts),
            "surfaces": .object(shown), "glass": .object(glasses), "text": .string(text.rawValue),
            "readable": .bool(readable), "logo": .object(logos), "greeting": .string(greeting),
        ]
    }
}

/// A change to some fields of a look. Only the fields it names change.
struct LookPatch: Equatable, Sendable {
    var json: LookJSON

    private static func one(_ group: String, _ key: String, _ value: JSONValue) -> LookPatch {
        LookPatch(json: [group: .object([key: value])])
    }

    static func on(_ on: Bool) -> LookPatch { LookPatch(json: ["on": .bool(on)]) }
    static func photo(_ id: String) -> LookPatch {
        LookPatch(json: ["wallpaper": .object(["kind": .string("photo"), "photoId": .string(id)])])
    }
    static func drawn(_ variant: String) -> LookPatch {
        LookPatch(json: ["wallpaper": .object(["kind": .string("look"), "variant": .string(variant)])])
    }
    static func baseColor(_ hex: String?) -> LookPatch { one("wallpaper", "baseColor", hex.map(JSONValue.string) ?? .null) }
    /// Only the wallpaper goes back to All screens.
    static let followWallpaper = LookPatch(json: ["wallpaper": .object([:])])
    static func blur(_ v: Double) -> LookPatch { one("tune", "blur", .number(v.rounded())) }
    static func dim(_ v: Double) -> LookPatch { one("tune", "dim", .number(v.rounded())) }
    static func light(_ v: Double) -> LookPatch { one("tune", "light", .number(v.rounded())) }
    static func motion(_ v: BackdropMotion) -> LookPatch { one("art", "motion", .string(v.rawValue)) }
    static func colour(_ v: AsciiColourMode) -> LookPatch { one("art", "colour", .string(v.rawValue)) }
    static func chars(_ v: AsciiCharMode) -> LookPatch { one("art", "chars", .string(v.rawValue)) }
    static func charSize(_ v: AsciiCharSize) -> LookPatch { one("art", "charSize", .string(v.rawValue)) }
    static func density(_ v: Double) -> LookPatch { one("art", "density", .number(v)) }
    static func veil(_ v: Double) -> LookPatch { one("art", "veil", .number(v.rounded())) }
    /// All screens only.
    static func showOn(_ surface: LookSurface, _ on: Bool) -> LookPatch { one("surfaces", surface.rawValue, .bool(on)) }
    static func glass(_ part: LookGlassPart, _ v: Double) -> LookPatch { one("glass", part.rawValue, .number(v.rounded())) }
    static func glass(_ preset: LookGlassPreset) -> LookPatch {
        LookPatch(json: ["glass": .object(Dictionary(uniqueKeysWithValues: preset.values.map { ($0.key.rawValue, JSONValue.number($0.value)) }))])
    }
    static func text(_ v: LookTextMode) -> LookPatch { LookPatch(json: ["text": .string(v.rawValue)]) }
    static func readable(_ v: Bool) -> LookPatch { LookPatch(json: ["readable": .bool(v)]) }
    static func logoStyle(_ v: LookLogoStyle) -> LookPatch { one("logo", "style", .string(v.rawValue)) }
    static func logoColor(_ hex: String?) -> LookPatch { one("logo", "color", hex.map(JSONValue.string) ?? .null) }
    static func logoOpacity(_ v: Double) -> LookPatch { one("logo", "opacity", .number(v.rounded())) }
    /// All screens only.
    static func greeting(_ v: String) -> LookPatch { LookPatch(json: ["greeting": .string(String(v.prefix(LookLimits.greeting)))]) }
}

struct LookPhoto: Equatable, Identifiable, Sendable {
    /// A photo id that starts with this exists on one device only. It is
    /// replaced by the account's id once uploaded, and is never sent.
    static let devicePrefix = "local-"
    static func isDeviceOnly(_ id: String?) -> Bool { id?.hasPrefix(devicePrefix) ?? false }

    let id: String
    let name: String
    let w: Int
    let h: Int
    let tone: LookTone
    /// Milliseconds since 1970.
    let addedAt: Double

    init(id: String, name: String, w: Int, h: Int, tone: LookTone, addedAt: Double) {
        self.id = id
        self.name = name
        self.w = w
        self.h = h
        self.tone = tone
        self.addedAt = addedAt
    }

    init?(json: JSONValue) {
        func number(_ v: JSONValue?) -> Double? { if case .number(let n)? = v, n.isFinite { return n } else { return nil } }
        func colour(_ v: JSONValue?) -> LookRGB? {
            let c = v?.jArray.compactMap { number($0) } ?? []
            guard c.count == 3 else { return nil }
            let clamped = c.map { min(255, max(0, $0)) }
            return LookRGB(clamped[0], clamped[1], clamped[2])
        }
        guard let id = json.at("id")?.jString, !id.isEmpty, let tone = json.at("tone"),
              let avg = number(tone.at("avg")), let lo = colour(tone.at("lo")), let hi = colour(tone.at("hi")),
              let w = number(json.at("w")), let h = number(json.at("h")), w > 0, h > 0, w < 1e6, h < 1e6 else { return nil }
        self.init(id: id, name: String((json.at("name")?.jString ?? "").prefix(200)), w: Int(w.rounded()), h: Int(h.rounded()),
                  tone: LookTone(avg: min(1, max(0, avg)), lo: lo, hi: hi), addedAt: number(json.at("addedAt")) ?? 0)
    }

    var json: JSONValue {
        func colour(_ c: LookRGB) -> JSONValue { .array([.number(c.r.rounded()), .number(c.g.rounded()), .number(c.b.rounded())]) }
        return .object([
            "id": .string(id), "name": .string(name), "w": .number(Double(w)), "h": .number(Double(h)),
            "tone": .object(["avg": .number(tone.avg), "lo": colour(tone.lo), "hi": colour(tone.hi)]),
            "addedAt": .number(addedAt),
        ])
    }
}

/// The document as JSON, with typed readers.
struct LookDoc: Codable, Equatable, Sendable {
    private(set) var json: LookJSON

    /// Any input becomes a usable document; unknown fields stay.
    init(_ value: JSONValue?) {
        var json = value?.jObject ?? [:]
        json["v"] = .number(1)
        if case .number(let n)? = json["rev"], n >= 0, n < 1e15, n == n.rounded() {} else { json["rev"] = .number(0) }
        json["all"] = .object(json["all"]?.jObject ?? Look().json)
        json["screens"] = .object((json["screens"]?.jObject ?? [:]).filter { $0.value.jObject != nil })
        var seen = Set<String>()
        json["photos"] = .array((json["photos"]?.jArray ?? []).filter { item in
            guard let id = item.at("id")?.jString, !id.isEmpty else { return false }
            return seen.insert(id).inserted
        })
        self.json = json
    }

    init(all: Look) { self.init(.object(["all": .object(all.json)])) }

    init(from decoder: Decoder) throws { self.init(try JSONValue(from: decoder)) }
    func encode(to encoder: Encoder) throws { try JSONValue.object(json).encode(to: encoder) }

    var rev: Int {
        get { if case .number(let n)? = json["rev"] { return Int(n) } else { return 0 } }
        set { json["rev"] = .number(Double(newValue)) }
    }
    var all: LookJSON {
        get { json["all"]?.jObject ?? [:] }
        set { json["all"] = .object(newValue) }
    }
    var screens: [String: LookJSON] {
        get { (json["screens"]?.jObject ?? [:]).compactMapValues(\.jObject) }
        set { json["screens"] = .object(newValue.mapValues(JSONValue.object)) }
    }
    /// The list as stored, unknown fields included.
    var photoItems: [JSONValue] {
        get { json["photos"]?.jArray ?? [] }
        set { json["photos"] = .array(newValue) }
    }
    /// Photos this app can show, oldest first.
    var photos: [LookPhoto] { photoItems.compactMap(LookPhoto.init(json:)).sorted { $0.addedAt < $1.addedAt } }
    var photoIds: [String] { photoItems.compactMap { $0.at("id")?.jString } }

    func screen(_ scope: LookScope) -> LookJSON? { json["screens"]?.at(scope.raw)?.jObject }

    /// The saved wallpaper of a screen named the old iOS way (`project:<id>`
    /// has no mode). Present, even empty, means the old device key is off.
    func wallpaper(oldRaw: String) -> LookJSON? { value("wallpaper", oldRaw: oldRaw)?.jObject }

    /// Whether Look is on for a screen named that way (nil: All screens): its own `on`, else All screens'.
    func isOn(oldRaw: String?) -> Bool {
        oldRaw.flatMap { value("on", oldRaw: $0)?.jBool } ?? all["on"]?.jBool ?? false
    }

    private func value(_ key: String, oldRaw: String) -> JSONValue? {
        if let own = json["screens"]?.at(oldRaw)?.at(key) { return own }
        guard oldRaw.hasPrefix("project:") else { return nil }
        let suffix = ":" + oldRaw.dropFirst("project:".count)
        return screens.first { $0.key.hasPrefix("project:") && $0.key.hasSuffix(suffix) && $0.value[key] != nil }?.value[key]
    }
}

// MARK: - Rules

enum LookRules {
    typealias Rule = @Sendable (JSONValue) -> JSONValue?
    indirect enum Spec: Sendable { case rule(Rule), group([String: Spec]) }

    private static func number(_ lo: Double, _ hi: Double, whole: Bool = true) -> Spec {
        .rule { v in
            guard case .number(let n) = v, n.isFinite else { return nil }
            let c = min(hi, max(lo, n))
            return .number(whole ? c.rounded() : c)
        }
    }
    private static func oneOf(_ values: [String]) -> Spec {
        .rule { v in
            guard let text = v.jString, values.contains(text) else { return nil }
            return v
        }
    }
    private static let bool = Spec.rule { $0.jBool == nil ? nil : $0 }
    private static let hex = Spec.rule { v in (v == .null || isHex(v.jString)) ? v : nil }

    static func isHex(_ value: String?) -> Bool {
        guard let value, value.utf8.count == 7, value.first == "#" else { return false }
        return value.dropFirst().allSatisfy { $0.isASCII && $0.isHexDigit }
    }

    // Small pieces, so the compiler never has one large literal to work out.
    private static let photoId = Spec.rule { v in
        if v == .null { return v }
        guard let id = v.jString, !id.isEmpty, id.count <= 128 else { return nil }
        return v
    }
    private static let variant = Spec.rule { v in StageBackdrops.isVariant(v.jString) ? v : nil }
    private static let greeting = Spec.rule { v in
        guard let text = v.jString else { return nil }
        return .string(String(text.prefix(LookLimits.greeting)))
    }
    private static let wallpaperSpec: [String: Spec] = [
        "kind": oneOf(["photo", "look"]), "photoId": photoId, "variant": variant, "baseColor": hex,
    ]
    private static let tuneSpec: [String: Spec] = ["blur": number(0, 100), "dim": number(0, 100), "light": number(0, 100)]
    private static let artSpec: [String: Spec] = [
        "motion": oneOf(["normal", "slow", "still"]), "colour": oneOf(["scene", "accent", "mono"]),
        "chars": oneOf(["design", "text", "tiles"]), "charSize": oneOf(["small", "medium", "large"]),
        "density": number(0.4, 1.6, whole: false), "veil": number(20, 70),
    ]
    private static let logoSpec: [String: Spec] = [
        "style": oneOf(LookLogoStyle.allCases.map(\.rawValue)), "color": hex, "opacity": number(0, 100),
    ]
    private static let glassSpec: [String: Spec] =
        Dictionary(uniqueKeysWithValues: LookGlassPart.allCases.map { ($0.rawValue, number(0, 100)) })
    private static let surfacesSpec: [String: Spec] =
        Dictionary(uniqueKeysWithValues: LookSurface.allCases.map { ($0.rawValue, bool) })

    private static let patchSpec: [String: Spec] = [
        "on": bool, "wallpaper": .group(wallpaperSpec), "tune": .group(tuneSpec), "art": .group(artSpec),
        "glass": .group(glassSpec), "text": oneOf(["auto", "dark", "light"]), "readable": bool, "logo": .group(logoSpec),
    ]
    /// All screens also carries the two settings a screen cannot override.
    private static let allSpec: [String: Spec] = {
        var spec = patchSpec
        spec["surfaces"] = .group(surfacesSpec)
        spec["greeting"] = greeting
        return spec
    }()

    private static func clean(_ spec: [String: Spec], _ input: LookJSON) -> LookJSON? {
        var out: LookJSON = [:]
        for (key, rule) in spec {
            guard let value = input[key] else { continue }
            switch rule {
            case .rule(let check): out[key] = check(value)
            case .group(let inner): out[key] = value.jObject.flatMap { clean(inner, $0) }.map(JSONValue.object)
            }
        }
        return out.isEmpty ? nil : out
    }

    /// Only the known, valid fields. nil when nothing is left.
    static func clean(_ input: LookJSON, all: Bool) -> LookJSON? {
        let out = clean(all ? allSpec : patchSpec, input)
        // An empty `wallpaper` says the screen follows All screens: kept.
        if !all, out?["wallpaper"] == nil, input["wallpaper"]?.jObject != nil {
            return (out ?? [:]).merging(["wallpaper": .object([:])]) { $1 }
        }
        return out
    }

    /// What Reset saves for one screen: nothing of its own, and its old device key no longer counts.
    static let followAllScreens: LookJSON = ["wallpaper": .object([:])]

    /// Whether a patch sets anything itself.
    static func hasOwnLook(_ patch: LookJSON?) -> Bool {
        (patch ?? [:]).values.contains { $0.jObject.map { !$0.isEmpty } ?? true }
    }

    static func merge(_ base: LookJSON, _ patch: LookJSON?) -> LookJSON {
        base.merging(patch ?? [:]) { before, next in
            guard let next = next.jObject else { return next }
            return .object((before.jObject ?? [:]).merging(next) { $1 })
        }
    }
}

// MARK: - Resolve

/// This device's old per-screen setting (never deleted, read as a fallback).
struct OldScreenLook: Equatable, Sendable {
    var variant: String?
    /// Only bots ever had a colour.
    var color: String?
}

struct ResolvedLook: Equatable, Sendable {
    var look: Look
    /// Draw the Look wallpaper on this screen.
    var show: Bool
    /// Set when `look.wallpaper.kind` is `.photo`.
    var photo: LookPhoto?
}

extension LookDoc {
    /// The look for one screen, field by field, first match wins: the screen's
    /// patch, a bot's synced `botProfile.stage`, the screen's old device key,
    /// then All screens. A patch with a `wallpaper` object, even an empty one,
    /// switches the old device key off for good.
    func resolve(_ scope: LookScope?, surface: LookSurface, botStage: BotStage? = nil, old: OldScreenLook = OldScreenLook()) -> ResolvedLook {
        let patch = scope.flatMap { screen($0) }.flatMap { LookRules.clean($0, all: false) }
        let isBot = scope?.isBot ?? false

        var oldWallpaper: LookJSON = [:]
        var hasOldVariant = false
        if scope != nil, patch?["wallpaper"] == nil {
            if let variant = old.variant, StageBackdrops.isVariant(variant) {
                hasOldVariant = true
                oldWallpaper["kind"] = .string("look")
                oldWallpaper["variant"] = .string(variant)
            }
            // A colour chosen before Look is a drawn look too, so All screens' photo does not cover it.
            if isBot, let color = old.color, LookRules.isHex(color) {
                oldWallpaper["kind"] = .string("look")
                oldWallpaper["baseColor"] = .string(color)
            }
        }

        var stage: LookJSON?
        if isBot, let variant = botStage?.variant, StageBackdrops.isVariant(variant) {
            let color = botStage?.color
            stage = ["wallpaper": .object([
                "kind": .string("look"), "variant": .string(variant),
                "baseColor": color.flatMap { LookRules.isHex($0) ? .string($0) : nil } ?? .null,
            ])]
        }

        let everywhere = Look(json: all)
        var json = LookRules.merge(everywhere.json, ["wallpaper": .object(oldWallpaper)])
        json = LookRules.merge(LookRules.merge(json, stage), patch)
        var look = Look(json: json)
        var photo: LookPhoto?
        if look.wallpaper.kind == .photo {
            let id = look.wallpaper.photoId
            photo = photoItems.first { $0.at("id")?.jString == id }.flatMap(LookPhoto.init(json:))
            // A photo that was deleted or not yet synced falls back to the drawn look.
            if photo == nil { look.wallpaper.kind = .look }
        }
        look.surfaces = everywhere.surfaces
        look.greeting = everywhere.greeting
        // A screen with a look of its own keeps it when its surface is switched off.
        let own = LookRules.hasOwnLook(patch) || stage != nil || hasOldVariant
        return ResolvedLook(look: look, show: look.on && (own || everywhere.surfaces[surface] ?? true), photo: photo)
    }
}
