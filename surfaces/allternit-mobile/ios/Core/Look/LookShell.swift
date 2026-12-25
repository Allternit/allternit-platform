import Combine
import SwiftUI
import UIKit

/// The screen a page says it is, so the shell can draw its wallpaper.
struct LookScreen: Equatable, Sendable {
    var surface: LookSurface
    /// nil for screens that only follow All screens.
    var scope: LookScope?
    /// `botProfile.stage` for a bot screen (`BotLookStore.stage(for:)`).
    var botStage: BotStage?
    /// The screen's own colours as hex, for the drawn looks.
    var colors: [String] = []
    /// Always solid: terminals, editors, browser pages, meetings. No wallpaper behind it.
    var solid = false

    static let home = LookScreen(surface: .home, scope: .view("home"))
    static let solidScreen = LookScreen(surface: .other, solid: true)
    static func view(_ name: String) -> LookScreen { LookScreen(surface: .other, scope: .view(name)) }
}

/// What the shell draws now. nil in the environment means Look is not drawn
/// here, and every view looks exactly as it did before Look.
struct ActiveLook: Equatable, Sendable {
    let look: Look
    let photo: LookPhoto?
    let colors: [String]
    /// The app is drawn dark while this shows (Text: Auto follows the wallpaper).
    let dark: Bool
    let frost: LookFrost
    /// Reduce Transparency or Increase Contrast is on: solid, no blur.
    let forcedSolid: Bool

    func alpha(_ part: LookGlassPart) -> Double {
        let asked = frost.alpha[part] ?? 1
        // An ASCII look's own veil is the least the page may be behind a conversation.
        guard part == .main, photo == nil, StageBackdrops.isAscii(look.wallpaper.variant) else { return asked }
        return max(asked, look.art.veil / 100)
    }
    /// The glass colour of a part, over the wallpaper.
    func fill(_ part: LookGlassPart) -> Color { Color("BgPrimary").opacity(alpha(part)) }
    /// The muted text the contrast floor is worked out for.
    var mutedText: Color { Color("TextPrimary").opacity(LookFrost.mutedText) }
    /// Nothing of the wallpaper would show.
    var hidesWallpaper: Bool { alpha(.main) > 0.995 && alpha(.rail) > 0.995 }
}

/// Works out the look of the open screen: the screens' own reports, the stored
/// document, the saved theme and the accessibility settings.
@MainActor
final class LookShell: ObservableObject {
    static let shared = LookShell()

    /// nil: draw today's app.
    @Published private(set) var active: ActiveLook?
    /// The open screen, for the panel's "This screen".
    @Published private(set) var screen = LookScreen.home

    private var reports: [(token: UUID, screen: LookScreen)] = []
    private var tab = LookScreen.home
    private var watch = Set<AnyCancellable>()
    private var forcedTheme: UIUserInterfaceStyle?
    private let store = LookStore.shared

    private init() {
        let center = NotificationCenter.default
        let changes: [AnyPublisher<Void, Never>] = [
            store.objectWillChange.eraseToAnyPublisher(),
            AppearanceStore.shared.objectWillChange.eraseToAnyPublisher(),
            center.publisher(for: UIAccessibility.reduceTransparencyStatusDidChangeNotification).map { _ in }.eraseToAnyPublisher(),
            center.publisher(for: UIAccessibility.darkerSystemColorsStatusDidChangeNotification).map { _ in }.eraseToAnyPublisher(),
            // AppearanceStore puts the saved theme back on the windows here.
            center.publisher(for: UIScene.didActivateNotification).map { _ in }.eraseToAnyPublisher(),
        ]
        // After the change landed: objectWillChange fires before it.
        Publishers.MergeMany(changes)
            .receive(on: DispatchQueue.main)
            .sink { [weak self] _ in self?.refresh() }
            .store(in: &watch)
        active = resolve()
    }

    // MARK: Screens

    /// The shell's tab, used while no page reports a screen of its own.
    func show(tab next: LookScreen) {
        guard tab != next else { return }
        tab = next
        refresh()
    }

    fileprivate func report(_ token: UUID, _ screen: LookScreen?) {
        let at = reports.firstIndex { $0.token == token }
        switch (at, screen) {
        case (let i?, let screen?): reports[i].screen = screen
        case (nil, let screen?): reports.append((token, screen))
        case (let i?, nil): reports.remove(at: i)
        case (nil, nil): return
        }
        refresh()
    }

    func refresh() {
        // The page that appeared last is the one in front.
        let next = reports.last?.screen ?? tab
        if screen != next { screen = next }
        let look = resolve()
        if active != look { active = look }
        applyTheme()
    }

    // MARK: Look

    private func resolve() -> ActiveLook? {
        let screen = reports.last?.screen ?? tab
        // A solid tab (ACI, Code drawn as a terminal) stays solid whatever a page inside reports.
        guard !screen.solid, !tab.solid else { return nil }
        let resolved = store.resolved(screen.scope, surface: screen.surface, botStage: screen.botStage)
        guard resolved.show else { return nil }
        let tone = LookTone.of(resolved, themeDark: savedThemeIsDark)
        let dark = LookTone.usesDarkTheme(resolved.look.text, tone: tone)
        let solid = UIAccessibility.isReduceTransparencyEnabled || UIAccessibility.isDarkerSystemColorsEnabled
        return ActiveLook(look: resolved.look, photo: resolved.photo, colors: screen.colors, dark: dark,
                          frost: solid ? .solid : LookFrost.make(resolved.look, tone: tone, dark: dark), forcedSolid: solid)
    }

    /// The saved theme, not the one Text: Auto put on the windows. The scene's
    /// own traits still say what the system uses.
    private var savedThemeIsDark: Bool {
        switch AppearanceStore.shared.theme {
        case .light: return false
        case .dark: return true
        case .system:
            let scene = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first
            return (scene?.traitCollection ?? UITraitCollection.current).userInterfaceStyle == .dark
        }
    }

    /// The whole app follows the wallpaper's text choice, menus and sheets
    /// included, and goes back to the saved theme when Look is not drawn.
    private func applyTheme() {
        guard let active else {
            if forcedTheme != nil {
                forcedTheme = nil
                AppearanceStore.shared.apply()
            }
            return
        }
        let style: UIUserInterfaceStyle = active.dark ? .dark : .light
        forcedTheme = style
        for case let scene as UIWindowScene in UIApplication.shared.connectedScenes {
            for window in scene.windows where window.overrideUserInterfaceStyle != style { window.overrideUserInterfaceStyle = style }
        }
    }
}

// MARK: - For pages

private struct ReportLookScreen: ViewModifier {
    let screen: LookScreen?
    @State private var token = UUID()

    func body(content: Content) -> some View {
        content
            .onAppear { LookShell.shared.report(token, screen) }
            .onChange(of: screen) { _, next in LookShell.shared.report(token, next) }
            .onDisappear { LookShell.shared.report(token, nil) }
    }
}

private struct ActiveLookKey: EnvironmentKey {
    static let defaultValue: ActiveLook? = nil
}

extension EnvironmentValues {
    /// The look drawn behind this view; nil: draw the view as before Look.
    var activeLook: ActiveLook? {
        get { self[ActiveLookKey.self] }
        set { self[ActiveLookKey.self] = newValue }
    }
}

private struct LookGlassBackground<S: Shape, Otherwise: ShapeStyle>: ViewModifier {
    let part: LookGlassPart
    let shape: S
    let otherwise: Otherwise
    @Environment(\.activeLook) private var active

    func body(content: Content) -> some View {
        content.background {
            if let active {
                ZStack {
                    // Live blur only where the plan allows it; cards and menus get the tint alone.
                    if (part == .composer || part == .rail || part == .side) && active.alpha(part) < 0.995 {
                        shape.fill(.ultraThinMaterial)
                    }
                    shape.fill(active.fill(part))
                }
            } else {
                shape.fill(otherwise)
            }
        }
    }
}

extension View {
    /// Says which screen this is while it shows (nil: none). The shell then
    /// draws that screen's look, and the panel edits it as "This screen".
    func lookScreen(_ screen: LookScreen?) -> some View { modifier(ReportLookScreen(screen: screen)) }

    /// A fill that turns to glass while Look is drawn, and is `otherwise` when it is not.
    func lookGlass<S: Shape, F: ShapeStyle>(_ part: LookGlassPart, in shape: S, otherwise: F) -> some View {
        modifier(LookGlassBackground(part: part, shape: shape, otherwise: otherwise))
    }

    /// For sheets, Settings and other pages that stay solid: their fills no
    /// longer step aside for a wallpaper.
    func lookSolid() -> some View {
        environment(\.backdropUnderneath, false).environment(\.activeLook, nil).environment(\.lookGlassText, false)
    }
}
