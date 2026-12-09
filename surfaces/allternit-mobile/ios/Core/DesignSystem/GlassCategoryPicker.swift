import SwiftUI

/// One control in the scroll flow; its category tiles are presented by the
/// page-level `glassCategoryOverlay`, so Lists never clip the floating panel.
struct GlassCategory: Identifiable {
    let id: String
    let label: String
    let symbol: String
    var count: Int? = nil
}

private struct GlassCategoryPresentation {
    let bounds: Anchor<CGRect>
    let title: String
    let categories: [GlassCategory]
    let selection: String
    let namespace: Namespace.ID
    let choose: (String) -> Void
    let dismiss: () -> Void
}

private struct GlassCategoryKey: PreferenceKey {
    static var defaultValue: GlassCategoryPresentation? { nil }
    static func reduce(value: inout GlassCategoryPresentation?, nextValue: () -> GlassCategoryPresentation?) {
        if let next = nextValue() { value = next }
    }
}

struct GlassCategoryPicker: View {
    let title: String
    let categories: [GlassCategory]
    @Binding var selection: String
    var defaultID = "all"
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Namespace private var namespace
    @State private var expanded = false
    @AccessibilityFocusState private var focused: Bool

    private var selected: GlassCategory? { categories.first { $0.id == selection } }
    private var animation: Animation { reduceMotion ? .easeOut(duration: 0.1) : .spring(response: 0.35, dampingFraction: 0.85) }

    var body: some View {
        HStack(spacing: 0) {
            Button {
                Haptics.light()
                withAnimation(animation) { expanded.toggle() }
            } label: {
                HStack(spacing: 8) {
                    Image(systemName: selected?.symbol ?? "square.grid.2x2")
                        .font(.system(size: 15, weight: .medium))
                    Text(selected?.label ?? "All").font(.subheadline.weight(.medium)).lineLimit(1)
                    Image(systemName: "chevron.down").font(.system(size: 10, weight: .semibold))
                        .foregroundStyle(Color("TextSecondary"))
                }
                .padding(.horizontal, 14)
                .frame(minHeight: 44)
                .contentShape(Capsule())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("\(title): \(selected?.label ?? "All")")
            .accessibilityHint("Opens category tiles")
            .accessibilityValue(expanded ? "Expanded" : "Collapsed")
            .accessibilityFocused($focused)
            if selection != defaultID {
                Rectangle().fill(Color("BorderSubtle")).frame(width: 1, height: 18)
                Button {
                    Haptics.selection()
                    selection = defaultID
                } label: {
                    Image(systemName: "xmark").font(.system(size: 11, weight: .semibold))
                        .frame(width: 44, height: 44).contentShape(Circle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Clear \(title.lowercased()) filter")
            }
        }
        .foregroundStyle(Color("TextPrimary"))
        .background {
            if !expanded {
                GlassCategorySurface(radius: 24, namespace: namespace, interactive: true)
            }
        }
        .anchorPreference(key: GlassCategoryKey.self, value: .bounds) { bounds in
            guard expanded else { return nil }
            return GlassCategoryPresentation(bounds: bounds, title: title, categories: categories,
                selection: selection, namespace: namespace, choose: { id in
                    Haptics.selection()
                    selection = id
                    close()
                }, dismiss: close)
        }
        .onDisappear { expanded = false }
    }

    private func close() {
        withAnimation(animation) { expanded = false }
        focused = true
    }
}

private struct GlassCategoryOverlay: ViewModifier {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.dynamicTypeSize) private var typeSize

    func body(content: Content) -> some View {
        content.overlayPreferenceValue(GlassCategoryKey.self) { presentation in
            GeometryReader { geometry in
                if let p = presentation {
                    let anchor = geometry[p.bounds]
                    let width = min(geometry.size.width - 24, 440)
                    let top = min(anchor.maxY + 10, max(12, geometry.size.height - 380))
                    ZStack(alignment: .topLeading) {
                        Color.black.opacity(0.14)
                            .contentShape(Rectangle())
                            .onTapGesture(perform: p.dismiss)
                            .accessibilityLabel("Dismiss categories")
                            .accessibilityAddTraits(.isButton)
                            .accessibilityAction { p.dismiss() }
                        panel(p, width: width, maxHeight: max(120, geometry.size.height - top - 12))
                            .frame(width: width)
                            .offset(x: min(max(12, anchor.minX), geometry.size.width - width - 12), y: top)
                            .transition(reduceMotion ? .opacity : .opacity.combined(with: .scale(scale: 0.97, anchor: .topLeading)))
                    }
                    .accessibilityAction(.escape) { p.dismiss() }
                    .zIndex(100)
                }
            }
        }
    }

    private func panel(_ p: GlassCategoryPresentation, width: CGFloat, maxHeight: CGFloat) -> some View {
        let columns = max(1, Int((width - 28 + 8) / (typeSize.isAccessibilitySize ? 138 : 84)))
        let rows = (p.categories.count + columns - 1) / columns
        return VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text(p.title).font(.headline)
                Spacer()
                Button(action: p.dismiss) {
                    Image(systemName: "xmark").font(.system(size: 12, weight: .semibold))
                        .frame(width: 44, height: 44).contentShape(Circle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Close categories")
            }
            ScrollView {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: typeSize.isAccessibilitySize ? 130 : 76), spacing: 8)], spacing: 8) {
                    ForEach(p.categories) { category in
                        tile(category, in: p)
                    }
                }
                .padding(2)
            }
            .scrollBounceBehavior(.basedOnSize)
            .frame(height: min(max(80, maxHeight - 88), CGFloat(rows) * (typeSize.isAccessibilitySize ? 150 : 108)))
        }
        .padding(14)
        .foregroundStyle(Color("TextPrimary"))
        .background {
            GlassCategorySurface(radius: 28, namespace: p.namespace)
        }
        .shadow(color: .black.opacity(0.12), radius: 20, y: 10)
        .accessibilityElement(children: .contain)
        .accessibilityAddTraits(.isModal)
    }

    private func tile(_ category: GlassCategory, in p: GlassCategoryPresentation) -> some View {
        let selected = category.id == p.selection
        return Button { p.choose(category.id) } label: {
            VStack(spacing: 7) {
                ZStack(alignment: .topTrailing) {
                    Image(systemName: category.symbol).font(.system(size: 21, weight: .medium))
                        .frame(maxWidth: .infinity, minHeight: 26)
                    if selected {
                        Image(systemName: "checkmark.circle.fill").font(.system(size: 12))
                    }
                }
                // Two lines at most, shrink before breaking a word ("All connec-tions").
                Text(category.label).font(.caption.weight(.medium))
                    .multilineTextAlignment(.center).lineLimit(2).minimumScaleFactor(0.8)
                    .allowsTightening(true).fixedSize(horizontal: false, vertical: true)
                if let count = category.count {
                    Text(count.formatted()).font(.caption2.monospacedDigit())
                }
            }
            .padding(.horizontal, 5).padding(.vertical, 12)
            .frame(maxWidth: .infinity, minHeight: 82)
            .foregroundStyle(selected ? Color("BgPanel") : Color("TextPrimary"))
            .background(selected ? Color("TextPrimary") : Color("FillNeutral").opacity(0.6), in: RoundedRectangle(cornerRadius: 18))
            .contentShape(RoundedRectangle(cornerRadius: 18))
        }
        .buttonStyle(GlassCategoryPressStyle())
        .accessibilityLabel(category.label)
        .accessibilityValue(category.count.map { "\($0) items" } ?? "")
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}

extension View {
    func glassCategoryOverlay() -> some View { modifier(GlassCategoryOverlay()) }
}

private struct GlassCategorySurface: View {
    let radius: CGFloat
    let namespace: Namespace.ID
    var interactive = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        if reduceMotion {
            Color.clear.glassSurface(cornerRadius: radius, interactive: interactive)
        } else {
            Color.clear.glassSurface(cornerRadius: radius, interactive: interactive)
                .matchedGeometryEffect(id: "category-surface", in: namespace)
        }
    }
}

private struct GlassCategoryPressStyle: ButtonStyle {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    func makeBody(configuration: Configuration) -> some View {
        configuration.label.scaleEffect(configuration.isPressed && !reduceMotion ? 0.96 : 1)
            .animation(reduceMotion ? nil : PolishTokens.press, value: configuration.isPressed)
    }
}
