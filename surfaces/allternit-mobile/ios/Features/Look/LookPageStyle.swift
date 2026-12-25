import SwiftUI

/// Behind a pushed page or a tab root inside a NavigationStack. Those are opaque
/// to the shell's wallpaper, so the page draws the same wallpaper itself.
/// `today` is what the page showed before Look.
struct LookPageBackground: View {
    var today: Color
    @Environment(\.activeLook) private var active

    var body: some View {
        Group {
            if let active {
                if active.hidesWallpaper {
                    Color("BgPrimary")
                } else {
                    ZStack {
                        LookWallpaperView(active: active)
                        active.fill(.main)
                    }
                }
            } else {
                today
            }
        }
        .ignoresSafeArea()
        .allowsHitTesting(false)
    }
}

/// The band behind a pinned header, which the page scrolls under.
struct LookPinnedFill: View {
    @Environment(\.activeLook) private var active

    var body: some View {
        if let active {
            ZStack {
                Rectangle().fill(.ultraThinMaterial)
                active.fill(.main)
            }
        } else {
            Color("BgPrimary")
        }
    }
}

/// Muted text that sits on the page: the contrast floor's own muted colour while
/// Look is drawn, else the usual one.
struct LookMuted: ShapeStyle {
    var today = "TextSecondary"

    func resolve(in environment: EnvironmentValues) -> Color {
        environment.activeLook?.mutedText ?? Color(today)
    }
}

private struct LookTabRootKey: EnvironmentKey {
    static let defaultValue = false
}

extension EnvironmentValues {
    /// A tab's first page: its docking title lets the wallpaper through.
    var lookTabRoot: Bool {
        get { self[LookTabRootKey.self] }
        set { self[LookTabRootKey.self] = newValue }
    }
}

private struct LookClearPage: ViewModifier {
    @Environment(\.activeLook) private var active

    func body(content: Content) -> some View {
        content.background((active == nil ? Color("BgPrimary") : Color.clear).ignoresSafeArea())
    }
}

extension View {
    /// The page fill of a screen that sits straight on the shell's wallpaper.
    func lookClearPage() -> some View { modifier(LookClearPage()) }

    /// On a tab's first page inside its NavigationStack, in place of its page fill.
    func lookTabPage(today: Color = Color("BgPrimary")) -> some View {
        environment(\.lookTabRoot, true)
            .background { LookPageBackground(today: today) }
    }
}

/// How the logo settings paint the wordmark (the approved mock's six styles).
struct LookLogoPaint {
    var ink = Color("TextPrimary")
    var core = Color(hex: "#D97757")
    var opacity = 1.0
    var glow = Color.clear

    init(_ logo: Look.Logo?) {
        guard let logo else { return }
        switch logo.style {
        case .original, .ink: break
        case .ghost: opacity = 0.42
        case .golden:
            ink = Color(hex: "#E8B84A")
            glow = ink.opacity(0.35)
        case .terminal:
            ink = Color(hex: "#3DDC84")
            glow = ink.opacity(0.4)
        case .coral: ink = Color(hex: "#D97757")
        }
        if let color = logo.color { ink = Color(hex: color) }
        if logo.style == .ink { core = ink }
        opacity *= logo.opacity / 100
    }
}
