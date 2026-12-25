import SwiftUI
import UIKit

/// The app's muted text colours. On a page the Look wallpaper is behind, they
/// turn to the muted colour the glass contrast floor is worked out for; on
/// solid pages, sheets and with Look off they are the asset colours as before.
///
/// Dynamic colours read a trait, so they work in SwiftUI and UIKit, in
/// ternaries, on icons and on placeholders, with no property in the view.
struct LookGlassTrait: UITraitDefinition {
    static let defaultValue = false
    static let affectsColorAppearance = true
}

private struct LookGlassKey: UITraitBridgedEnvironmentKey {
    static let defaultValue = false
    static func read(from traitCollection: UITraitCollection) -> Bool { traitCollection[LookGlassTrait.self] }
    static func write(to mutableTraits: inout UIMutableTraits, value: Bool) { mutableTraits[LookGlassTrait.self] = value }
}

extension EnvironmentValues {
    /// This view sits on the Look wallpaper.
    var lookGlassText: Bool {
        get { self[LookGlassKey.self] }
        set { self[LookGlassKey.self] = newValue }
    }
}

extension UIColor {
    /// `today` off the glass. Sheets and popovers are elevated, and stay solid.
    static func lookMuted(today: @escaping @Sendable (UITraitCollection) -> UIColor) -> UIColor {
        UIColor { traits in
            guard traits[LookGlassTrait.self], traits.userInterfaceLevel != .elevated else {
                return today(traits).resolvedColor(with: traits)
            }
            let primary = UIColor(named: "TextPrimary", in: .main, compatibleWith: traits) ?? .label
            return primary.resolvedColor(with: traits).withAlphaComponent(CGFloat(LookFrost.mutedText))
        }
    }

    static let lookSecondary = lookMuted { UIColor(named: "TextSecondary", in: .main, compatibleWith: $0) ?? .secondaryLabel }
    static let lookTertiary = lookMuted { UIColor(named: "TextTertiary", in: .main, compatibleWith: $0) ?? .tertiaryLabel }

    /// For a colour picked by asset name; only the two muted names change.
    static func lookNamed(_ name: String) -> UIColor {
        switch name {
        case "TextSecondary": return lookSecondary
        case "TextTertiary": return lookTertiary
        default: return UIColor(named: name) ?? .label
        }
    }
}

extension Color {
    static let lookSecondary = Color(uiColor: .lookSecondary)
    static let lookTertiary = Color(uiColor: .lookTertiary)
    /// In place of SwiftUI's `.secondary` on a page that can sit on glass.
    static let lookSystemSecondary = Color(uiColor: .lookMuted { _ in .secondaryLabel })

    /// A text field prompt on a page that can sit on glass.
    static let lookPlaceholder = Color(uiColor: .lookMuted { _ in .placeholderText })

    /// For a colour picked by asset name.
    static func lookNamed(_ name: String) -> Color {
        switch name {
        case "TextSecondary": return lookSecondary
        case "TextTertiary": return lookTertiary
        default: return Color(name)
        }
    }
}

private struct LookOnGlass: ViewModifier {
    let on: Bool
    @Environment(\.activeLook) private var active

    func body(content: Content) -> some View {
        content.environment(\.lookGlassText, on && active.map { !$0.hidesWallpaper } == true)
    }
}

extension View {
    /// Marks a page that shows the wallpaper. Put it inside the page's sheet
    /// and cover modifiers, so what they present stays solid.
    func lookOnGlass(_ on: Bool = true) -> some View { modifier(LookOnGlass(on: on)) }
}
