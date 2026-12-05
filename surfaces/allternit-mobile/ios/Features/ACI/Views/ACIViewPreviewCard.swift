import SwiftUI

// Shell IA 2026-12-04 (I5; DECISIONS "ACI home cards = live view previews"):
// each ACI home Grid / Deck card shows a live miniature of the real screen it
// opens. The real SwiftUI screen is laid out at a fixed virtual size, scaled
// down with .scaleEffect inside a clipped frame, with hit testing off and
// hidden from VoiceOver. A solid front layer sits over the lower part: the
// view's big icon, its name in the dot-word type and one live line in mono
// caps. The Browser card is drawn as a browser window (never a second live
// browser). Teach, Files and Phones are text cards (no native screen safe to
// mount twice: Teach takes the pending recording, Files lives inside a
// computer, Phones is a sheet).

// MARK: - Preview flag

private struct IsViewPreviewKey: EnvironmentKey {
    static let defaultValue = false
}

extension EnvironmentValues {
    /// True inside an ACI home live preview. A screen checks it where it would
    /// present something, take a one-shot handoff or write state on appear.
    var isViewPreview: Bool {
        get { self[IsViewPreviewKey.self] }
        set { self[IsViewPreviewKey.self] = newValue }
    }
}

// MARK: - Which views preview

enum ACIViewPreview {
    /// Views with a native screen that can run a second, read-only copy (S0).
    static let liveIds: Set<String> = [
        "computers", "projects", "artifacts", "automation", "catalog", "freeweights", "extensions", "meetings",
    ]

    /// Cards with a picture: the live screens and the drawn browser window.
    static func hasArt(_ id: String) -> Bool { id == "browser" || liveIds.contains(id) }

    /// The real screen, as the shell shows it, with nothing wired to act.
    @MainActor @ViewBuilder
    static func screen(_ id: String) -> some View {
        switch id {
        case "computers": ACIComputersPane()
        case "projects": ProjectsListView(onNewChatInProject: { _ in }, onOpenChat: { _ in })
        case "artifacts": ArtifactsLibraryView(isSidebarOpen: .constant(false))
        case "automation": AutomationTasksPhoneView(isSidebarOpen: .constant(false))
        case "catalog": CustomizeScreen(isSidebarOpen: .constant(false))
        case "freeweights": ModelsTabView(isSidebarOpen: .constant(false))
        case "extensions": ACIExtensionsView()
        case "meetings": MeetingsView()
        default: EmptyView()
        }
    }
}

// MARK: - Slots

/// At most `max` live previews mounted at once (one phone screen of Grid cards), first come first served;
/// a card that leaves the screen gives its slot to the next one waiting.
@MainActor
final class ACIPreviewSlots: ObservableObject {
    static let shared = ACIPreviewSlots()
    static let max = 6

    @Published private(set) var granted: [String] = []
    private var waiting: [String] = []

    func request(_ key: String) {
        guard !granted.contains(key), !waiting.contains(key) else { return }
        if granted.count < Self.max { granted.append(key) } else { waiting.append(key) }
    }

    func release(_ key: String) {
        waiting.removeAll { $0 == key }
        guard let i = granted.firstIndex(of: key) else { return }
        granted.remove(at: i)
        if !waiting.isEmpty { granted.append(waiting.removeFirst()) }
    }
}

// MARK: - Card art

/// What fills an ACI home card on Grid and Deck: the live screen (or the drawn
/// browser window) and the front layer.
struct ACIViewCardArt: View {
    let id: String
    /// The front layer's one line.
    let keyLine: String
    let size: CGSize
    /// Big / Deck cards: bigger icon and lettering.
    var large = false

    var body: some View {
        ZStack(alignment: .bottom) {
            if id == "browser" {
                ACIBrowserCardPreview()
                    .padding(8)
                    .frame(width: size.width, height: size.height, alignment: .top)
            } else {
                ACILivePreview(id: id, size: size)
            }
            ACIFrontLayer(id: id, line: keyLine, width: size.width, large: large)
        }
        .frame(width: size.width, height: size.height)
        .clipped()
    }
}

/// The real screen at a virtual phone size, scaled to the card. Mounted only
/// while the card is on screen and holds a slot; fades in and pans slowly
/// (neither under Reduce Motion).
private struct ACILivePreview: View {
    let id: String
    let size: CGSize

    @ObservedObject private var slots = ACIPreviewSlots.shared
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var key = UUID().uuidString
    @State private var shown = false
    @State private var panned = false

    /// A phone-width window; a wide card gets a wider one so the scale stays <= 0.6.
    private var virtualWidth: CGFloat { max(390, size.width / 0.6) }
    private var scale: CGFloat { size.width / virtualWidth }
    /// At least a phone's height, more when the card is taller than that scaled.
    private var virtualHeight: CGFloat { max(844, size.height / max(scale, 0.01)) }
    /// Room above the screen's own top bar, so its round buttons never touch
    /// the card edge; while it pans they fade out in this band.
    private static let topInset: CGFloat = 14
    /// The pan: a little, never past the screen's own bottom.
    private var travel: CGFloat {
        min(36, max(0, virtualHeight * scale + Self.topInset - size.height))
    }
    private var mounted: Bool { slots.granted.contains(key) }

    var body: some View {
        ZStack(alignment: .topLeading) {
            Color("FillNeutral")
            if mounted {
                ACIViewPreview.screen(id)
                    .environment(\.isViewPreview, true)
                    .frame(width: virtualWidth, height: virtualHeight, alignment: .top)
                    .background(Color("BgPrimary"))
                    .scaleEffect(scale * (shown ? 1 : 1.02), anchor: .topLeading)
                    .frame(width: size.width, height: size.height, alignment: .topLeading)
                    .offset(y: Self.topInset - (panned ? travel : 0))
                    // While it pans, the screen fades out in the inset band instead of being sliced by the edge.
                    .mask {
                        VStack(spacing: 0) {
                            LinearGradient(colors: [.clear, .black], startPoint: .top, endPoint: .bottom)
                                .frame(height: Self.topInset)
                            Color.black
                        }
                    }
                    .opacity(shown ? 1 : 0)
                    .allowsHitTesting(false)
                    .accessibilityHidden(true)
                    .onAppear(perform: start)
                    .onDisappear { shown = false; panned = false }
            }
        }
        .frame(width: size.width, height: size.height)
        .clipped()
        .accessibilityHidden(true)
        .onAppear { slots.request(key) }
        .onDisappear { slots.release(key) }
    }

    private func start() {
        if reduceMotion {
            shown = true
            return
        }
        withAnimation(.easeOut(duration: 0.3)) { shown = true }
        guard travel >= 4 else { return }
        withAnimation(.easeInOut(duration: 12).repeatForever(autoreverses: true).delay(0.3)) { panned = true }
    }
}

/// The solid panel over the lower part of a card: big icon, the view's name in
/// the dot-word type (wrapped at spaces, sized to fit), the live line in mono caps.
struct ACIFrontLayer: View {
    let id: String
    let line: String
    let width: CGFloat
    var large = false

    private var inset: CGFloat { large ? 12 : 8 }
    private var pad: CGFloat { large ? 12 : 9 }
    private var icon: CGFloat { large ? 40 : 30 }
    private var gap: CGFloat { large ? 12 : 8 }

    /// Lettering height: as big as allowed while the longest word fits.
    private var letterHeight: CGFloat {
        let available = width - inset * 2 - pad * 2 - icon - gap
        let name = ACIViewMeta.label(id).uppercased()
        let longest = name.split(separator: " ").map { BlockText.columns(of: String($0)) }.max() ?? 1
        let fit = available * CGFloat(BlockGlyphs.rows) / CGFloat(max(longest, 1))
        return min(large ? 13 : 10, max(5, fit.rounded(.down)))
    }

    var body: some View {
        let available = width - inset * 2 - pad * 2 - icon - gap
        HStack(spacing: gap) {
            Image(systemName: ACIViewMeta.symbol(id))
                .font(.system(size: large ? 20 : 15, weight: .regular))
                .foregroundColor(Color("TextPrimary"))
                .frame(width: icon, height: icon)
                .background(RoundedRectangle(cornerRadius: large ? 12 : 9, style: .continuous).fill(Color("FillNeutral")))
            VStack(alignment: .leading, spacing: large ? 6 : 4) {
                BlockText(ACIViewMeta.label(id).uppercased(), height: letterHeight, maxWidth: max(available, 1))
                Text(line)
                    .font(.system(size: large ? 10.5 : 9, design: .monospaced))
                    .textCase(.uppercase)
                    .tracking(0.6)
                    .foregroundColor(Color("TextTertiary"))
                    .lineLimit(1)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(pad)
        .background(RoundedRectangle(cornerRadius: large ? 16 : 13, style: .continuous).fill(Color("BgPanel")))
        .overlay(RoundedRectangle(cornerRadius: large ? 16 : 13, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
        .shadow(color: .black.opacity(0.08), radius: 9, y: 4)
        .padding(inset)
        .accessibilityHidden(true)
    }
}

// MARK: - Browser card

/// The Browser card drawn as a browser window (web AciBrowserCardPreview):
/// tab strip, back / forward / reload and the URL bar, then the start page
/// with the user's own shortcut tiles. Reads the shortcuts store only; never
/// mounts a browser.
struct ACIBrowserCardPreview: View {
    @ObservedObject private var shortcuts = ACIShortcutsStore.shared

    var body: some View {
        VStack(spacing: 0) {
            // Tab strip: the start page tab and +.
            HStack(spacing: 6) {
                HStack(spacing: 5) {
                    Image(systemName: "globe")
                        .font(.system(size: 8))
                        .foregroundColor(Color("TextSecondary"))
                    Text("New tab")
                        .font(.system(size: 8.5))
                        .foregroundColor(Color("TextPrimary"))
                        .lineLimit(1)
                    Spacer(minLength: 0)
                }
                .padding(.horizontal, 7)
                .frame(maxWidth: 110, minHeight: 18)
                .background(RoundedRectangle(cornerRadius: 6, style: .continuous).fill(Color("BgPanel")))
                Image(systemName: "plus")
                    .font(.system(size: 8, weight: .medium))
                    .foregroundColor(Color("TextTertiary"))
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 6)
            .padding(.top, 6)
            .padding(.bottom, 4)
            .background(Color("FillNeutral"))

            // Toolbar: nav buttons and the URL bar.
            HStack(spacing: 7) {
                ForEach(["chevron.left", "chevron.right", "arrow.clockwise"], id: \.self) { name in
                    Image(systemName: name)
                        .font(.system(size: 8, weight: .medium))
                        .foregroundColor(Color("TextTertiary"))
                }
                HStack(spacing: 4) {
                    Image(systemName: "magnifyingglass")
                        .font(.system(size: 7.5))
                    Text("Search or enter URL")
                        .font(.system(size: 8.5))
                        .lineLimit(1)
                    Spacer(minLength: 0)
                }
                .foregroundColor(Color("TextTertiary"))
                .padding(.horizontal, 7)
                .frame(height: 18)
                .background(Capsule().fill(Color("FillNeutral")))
            }
            .padding(.horizontal, 8)
            .padding(.vertical, 5)
            .background(Color("BgPanel"))
            Rectangle().fill(Color("BorderSubtle")).frame(height: 1)

            // The start page: the Allternit mark and the shortcut tiles.
            VStack(spacing: 8) {
                PixelWordmark(height: 9)
                    .padding(.top, 12)
                HStack(spacing: 6) {
                    ForEach(shortcuts.items.prefix(4)) { item in
                        VStack(spacing: 3) {
                            Text(String(item.label.prefix(1)).uppercased())
                                .font(.system(size: 9, weight: .semibold))
                                .foregroundColor(Color("TextSecondary"))
                                .frame(width: 20, height: 20)
                                .background(Circle().fill(Color("BorderSubtle")))
                            Text(item.label)
                                .font(.system(size: 7))
                                .foregroundColor(Color("TextSecondary"))
                                .lineLimit(1)
                        }
                        .frame(maxWidth: 46)
                        .padding(.vertical, 5)
                        .background(RoundedRectangle(cornerRadius: 7, style: .continuous).fill(Color("FillNeutral")))
                    }
                }
                Spacer(minLength: 0)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(Color("BgPrimary"))
        }
        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
}
