import SwiftUI
import UIKit

// Phone chrome for list screens (allternit-ai src/fabric-session/phone/
// PhoneSectionChrome.tsx), after the Claude iOS pattern: a top bar with a
// round ☰, the title and the header capsule (Search · Filter · View), the
// top search field, and the dark New pill bottom-right. There is no floating
// bottom search (batch 2). Screens keep their own data, filters and menus;
// these only place them.

/// ☰ (round) · centered 17pt title · filter slot (round).
struct PhoneSectionHeader<Filter: View>: View {
    var title: String?
    let onMenu: () -> Void
    @ViewBuilder var filter: () -> Filter

    var body: some View {
        PhoneHeader(title: title, sectionStyle: true, onMenu: onMenu, trailing: filter)
    }
}

extension PhoneSectionHeader where Filter == EmptyView {
    init(title: String?, onMenu: @escaping () -> Void) {
        self.init(title: title, onMenu: onMenu) { EmptyView() }
    }
}

/// Round filter/sort button's face; a dot shows when a filter is on. Use it
/// as a `Menu` label. Screens with List · Grid · Deck pass their layout's icon.
struct PhoneFilterButtonLabel: View {
    var active: Bool = false
    var systemName: String = "slider.horizontal.3"

    var body: some View {
        Image(systemName: systemName)
            .font(.system(size: 18, weight: .regular))
            .foregroundColor(Color("TextPrimary"))
            .frame(width: 44, height: 44)
            .overlay(alignment: .topTrailing) {
                if active { PhoneRoundDot().offset(x: -9, y: 9) }
            }
            .contentShape(Circle())
    }
}

// MARK: - New pill (I9)

/// Dark "+ New …" pill, bottom-right, for views WITHOUT a composer. Slides
/// down and fades while the page scrolls down (`hidden`, from
/// `.tracksScrollForHide`) and returns on scroll up or when scrolling stops.
///
/// It sits on the mode orb's line (items 50, 62): its centre is the orb's
/// centre. Under the shell (and ACI's panes) the pill measures where the
/// orb really is (`ShellOrbLineTracker`, reported by `ShellOrbLine`) and
/// moves by the difference from its own laid-out centre, so it does not
/// matter whether the caller's container stops at the orb line's top
/// (`safeAreaInset`) or at the bottom safe edge (a NavigationStack, which
/// does not pass the shell's inset in). The orb line rides on the keyboard,
/// so the pill rises with the orb when the keyboard or the top search opens.
/// Screens with no orb (the session overviews, Code's overview) put the
/// centre `ShellOrbLineMetrics.bottom + orbSize / 2` over the safe edge.
struct PhoneNewPill: View {
    let title: String
    var hidden: Bool = false
    var busy: Bool = false
    let action: () -> Void

    @Environment(\.phoneOrbLineBelow) private var orbLineBelow
    /// ACI home live previews show the screen, not its actions.
    @Environment(\.isViewPreview) private var isViewPreview
    /// Global centre of the pill's laid-out slot (the anchor below, which
    /// no offset touches).
    @State private var laidOutCenterY: CGFloat?

    static let height: CGFloat = 46

    /// How far to move the pill down (negative = up) so its centre lands on
    /// the orb's centre.
    private var dropToOrbLine: CGFloat {
        if orbLineBelow, let orbY = ShellOrbLineTracker.shared.centerY, let ownY = laidOutCenterY {
            return orbY - ownY
        }
        // No orb on screen: the orb line's height over the container's
        // bottom, which is the bottom safe edge here.
        return Self.height / 2 - ShellOrbLineMetrics.bottom - ModeHubSpec.orbSize / 2
    }

    var body: some View {
        if isViewPreview { EmptyView() } else { slot }
    }

    private var slot: some View {
        // The anchor holds the slot and is measured; the pill draws over it.
        // Measuring the pill itself would include its own offsets (the drop
        // and the scroll hide), and every move would re-measure: a layout loop.
        Color.clear
            .allowsHitTesting(false)
            .frame(maxWidth: .infinity)
            .frame(height: Self.height)
            .onGeometryChange(for: CGFloat.self) { $0.frame(in: .global).midY } action: { laidOutCenterY = $0 }
            .overlay { pill }
    }

    private var pill: some View {
        HStack {
            Spacer(minLength: 0)
            Button {
                Haptics.light()
                action()
            } label: {
                HStack(spacing: 7) {
                    Image(systemName: "plus").font(.system(size: 14, weight: .bold))
                    Text(busy ? "Creating…" : title).font(.system(size: 15, weight: .semibold))
                }
                .foregroundColor(Color("BgPrimary"))
                .padding(.horizontal, 18)
                .frame(height: Self.height)
                .background(Capsule().fill(Color("TextPrimary")))
                .shadow(color: .black.opacity(0.18), radius: 8, x: 0, y: 4)
                .contentShape(Capsule())
            }
            .buttonStyle(.plain)
            .disabled(busy)
            .accessibilityLabel(title)
            .accessibilityIdentifier("phoneNewPill")
        }
        .padding(.horizontal, ShellOrbLineMetrics.horizontal)
        // Onto the orb line (offset moves the tap area with it).
        .offset(y: dropToOrbLine)
        .hidesOnScroll(hidden)
    }
}

/// True on screens drawn over a `ShellOrbLine` (WorkspaceShell sets it for
/// the tabs whose orb it or ACI draws), so `PhoneNewPill` follows that orb's
/// measured centre. Covers presented from the shell root (the session
/// overviews) do not inherit it and use the fixed safe-edge height.
private struct PhoneOrbLineBelowKey: EnvironmentKey {
    static let defaultValue = false
}

extension EnvironmentValues {
    var phoneOrbLineBelow: Bool {
        get { self[PhoneOrbLineBelowKey.self] }
        set { self[PhoneOrbLineBelowKey.self] = newValue }
    }
}

// MARK: - Top search (I9)

/// The Bots search pattern, shared: the field drops in at the very top under
/// the status bar in place of the header row (the nav bar steps aside; a
/// screen with its own header row hides it while `open`), the keyboard comes
/// up, and Cancel closes it. The row is the header's height, so the page
/// does not jump. Spring about 0.35 s.
private struct PhoneTopSearch: ViewModifier {
    @Binding var active: Bool
    @Binding var query: String
    let placeholder: String
    @FocusState private var focused: Bool
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private var open: Bool { active || !query.isEmpty }

    func body(content: Content) -> some View {
        content
            .toolbar(open ? .hidden : .automatic, for: .navigationBar)
            .safeAreaInset(edge: .top, spacing: 0) {
                if open {
                    HStack(spacing: 10) {
                        HStack(spacing: 8) {
                            Image(systemName: "magnifyingglass")
                                .font(.system(size: 15))
                                .foregroundColor(Color("TextTertiary"))
                            TextField(placeholder, text: $query)
                                .font(.system(size: 16))
                                .focused($focused)
                                .submitLabel(.search)
                            if !query.isEmpty {
                                Button { query = "" } label: {
                                    Image(systemName: "xmark.circle.fill").foregroundColor(Color("TextTertiary"))
                                }
                                .buttonStyle(.plain)
                                .accessibilityLabel("Clear search")
                            }
                        }
                        .padding(.horizontal, 12)
                        .frame(height: 38)
                        .background(Capsule().fill(Color("BgPanel")))
                        .overlay(Capsule().stroke(Color("BorderSubtle"), lineWidth: 0.5))
                        Button("Cancel") {
                            focused = false
                            query = ""
                            active = false
                        }
                        .font(.system(size: 16))
                        .foregroundColor(Color("TextPrimary"))
                        .accessibilityIdentifier("phoneTopSearchCancel")
                    }
                    .padding(.horizontal, 16)
                    // Exactly the header row's height: the field takes the
                    // row's place (screens hide their own header row while it
                    // is open), so the page under it does not move.
                    .frame(height: PhoneHeaderMetrics.barHeight)
                    .background(Color("BgPrimary"))
                    .transition(reduceMotion ? .opacity : .move(edge: .top).combined(with: .opacity))
                    .onAppear { focused = true }
                }
            }
            .animation(reduceMotion ? .easeOut(duration: 0.15) : .spring(response: 0.35, dampingFraction: 0.85), value: open)
    }
}

extension View {
    /// Top search field (Bots pattern). `active` is the search button's
    /// toggle; the field also stays open while `query` is non-empty.
    func phoneTopSearch(active: Binding<Bool>, query: Binding<String>, placeholder: String = "Search") -> some View {
        modifier(PhoneTopSearch(active: active, query: query, placeholder: placeholder))
    }
}

// MARK: - Filter menu (I10)

/// One Filter menu that grows out of its round button like a liquid drop
/// (Claude iOS Artifacts): the button stretches down into the menu shape
/// (spring about 0.25 s), the rows fade and un-blur in, and it shrinks back
/// on close. Clear surface, no blur behind the page; a tap outside closes it.
///
/// Place it as an overlay on the screen's ZStack, top-trailing. Hide it while
/// the top search is open.
///
/// Header capsule pages (night N4, N8) put `PhoneFilterSlotButton` in the
/// capsule's Filter slot and pass `inHeader: true`: the menu then draws no
/// button of its own (one shared capsule background, no circle in or beside
/// it) and drops from the capsule, right-aligned to its trailing edge,
/// under the header row, so it never covers the title. Without `inHeader`
/// the old behaviour stays: a round button that grows into the menu.
/// `activeIcon` (SF Symbol) shows on the coral fill when a Type is picked;
/// `dot` adds the small accent dot (Who is not All).
struct PhoneFilterMenu<Content: View>: View {
    @Binding var open: Bool
    var activeIcon: String? = nil
    var dot: Bool = false
    var menuWidth: CGFloat = 248
    var maxMenuHeight: CGFloat = 440
    var accessibilityLabelText = "Filter"
    /// Extra room right of the button: a View button sits there in the
    /// header capsule (Search · Filter · View).
    var trailingOffset: CGFloat = 0
    /// The Filter button is `PhoneFilterSlotButton` inside the header capsule.
    var inHeader: Bool = false
    /// `inHeader`: the capsule's trailing inset from the screen edge, and the
    /// menu's top below the overlay's top (under the header row).
    var headerTrailing: CGFloat = 16
    var headerDrop: CGFloat = PhoneHeaderMetrics.barHeight + 8
    @ViewBuilder var content: () -> Content

    @State private var contentHeight: CGFloat = 320
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private let button: CGFloat = 44

    private var morph: Animation {
        reduceMotion ? .easeOut(duration: 0.15) : .spring(response: 0.28, dampingFraction: 0.8)
    }
    private var menuHeight: CGFloat { min(contentHeight, maxMenuHeight) }

    var body: some View {
        ZStack(alignment: .topTrailing) {
            if open {
                Color.clear
                    .contentShape(Rectangle())
                    .ignoresSafeArea()
                    .onTapGesture { close() }
                    .accessibilityHidden(true)
            }
            if inHeader {
                // Drops from the capsule: grows from its trailing end, under the row.
                shape
                    .opacity(open ? 1 : 0)
                    .allowsHitTesting(open)
                    .accessibilityHidden(!open)
                    .padding(.top, open || reduceMotion ? headerDrop : headerDrop - 12)
                    .padding(.trailing, headerTrailing)
            } else {
                shape
                    .padding(.trailing, 14 + trailingOffset)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topTrailing)
        .animation(morph, value: open)
    }

    private var shape: some View {
        let w = open ? menuWidth : button
        let h = open ? menuHeight : button
        let coral = activeIcon != nil && !open && !inHeader
        return ZStack(alignment: .topTrailing) {
            // Sized to the visible shape. Left to fill the ZStack it took the
            // full menu size (the rows below are always laid out at
            // menuWidth), and `clipShape` does not limit touches, so the
            // closed button swallowed taps on everything to its left: the
            // header's Search icon did nothing (proof 24-header-search-*).
            RoundedRectangle(cornerRadius: 22, style: .continuous)
                .fill(coral ? Color("AccentPrimary") : Color("BgPanel"))
                .overlay(RoundedRectangle(cornerRadius: 22, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 0.5))
                .shadow(color: .black.opacity(open ? 0.22 : 0.08), radius: open ? 18 : 6, x: 0, y: open ? 8 : 2)
                .frame(width: w, height: h)

            // Rows: always laid out at full width so the height can be measured.
            ScrollView {
                VStack(alignment: .leading, spacing: 2) { content() }
                    // Every row closes the menu after it runs (SPEC 2).
                    .environment(\.phoneMenuClose, { [open = $open] in open.wrappedValue = false })
                    .padding(.vertical, 10)
                    .padding(.horizontal, 8)
                    .frame(width: menuWidth, alignment: .leading)
                    .background(GeometryReader { g in Color.clear.preference(key: PhoneFilterHeightKey.self, value: g.size.height) })
            }
            .frame(width: menuWidth, height: menuHeight)
            .opacity(open ? 1 : 0)
            .blur(radius: open ? 0 : 8)
            .animation(reduceMotion ? .easeOut(duration: 0.12) : .easeOut(duration: 0.18).delay(open ? 0.07 : 0), value: open)
            .allowsHitTesting(open)
            .accessibilityHidden(!open)

            if !inHeader {
                Button {
                    Haptics.light()
                    open.toggle()
                } label: {
                    Image(systemName: activeIcon ?? "slider.horizontal.3")
                        .font(.system(size: 17, weight: activeIcon == nil ? .regular : .semibold))
                        .foregroundColor(activeIcon != nil ? .white : Color("TextPrimary"))
                        .frame(width: button, height: button)
                        .overlay(alignment: .topTrailing) {
                            if dot && activeIcon == nil { PhoneRoundDot().offset(x: -9, y: 9) }
                            else if dot { Circle().fill(.white).frame(width: 7, height: 7).offset(x: -8, y: 8) }
                        }
                        .contentShape(Circle())
                }
                .buttonStyle(.plain)
                .opacity(open ? 0 : 1)
                .allowsHitTesting(!open)
                .accessibilityLabel(accessibilityLabelText)
                .accessibilityHint("Opens the filter menu")
                .accessibilityIdentifier("phoneFilterButton")
            }
        }
        .frame(width: w, height: h, alignment: .topTrailing)
        .clipShape(RoundedRectangle(cornerRadius: 22, style: .continuous))
        .contentShape(RoundedRectangle(cornerRadius: 22, style: .continuous))
        .onPreferenceChange(PhoneFilterHeightKey.self) { if $0 > 0 { contentHeight = $0 } }
    }

    private func close() { Haptics.light(); open = false }
}

/// The Filter icon in a header capsule's middle slot (Search · Filter · View),
/// for a `PhoneFilterMenu(inHeader: true)`. Flat like the capsule's other
/// icons: no circle of its own. A picked Type shows its icon; any active
/// filter shows the accent dot.
struct PhoneFilterSlotButton: View {
    @Binding var open: Bool
    var activeIcon: String? = nil
    var dot: Bool = false
    var accessibilityLabelText = "Filter"
    /// 44 in a toolbar capsule, `PhoneHeaderMetrics.capsuleIcon` in `PhoneHeaderCapsule`.
    var width: CGFloat = 44

    var body: some View {
        Button {
            Haptics.light()
            open.toggle()
        } label: {
            Image(systemName: activeIcon ?? "slider.horizontal.3")
                .font(.system(size: 17, weight: activeIcon == nil ? .regular : .semibold))
                .foregroundColor(Color("TextPrimary"))
                .frame(width: width, height: PhoneHeaderMetrics.barHeight)
                .overlay(alignment: .topTrailing) {
                    if dot || activeIcon != nil { PhoneRoundDot().offset(x: -7, y: 9) }
                }
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(accessibilityLabelText)
        .accessibilityValue(dot || activeIcon != nil ? "On" : "")
        .accessibilityHint("Opens the filter menu")
        .accessibilityIdentifier("phoneFilterButton")
    }
}

private struct PhoneFilterHeightKey: PreferenceKey {
    static let defaultValue: CGFloat = 0
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) { value = max(value, nextValue()) }
}

/// A group title inside a `PhoneFilterMenu`.
struct PhoneFilterGroupTitle: View {
    let title: String
    var body: some View {
        Text(title)
            .font(.system(size: 12, weight: .semibold))
            .foregroundColor(Color("TextTertiary"))
            .padding(.horizontal, 10)
            .padding(.top, 8)
            .padding(.bottom, 2)
            .accessibilityAddTraits(.isHeader)
    }
}

private struct PhoneMenuCloseKey: EnvironmentKey {
    nonisolated(unsafe) static let defaultValue: (() -> Void)? = nil
}

extension EnvironmentValues {
    /// Set by `PhoneFilterMenu` on its rows: closes the menu.
    var phoneMenuClose: (() -> Void)? {
        get { self[PhoneMenuCloseKey.self] }
        set { self[PhoneMenuCloseKey.self] = newValue }
    }
}

/// A single-select row with a checkmark. Inside a `PhoneFilterMenu` a tap
/// also closes the menu (every menu option closes its menu).
struct PhoneFilterRow: View {
    let title: String
    var icon: String? = nil
    let selected: Bool
    let action: () -> Void
    @Environment(\.phoneMenuClose) private var closeMenu

    var body: some View {
        Button {
            Haptics.light()
            action()
            closeMenu?()
        } label: {
            HStack(spacing: 10) {
                Image(systemName: "checkmark")
                    .font(.system(size: 12, weight: .semibold))
                    .opacity(selected ? 1 : 0)
                    .frame(width: 14)
                if let icon {
                    Image(systemName: icon).font(.system(size: 15)).frame(width: 20)
                        .foregroundColor(Color("TextSecondary"))
                }
                Text(title).font(.system(size: 15))
                Spacer(minLength: 0)
            }
            .foregroundColor(Color("TextPrimary"))
            .padding(.horizontal, 10)
            .frame(minHeight: 40)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}
