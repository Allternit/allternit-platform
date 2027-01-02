import Foundation

/// Which recognizer the catalog's `light` profile names. Everything TinyASR on
/// iOS sits behind `usesTinyAsr`, so changing `localSttSelections.light` in
/// contracts/speech/catalog.json (bundled with the app) is the whole switch.
enum LightListening {
    static let usesTinyAsr: Bool = {
        #if DEBUG
        // Try it before the catalog changes: `-tinyasr-listening`.
        if launchArgumentEnabled("tinyasr-listening") { return true }
        #endif
        return selection(catalog: Bundle.main.url(forResource: "catalog", withExtension: "json")) == "tinyasr"
    }()

    static func selection(catalog url: URL?) -> String? {
        struct Catalog: Decodable { let localSttSelections: [String: String] }
        guard let url, let data = try? Data(contentsOf: url) else { return nil }
        return (try? JSONDecoder().decode(Catalog.self, from: data))?.localSttSelections["light"]
    }
}

/// The one language of a recognition, resolved by the rule in
/// services/voice/spec/API.md ("TinyASR contract"). A language without a pack
/// keeps `code` nil; it is never replaced by another language.
struct RecognitionLanguage: Hashable, Sendable {
    /// BCP-47, for Apple's recognizer and the language's name.
    let tag: String
    /// TinyASR's code and the pack that holds it.
    let code: String?
    let packId: String?

    /// `picked`: the person chose this language. A locale that only comes from
    /// the phone skips the exact match, so `ar-EG` is plain Arabic there.
    init(_ tag: String, picked: Bool) {
        typealias Catalog = SpeechCatalog.TinyAsr
        let wanted = Self.normalized(tag)
        var found: String?
        if picked {
            found = Catalog.packs.lazy.flatMap(\.languages).first { Self.normalized($0) == wanted }
        }
        if found == nil {
            found = Catalog.languageAliases
                .filter { alias in
                    let key = Self.normalized(alias.key)
                    return wanted == key || wanted.hasPrefix(key + "-")
                }
                .max { $0.key.count < $1.key.count }?.value
        }
        let code = found ?? Self.base(wanted)
        let pack = Catalog.languagePack[code] ?? Catalog.languagePack[Self.base(code)]
        self.tag = tag
        self.code = pack == nil ? nil : code
        self.packId = pack
    }

    /// The Speech language setting, else the phone's first language.
    /// (`Locale.current` is the app's: English on a phone set to Somali.)
    @MainActor static var current: RecognitionLanguage {
        if let picked = SettingsStore.shared.speechLanguage { return .init(picked.rawValue, picked: true) }
        return .init(Locale.preferredLanguages.first ?? Locale.current.identifier(.bcp47), picked: false)
    }

    var locale: Locale { Locale(identifier: tag) }
    /// The plain language code, "pt" for "pt-BR".
    var baseCode: String { Self.base(Self.normalized(tag)) }

    /// In the interface's language, for sentences: "French".
    var name: String {
        Locale.current.localizedString(forLanguageCode: baseCode) ?? tag
    }

    private static func normalized(_ code: String) -> String {
        code.replacingOccurrences(of: "_", with: "-").lowercased()
    }

    private static func base(_ code: String) -> String {
        String(code.prefix { $0 != "-" && $0 != "_" })
    }
}
