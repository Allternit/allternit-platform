import SwiftUI

/// The drawer header's wordmark for the current mode (moved out of the removed
/// ModeDialView when Shelves replaced the dial; the sidebar header still shows it).
struct ShellWordmark: View {
    let mode: ShellMode

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    /// Letters revealed so far; spells in on every mode switch (about 35 ms per letter, ease-out).
    @State private var shown: Double = 1
    @State private var spellTask: Task<Void, Never>?

    private var letterCount: Int {
        if mode == .code { return "GIZZI CODE".count }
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
        Group {
            if mode == .code {
                // The pixel GIZZI CODE lockup the web drawer shows.
                GizziCodeWordmark(height: 15)
            } else if let suffix = mode.wordmarkSuffix {
                // Bots and ACI show their word alone (no Allternit in front; Eoj 2026-11-24).
                PixelWordmark(height: 16, suffix: suffix, wordOnly: true)
            } else {
                PixelWordmark(height: 16)
            }
        }
        .lineLimit(1)
        .mask(alignment: .leading) {
            GeometryReader { geo in
                Rectangle().frame(width: geo.size.width * shown)
            }
        }
        .opacity(shown > 0 ? 1 : 0)
        .onAppear { spell() }
        .onChange(of: mode) { _ in spell() }
        .onDisappear { spellTask?.cancel() }
        .accessibilityIdentifier("shellWordmark\(mode.rawValue)")
    }
}
