import SwiftUI

/// The pixel A://TERNIT wordmark with an optional pixel-letter suffix on the
/// same grid (web AProtocolWordmark): the A:// mark in cols 0–14, letters at
/// pitch 6 from col 16, 10-unit cells with 8.5 blocks and 1.5 corner radius,
/// the A core block in coral. Ink follows the text colour.
struct PixelWordmark: View {
    var height: CGFloat = 16
    var suffix: String = ""
    /// Draw only `suffix`: no A:// mark, no TERNIT (Bots and ACI; Eoj 2026-11-24:
    /// no "Allternit" in front of Bots or ACI).
    var wordOnly: Bool = false
    /// Ink for the blocks (the A core stays coral).
    var ink: Color = Color("TextPrimary")

    private static let cell: CGFloat = 10
    private static let block: CGFloat = 8.5
    private static let rows: CGFloat = 5
    private static let ternitStart = 16
    private static let pitch = 6
    private static let spaceCols = 3

    nonisolated static let markCells: [(Int, Int)] = [
        (2, 0), (1, 1), (3, 1), (0, 2), (1, 2), (3, 2), (4, 2), (0, 3), (4, 3), (0, 4), (4, 4),
        (6, 1), (6, 3),
        (8, 3), (8, 4), (9, 2), (10, 0), (10, 1),
        (12, 3), (12, 4), (13, 2), (14, 0), (14, 1),
    ]
    nonisolated static let coreCell = (2, 2)

    /// Every inked cell (letters placed at their origin columns) and the
    /// total column count, as the web's layout().
    private static func layout(_ word: String, start: Int = ternitStart) -> (cells: [(Int, Int)], cols: Int) {
        var cells: [(Int, Int)] = []
        var col = start
        for ch in word.uppercased() {
            if ch == " " { col += spaceCols; continue }
            if let glyph = BlockGlyphs.glyphs[ch] { cells += glyph.map { ($0.0 + col, $0.1) } }
            col += pitch
        }
        return (cells, col - 1)
    }

    var body: some View {
        let bare = wordOnly && !suffix.isEmpty
        let (letters, cols) = bare ? Self.layout(suffix, start: 0)
            : Self.layout("TERNIT \(suffix)".trimmingCharacters(in: .whitespaces))
        let width = height * CGFloat(cols) / Self.rows
        Canvas { context, size in
            let scale = size.height / (Self.rows * Self.cell)
            let off = (Self.cell - Self.block) / 2
            func rect(_ c: (Int, Int)) -> Path {
                Path(roundedRect: CGRect(x: (CGFloat(c.0) * Self.cell + off) * scale,
                                         y: (CGFloat(c.1) * Self.cell + off) * scale,
                                         width: Self.block * scale, height: Self.block * scale),
                     cornerRadius: 1.5 * scale)
            }
            var inked = Path()
            for c in (bare ? [] : Self.markCells) + letters { inked.addPath(rect(c)) }
            context.fill(inked, with: .color(ink))
            if !bare { context.fill(rect(Self.coreCell), with: .color(Color(red: 0xD9 / 255, green: 0x77 / 255, blue: 0x57 / 255))) }
        }
        .frame(width: width, height: height)
        .accessibilityElement()
        .accessibilityLabel(bare ? suffix : "Allternit \(suffix)".trimmingCharacters(in: .whitespaces))
    }
}

/// The condensed A:// protocol mark (web AProtocolMark): the pixel A:// of the
/// wordmark with its coral core, 3:1. Ink follows the foreground style.
struct AProtocolMark: View {
    var height: CGFloat = 14
    var label = "A://"

    var body: some View {
        ZStack {
            AProtocolCells(core: false)
            AProtocolCells(core: true).fill(Color(red: 0xD9 / 255, green: 0x77 / 255, blue: 0x57 / 255))
        }
        .frame(width: height * 3, height: height)
        .accessibilityElement()
        .accessibilityLabel(label)
    }

    /// The mark drawn once, for inlining in Text (BotNameText).
    @MainActor
    static func image(height: CGFloat, ink: UIColor) -> UIImage {
        let key = "\(height)-\(ink.description)" as NSString
        if let cached = imageCache.object(forKey: key) { return cached }
        let size = CGSize(width: height * 3, height: height)
        let image = UIGraphicsImageRenderer(size: size).image { _ in
            ink.setFill()
            AProtocolCells.path(in: CGRect(origin: .zero, size: size), core: false).fill()
            UIColor(red: 0xD9 / 255, green: 0x77 / 255, blue: 0x57 / 255, alpha: 1).setFill()
            AProtocolCells.path(in: CGRect(origin: .zero, size: size), core: true).fill()
        }
        imageCache.setObject(image, forKey: key)
        return image
    }

    @MainActor private static let imageCache = NSCache<NSString, UIImage>()
}

private struct AProtocolCells: Shape {
    let core: Bool

    func path(in rect: CGRect) -> Path { Path(Self.path(in: rect, core: core).cgPath) }

    static func path(in rect: CGRect, core: Bool) -> UIBezierPath {
        let cell: CGFloat = 10, block: CGFloat = 8.5
        let scale = rect.height / 50
        let off = (cell - block) / 2
        let path = UIBezierPath()
        for c in core ? [PixelWordmark.coreCell] : PixelWordmark.markCells {
            path.append(UIBezierPath(roundedRect: CGRect(x: rect.minX + (CGFloat(c.0) * cell + off) * scale,
                                                         y: rect.minY + (CGFloat(c.1) * cell + off) * scale,
                                                         width: block * scale, height: block * scale),
                                     cornerRadius: 1.5 * scale))
        }
        return path
    }
}

extension BotNameText {
    /// `text` as an attributed string with every "A://" drawn as the pixel mark
    /// (an image attachment sized to the font), for UIKit labels such as the
    /// composer placeholder. Text without "A://" comes back as plain attributed
    /// text. Keep the plain string as the accessibility label.
    @MainActor
    static func attributed(_ text: String, attributes: [NSAttributedString.Key: Any], font: UIFont,
                           ink: UIColor, traits: UITraitCollection = .current) -> NSAttributedString {
        let parts = text.components(separatedBy: "A://")
        guard parts.count > 1 else { return NSAttributedString(string: text, attributes: attributes) }
        let out = NSMutableAttributedString(string: parts[0], attributes: attributes)
        let markHeight = (font.pointSize * 0.78).rounded()
        let image = AProtocolMark.image(height: markHeight, ink: ink.resolvedColor(with: traits))
        for part in parts.dropFirst() {
            let attachment = NSTextAttachment()
            attachment.image = image
            attachment.bounds = CGRect(x: 0, y: (font.capHeight - markHeight) / 2,
                                       width: markHeight * 3, height: markHeight)
            out.append(NSAttributedString(attachment: attachment))
            out.append(NSAttributedString(string: part, attributes: attributes))
        }
        return out
    }
}

/// A bot name or sentence with every "A://" drawn as the pixel mark (web
/// BotName / BotNameText). `size` is the font size the text runs at; `ink`
/// names the colour asset the mark is drawn in.
struct BotNameText: View {
    let text: String
    var size: CGFloat = 15
    var ink = "TextPrimary"
    @Environment(\.colorScheme) private var scheme

    init(_ text: String, size: CGFloat = 15, ink: String = "TextPrimary") {
        self.text = text
        self.size = size
        self.ink = ink
    }

    var body: some View {
        let color = (UIColor(named: ink) ?? .label)
            .resolvedColor(with: UITraitCollection(userInterfaceStyle: scheme == .dark ? .dark : .light))
        let parts = text.components(separatedBy: "A://")
        var out = Text(parts[0])
        for part in parts.dropFirst() {
            let mark = Image(uiImage: AProtocolMark.image(height: (size * 0.78).rounded(), ink: color))
            out = out + Text(mark).baselineOffset(-size * 0.04) + Text(part)
        }
        return out.accessibilityLabel(text)
    }
}
