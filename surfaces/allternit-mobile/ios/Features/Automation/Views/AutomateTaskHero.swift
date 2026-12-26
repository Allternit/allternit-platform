import SwiftUI

/// The card at the top of Automation Tasks: the A:// mark as a ticking clock
/// (the hand steps once a second, a coral arc turns every 4 s) beside "Say
/// what should happen". Send opens the new-task form with the typed words.
/// Reduce Motion holds the clock still.
struct AutomateTaskHero: View {
    let onCreate: (String) -> Void

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.dynamicTypeSize) private var typeSize
    @FocusState private var focused: Bool
    @State private var text = ""

    /// Clock ring on the pixel grid (24 cells, centre 7,4).
    static let ring: [(Int, Int)] = [(6, 0), (7, 0), (8, 0), (4, 1), (5, 1), (9, 1), (10, 1), (4, 2), (10, 2), (3, 3), (11, 3), (3, 4), (11, 4), (3, 5), (11, 5), (4, 6), (10, 6), (4, 7), (5, 7), (9, 7), (10, 7), (6, 8), (7, 8), (8, 8)]

    private var ready: Bool { !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 14) {
                ClockMark(reduce: reduceMotion).frame(width: 86, height: 52)
                VStack(alignment: .leading, spacing: 3) {
                    Text("Automate a task").font(.system(.callout, weight: .semibold)).foregroundColor(Color("TextPrimary"))
                    Text("Say what should happen.").font(.system(.subheadline)).foregroundColor(Color("TextSecondary"))
                }
                .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 0)
            }
            HStack(alignment: .bottom, spacing: 8) {
                // A placeholder never wraps, so the largest sizes get a shorter one.
                TextField(typeSize.isAccessibilitySize ? "What to do" : "Say what should happen", text: $text, axis: .vertical)
                    .font(.system(.callout))
                    .foregroundColor(Color("TextPrimary"))
                    .lineLimit(1...4)
                    .focused($focused)
                    .padding(.vertical, 13)
                    .accessibilityLabel("Say what should happen")
                Button(action: create) {
                    Image(systemName: "arrow.up")
                        .font(.system(size: 16, weight: .semibold))
                        .foregroundColor(Color("BgPrimary"))
                        .frame(width: 38, height: 38)
                        .background(Circle().fill(Color("TextPrimary").opacity(ready ? 1 : 0.35)))
                        .contentShape(Circle().inset(by: -5))
                }
                .buttonStyle(.plain)
                .disabled(!ready)
                .padding(.bottom, 5)
                .accessibilityLabel("Create")
                .accessibilityHint("Opens the new task form with these words")
            }
            .padding(.leading, 18)
            .padding(.trailing, 5)
            .background(RoundedRectangle(cornerRadius: 24, style: .continuous).fill(Color("FillNeutral")))
        }
        .padding(14)
        .overlay(RoundedRectangle(cornerRadius: 18, style: .continuous).stroke(Color("BorderStrong"), lineWidth: 1))
    }

    private func create() {
        guard ready else { return }
        Haptics.light()
        focused = false
        onCreate(text.trimmingCharacters(in: .whitespacesAndNewlines))
    }
}

// MARK: - Clock

/// B.jsx ClockMark: the mark becomes a ring; the hand steps once a second
/// (12 steps in 12 s) and a coral loop arc turns every 4 s.
private struct ClockMark: View {
    let reduce: Bool
    @State private var handOn = false

    var body: some View {
        ZStack {
            HeroPixelMorph(cells: AutomateTaskHero.ring, coreTo: (7, 4), cols: 15, rows: 9, dy: 2, reduce: reduce)
            GeometryReader { geo in
                let s = geo.size.width / 150
                TimelineView(.animation(minimumInterval: reduce ? nil : 1.0 / 30, paused: reduce)) { ctx in
                    let t = ctx.date.timeIntervalSinceReferenceDate
                    let hand = reduce ? 60.0 : Double(Int(t.truncatingRemainder(dividingBy: 12))) * 30
                    let arc = reduce ? 0.0 : t.truncatingRemainder(dividingBy: 4) / 4 * 360
                    ZStack {
                        Path { p in
                            p.move(to: CGPoint(x: 75 * s, y: 45 * s)); p.addLine(to: CGPoint(x: 75 * s, y: 20 * s))
                        }
                        .stroke(Color("TextPrimary"), style: StrokeStyle(lineWidth: 5 * s, lineCap: .round))
                        .rotationEffect(.degrees(hand), anchor: UnitPoint(x: 0.5, y: 45.0 / 90))
                        Path { p in
                            p.addArc(center: CGPoint(x: 75 * s, y: 45 * s), radius: 54 * s, startAngle: .degrees(-90), endAngle: .degrees(-7.5), clockwise: false)
                            p.move(to: CGPoint(x: 122 * s, y: 30 * s)); p.addLine(to: CGPoint(x: 128 * s, y: 40 * s)); p.addLine(to: CGPoint(x: 134 * s, y: 30 * s))
                        }
                        .stroke(PolishTokens.coral, style: StrokeStyle(lineWidth: 4 * s, lineCap: .round, lineJoin: .round))
                        .rotationEffect(.degrees(arc), anchor: UnitPoint(x: 0.5, y: 45.0 / 90))
                    }
                }
                .opacity(handOn || reduce ? 1 : 0)
            }
            .aspectRatio(150.0 / 90.0, contentMode: .fit)
        }
        .onAppear {
            guard !reduce else { return }
            withAnimation(.easeOut(duration: 0.3).delay(1)) { handOn = true }
        }
        .accessibilityHidden(true)
    }
}
