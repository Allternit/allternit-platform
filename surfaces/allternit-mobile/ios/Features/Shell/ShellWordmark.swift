import SwiftUI

/// The drawer header's wordmark for the current mode (moved out of the removed
/// ModeDialView when Shelves replaced the dial; the sidebar header still shows it).
struct ShellWordmark: View {
    let mode: ShellMode

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    /// The logo style of the drawn Look; nil look paints it as usual.
    @Environment(\.activeLook) private var activeLook
    /// Letters revealed so far; spells in on every mode switch (about 35 ms per letter, ease-out).
    @State private var shown: Double = 1
    @State private var spellTask: Task<Void, Never>?

    private var letterCount: Int {
        if mode == .code { return "GIZZI CODE".count }
        if mode == .bots, let suffix = mode.wordmarkSuffix { return suffix.count + 4 }
        if let suffix = mode.wordmarkSuffix { return max(suffix.count, 1) }
        return "A://TERNIT".count
    }

    private func spell() {
        spellTask?.cancel()
        let n = letterCount
        if reduceMotion { shown = 1; return }
        shown = 0
        spellTask = Task { @MainActor in
            for i in 1...n {
                try? await Task.sleep(nanoseconds: 35_000_000)
                if Task.isCancelled { return }
                withAnimation(.easeOut(duration: 0.12)) { shown = Double(i) / Double(n) }
            }
        }
    }

    var body: some View {
        let paint = LookLogoPaint(activeLook?.look.logo)
        return Group {
            if mode == .code {
                // The pixel GIZZI CODE lockup the web drawer shows.
                GizziCodeWordmark(height: 15, ink: paint.ink)
            } else if mode == .bots, let suffix = mode.wordmarkSuffix {
                // The Bots rail reads A://BOTS: the pixel A:// mark, then the word (Shell IA 12-04).
                PixelWordmark(height: 16, suffix: suffix, markLead: true, ink: paint.ink, core: paint.core)
            } else if let suffix = mode.wordmarkSuffix {
                // ACI shows its word alone (no Allternit in front; Eoj 2026-11-24).
                PixelWordmark(height: 16, suffix: suffix, wordOnly: true, ink: paint.ink, core: paint.core)
            } else {
                PixelWordmark(height: 16, ink: paint.ink, core: paint.core)
            }
        }
        .lineLimit(1)
        .mask(alignment: .leading) {
            GeometryReader { geo in
                Rectangle().frame(width: geo.size.width * shown)
            }
        }
        .opacity(shown > 0 ? paint.opacity : 0)
        .shadow(color: paint.glow, radius: paint.glow == .clear ? 0 : 6)
        .onAppear { spell() }
        .onChange(of: mode) { _ in spell() }
        .onDisappear { spellTask?.cancel() }
        .accessibilityIdentifier("shellWordmark\(mode.rawValue)")
    }
}
