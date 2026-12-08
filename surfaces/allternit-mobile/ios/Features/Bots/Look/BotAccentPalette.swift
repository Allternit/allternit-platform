import SwiftUI
import UIKit

/// The bot accent palette (allternit-ai src/lib/bots/accent-palette.ts, Shell
/// IA M3): 24 swatches, Graphite first, plus any custom colour. New bots start
/// Graphite; tan stays at the end because existing bots keep it. A custom
/// colour has to read on white and on graphite (3:1); when it does not, the
/// nearest shade that does is offered.
enum BotAccentPalette {
    /// The default for new bots. Mid-tone, reads on white and on graphite.
    static let graphite = "#6B6B68"
    /// The old default. Kept so existing bots keep their colour; new bots never get it.
    static let legacyTan = "#B08D6E"

    static let swatches: [(hex: String, name: String)] = [
        (graphite, "Graphite"), ("#475569", "Slate"), ("#64748b", "Steel"), ("#6366f1", "Indigo"),
        ("#8b5cf6", "Violet"), ("#a855f7", "Purple"), ("#d946ef", "Fuchsia"), ("#ec4899", "Pink"),
        ("#f43f5e", "Rose"), ("#ef4444", "Red"), ("#f97316", "Orange"), ("#f59e0b", "Amber"),
        ("#eab308", "Yellow"), ("#84cc16", "Lime"), ("#22c55e", "Green"), ("#10b981", "Emerald"),
        ("#14b8a6", "Teal"), ("#06b6d4", "Cyan"), ("#0ea5e9", "Sky"), ("#3b82f6", "Blue"),
        ("#1d4ed8", "Royal"), ("#9a3412", "Rust"), ("#7c2d12", "Umber"), (legacyTan, "Tan"),
    ]

    /// Accents that mean "no colour of its own" (the workspace defaults and Graphite).
    static let neutralAccents: Set<String> = ["#b08d6e", "#d4b08c", graphite.lowercased()]

    private static let stageWhite = "#FFFFFF"
    private static let stageGraphite = "#1F1F1E"
    static let minContrast = 3.0

    /// "abc" / "#ABC" / "aabbcc" to "#aabbcc"; nil when it is not a colour yet.
    static func normalize(_ input: String) -> String? {
        var v = input.trimmingCharacters(in: .whitespaces)
        if v.hasPrefix("#") { v.removeFirst() }
        if v.count == 3 { v = v.map { "\($0)\($0)" }.joined() }
        guard v.count == 6, v.allSatisfy({ $0.isHexDigit }) else { return nil }
        return "#" + v.lowercased()
    }

    private static func channels(_ hex: String) -> [Double] {
        let v = UInt64(hex.dropFirst(), radix: 16) ?? 0
        return [Double((v >> 16) & 0xFF), Double((v >> 8) & 0xFF), Double(v & 0xFF)]
    }

    private static func luminance(_ hex: String) -> Double {
        let c = channels(hex).map { c -> Double in
            let v = c / 255
            return v <= 0.03928 ? v / 12.92 : pow((v + 0.055) / 1.055, 2.4)
        }
        return 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
    }

    static func contrast(_ a: String, _ b: String) -> Double {
        let (x, y) = (luminance(a), luminance(b))
        return (max(x, y) + 0.05) / (min(x, y) + 0.05)
    }

    /// True when light text reads better on this background: whichever of white or black text
    /// has the higher contrast, so body text always gets 4.5:1 or more (the two tie at about 4.6).
    static func prefersLightText(on hex: String) -> Bool {
        contrast(hex, "#ffffff") >= contrast(hex, "#000000")
    }

    private static func mix(_ hex: String, toward target: Double, _ amount: Double) -> String {
        "#" + channels(hex).map { String(format: "%02x", Int(($0 * (1 - amount) + target * amount).rounded())) }.joined()
    }

    struct Check {
        let ok: Bool
        let onWhite: Double
        let onGraphite: Double
        /// "white" when too light, "graphite" when too dark, nil when fine.
        let failsOn: String?
        /// The nearest shade that passes both stages (the colour itself when it already does).
        let fix: String?
    }

    private static func passes(_ hex: String) -> Bool {
        contrast(hex, stageWhite) >= minContrast && contrast(hex, stageGraphite) >= minContrast
    }

    static func check(_ hex: String) -> Check {
        let onWhite = contrast(hex, stageWhite)
        let onGraphite = contrast(hex, stageGraphite)
        let ok = onWhite >= minContrast && onGraphite >= minContrast
        let failsOn: String? = ok ? nil : (onWhite < minContrast ? "white" : "graphite")
        var fix: String? = ok ? hex : nil
        if !ok {
            let target: Double = failsOn == "white" ? 0 : 255
            var c = hex
            for _ in 0..<24 {
                c = mix(c, toward: target, 0.06)
                if passes(c) { fix = c; break }
            }
        }
        return Check(ok: ok, onWhite: onWhite, onGraphite: onGraphite, failsOn: failsOn, fix: fix)
    }

    /// A SwiftUI colour as "#rrggbb".
    static func hex(_ color: Color) -> String {
        var r: CGFloat = 0, g: CGFloat = 0, b: CGFloat = 0, a: CGFloat = 0
        UIColor(color).getRed(&r, green: &g, blue: &b, alpha: &a)
        return String(format: "#%02x%02x%02x", Int((r * 255).rounded()), Int((g * 255).rounded()), Int((b * 255).rounded()))
    }
}

/// 24 swatches and a custom colour, with the 3:1 guard and "Use nearest shade".
struct BotAccentPicker: View {
    let accent: String
    let onPick: (String) -> Void

    @State private var custom = Color.gray
    @State private var customHex: String?
    @State private var warning: BotAccentPalette.Check?

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            ProjectChipWrap(spacing: 4) {
                ForEach(BotAccentPalette.swatches, id: \.hex) { swatch in
                    let on = accent.lowercased() == swatch.hex.lowercased()
                    Button { warning = nil; onPick(swatch.hex) } label: {
                        Circle()
                            .fill(Color(hex: swatch.hex))
                            .frame(width: 28, height: 28)
                            .overlay(Circle().stroke(Color("TextPrimary"), lineWidth: on ? 2 : 0).padding(-3))
                            .frame(width: 44, height: 44)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel(swatch.name)
                    .accessibilityAddTraits(on ? .isSelected : [])
                }
            }
            HStack(spacing: 10) {
                ColorPicker("Custom colour", selection: $custom, supportsOpacity: false)
                    .font(.system(size: 14))
                    .foregroundColor(Color("TextPrimary"))
                    .frame(minHeight: 44)
                    .onChange(of: custom) { _, value in choose(BotAccentPalette.hex(value)) }
            }
            if let warning, let hex = customHex {
                VStack(alignment: .leading, spacing: 6) {
                    Text(warning.failsOn == "white"
                         ? "That colour is too light to read on white (\(String(format: "%.1f", warning.onWhite)) to 1; it needs 3 to 1)."
                         : "That colour is too dark to read on graphite (\(String(format: "%.1f", warning.onGraphite)) to 1; it needs 3 to 1).")
                        .font(.system(size: 12.5))
                        .foregroundColor(Color("TextSecondary"))
                        .fixedSize(horizontal: false, vertical: true)
                    if let fix = warning.fix {
                        Button { self.warning = nil; custom = Color(hex: fix); onPick(fix) } label: {
                            HStack(spacing: 8) {
                                Circle().fill(Color(hex: fix)).frame(width: 16, height: 16)
                                Text("Use nearest shade").font(.system(size: 13, weight: .medium))
                            }
                            .foregroundColor(Color("TextPrimary"))
                            .padding(.horizontal, 12)
                            .frame(minHeight: 44)
                            .background(Capsule().fill(Color("FillNeutral")))
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel("Use nearest shade \(fix) instead of \(hex)")
                    }
                }
            }
        }
        .onAppear { if BotAccentPalette.normalize(accent) != nil { custom = Color(hex: accent) } }
    }

    private func choose(_ hex: String) {
        if hex.lowercased() == accent.lowercased() { return }
        let result = BotAccentPalette.check(hex)
        customHex = hex
        if result.ok { warning = nil; onPick(hex) } else { warning = result }
    }
}
