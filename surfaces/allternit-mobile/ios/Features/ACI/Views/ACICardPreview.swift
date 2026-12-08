import AVFoundation
import SwiftUI
import UIKit

// Shell IA 3I1 (DECISIONS M11, hybrid play policy; web AciCardPreview.tsx #1713,
// Android AciCardPreview.kt #3818): the ACI drawer's Big cards show the view's
// hero preview above its name and live line. The card shows the poster while the
// drawer list scrolls. The muted loop starts ~150 ms after scrolling stops, for
// cards at least 25% on screen, only while the app is active. Tap opens the view.
// Reduce Motion = poster only. Light or graphite follows the colour scheme.
// Assets: the web hero loops (allternit-ai #1688 public/aci-previews), bundled as
// Features/ACI/Previews/aci_preview_<view>_<theme>.mp4 + .png (480x300, no audio
// track, so playing never touches the audio session). One AVQueuePlayer +
// AVPlayerLooper per playing card, torn down as soon as the card stops playing.

enum ACICardPreviewAsset {
    /// Asset name per ACI view (ShellIA.aciViewIds). Automation's files are named "automate", as on the web.
    static func name(_ id: String) -> String { id == "automation" ? "automate" : id }

    static func posterPath(_ id: String, graphite: Bool) -> String? {
        Bundle.main.path(forResource: "aci_preview_\(name(id))_\(graphite ? "graphite" : "light")", ofType: "png")
    }

    static func videoURL(_ id: String, graphite: Bool) -> URL? {
        Bundle.main.url(forResource: "aci_preview_\(name(id))_\(graphite ? "graphite" : "light")", withExtension: "mp4")
    }

    /// The previews' aspect ratio (480x300).
    static let aspect: CGFloat = 480.0 / 300.0
}

/// The poster, with the muted loop on top while the card is on screen and the list is still.
struct ACICardPreview: View {
    let id: String

    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.scenePhase) private var scenePhase
    @State private var frame: CGRect = .zero
    @State private var still = false
    @State private var settle: Task<Void, Never>?

    /// How long the list must hold still before the loop starts.
    private static let settleDelay: UInt64 = 150_000_000
    /// Share of the card that must be on screen to play.
    private static let minVisible: CGFloat = 0.25

    private var graphite: Bool { colorScheme == .dark }

    private var onScreen: Bool {
        guard frame.width > 0, frame.height > 0 else { return false }
        let screen = UIApplication.shared.connectedScenes
            .compactMap { $0 as? UIWindowScene }.first?.screen.bounds ?? .zero
        let hit = frame.intersection(screen)
        guard !hit.isNull else { return false }
        return (hit.width * hit.height) / (frame.width * frame.height) >= Self.minVisible
    }

    private var playing: Bool { !reduceMotion && still && onScreen && scenePhase == .active }

    var body: some View {
        Color.clear
            .aspectRatio(ACICardPreviewAsset.aspect, contentMode: .fit)
            .overlay {
                ZStack {
                    if let path = ACICardPreviewAsset.posterPath(id, graphite: graphite),
                       let image = UIImage(contentsOfFile: path) {
                        Image(uiImage: image)
                            .resizable()
                            .aspectRatio(contentMode: .fill)
                    }
                    if playing, let url = ACICardPreviewAsset.videoURL(id, graphite: graphite) {
                        ACILoopPlayerView(url: url)
                            .id(url)
                            .transition(.opacity)
                    }
                }
            }
            .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
            .animation(reduceMotion ? nil : .easeOut(duration: 0.2), value: playing)
            .onGeometryChange(for: CGRect.self) { $0.frame(in: .global) } action: { newFrame in
                frame = newFrame
                // Any frame change (scrolling, the drawer sliding) means moving: poster until it settles.
                still = false
                settle?.cancel()
                settle = Task { @MainActor in
                    try? await Task.sleep(nanoseconds: Self.settleDelay)
                    if !Task.isCancelled { still = true }
                }
            }
            .onDisappear {
                settle?.cancel()
                still = false
            }
            .accessibilityHidden(true)
    }
}

/// A muted, looping AVPlayerLayer. The player is paused and released when the view goes away.
private struct ACILoopPlayerView: UIViewRepresentable {
    let url: URL

    final class Holder {
        var player: AVQueuePlayer?
        var looper: AVPlayerLooper?
    }

    final class PlayerView: UIView {
        override class var layerClass: AnyClass { AVPlayerLayer.self }
        var playerLayer: AVPlayerLayer { layer as! AVPlayerLayer }
    }

    func makeCoordinator() -> Holder { Holder() }

    func makeUIView(context: Context) -> PlayerView {
        let view = PlayerView()
        view.isUserInteractionEnabled = false
        view.playerLayer.videoGravity = .resizeAspectFill
        let player = AVQueuePlayer()
        player.isMuted = true
        player.actionAtItemEnd = .advance
        context.coordinator.looper = AVPlayerLooper(player: player, templateItem: AVPlayerItem(url: url))
        context.coordinator.player = player
        view.playerLayer.player = player
        player.play()
        return view
    }

    func updateUIView(_ uiView: PlayerView, context: Context) {}

    static func dismantleUIView(_ uiView: PlayerView, coordinator: Holder) {
        coordinator.player?.pause()
        coordinator.looper?.disableLooping()
        uiView.playerLayer.player = nil
        coordinator.looper = nil
        coordinator.player = nil
    }
}
