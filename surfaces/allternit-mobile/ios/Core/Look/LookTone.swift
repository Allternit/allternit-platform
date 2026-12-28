import Foundation

/// sRGB channels, 0–255.
struct LookRGB: Equatable, Sendable {
    var r: Double, g: Double, b: Double

    init(_ r: Double, _ g: Double, _ b: Double) {
        self.r = r
        self.g = g
        self.b = b
    }

    /// `#rrggbb`.
    init(hex: String) {
        let n = UInt32(hex.dropFirst(), radix: 16) ?? 0
        self.init(Double((n >> 16) & 255), Double((n >> 8) & 255), Double(n & 255))
    }

    var luminance: Double {
        func f(_ v: Double) -> Double {
            let s = v / 255
            return s <= 0.03928 ? s / 12.92 : pow((s + 0.055) / 1.055, 2.4)
        }
        return 0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b)
    }

    func mixed(_ other: LookRGB, _ amount: Double) -> LookRGB {
        LookRGB(r * (1 - amount) + other.r * amount, g * (1 - amount) + other.g * amount, b * (1 - amount) + other.b * amount)
    }

    func scaled(_ k: Double) -> LookRGB { LookRGB(r * k, g * k, b * k) }
}

/// How light or dark a wallpaper is. `avg` is relative luminance 0–1; `lo` and
/// `hi` are the 5th and 95th percentile colours.
struct LookTone: Equatable, Sendable {
    var avg: Double
    var lo: LookRGB
    var hi: LookRGB

    /// The page colours the frost mixes toward, and the text drawn on them
    /// (the shared contract's values, so every device holds back the same parts).
    static func base(dark: Bool) -> LookRGB { dark ? LookRGB(31, 31, 30) : LookRGB(255, 255, 255) }
    static func text(dark: Bool) -> LookRGB { dark ? LookRGB(250, 249, 245) : LookRGB(26, 24, 21) }
    /// Below this average luminance, Auto text goes light.
    static let darkLuminance = 0.32

    init(avg: Double, lo: LookRGB, hi: LookRGB) {
        self.avg = avg
        self.lo = lo
        self.hi = hi
    }

    /// No colours reads as mid grey.
    init(_ colours: [LookRGB]) {
        let sorted = (colours.isEmpty ? [LookRGB(128, 128, 128)] : colours)
            .map { (colour: $0, l: $0.luminance) }.sorted { $0.l < $1.l }
        func at(_ p: Double) -> LookRGB { sorted[Int(Double(sorted.count - 1) * p)].colour }
        self.init(avg: sorted.reduce(0) { $0 + $1.l } / Double(sorted.count), lo: at(0.05), hi: at(0.95))
    }

    /// ASCII looks paint their own background; the characters on top are
    /// estimated by pushing the far end of the range 30% toward their side.
    private static let ascii: [String: LookTone] = Dictionary(uniqueKeysWithValues: AsciiScenes.all.map { scene in
        var tone = LookTone(scene.bg.map(LookRGB.init(hex:)))
        if tone.avg < darkLuminance {
            tone.hi = tone.hi.mixed(LookRGB(255, 255, 255), 0.3)
        } else {
            tone.lo = tone.lo.mixed(LookRGB(0, 0, 0), 0.3)
        }
        return (scene.id, tone)
    })

    /// Tone of a drawn look. Night and Rain are dark in both themes; other
    /// Classic looks are faint colour over the page, which is the look's own
    /// background colour when it has one.
    static func drawn(_ variant: String, themeDark: Bool, baseColor: String? = nil) -> LookTone {
        if let own = ascii[variant] { return own }
        if variant == "night" { return LookTone(avg: 0.01, lo: LookRGB(3, 3, 8), hi: LookRGB(96, 96, 112)) }
        if variant == "rain" { return LookTone(avg: 0.012, lo: LookRGB(18, 23, 34), hi: LookRGB(72, 78, 94)) }
        let page = baseColor.map(LookRGB.init(hex:)) ?? base(dark: themeDark)
        let far = variant == "plain" ? page : page.mixed(LookRGB(128, 128, 128), 0.35)
        let darkPage = page.luminance < far.luminance
        return LookTone(avg: page.luminance, lo: darkPage ? page : far, hi: darkPage ? far : page)
    }

    static func of(_ resolved: ResolvedLook, themeDark: Bool) -> LookTone {
        let w = resolved.look.wallpaper
        return resolved.photo?.tone ?? drawn(w.variant, themeDark: themeDark, baseColor: w.baseColor)
    }

    /// Whether the app should be dark: a fixed choice, else decided by the wallpaper.
    static func usesDarkTheme(_ text: LookTextMode, tone: LookTone) -> Bool {
        text == .auto ? tone.avg < darkLuminance : text == .light
    }
}

/// How solid each part is drawn.
struct LookFrost: Equatable, Sendable {
    static let minContrast = 4.5
    /// Muted text is this share of the text colour over its backing.
    static let mutedText = 0.76

    /// Opacity 0–1 of each part's veil.
    var alpha: [LookGlassPart: Double]
    /// The least a main surface may be for readable muted text.
    var floor: Double
    /// Parts shown more solid than their slider asks ("Holding back: …").
    var held: [LookGlassPart]

    /// Reduce Transparency or Increase Contrast: no glass at all.
    static let solid = LookFrost(alpha: Dictionary(uniqueKeysWithValues: LookGlassPart.allCases.map { ($0, 1) }), floor: 1, held: [])

    /// Contrast of muted text over the wallpaper's worst area under a veil of this opacity.
    static func mutedContrast(_ tone: LookTone, dim: Double, dark: Bool, alpha: Double) -> Double {
        // Light text fails over the brightest area, dark text over the darkest.
        let wall = (dark ? tone.hi : tone.lo).scaled(1 - dim / 100)
        let behind = wall.mixed(LookTone.base(dark: dark), alpha)
        let a = behind.luminance
        let b = behind.mixed(LookTone.text(dark: dark), mutedText).luminance
        return (max(a, b) + 0.05) / (min(a, b) + 0.05)
    }

    /// Veil opacities from the glass sliders, raised until muted text reaches
    /// 4.5:1. Composer and cards sit on the main veil, so they need only 60% of
    /// the floor. Menus are never raised.
    static func make(_ look: Look, tone: LookTone, dark: Bool) -> LookFrost {
        var step = 0
        while step < 50, mutedContrast(tone, dim: look.tune.dim, dark: dark, alpha: Double(step) / 50) < minContrast { step += 1 }
        let floor = Double(step) / 50
        var alpha: [LookGlassPart: Double] = [:]
        var held: [LookGlassPart] = []
        for part in LookGlassPart.allCases {
            let asked = 1 - (look.glass[part] ?? 0) / 100
            let least: Double
            switch part {
            case .menus: least = 0
            case .composer, .cards: least = floor * 0.6
            case .rail, .main, .side: least = floor
            }
            let min = look.readable ? least : 0
            alpha[part] = max(asked, min)
            if min > asked + 0.005 { held.append(part) }
        }
        return LookFrost(alpha: alpha, floor: floor, held: held)
    }
}
