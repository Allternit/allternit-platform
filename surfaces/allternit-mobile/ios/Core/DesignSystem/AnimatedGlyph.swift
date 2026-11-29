import SwiftUI

/// The motion vocabulary of the Settings icon tiles (web `AnimatedIcon` MOTION
/// map) reduced to what SF Symbol effects can do: ring/wiggle, spin/rotate,
/// breathe, halo/pulse; every other motion (pop, bob, rise, ...) is a bounce.
enum GlyphMotion {
    case bounce, wiggle, rotate, breathe, pulse

    /// The motion for an SF Symbol name. Unlisted symbols bob (default D:
    /// the quietest motion, so no row sits still beside moving ones).
    static func forSymbol(_ name: String) -> GlyphMotion {
        switch name {
        case "bell": return .wiggle
        case "gearshape", "gearshape.2": return .rotate
        case "brain": return .breathe
        case "mic", "waveform.path.ecg", "cpu", "heart.text.square": return .pulse
        case "iphone.radiowaves.left.and.right": return .wiggle
        default: return .bounce
        }
    }
}

/// An SF Symbol that plays one effect each time `trigger` changes. Reduce
/// motion (system or the in-app preference) means no effect at all.
struct AnimatedGlyph: View {
    let systemImage: String
    var motion: GlyphMotion? = nil
    var trigger: Int

    @ReducedMotion private var reduced

    var body: some View {
        let image = Image(systemName: systemImage)
        let kind = motion ?? GlyphMotion.forSymbol(systemImage)
        if reduced {
            image
        } else {
            effect(image, kind)
        }
    }

    @ViewBuilder
    private func effect(_ image: Image, _ kind: GlyphMotion) -> some View {
        switch kind {
        case .pulse:
            image.symbolEffect(.pulse, options: .nonRepeating, value: trigger)
        case .wiggle:
            if #available(iOS 18.0, *) {
                image.symbolEffect(.wiggle, options: .nonRepeating, value: trigger)
            } else {
                image.symbolEffect(.bounce, options: .nonRepeating, value: trigger)
            }
        case .rotate:
            if #available(iOS 18.0, *) {
                image.symbolEffect(.rotate, options: .nonRepeating, value: trigger)
            } else {
                image.symbolEffect(.bounce, options: .nonRepeating, value: trigger)
            }
        case .breathe:
            if #available(iOS 18.0, *) {
                image.symbolEffect(.breathe, options: .nonRepeating, value: trigger)
            } else {
                image.symbolEffect(.pulse, options: .nonRepeating, value: trigger)
            }
        case .bounce:
            image.symbolEffect(.bounce, options: .nonRepeating, value: trigger)
        }
    }
}

/// True while the row holding a tile is pressed; set by the Settings row
/// button styles so the tile can play on press.
private struct SettingsRowPressedKey: EnvironmentKey {
    static let defaultValue = false
}

private struct SettingsPageSymbolKey: EnvironmentKey {
    static let defaultValue: String? = nil
}

extension EnvironmentValues {
    /// The SF Symbol of the pushed settings page, shown as a tile by its title.
    var settingsPageSymbol: String? {
        get { self[SettingsPageSymbolKey.self] }
        set { self[SettingsPageSymbolKey.self] = newValue }
    }

    var settingsRowPressed: Bool {
        get { self[SettingsRowPressedKey.self] }
        set { self[SettingsRowPressedKey.self] = newValue }
    }
}

/// White tile (graphite-safe: the primary background, a hairline border) with
/// an animated SF Symbol in neutral ink. Plays on appear and on row press.
struct SettingsIconTile: View {
    let systemImage: String
    var size: CGFloat = 30

    @Environment(\.settingsRowPressed) private var pressed
    @State private var tick = 0

    var body: some View {
        RoundedRectangle(cornerRadius: size * 0.27, style: .continuous)
            .fill(Color("BgPrimary"))
            .overlay(
                RoundedRectangle(cornerRadius: size * 0.27, style: .continuous)
                    .strokeBorder(Color("BorderSubtle"), lineWidth: 1)
            )
            .frame(width: size, height: size)
            .overlay(
                AnimatedGlyph(systemImage: systemImage, trigger: tick)
                    .font(.system(size: size * 0.54, weight: .regular))
                    .foregroundColor(Color("TextPrimary"))
            )
            .task {
                // Let the row settle before the one-shot plays.
                try? await Task.sleep(nanoseconds: 250_000_000)
                tick += 1
            }
            .onChange(of: pressed) { _, isPressed in
                if isPressed { tick += 1 }
            }
            .accessibilityHidden(true)
    }
}


// MARK: - Mode glyphs (Home · Bots · Code · ACI)

enum ModeGlyphKind: String, CaseIterable, Sendable { case home, bots, code, aci }

/// Bot body cells on the 5x4 A:// block grid; matches BOT_CELLS in allternit-ai ModeGlyph.tsx.
let botGlyphCells: [(Int, Int)] = [(1, 0), (2, 0), (3, 0), (0, 1), (4, 1), (0, 2), (4, 2), (0, 3), (1, 3), (2, 3), (3, 3), (4, 3)]

/// The four mode glyphs drawn from glyphs-mode.json (line paths + one coral
/// accent). Raise `play` to play the motion once; Reduce Motion (system or
/// in-app) draws it still. Colour: the surrounding foreground style.
struct ModeGlyphView: View {
    let kind: ModeGlyphKind
    var size: CGFloat = 24
    var weight: Font.Weight = .regular
    var play: Int = 0

    @ReducedMotion private var reduced

    private static let coral = Color(red: 0xD9 / 255, green: 0x77 / 255, blue: 0x57 / 255)
    private static let total = 0.6 // longest motion (turn), seconds

    var body: some View {
        if reduced || play == 0 {
            glyph(0, still: true).frame(width: size, height: size)
        } else {
            glyph(0, still: true)
                .frame(width: size, height: size)
                .keyframeAnimator(initialValue: 0.0, trigger: play) { _, t in
                    glyph(t, still: false).frame(width: size, height: size)
                } keyframes: { _ in
                    LinearKeyframe(1.0, duration: Self.total)
                }
        }
    }

    private nonisolated var lineWidth: CGFloat {
        switch weight { case .bold, .heavy, .black, .semibold: return 2.4; case .light, .thin, .ultraLight: return 1.4; default: return 1.8 }
    }

    /// Piecewise-linear value of a motion at global progress `t` (0..1 of 600 ms).
    private nonisolated func motion(_ ms: Double, _ keys: [(Double, Double)], _ t: Double, still: Bool) -> Double {
        let end = keys.last!.1
        if still { return end }
        let u = min(max(t * Self.total * 1000 / ms, 0), 1)
        for i in 1..<keys.count where u <= keys[i].0 {
            let a = keys[i - 1], b = keys[i]
            let f = (u - a.0) / max(b.0 - a.0, 0.0001)
            return a.1 + (b.1 - a.1) * f
        }
        return end
    }

    private nonisolated func glyph(_ t: Double, still: Bool) -> some View {
        let k = kind, w = lineWidth, size = size
        return Canvas { ctx, sz in
            let coral = GraphicsContext.Shading.color(Self.coral)
            let ink = GraphicsContext.Shading.foreground
            let style = StrokeStyle(lineWidth: w, lineCap: .round, lineJoin: .round)
            func cells(_ g: inout GraphicsContext, _ pts: [(Int, Int)], _ shade: GraphicsContext.Shading) {
                for (x, y) in pts {
                    g.fill(Path(roundedRect: CGRect(x: Double(x) * 10 + 0.75, y: Double(y) * 10 + 0.75, width: 8.5, height: 8.5), cornerRadius: 1.5), with: shade)
                }
            }
            switch k {
            case .home, .code, .aci:
                ctx.scaleBy(x: sz.width / 24, y: sz.height / 24)
            case .bots:
                ctx.scaleBy(x: sz.width / 50, y: sz.height / 50)
            }
            switch k {
            case .home:
                let roofY = motion(380, [(0, -3), (0.6, 1), (1, 0)], t, still: still)
                var roof = Path(); roof.move(to: CGPoint(x: 3.5, y: 11)); roof.addLine(to: CGPoint(x: 12, y: 4)); roof.addLine(to: CGPoint(x: 20.5, y: 11))
                var rc = ctx; rc.translateBy(x: 0, y: roofY)
                rc.stroke(roof, with: ink, style: style)
                var body = Path(); body.move(to: CGPoint(x: 5.5, y: 9.8)); body.addLine(to: CGPoint(x: 5.5, y: 20)); body.addLine(to: CGPoint(x: 18.5, y: 20)); body.addLine(to: CGPoint(x: 18.5, y: 9.8))
                ctx.stroke(body, with: ink, style: style)
                let door = motion(420, [(0, 0), (0.4, 0), (1, 1)], t, still: still)
                var dc = ctx; dc.opacity = door
                dc.fill(Path(roundedRect: CGRect(x: 10, y: 14, width: 4, height: 6), cornerRadius: 1), with: coral)
            case .code:
                ctx.stroke(Path(roundedRect: CGRect(x: 3, y: 4.5, width: 18, height: 15), cornerRadius: 3), with: ink, style: style)
                var prompt = Path(); prompt.move(to: CGPoint(x: 7, y: 10)); prompt.addLine(to: CGPoint(x: 10, y: 12.5)); prompt.addLine(to: CGPoint(x: 7, y: 15))
                let drawn = motion(300, [(0, 0), (1, 1)], t, still: still)
                ctx.stroke(prompt.trimmedPath(from: 0, to: max(drawn, 0.001)), with: ink, style: style)
                // cursor: 3 blinks of 300 ms (steps), on for the first half of each
                let ms = t * Self.total * 1000
                let on = still || ms >= 900 || ms.truncatingRemainder(dividingBy: 300) < 150
                var cc = ctx; cc.opacity = on ? 1 : 0
                cc.fill(Path(roundedRect: CGRect(x: 12, y: 14, width: 5, height: 1.8), cornerRadius: 0.9), with: coral)
            case .aci:
                ctx.stroke(Path(ellipseIn: CGRect(x: 3.5, y: 3.5, width: 17, height: 17)), with: ink, style: style)
                var eq = Path(); eq.move(to: CGPoint(x: 3.5, y: 12)); eq.addLine(to: CGPoint(x: 20.5, y: 12))
                ctx.stroke(eq, with: ink, style: style)
                let sx = motion(600, [(0, 1), (0.5, -1), (1, 1)], t, still: still)
                var mc = ctx
                mc.translateBy(x: 12, y: 12); mc.scaleBy(x: sx, y: 1); mc.translateBy(x: -12, y: -12)
                mc.stroke(Path(ellipseIn: CGRect(x: 8.4, y: 3.5, width: 7.2, height: 17)), with: ink, style: style)
                ctx.fill(Path(ellipseIn: CGRect(x: 16.2, y: 5.7, width: 2.6, height: 2.6)), with: coral)
            case .bots:
                var g = ctx; g.translateBy(x: 0, y: 6)
                cells(&g, botGlyphCells, ink)
                let sy = motion(360, [(0, 1), (0.45, 0.1), (0.55, 0.1), (1, 1)], t, still: still)
                var eyes = g; eyes.translateBy(x: 25, y: 21); eyes.scaleBy(x: 1, y: sy); eyes.translateBy(x: -25, y: -21)
                cells(&eyes, [(1, 1)], coral)
                cells(&eyes, [(3, 1)], ink)
                let rot = motion(520, [(0, 0), (0.3, -14), (0.65, 10), (1, 0)], t, still: still)
                var ant = ctx; ant.translateBy(x: 25, y: 7); ant.rotate(by: .degrees(rot)); ant.translateBy(x: -25, y: -7)
                ant.fill(Path(roundedRect: CGRect(x: 20.75, y: -0.25, width: 8.5, height: 6), cornerRadius: 1.5), with: ink)
            }
        }
        .frame(width: size, height: size)
    }
}
