import SwiftUI
import UIKit

/// The "working" look for anything that is waiting on something real: a field
/// of dots (the iOS side of the web/Android dot field, DOT-EFFECTS spec).
///
/// - `.field`: ink dots on the card, a light band sweeping (or sine waves).
/// - `.halftone`: a real picture drawn as H1 "blocks then dots" (spec:
///   handoffs/dither-reveal-2026-12-01/H1-SPEC.md). Levels 0-6 come from the
///   REAL fraction only (or the real byte fraction while downloading); each
///   change wipes in from the top over 600 ms; level 0 pops in over 900 ms.
/// - `.reveal`: the real picture arriving, cells blooming in random order or a
///   crossfade from the sharp preview (never back to dots), once, over `duration`.
///
/// The dots only mean "working": callers keep their own words, seconds and
/// bar. Paper is never painted (D3): the caller's card shows through. Reduce
/// Motion draws one static level: no wipe, no pop-in, no sweep, the reveal at
/// its end. The timeline runs only while something animates, and pauses off
/// screen and when the app is not active.
struct DotFieldView: View {
    enum Pattern { case band, sine }
    enum RevealStyle { case cells, crossfade }

    enum Mode {
        case field(Pattern = .band, amplitude: Double = 1)
        /// `stage` + `bytes`/`totalBytes` feed gate B: while downloading with a known total the
        /// level follows the real byte fraction; with no total it is the sharp picture.
        case halftone(UIImage, fraction: Double?, stage: GenerationStage? = nil, bytes: Double? = nil, totalBytes: Double? = nil)
        /// `from`: the sharp preview the finished picture crossfades out of (D8).
        case reveal(UIImage, RevealStyle, duration: Double = 0.8, from: UIImage? = nil)
    }

    var mode: Mode
    /// Dot pitch in points (the `.field` and `.cells` grids).
    var pitch: CGFloat = 9
    /// Crop the picture from the top edge instead of the center (cards that show the top of a page).
    var anchorTop = false

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.displayScale) private var displayScale
    @State private var onScreen = false
    @State private var startedAt = Date()
    @State private var sampler: DotSampler?
    @State private var settled = false
    @State private var engine = H1Engine()

    private var running: Bool { onScreen && scenePhase == .active && !reduceMotion && !settled }

    var body: some View {
        GeometryReader { proxy in
            TimelineView(.animation(minimumInterval: 1.0 / 30.0, paused: !running)) { _ in
                Canvas { ctx, size in
                    draw(&ctx, size: size, now: Date())
                }
            }
            .task(id: samplerKey(proxy.size)) { sampler = makeSampler(proxy.size) }
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
        .task(id: animationKey) { await advance() }
        .onAppear { onScreen = true }
        .onDisappear { onScreen = false }
    }

    // MARK: - Image sampling (once per image and size)

    private var image: UIImage? {
        switch mode {
        case .field: return nil
        case .halftone(let i, _, _, _, _), .reveal(let i, _, _, _): return i
        }
    }

    private func samplerKey(_ size: CGSize) -> String {
        guard let image else { return "none" }
        return "\(ObjectIdentifier(image).hashValue)-\(Int(size.width))x\(Int(size.height))"
    }

    private func makeSampler(_ size: CGSize) -> DotSampler? {
        guard let image, size.width > 1, size.height > 1 else { return nil }
        return DotSampler(image: image, size: size, anchorTop: anchorTop)
    }

    // MARK: - What is animating

    /// The H1 level the real numbers ask for right now (nil outside `.halftone`).
    private var targetLevel: Int? {
        guard case .halftone(_, let fraction, let stage, let bytes, let total) = mode else { return nil }
        return Self.h1Level(fraction: fraction, stage: stage, bytes: bytes.map { (done: $0, total: total) })
    }

    private var animationKey: String {
        switch mode {
        case .field: return "field"
        case .halftone: return "halftone-\(targetLevel ?? 0)"
        case .reveal(let i, let style, _, _): return "reveal-\(style)-\(ObjectIdentifier(i).hashValue)"
        }
    }

    /// Runs when the mode or level changes: tells the engine, then lets the timeline run until
    /// the wipe, pop-in or reveal has finished, and stops it.
    private func advance() async {
        startedAt = Date()
        settled = false
        var hold: Double
        switch mode {
        case .field:
            engine.leftHalftone()
            return
        case .halftone:
            engine.arrive(level: targetLevel ?? 0, now: Date(), animate: !reduceMotion)
            hold = 0.95
        case .reveal(_, _, let duration, _):
            engine.leftHalftone()
            hold = duration + 0.1
        }
        if reduceMotion { hold = 0 }
        try? await Task.sleep(nanoseconds: UInt64(hold * 1_000_000_000))
        if !Task.isCancelled { settled = true }
    }

    // MARK: - Drawing

    private func draw(_ ctx: inout GraphicsContext, size: CGSize, now: Date) {
        let t = reduceMotion ? 3.2 : now.timeIntervalSinceReferenceDate
        let ink = Color("TextPrimary")
        switch mode {
        case .field(let pattern, let amplitude):
            drawField(&ctx, size: size, t: t, ink: ink, pattern: pattern, amplitude: reduceMotion ? 0.55 : amplitude)
        case .halftone(let picture, _, _, _, _):
            drawH1(&ctx, size: size, picture: picture, now: now, ink: ink)
        case .reveal(_, let style, let duration, let from):
            let q = reduceMotion ? 1 : min(1, max(0, now.timeIntervalSince(startedAt) / duration))
            drawReveal(&ctx, size: size, q: q, style: style, from: from, ink: ink)
        }
    }

    static func pattern(_ p: Pattern, t: Double, x: CGFloat, y: CGFloat, w: CGFloat, h: CGFloat) -> Double {
        let cx = Double(x / w) - 0.5, cy = Double(y / h) - 0.5
        switch p {
        case .band:
            let d = (cx + cy * 0.6) - ((t * 0.35).truncatingRemainder(dividingBy: 1.6) - 0.8)
            return 0.25 + 0.75 * exp(-d * d * 40)
        case .sine:
            return 0.5 + 0.5 * sin(cx * 9 + sin(cy * 6 + t) * 1.2 - t * 2.2)
        }
    }

    private func drawField(_ ctx: inout GraphicsContext, size: CGSize, t: Double, ink: Color, pattern: Pattern, amplitude: Double) {
        let p = pitch
        var y = p / 2
        while y < size.height {
            var x = p / 2
            while x < size.width {
                let v = Self.pattern(pattern, t: t, x: x, y: y, w: size.width, h: size.height) * amplitude
                let r = p * 0.16 + p * 0.2 * v
                let dot = Path(ellipseIn: CGRect(x: x - r, y: y - r, width: r * 2, height: r * 2))
                ctx.fill(dot, with: .color(ink.opacity(0.18 + 0.6 * v)))
                x += p
            }
            y += p
        }
    }

    // MARK: H1 painting

    private var inkRGB: (r: Double, g: Double, b: Double) {
        let trait = UITraitCollection(userInterfaceStyle: colorScheme == .dark ? .dark : .light)
        let color = (UIColor(named: "TextPrimary") ?? .label).resolvedColor(with: trait)
        var r: CGFloat = 0, g: CGFloat = 0, b: CGFloat = 0, a: CGFloat = 0
        color.getRed(&r, green: &g, blue: &b, alpha: &a)
        return (Double(r), Double(g), Double(b))
    }

    private func drawH1(_ ctx: inout GraphicsContext, size: CGSize, picture: UIImage, now: Date, ink: Color) {
        guard let sampler, let shown = engine.shown else {
            // The picture is not sampled yet (or this is the first frame): the field keeps drawing live.
            drawField(&ctx, size: size, t: reduceMotion ? 3.2 : now.timeIntervalSinceReferenceDate, ink: ink, pattern: .band, amplitude: 1)
            return
        }
        let rgb = inkRGB
        let inkIsLight = Self.luminance(rgb.r, rgb.g, rgb.b) > 0.5
        let bounds = CGRect(origin: .zero, size: size)
        let setup = H1Setup(sampler: sampler, size: size, scale: displayScale, ink: rgb, inkIsLight: inkIsLight)
        engine.prepare(setup, picture: picture)

        let popMs = engine.popStart.map { now.timeIntervalSince($0) * 1000 }
        let pop = popMs.map { Self.popShare(ms: $0) }.flatMap { $0 < 1 ? $0 : nil }
        let wipeMs = engine.wipeStart.map { now.timeIntervalSince($0) * 1000 } ?? 600
        let wiping = wipeMs < 600 && engine.prior != nil

        func paint(_ level: Int, in region: CGRect, popping: Double?) {
            var layer = ctx
            layer.clip(to: Path(region))
            if level == 6 {
                layer.draw(Image(uiImage: picture), in: bounds.aspectFillRect(of: picture.size, anchorTop: anchorTop))
            } else if let cg = engine.levelImage(level, setup: setup, popping: popping) {
                let s = Self.levelScale(level, displayScale: displayScale)
                let w = CGFloat(cg.width) / s, h = CGFloat(cg.height) / s
                layer.draw(layer.resolve(Image(decorative: cg, scale: 1).interpolation(.none)), in: CGRect(x: 0, y: 0, width: w, height: h))
            }
        }

        guard wiping, let prior = engine.prior else {
            paint(shown, in: bounds, popping: shown == 0 ? pop : nil)
            return
        }
        let y = CGFloat(Self.wipeY(ms: wipeMs, height: Double(size.height)))
        paint(shown, in: CGRect(x: 0, y: 0, width: size.width, height: y), popping: shown == 0 ? pop : nil)
        let below = CGRect(x: 0, y: y, width: size.width, height: size.height - y)
        switch prior {
        case .field:
            var layer = ctx
            layer.clip(to: Path(below))
            drawField(&layer, size: size, t: now.timeIntervalSinceReferenceDate, ink: ink, pattern: .band, amplitude: 1)
        case .level(let l):
            paint(l, in: below, popping: nil)
        }
        ctx.fill(Path(CGRect(x: 0, y: y, width: size.width, height: 1)), with: .color(.white.opacity(0.85)))
    }

    private func drawReveal(_ ctx: inout GraphicsContext, size: CGSize, q: Double, style: RevealStyle, from: UIImage?, ink: Color) {
        guard let sampler, let image else { return }
        switch style {
        case .crossfade:
            // The sharp preview (or the picture itself) under the picture: never dots.
            let rect = CGRect(origin: .zero, size: size)
            if let from {
                ctx.draw(Image(uiImage: from), in: rect.aspectFillRect(of: from.size, anchorTop: anchorTop))
                var layer = ctx
                layer.opacity = q
                layer.draw(Image(uiImage: image), in: rect.aspectFillRect(of: image.size, anchorTop: anchorTop))
            } else {
                ctx.draw(Image(uiImage: image), in: rect.aspectFillRect(of: image.size, anchorTop: anchorTop))
            }
        case .cells:
            let p = pitch
            var y = p / 2
            var row = 0
            while y < size.height {
                var x = p / 2
                var col = 0
                while x < size.width {
                    if q >= Self.cellThreshold(col, row) {
                        let c = sampler.color(x: x, y: y)
                        ctx.fill(Path(CGRect(x: x - p / 2, y: y - p / 2, width: p + 1, height: p + 1)),
                                 with: .color(Color(red: c.r, green: c.g, blue: c.b)))
                    } else {
                        let v = 0.55
                        let r = p * 0.16 + p * 0.2 * v
                        ctx.fill(Path(ellipseIn: CGRect(x: x - r, y: y - r, width: r * 2, height: r * 2)),
                                 with: .color(ink.opacity(0.18 + 0.6 * v)))
                    }
                    x += p; col += 1
                }
                y += p; row += 1
            }
            if q > 0.75 {
                var layer = ctx
                layer.opacity = (q - 0.75) * 4
                layer.draw(Image(uiImage: image), in: CGRect(origin: .zero, size: size).aspectFillRect(of: image.size, anchorTop: anchorTop))
            }
        }
    }

    /// Stable per-cell value in 0...1, so the same cells bloom (and pop in) in the same order.
    static func cellThreshold(_ col: Int, _ row: Int) -> Double {
        let s = sin(Double(col) * 12.9898 + Double(row) * 78.233) * 43758.5453
        return s - s.rounded(.down)
    }
}

// MARK: - H1 maths (same names and vectors as the web module)

extension DotFieldView {
    /// Where each level starts, by the real fraction.
    static let h1Starts: [Double] = [0, 0.15, 0.32, 0.5, 0.66, 0.8, 0.93]

    private static func levelOf(fraction f: Double) -> Int {
        var out = 0
        for (i, s) in h1Starts.enumerated() where f >= s { out = i }
        return out
    }

    /// Level from the REAL fraction only. Gate B: downloading follows bytes/total; no total = 6.
    static func h1Level(fraction: Double?, stage: GenerationStage? = nil, bytes: (done: Double, total: Double?)? = nil) -> Int {
        if stage == .saving { return 6 }
        if stage == .downloading {
            guard let total = bytes?.total, total > 0 else { return 6 }
            return levelOf(fraction: (bytes?.done ?? 0) / total)
        }
        guard let f = fraction, f.isFinite else { return 0 }
        return levelOf(fraction: f)
    }

    /// Levels never go down within one job.
    static func nextLevel(shown: Int, target: Int) -> Int { max(shown, target) }

    private static let bayerRows: [Int] = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5]

    /// Bayer 4x4 threshold for cell (x, y), in (0, 1).
    static func bayer(_ x: Int, _ y: Int) -> Double { (Double(bayerRows[(y & 3) * 4 + (x & 3)]) + 0.5) / 16 }

    /// Tone follows the ink (D4): light ink reads the picture inverted so dark mode is never a negative.
    static func tone(lum: Double, inkIsLight: Bool) -> Double { inkIsLight ? 1 - lum : lum }

    /// True when the 1-bit cell is ink.
    static func bitOn(lum: Double, bayer b: Double, inkIsLight: Bool) -> Bool {
        tone(lum: lum, inkIsLight: inkIsLight) < 0.5 + (b - 0.5) * 0.9
    }

    /// Absolute gray 20...245, the same in both themes.
    static func grayValue(lum: Double, bayer b: Double) -> Double {
        Double(min(3, Int(floor(lum * 3 + b)))) / 3 * 225 + 20
    }

    /// `tone` is already polarity-adjusted.
    static func dotRadius(tone: Double, pitch: Double) -> Double { max(0.5, (1 - tone * 0.75) * pitch * 0.62) }

    /// 600 ms top-to-bottom wipe.
    static func wipeY(ms: Double, height: Double) -> Double { (min(1, max(0, ms) / 600) * height).rounded() }

    /// Level 0 pop-in: 15% of cells at first paint, all of them by 900 ms.
    static func popShare(ms: Double) -> Double { 0.15 + 0.85 * min(1, max(0, ms) / 900) }

    /// Bar edge: `rows` x `columns` pixels after the fill edge, on when bayer(i, j) > i / columns.
    static func pixelEdge(columns: Int = 12, rows: Int = 2) -> [[Bool]] {
        (0..<rows).map { j in (0..<columns).map { i in bayer(i, j) > Double(i) / Double(columns) } }
    }

    static func luminance(_ r: Double, _ g: Double, _ b: Double) -> Double { 0.299 * r + 0.587 * g + 0.114 * b }

    /// Bitmap pixels per point for a level: blocks at 1, dots at min(device scale, 2) (D5).
    static func levelScale(_ level: Int, displayScale: CGFloat) -> CGFloat { level <= 2 ? 1 : min(displayScale, 2) }

    /// Paints level 0...5 once into a transparent bitmap (D3: no paper). `popping` (level 0 only)
    /// keeps the cells whose hash is at or under that share.
    static func renderLevel(_ level: Int, sampler: DotSampler, size: CGSize, scale: CGFloat,
                            ink: (r: Double, g: Double, b: Double), inkIsLight: Bool, popping: Double? = nil) -> CGImage? {
        guard (0...5).contains(level), size.width >= 1, size.height >= 1 else { return nil }
        let s = levelScale(level, displayScale: scale)
        let pw = max(1, Int(ceil(size.width * s))), ph = max(1, Int(ceil(size.height * s)))
        guard let cg = CGContext(data: nil, width: pw, height: ph, bitsPerComponent: 8, bytesPerRow: 0,
                                 space: CGColorSpaceCreateDeviceRGB(),
                                 bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return nil }
        // Top-left origin in points.
        cg.translateBy(x: 0, y: CGFloat(ph))
        cg.scaleBy(x: s, y: -s)
        let w = Double(pw) / Double(s), h = Double(ph) / Double(s)
        switch level {
        case 0, 1, 2:
            let cell = [12.0, 8.0, 6.0][level]
            cg.setShouldAntialias(false)
            var row = 0
            while Double(row) * cell < h {
                var col = 0
                while Double(col) * cell < w {
                    defer { col += 1 }
                    if level == 0, let popping, cellThreshold(col, row) > popping { continue }
                    let c = sampler.color(x: CGFloat(Double(col) * cell + cell / 2), y: CGFloat(Double(row) * cell + cell / 2))
                    let b = bayer(col, row)
                    let rect: CGRect
                    if level == 2 {
                        let v = grayValue(lum: c.luma, bayer: b) / 255
                        cg.setFillColor(red: v, green: v, blue: v, alpha: 1)
                        rect = CGRect(x: Double(col) * cell, y: Double(row) * cell, width: cell - 1, height: cell - 1)
                    } else {
                        guard bitOn(lum: c.luma, bayer: b, inkIsLight: inkIsLight) else { continue }
                        cg.setFillColor(red: ink.r, green: ink.g, blue: ink.b, alpha: 1)
                        rect = CGRect(x: Double(col) * cell + 1, y: Double(row) * cell + 1, width: cell - 2, height: cell - 2)
                    }
                    cg.fill(rect)
                }
                row += 1
            }
        default:
            let pitch = [10.0, 6.0, 3.5][level - 3]
            var row = 0
            while Double(row) * pitch < h {
                var col = 0
                while Double(col) * pitch < w {
                    let cx = Double(col) * pitch + pitch / 2, cy = Double(row) * pitch + pitch / 2
                    let c = sampler.color(x: CGFloat(cx), y: CGFloat(cy))
                    let r = dotRadius(tone: tone(lum: c.luma, inkIsLight: inkIsLight), pitch: pitch)
                    cg.setFillColor(red: c.r, green: c.g, blue: c.b, alpha: 1)
                    cg.fillEllipse(in: CGRect(x: cx - r, y: cy - r, width: r * 2, height: r * 2))
                    col += 1
                }
                row += 1
            }
        }
        return cg.makeImage()
    }
}

/// What a level bitmap depends on; a change throws the cache away.
struct H1Setup {
    let sampler: DotSampler
    let size: CGSize
    let scale: CGFloat
    let ink: (r: Double, g: Double, b: Double)
    let inkIsLight: Bool
    var key: String { "\(ObjectIdentifier(sampler).hashValue)-\(Int(size.width))x\(Int(size.height))-\(scale)-\(inkIsLight)-\(ink.r)" }
}

/// The H1 state for one view: which level shows, what shows under the wipe line, and each
/// level painted once (D5). Never more than two bitmaps (the level above and below the line).
@MainActor
final class H1Engine {
    enum Prior: Equatable { case field, level(Int) }

    private(set) var shown: Int?
    private(set) var prior: Prior?
    private(set) var wipeStart: Date?
    private(set) var popStart: Date?
    private var cameFromField = false
    private var caches: [Int: CGImage] = [:]
    private var cacheKey = ""
    private var pictureID: ObjectIdentifier?

    /// The mode left H1 (field or reveal): the next preview wipes in over the field.
    func leftHalftone() {
        shown = nil; prior = nil; wipeStart = nil; popStart = nil
        cameFromField = true
    }

    /// The real numbers now ask for `level`. Goes straight to it (no wipe per skipped level),
    /// never down within a job; a change mid-wipe makes the arriving level the "from" (D6).
    func arrive(level: Int, now: Date, animate: Bool) {
        guard let current = shown else {
            shown = level
            prior = animate && cameFromField ? .field : nil
            wipeStart = prior == nil ? nil : now
            popStart = animate && level == 0 ? now : nil
            return
        }
        let next = DotFieldView.nextLevel(shown: current, target: level)
        guard next != current else { return }
        shown = next
        prior = animate ? .level(current) : nil
        wipeStart = animate ? now : nil
    }

    func prepare(_ setup: H1Setup, picture: UIImage) {
        let id = ObjectIdentifier(picture)
        let key = setup.key
        if key != cacheKey || id != pictureID { caches = [:]; cacheKey = key; pictureID = id }
        // Keep only the bitmaps still on screen: the level shown and the one under the line.
        var keep: Set<Int> = []
        if let shown { keep.insert(shown) }
        if case .level(let l)? = prior { keep.insert(l) }
        caches = caches.filter { keep.contains($0.key) }
    }

    /// The bitmap for `level`, painted on first use. A pop-in frame is not cached.
    func levelImage(_ level: Int, setup: H1Setup, popping: Double?) -> CGImage? {
        if let popping {
            return DotFieldView.renderLevel(level, sampler: setup.sampler, size: setup.size, scale: setup.scale,
                                            ink: setup.ink, inkIsLight: setup.inkIsLight, popping: popping)
        }
        if let hit = caches[level] { return hit }
        let made = DotFieldView.renderLevel(level, sampler: setup.sampler, size: setup.size, scale: setup.scale,
                                            ink: setup.ink, inkIsLight: setup.inkIsLight)
        caches[level] = made
        return made
    }
}

// MARK: - Helpers

/// The picture reduced once to a small aspect-filled bitmap the dots read from.
final class DotSampler {
    struct RGB { let r: Double, g: Double, b: Double; var luma: Double { r * 0.299 + g * 0.587 + b * 0.114 } }

    private let w: Int, h: Int
    private let scaleX: CGFloat, scaleY: CGFloat
    private var data = [UInt8]()

    init?(image: UIImage, size: CGSize, anchorTop: Bool = false) {
        let maxSide: CGFloat = 200
        let k = min(1, maxSide / max(size.width, size.height))
        w = max(1, Int(size.width * k)); h = max(1, Int(size.height * k))
        scaleX = CGFloat(w) / size.width; scaleY = CGFloat(h) / size.height
        data = [UInt8](repeating: 0, count: w * h * 4)
        let space = CGColorSpaceCreateDeviceRGB()
        let drawn: Bool = data.withUnsafeMutableBytes { buf in
            guard let cg = CGContext(data: buf.baseAddress, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w * 4, space: space,
                                     bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue),
                  let src = image.cgImage else { return false }
            cg.interpolationQuality = .medium
            let rect = CGRect(x: 0, y: 0, width: w, height: h).aspectFillRect(of: CGSize(width: src.width, height: src.height), anchorTop: anchorTop)
            cg.draw(src, in: rect)
            return true
        }
        if !drawn { return nil }
    }

    func color(x: CGFloat, y: CGFloat) -> RGB {
        let ix = min(w - 1, max(0, Int(x * scaleX))), iy = min(h - 1, max(0, Int(y * scaleY)))
        let i = (iy * w + ix) * 4
        return RGB(r: Double(data[i]) / 255, g: Double(data[i + 1]) / 255, b: Double(data[i + 2]) / 255)
    }
}

extension CGRect {
    /// This rect grown (centered) so a picture of `source` size covers it.
    /// `anchorTop` pins the top edge (a thumbnail of the top of a page) instead of centering.
    func aspectFillRect(of source: CGSize, anchorTop: Bool = false) -> CGRect {
        guard source.width > 0, source.height > 0, width > 0, height > 0 else { return self }
        let s = max(width / source.width, height / source.height)
        let nw = source.width * s, nh = source.height * s
        return CGRect(x: minX - (nw - width) / 2, y: anchorTop ? minY : minY - (nh - height) / 2, width: nw, height: nh)
    }
}

// MARK: - Loading pane

/// A pane that is waiting on a real load (an app, artifact or site preview, a
/// thumbnail): the band dot field on the card color, with the caller's own
/// words on top. Shown while `loading`; when it turns false the field fades out
/// (no fade under Reduce Motion). The caller keeps the real content underneath.
struct DotLoadingPane: View {
    var loading: Bool
    var label: String? = nil

    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        ZStack {
            if loading {
                ZStack {
                    Color("FillNeutral")
                    DotFieldView(mode: .field(.band, amplitude: 0.45))
                    if let label {
                        Text(label)
                            .font(.system(size: 12.5, weight: .medium))
                            .foregroundColor(Color("TextPrimary"))
                            .padding(.horizontal, 12)
                            .padding(.vertical, 7)
                            .background(Capsule().fill(Color("BgPanel")))
                            .overlay(Capsule().stroke(Color("BorderSubtle"), lineWidth: 1))
                    }
                }
                .transition(.opacity)
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(label ?? "Loading")
            }
        }
        .animation(reduceMotion ? nil : .easeOut(duration: 0.3), value: loading)
        .allowsHitTesting(loading)
    }
}
