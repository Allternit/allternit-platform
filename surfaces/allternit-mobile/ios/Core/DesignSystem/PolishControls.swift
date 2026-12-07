import SwiftUI

// Polish controls (handoffs/mobile-refresh-2026-11-23, step I4).
// Neutral glass (D8), press springs from PolishTokens, haptics through the
// Haptics enum (D10). No tan: white .72 light, graphite dark.

/// Neutral glass backing: built on `glassSurface`, with the contract's fill,
/// hairline border and soft shadow on top.
private struct PolishGlass: ViewModifier {
    let cornerRadius: CGFloat
    let interactive: Bool
    @Environment(\.colorScheme) private var scheme

    private var shape: RoundedRectangle { RoundedRectangle(cornerRadius: cornerRadius, style: .continuous) }

    func body(content: Content) -> some View {
        content
            .background(shape.fill(scheme == .dark ? Color(white: 0.14).opacity(0.78) : PolishTokens.glassFill))
            .glassSurface(cornerRadius: cornerRadius, interactive: interactive)
            .overlay(shape.strokeBorder(scheme == .dark ? Color.white.opacity(0.10) : PolishTokens.glassBorder, lineWidth: 0.5))
            .shadow(color: Color.black.opacity(scheme == .dark ? 0.35 : 0.08), radius: 10, x: 0, y: 3)
    }
}

extension View {
    /// Neutral glass surface from the polish contract. `interactive`: the
    /// glass answers touches on iOS 26 (see `glassSurface`).
    func polishGlass(cornerRadius: CGFloat = 20, interactive: Bool = false) -> some View {
        modifier(PolishGlass(cornerRadius: cornerRadius, interactive: interactive))
    }
}

/// Press scale with the polish press spring.
private struct PolishPressStyle: ButtonStyle {
    let scale: CGFloat
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .scaleEffect(configuration.isPressed ? scale : 1)
            .animation(reduceMotion ? nil : PolishTokens.press, value: configuration.isPressed)
    }
}

/// Round glass icon button (hamburger, back, plus).
struct GlassCircleButton: View {
    let systemImage: String
    let label: String
    var size: CGFloat = 40
    let action: () -> Void

    var body: some View {
        Button {
            Haptics.light()
            action()
        } label: {
            Image(systemName: systemImage)
                .font(.system(size: size * 0.42, weight: .semibold))
                .foregroundStyle(PolishTokens.ink)
                .frame(width: size, height: size)
                .polishGlass(cornerRadius: size / 2)
                .contentShape(Circle())
        }
        .buttonStyle(PolishPressStyle(scale: PolishTokens.pressButton))
        .accessibilityLabel(label)
        .accessibilityAddTraits(.isButton)
    }
}

/// Glass pill (the right pill: a short label, optional icon).
struct GlassPill: View {
    let title: String
    var systemImage: String?
    var accessibilityLabelText: String?
    let action: () -> Void

    var body: some View {
        Button {
            Haptics.light()
            action()
        } label: {
            HStack(spacing: 6) {
                if let systemImage { Image(systemName: systemImage).font(.system(size: 13, weight: .semibold)) }
                Text(title).font(.system(size: 14, weight: .semibold))
            }
            .foregroundStyle(PolishTokens.ink)
            .padding(.horizontal, 14)
            .frame(height: 36)
            .polishGlass(cornerRadius: 18)
            .contentShape(Capsule())
        }
        .buttonStyle(PolishPressStyle(scale: PolishTokens.pressPill))
        .accessibilityLabel(accessibilityLabelText ?? title)
        .accessibilityAddTraits(.isButton)
    }
}

/// Wrapping left-aligned flow: children fill a line, then wrap to the next.
struct PillFlowLayout: Layout {
    var spacing: CGFloat = 8

    private func rows(_ subviews: Subviews, width: CGFloat) -> (positions: [CGPoint], size: CGSize) {
        var pts: [CGPoint] = []
        var x: CGFloat = 0, y: CGFloat = 0, rowH: CGFloat = 0, maxW: CGFloat = 0
        for v in subviews {
            let sz = v.sizeThatFits(.unspecified)
            if x > 0 && x + sz.width > width { x = 0; y += rowH + spacing; rowH = 0 }
            pts.append(CGPoint(x: x, y: y))
            x += sz.width + spacing
            rowH = max(rowH, sz.height)
            maxW = max(maxW, x - spacing)
        }
        return (pts, CGSize(width: maxW, height: y + rowH))
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let w = proposal.width ?? .infinity
        let r = rows(subviews, width: w)
        return CGSize(width: proposal.width ?? r.size.width, height: r.size.height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let r = rows(subviews, width: bounds.width)
        for (i, v) in subviews.enumerated() {
            v.place(at: CGPoint(x: bounds.minX + r.positions[i].x, y: bounds.minY + r.positions[i].y), proposal: .unspecified)
        }
    }
}

/// Filter pills: the picked pill is an ink chip that slides to the new pick.
/// An item may carry an SF Symbol `icon` shown before the title.
struct FilterPills<ID: Hashable>: View {
    struct Item: Identifiable {
        let id: ID
        let title: String
        let icon: String?
        let accessibilityID: String?
        init(id: ID, title: String, icon: String? = nil, accessibilityID: String? = nil) {
            self.id = id; self.title = title; self.icon = icon; self.accessibilityID = accessibilityID
        }
    }

    let items: [Item]
    @Binding var selection: ID
    @Namespace private var ns
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        PillFlowLayout(spacing: 8) {
            ForEach(items) { item in pill(item) }
        }
        .padding(.horizontal, 14)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func pill(_ item: Item) -> some View {
        let picked = item.id == selection
        return Button {
            guard !picked else { return }
            Haptics.selection()
            withAnimation(reduceMotion ? nil : PolishTokens.base) { selection = item.id }
        } label: {
            HStack(spacing: 6) {
                if let icon = item.icon {
                    Image(systemName: icon).font(.system(size: 12, weight: .semibold))
                }
                Text(item.title)
                    .font(.system(size: 14, weight: .semibold))
                    .fixedSize()
            }
            .foregroundStyle(picked ? Color("BgPrimary") : PolishTokens.ink)
            .padding(.horizontal, 14)
            .frame(height: 34)
            .background {
                if picked {
                    Capsule().fill(PolishTokens.ink)
                        .matchedGeometryEffect(id: "filterPick", in: ns)
                } else {
                    Capsule().fill(PolishTokens.neutralFill)
                }
            }
            .contentShape(Capsule())
        }
        .buttonStyle(PolishPressStyle(scale: PolishTokens.pressPill))
        .id(item.id)
        .accessibilityLabel(item.title)
        .accessibilityAddTraits(picked ? [.isButton, .isSelected] : .isButton)
        .accessibilityIdentifier(item.accessibilityID ?? "")
    }
}

/// Sliding segmented control: a white thumb on a grey track (List / Graph /
/// Calendar, Yours / Discover).
struct SlidingSegmented<ID: Hashable>: View {
    struct Item: Identifiable {
        let id: ID
        let title: String
        init(id: ID, title: String) { self.id = id; self.title = title }
    }

    let items: [Item]
    @Binding var selection: ID
    @Namespace private var ns
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        HStack(spacing: 0) {
            ForEach(items) { item in
                let picked = item.id == selection
                Button {
                    guard !picked else { return }
                    Haptics.selection()
                    withAnimation(reduceMotion ? nil : PolishTokens.lens) { selection = item.id }
                } label: {
                    Text(item.title)
                        .font(.system(size: 14, weight: .semibold))
                        .foregroundStyle(picked ? PolishTokens.ink : Color("TextSecondary"))
                        .frame(maxWidth: .infinity)
                        .frame(height: 32)
                        .background {
                            if picked {
                                RoundedRectangle(cornerRadius: 10, style: .continuous)
                                    .fill(scheme == .dark ? Color(white: 0.28) : Color.white)
                                    .shadow(color: Color.black.opacity(0.10), radius: 3, x: 0, y: 1)
                                    .matchedGeometryEffect(id: "segThumb", in: ns)
                            }
                        }
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(item.title)
                .accessibilityAddTraits(picked ? [.isButton, .isSelected] : .isButton)
            }
        }
        .padding(3)
        .background(RoundedRectangle(cornerRadius: 13, style: .continuous).fill(PolishTokens.neutralFill))
        .accessibilityElement(children: .contain)
    }
}

/// Standard error row: the message and a Try again button. Same on every
/// work view (Delegate, steps graph, threads); loading uses the shared
/// skeleton and empty uses `FriendlyInlineStateView`.
struct ErrorRetryRow: View {
    let message: String
    var retryTitle = "Try again"
    let retry: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(message)
                .font(.system(size: 13))
                .foregroundColor(Color("TextSecondary"))
                .fixedSize(horizontal: false, vertical: true)
            Button(action: retry) {
                Text(retryTitle)
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundColor(Color("TextPrimary"))
                    .frame(minHeight: 44)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .combine)
        .accessibilityLabel(message)
        .accessibilityHint(retryTitle)
        .accessibilityAddTraits(.isStaticText)
    }
}
