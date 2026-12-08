import SwiftUI

// Shell IA D2-8a: the glass dock beside the mode orb on ACI home (PLAN-D2
// decision 12). Pinned views, same device-local key and default pins as web
// (allternit:aci:dock, ACI_DOCK_DEFAULT_PINS). Tapping a pin opens the view
// full screen as the icon grid does. Scrolls sideways when pins outgrow the line.

struct ACIHomeDock: View {
    var onOpen: (String) -> Void

    @ObservedObject private var store = ACIHomeStore.shared

    var body: some View {
        let pins = store.dockPins
        if pins.isEmpty {
            EmptyView()
        } else {
            // Prefer the pins' intrinsic width. Scroll only when they cannot fit beside the orb.
            ViewThatFits(in: .horizontal) {
                dockItems.fixedSize(horizontal: true, vertical: false)
                ScrollView(.horizontal, showsIndicators: false) {
                    dockItems
                }
            }
            .frame(height: ModeHubSpec.orbSize)
            .glassSurface(cornerRadius: ModeHubSpec.orbSize / 2)
            .accessibilityElement(children: .contain)
            .accessibilityLabel("Dock")
            .accessibilityIdentifier("aciHomeDock")
        }
    }

    private var dockItems: some View {
        HStack(spacing: 6) {
            ForEach(store.dockPins, id: \.self) { id in
                Button {
                    Haptics.light()
                    onOpen(id)
                } label: {
                    Image(systemName: ACIViewMeta.symbol(id))
                        .font(.system(size: 17))
                        .foregroundColor(Color("TextPrimary"))
                        .frame(width: 36, height: 36)
                        .background(Circle().fill(Color("FillNeutral")))
                        .contentShape(Circle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(ACIViewMeta.label(id))
                .accessibilityIdentifier("aciDock-\(id)")
            }
        }
        .padding(.horizontal, 7)
        .frame(minHeight: ModeHubSpec.orbSize)
    }

}

/// The icon grid of ACI views: every visible view, in the user's order, four
/// to a row. A tap opens the view full screen (ACIViewRoute, via onOpen).
struct ACIHomeIconGrid: View {
    var onOpen: (String) -> Void

    @ObservedObject private var store = ACIHomeStore.shared

    private let columns = Array(repeating: GridItem(.flexible(), spacing: 8), count: 4)

    var body: some View {
        LazyVGrid(columns: columns, spacing: 16) {
            ForEach(store.visible, id: \.self) { id in
                Button {
                    Haptics.light()
                    onOpen(id)
                } label: {
                    VStack(spacing: 6) {
                        Image(systemName: ACIViewMeta.symbol(id))
                            .font(.system(size: 24))
                            .foregroundColor(Color("TextPrimary"))
                            .frame(width: 60, height: 60)
                            .background(RoundedRectangle(cornerRadius: 16, style: .continuous).fill(Color("FillNeutral")))
                            .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
                        Text(ACIViewMeta.label(id))
                            .font(.system(size: 11))
                            .foregroundColor(Color("TextSecondary"))
                            .lineLimit(1)
                            .minimumScaleFactor(0.8)
                    }
                    .frame(maxWidth: .infinity)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(ACIViewMeta.label(id))
                .accessibilityIdentifier("aciIcon-\(id)")
            }
        }
    }
}
