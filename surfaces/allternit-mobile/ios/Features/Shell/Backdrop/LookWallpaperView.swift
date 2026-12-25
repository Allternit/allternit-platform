import SwiftUI
import UIKit

/// The wallpaper behind the whole shell: a photo with blur, dim and moving
/// light, or one of the drawn looks. One frame under Reduce Motion or Low Power
/// Mode; nothing moves while the app is not in front.
struct LookWallpaperView: View {
    let active: ActiveLook

    @State private var lowPower = ProcessInfo.processInfo.isLowPowerModeEnabled
    @ReducedMotion private var reduceMotion
    @Environment(\.scenePhase) private var scenePhase

    private var look: Look { active.look }
    private var still: Bool { reduceMotion || lowPower || look.art.motion == .still }
    private var paused: Bool { scenePhase != .active }

    var body: some View {
        ZStack {
            if let photo = active.photo {
                LookPhotoLayer(photo: photo, blur: look.tune.blur) { drawn }
                if look.tune.light > 0 {
                    LookMovingLight(strength: look.tune.light / 100, still: reduceMotion || lowPower, paused: paused)
                }
            } else {
                drawn
            }
            Color.black.opacity(look.tune.dim / 100)
        }
        .compositingGroup()
        .clipped()
        .allowsHitTesting(false)
        .accessibilityHidden(true)
        .onReceive(NotificationCenter.default.publisher(for: .NSProcessInfoPowerStateDidChange).receive(on: DispatchQueue.main)) { _ in
            lowPower = ProcessInfo.processInfo.isLowPowerModeEnabled
        }
    }

    /// Movement 60 is a look's usual speed; 0 stands still.
    private var drawn: some View {
        let page = look.wallpaper.baseColor.map { Color(hex: $0) } ?? Color("BgPrimary")
        return StageBackdropView(
            variant: look.wallpaper.variant,
            colors: active.colors.isEmpty ? StageBackdrops.sampleColors : active.colors,
            still: still || look.tune.light == 0,
            veil: false,
            veilColor: page,
            darkOverride: active.dark,
            art: look.art,
            speed: look.tune.light / 60,
            paused: paused,
            asciiFPS: 15
        )
        .blur(radius: look.tune.blur * 0.4, opaque: true)
    }
}

/// The photo, filling the screen. `placeholder` shows until it is ready, and
/// when it cannot be had.
private struct LookPhotoLayer<Placeholder: View>: View {
    let photo: LookPhoto
    let blur: Double
    @ViewBuilder let placeholder: () -> Placeholder

    @State private var shown: (id: String, image: UIImage)?
    @Environment(\.displayScale) private var displayScale

    private struct Request: Equatable { let id: String; let blur: Double; let size: CGSize }

    var body: some View {
        GeometryReader { geo in
            Group {
                if let shown {
                    Image(uiImage: shown.image).resizable().scaledToFill()
                        .frame(width: geo.size.width, height: geo.size.height)
                        .clipped()
                } else {
                    placeholder()
                }
            }
            .task(id: Request(id: photo.id, blur: blur, size: geo.size)) { await load(geo.size) }
        }
    }

    private func load(_ size: CGSize) async {
        guard size.width > 0, size.height > 0, let data = await LookSync.shared.photoData(photo.id), !Task.isCancelled else {
            // Another photo that cannot be had must not leave the old one up.
            if !Task.isCancelled, shown?.id != photo.id { shown = nil }
            return
        }
        let image = await LookPhotoRenderer.shared.render(data, size: size, scale: Double(displayScale), blur: blur)
        guard !Task.isCancelled else { return }
        if let image { shown = (id: photo.id, image: image) } else { shown = nil }
    }
}

/// A soft light drifting across the photo, 16 seconds each way.
private struct LookMovingLight: View {
    let strength: Double
    let still: Bool
    let paused: Bool
    @State private var start = Date()

    var body: some View {
        GeometryReader { geo in
            TimelineView(.animation(minimumInterval: 1.0 / 15, paused: still || paused)) { timeline in
                let t = still ? 8 : timeline.date.timeIntervalSince(start)
                // 0…1…0 over 32 seconds, slow at both ends.
                let k = 0.5 - 0.5 * cos(t / 32 * .pi * 2)
                EllipticalGradient(colors: [.white.opacity(0.55), .clear], center: .center, startRadiusFraction: 0, endRadiusFraction: 0.35)
                    .frame(width: geo.size.width * 0.76, height: geo.size.height * 1.04)
                    .position(x: geo.size.width * (0.12 + 0.76 * k), y: geo.size.height * (0.32 + 0.38 * k))
            }
        }
        .opacity(strength)
        .blendMode(.softLight)
    }
}

// MARK: - Shell layers

/// The shell's root layer: the wallpaper while Look is drawn, else `today`.
struct LookRootLayer: View {
    let today: Color
    @ObservedObject private var shell = LookShell.shared

    var body: some View {
        if let active = shell.active, !active.hidesWallpaper {
            LookWallpaperView(active: active)
        } else {
            today
        }
    }
}

/// The fill behind the page or the drawer: glass over the wallpaper while Look
/// is drawn, else `today`.
struct LookPartFill: View {
    let part: LookGlassPart
    let today: Color
    /// This part covers other content instead of the wallpaper, so it cannot be glass.
    var solid = false
    @ObservedObject private var shell = LookShell.shared

    var body: some View {
        if let active = shell.active, !solid {
            ZStack {
                if part != .main, active.alpha(part) < 0.995 { Rectangle().fill(.ultraThinMaterial) }
                active.fill(part)
            }
        } else {
            today
        }
    }
}

/// On the shell's page: names the tab's screen, tells the views inside that a
/// wallpaper is behind them, and keeps the account copy fresh.
private struct LookHost: ViewModifier {
    let tab: LookScreen
    @ObservedObject private var shell = LookShell.shared
    @Environment(\.scenePhase) private var scenePhase

    func body(content: Content) -> some View {
        content
            .environment(\.activeLook, shell.active)
            .environment(\.backdropUnderneath, shell.active != nil)
            .onAppear {
                shell.show(tab: tab)
                shell.refresh()
                LookSync.shared.start()
            }
            .onChange(of: tab) { _, next in shell.show(tab: next) }
            .onChange(of: scenePhase) { _, phase in
                if phase == .active { LookSync.shared.appActive() }
                if phase == .background { LookSync.shared.appBackground() }
            }
    }
}

private struct LookEnvironment: ViewModifier {
    @ObservedObject private var shell = LookShell.shared
    func body(content: Content) -> some View { content.lookOnGlass().environment(\.activeLook, shell.active) }
}

extension View {
    func lookHost(tab: LookScreen) -> some View { modifier(LookHost(tab: tab)) }
    /// On the rail: its glass and wordmark follow the open screen's look.
    func lookEnvironment() -> some View { modifier(LookEnvironment()) }
}
