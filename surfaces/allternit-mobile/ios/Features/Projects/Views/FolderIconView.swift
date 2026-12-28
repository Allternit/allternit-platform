import SwiftUI

/// The small folder icon with its overlay, drawn the same as the web's `AppearanceIcon`
/// (allternit-ai src/components/appearance/AppearanceIcon.tsx, 256 x 256). The web and Desktop show it
/// for folders; Download PNG and Copy image export it.
struct FolderIconView: View {
    let appearance: Appearance
    var size: CGFloat = 112

    var body: some View {
        Canvas { ctx, area in
            var c = ctx
            c.scaleBy(x: area.width / 256, y: area.width / 256)
            draw(&c)
        }
        .frame(width: size, height: size)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Folder icon")
        .accessibilityAddTraits(.isImage)
    }

    private func draw(_ c: inout GraphicsContext) {
        let a = appearance
        let color = Color(hex: a.color)
        var back = Path()
        back.move(to: CGPoint(x: 18, y: 60))
        back.addQuadCurve(to: CGPoint(x: 38, y: 40), control: CGPoint(x: 18, y: 40))
        back.addLine(to: CGPoint(x: 91, y: 40))
        back.addQuadCurve(to: CGPoint(x: 108, y: 51), control: CGPoint(x: 100, y: 40))
        back.addLine(to: CGPoint(x: 118, y: 62))
        back.addLine(to: CGPoint(x: 218, y: 62))
        back.addQuadCurve(to: CGPoint(x: 238, y: 82), control: CGPoint(x: 238, y: 62))
        back.addLine(to: CGPoint(x: 238, y: 214))
        back.addQuadCurve(to: CGPoint(x: 218, y: 234), control: CGPoint(x: 238, y: 234))
        back.addLine(to: CGPoint(x: 38, y: 234))
        back.addQuadCurve(to: CGPoint(x: 18, y: 214), control: CGPoint(x: 18, y: 234))
        back.closeSubpath()
        c.fill(back, with: .color(color))
        c.fill(back, with: .color(.black.opacity(0.12)))
        if a.documents {
            c.fill(Path(roundedRect: CGRect(x: 30, y: 76, width: 196, height: 135), cornerRadius: 10), with: .color(Color(hex: a.paperColor)))
        }
        let front: CGFloat = a.documents ? 91 : 80
        c.fill(Path(roundedRect: CGRect(x: 18, y: front, width: 220, height: 234 - front), cornerRadius: 19), with: .color(color))
        var edge = Path()
        edge.move(to: CGPoint(x: 38, y: front + 1))
        edge.addLine(to: CGPoint(x: 218, y: front + 1))
        edge.addQuadCurve(to: CGPoint(x: 237, y: front + 19), control: CGPoint(x: 237, y: front + 1))
        c.stroke(edge, with: .color(.white.opacity(0.25)), lineWidth: 2)

        c.translateBy(x: 128 + a.x, y: 158 + a.y)
        c.rotate(by: .degrees(a.rotation))
        c.scaleBy(x: a.scale, y: a.scale)
        let ink = Color(hex: a.overlayColor)
        switch a.overlay {
        case "symbol":
            FolderSymbols.draw(a.symbol, in: CGRect(x: -45, y: -45, width: 90, height: 90), ink: ink, &c)
        case "text":
            c.draw(Text(a.text).font(.system(size: a.text.count > 4 ? 28 : 54, weight: .bold)).foregroundColor(ink), at: .zero)
        case "image":
            guard let image = FolderImageCache.image(for: a.image), image.size.width > 0, image.size.height > 0 else { return }
            let fit = 96 / max(image.size.width, image.size.height)
            let w = image.size.width * fit, h = image.size.height * fit
            c.draw(Image(uiImage: image), in: CGRect(x: -w / 2, y: -h / 2, width: w, height: h))
        default:
            break
        }
    }

    /// 512 x 512, clear behind the folder.
    @MainActor
    static func png(_ appearance: Appearance) -> Data? {
        let renderer = ImageRenderer(content: FolderIconView(appearance: appearance, size: 256))
        renderer.scale = 2
        return renderer.uiImage?.pngData()
    }
}

/// A brand mark in the text colour, for the picker.
struct FolderBrandShape: Shape {
    let name: String

    func path(in rect: CGRect) -> Path {
        FolderBrands.path(name, in: rect) ?? Path()
    }
}
