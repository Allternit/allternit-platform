import SwiftUI

// Docking block title (contract D6, D11, D13). The page title is drawn in the
// block type; as the page scrolls the whole title moves and shrinks into the
// nav bar as one motion, in ink. Every block is drawn in one Canvas, driven by
// the scroll offset (no per-pixel view state).
//
// Eoj 12-01 (FEEDBACK 80): the letter-by-letter hop and the coral shimmer on
// landing are back (night N2 had flattened them into one move).

/// Pure docking math, ported from CONTRACT.md `dockFrame`.
enum DockMath {
    nonisolated static func ease(_ v: Double) -> Double {
        v < 0.5 ? 4 * v * v * v : 1 - pow(-2 * v + 2, 3) / 2
    }
    nonisolated static func clamp(_ v: Double) -> Double { min(1, max(0, v)) }

    struct Frame: Equatable {
        var t: Double
        var landed: Int
        var docked: Bool
        var reducedDone: Bool
        var bandFactor: Double
        var descOpacity: Double
        var descBlur: Double
        var descDrift: Double
    }

    nonisolated static func frame(y: CGFloat, n: Int, reduced: Bool) -> Frame {
        let dock = Double(PolishTokens.dock)
        let y = Double(max(0, y))
        let t = clamp(y / dock)
        if reduced {
            let done = y >= dock / 2
            return Frame(t: t, landed: done ? n : 0, docked: done, reducedDone: done,
                         bandFactor: done ? 0 : 1, descOpacity: done ? 0 : 1, descBlur: 0, descDrift: 0)
        }
        let landed = min(n, Int(floor(t * (Double(n) + 0.6) + 0.0001)))
        let f = min(1, y / (dock * Double(PolishTokens.descriptionFadeFraction)))
        return Frame(t: t, landed: landed, docked: t >= 1, reducedDone: false,
                     bandFactor: 1 - ease(clamp((t - 0.82) / 0.18)),
                     descOpacity: 1 - f, descBlur: f * Double(PolishTokens.descriptionBlur),
                     descDrift: y * Double(PolishTokens.descriptionDrift))
    }

    /// Docked x origin (A1): the title starts at the page edge, or 12 after the
    /// bar's leading control. `leadEnd` is 0 when the bar has none.
    nonisolated static func dockX(leadEnd: CGFloat, base: CGFloat = PolishTokens.dockLeadRoot) -> CGFloat {
        max(base, leadEnd + PolishTokens.dockLeadGap)
    }

    /// Top-left of the docked (small) title block. LTR: x = dockX. RTL: the
    /// anchor mirrors (glyph order unchanged). y rises 7 when a subtitle shows.
    nonisolated static func smallOrigin(width: CGFloat, leadEnd: CGFloat, cols: Int,
                                        barCenter: CGFloat, hasSub: Bool, rtl: Bool,
                                        base: CGFloat = PolishTokens.dockLeadRoot) -> CGPoint {
        let dx = dockX(leadEnd: leadEnd, base: base)
        let s = PolishTokens.smallHeight / 5
        let x = rtl ? width - dx - CGFloat(cols) * s : dx
        let y = barCenter - PolishTokens.smallHeight / 2 - (hasSub ? PolishTokens.dockSubRaise : 0)
        return CGPoint(x: x, y: y)
    }

    /// How the docked title fits left of the header's trailing icons (batch 2):
    /// natural size when it fits, else it shrinks (down to 60%), else it
    /// truncates: whole letters drop and three dots end it. `visibleCols` is
    /// the last small column drawn; `truncated` adds the dots after it.
    struct DockFit: Equatable { var cell: CGFloat; var visibleCols: Int; var truncated: Bool }

    nonisolated static let dockMinScale: CGFloat = 0.6
    /// Columns the ending dots take: gap, dot, gap, dot, gap, dot.
    nonisolated static let dockDotsCols = 6

    nonisolated static func dockFit(cols: Int, natural: CGFloat, available: CGFloat) -> DockFit {
        guard cols > 0, available.isFinite, available > 0 else {
            return DockFit(cell: natural, visibleCols: cols, truncated: false)
        }
        if CGFloat(cols) * natural <= available { return DockFit(cell: natural, visibleCols: cols, truncated: false) }
        let shrunk = max(natural * dockMinScale, available / CGFloat(cols))
        if CGFloat(cols) * shrunk <= available + 0.5 { return DockFit(cell: shrunk, visibleCols: cols, truncated: false) }
        let fitCols = Int(floor(available / shrunk)) - dockDotsCols
        return DockFit(cell: shrunk, visibleCols: max(0, fitCols), truncated: true)
    }

    struct SubtitleFrame: Equatable { var opacity: Double; var blur: CGFloat; var rise: CGFloat }

    nonisolated static func barSubtitleFrame(t: Double) -> SubtitleFrame {
        let start = PolishTokens.dockSubStart
        let op = ease(clamp((t - start) / (1 - start)))
        return SubtitleFrame(opacity: op,
                             blur: CGFloat(1 - op) * PolishTokens.dockSubBlur,
                             rise: CGFloat(1 - op) * PolishTokens.dockSubRise)
    }

    /// One line, 1...24 characters; anything else is not drawn.
    nonisolated static func barSubtitleAllowed(_ s: String?) -> Bool {
        guard let s, !s.isEmpty, !s.contains("\n") else { return false }
        return s.count <= PolishTokens.dockSubMaxChars
    }

    /// Letter progress for letter `l`: letters hop into the bar one by one.
    nonisolated static func progress(t: Double, n: Int, letter l: Int) -> Double {
        ease(clamp(t * (Double(n) + 0.6) - Double(l)))
    }

    /// Clear room to add below a page's content so its title can finish docking.
    /// `maxScroll` is how far the page scrolls without that room. A page that
    /// overflows by less than the dock distance could not scroll far enough, so
    /// its last letters froze mid-flight; the room makes up the difference and
    /// the title motion stays the same on every page. No overflow (up to 1 pt of
    /// rounding) gets no room, so a short page stays put and never docks.
    nonisolated static func bottomRoom(maxScroll: CGFloat) -> CGFloat {
        let dock = PolishTokens.dock
        guard maxScroll > 1, maxScroll < dock else { return 0 }
        return ceil(dock - maxScroll)
    }
}

/// Smallest height of the bottom-room row of a `DockingTitleList`. A List row
/// is never shorter than its minimum row height (44 pt), so the row is drawn at
/// least this tall and its height is always known exactly. A little extra
/// scroll past the docked point is harmless; a guessed height could make the
/// room flip on and off.
private let dockListRoomMinimum: CGFloat = 64

/// Big (wrapped) and docked (one row) cells of a title, paired by order.
struct DockTitleLayout {
    struct Pair {
        let bigCol: Int, bigRow: Int, line: Int, letter: Int
        let smallCol: Int, smallRow: Int
    }
    let pairs: [Pair]
    let lines: Int
    let letters: Int
    let smallCols: Int
    /// Width in cells of each wrapped (big) line, for a centred title.
    private(set) var lineCols: [Int] = []

    init(text: String) {
        let wrapped = BlockText.lines(for: text, height: PolishTokens.bigHeight, maxWidth: PolishTokens.titleMaxWidth)
        var big: [(col: Int, row: Int, line: Int, letter: Int)] = []
        var offset = 0
        for (li, line) in wrapped.enumerated() {
            let r = BlockText.cells(for: line)
            lineCols.append(r.cols)
            var count = 0
            for c in r.cells {
                big.append((c.col, c.row, li, c.letter + offset))
                count = max(count, c.letter + 1)
            }
            offset += count
        }
        let small = BlockText.cells(for: text)
        self.pairs = zip(big, small.cells).map {
            Pair(bigCol: $0.col, bigRow: $0.row, line: $0.line, letter: $0.letter,
                 smallCol: $1.col, smallRow: $1.row)
        }
        self.lines = wrapped.count
        self.letters = offset
        self.smallCols = small.cols
    }

    var titleHeight: CGFloat {
        let bh = PolishTokens.bigHeight
        return CGFloat(lines) * bh + CGFloat(max(0, lines - 1)) * (bh * 1.36 - bh)
    }
}

/// Where the docked title sits (T11).
enum DockChrome: Equatable {
    /// An inline navigation bar directly above the page; the title docks into
    /// its centre. The bar's own background is hidden and the page draws the
    /// bar's fill under the docked title, because UIKit draws the bar above
    /// SwiftUI content and its material would cover the title.
    case navigationBar
    /// No navigation bar. The docked title is drawn over a custom header
    /// (ACIViewHeader, LibrarySectionHeader, a sheet header) that the page is
    /// drawn above. `barCenter` is the y of the bar's centre, measured from the
    /// top of the page's safe-area-extended frame (the page's own top when it
    /// does not reach a safe-area edge); negative when the bar sits above it.
    /// `leading` is the x where the docked title starts (default 16); pass
    /// the trailing edge of the bar's leading control plus 12 when it has one.
    case overlay(barCenter: CGFloat, leading: CGFloat = PolishTokens.dockLeadRoot)
    /// Like `overlay`, for a header row drawn right under the status bar of a
    /// page that runs edge to edge: the bar's centre is the window's top
    /// safe-area inset plus `barOffset`, in the same space as `overlay`.
    /// The page measures that inset itself (`DockWindowSafeTopProbe`), so a
    /// screen never reads `UIWindow.safeAreaInsets` in its `body`. That read
    /// asks UIKit for the status bar, which asks SwiftUI's root for its
    /// preferences in the middle of the update that is computing the screen:
    /// an AttributeGraph cycle, after which SwiftUI keeps the screen's old
    /// body, so a changing `description` stayed on its first value (I5b).
    case overlayBelowStatusBar(barOffset: CGFloat, leading: CGFloat = PolishTokens.dockLeadRoot)

    /// The docked title's leading x for the overlay chromes; nil for the nav bar.
    fileprivate var overlayLeading: CGFloat? {
        switch self {
        case .navigationBar: return nil
        case .overlay(_, let l), .overlayBelowStatusBar(_, let l): return l
        }
    }
}

/// Opt-in extras for a docking page whose header row the screen draws itself
/// over its own backdrop (a bot chat's Threads and Tasks tabs, FEEDBACK
/// 101-102). The defaults change nothing, so every other page stays as it is.
struct DockPageOptions {
    /// A control at the trailing end of the title's rest row (the Search ·
    /// Filter · Layout · New capsule), centred on the big title. It scrolls
    /// with the page and fades out as the title starts to dock; once faded it
    /// takes no touches. The screen pads it from the edge. The big title then
    /// keeps clear of `dockTrailingReserve` too (shrinking, never under half
    /// size), so on a narrow phone it never runs under the control.
    var restTrailing: AnyView? = nil
    /// Called with true once the title starts leaving its rest spot (the
    /// header should make room: show its docked controls), false when it is
    /// back. Fires on change only; the screen starts from false.
    var onDocking: ((Bool) -> Void)? = nil
    /// No page colour: the screen's backdrop shows through. The bar's fill
    /// and the band under the waiting letters become a fade on the page's
    /// content instead, so cards still never run under the docked title and
    /// no hard edge shows at the bar's bottom.
    var showsBackdrop = false

    init(restTrailing: AnyView? = nil, onDocking: ((Bool) -> Void)? = nil, showsBackdrop: Bool = false) {
        self.restTrailing = restTrailing
        self.onDocking = onDocking
        self.showsBackdrop = showsBackdrop
    }

    /// The rest-row control is gone after this much scroll.
    static let restFade: CGFloat = 24
    /// The header swaps to its docked controls past this dock progress
    /// (about 5 pt), before the first letter reaches the bar.
    static let dockingStart: Double = 0.03
    /// Softest fade at the bar's bottom once the band has collapsed.
    static let backdropEdgeFade: CGFloat = 12
}

private struct DockTrailingReserveKey: EnvironmentKey {
    static let defaultValue: CGFloat? = nil
}

extension EnvironmentValues {
    /// Width at the bar's trailing edge the docked title keeps clear of (the
    /// header capsule plus its inset). nil: measured from the nav bar's
    /// trailing items (`.navigationBar` chrome), else none. A page with a
    /// rest-row control (`DockPageOptions.restTrailing`) keeps its big title
    /// clear of the same width.
    var dockTrailingReserve: CGFloat? {
        get { self[DockTrailingReserveKey.self] }
        set { self[DockTrailingReserveKey.self] = newValue }
    }
}

extension View {
    /// The docked block title gets only the width left of the header's
    /// trailing icons: it shrinks, then truncates, never runs under them.
    func dockTrailingReserve(_ width: CGFloat?) -> some View {
        environment(\.dockTrailingReserve, width)
    }

    /// Sheet bars (✕ / ✓ / Cancel / Done toolbar items). SwiftUI toolbar items
    /// are not always found by the nav-bar probe, so the title would dock under
    /// the leading button (FEEDBACK 80, "INGS" behind ✕). `leadingText` is true
    /// for a text button (Cancel, Close) instead of a round icon.
    func dockSheetBar(leadingText: Bool = false, trailingText: Bool = false) -> some View {
        self
            .dockLeadingReserve(leadingText ? 16 + 84 : PhoneHeaderMetrics.toolbarLeadEnd)
            .dockTrailingReserve(trailingText ? 16 + 84 : 16 + 44 + 8)
    }

    /// x of the trailing edge of the bar's leading control (☰ or ‹); the
    /// docked title starts 12 after it. Night N1: SwiftUI ToolbarItems on
    /// iOS 26 are not found by the nav-bar probe, so the title docked at 16,
    /// under ☰. Pages with a ☰ ToolbarItem set this (`phoneToolbarDock`).
    func dockLeadingReserve(_ x: CGFloat?) -> some View {
        environment(\.dockLeadingReserve, x)
    }
}

private struct DockLeadingReserveKey: EnvironmentKey {
    static let defaultValue: CGFloat? = nil
}

extension EnvironmentValues {
    /// Trailing edge of the bar's leading control, in page x. nil: measured
    /// from the nav bar (`.navigationBar` chrome). The larger of the two wins.
    var dockLeadingReserve: CGFloat? {
        get { self[DockLeadingReserveKey.self] }
        set { self[DockLeadingReserveKey.self] = newValue }
    }
}

private struct DockOffsetKey: PreferenceKey {
    static let defaultValue: CGFloat = 0
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) { value = nextValue() }
}

/// Height of a ScrollView page's content without its bottom room (iOS 17).
private struct DockContentHeightKey: PreferenceKey {
    static let defaultValue: CGFloat = 0
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) { value = nextValue() }
}

/// A scroll page with a big block title that docks into the nav bar's
/// principal area. Put it inside a NavigationStack. With the default chrome the
/// nav bar is forced inline; the docked title is drawn by this view in the bar.
///
/// - `chrome`: `.navigationBar` (default), `.overlay(barCenter:)` or `.overlayBelowStatusBar(barOffset:)`.
///
/// A page that overflows by less than the dock distance gets clear room below
/// its content so the title still finishes docking; a page that does not
/// overflow gets none and its title stays big.
struct DockingTitleScrollView<Content: View>: View {
    let title: String
    var description: String?
    /// Short line (max 24 chars) shown under the docked title in the bar (A1).
    var barSubtitle: String?
    /// Freeweights uses a taller header: top 112, bar centre 75 in the mockup.
    var taller = false
    var chrome: DockChrome = .navigationBar
    /// Centre the title, at rest and docked (default: leading edge).
    var centered = false
    /// Rest-row control, docking callback, backdrop (default: none).
    var options = DockPageOptions()
    /// True when `content` is List rows (see `DockingTitleList`).
    fileprivate var isList = false
    /// Inset-grouped List (Form look) instead of plain rows.
    fileprivate var listGrouped = false
    @ViewBuilder var content: () -> Content

    /// A tab's first page with a Look drawn: the wallpaper shows through.
    @Environment(\.lookTabRoot) private var lookTabRoot
    @Environment(\.activeLook) private var activeLook
    private var showsBackdrop: Bool { options.showsBackdrop || (lookTabRoot && activeLook != nil) }
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var offset: CGFloat = 0
    @State private var baseline: CGFloat?
    @State private var flashStart: Date?
    @State private var layout: DockTitleLayout
    /// Clear room below the content (`DockMath.bottomRoom`).
    @State private var room: CGFloat = 0
    /// iOS 17 ScrollView only: content height without the room.
    @State private var contentH: CGFloat = 0
    /// Trailing edge of the bar's leading control, in this view's x (A1).
    @State private var leadEnd: CGFloat = 0
    /// Width of the nav bar's trailing items from its edge (measured), 0 = none.
    @State private var measuredTrail: CGFloat = 0
    /// `.overlayBelowStatusBar`: the window's top safe-area inset, measured
    /// outside the SwiftUI update; nil until the probe reports.
    @State private var windowSafeTop: CGFloat?
    /// Top of the inline nav bar in window y (measured), nil until measured.
    /// Its controls sit in the 44 pt row under it. On iOS 26 the bar is taller
    /// than that row, so `safeTop - 22` put the docked title ~10 pt below the
    /// back button and the capsule (FEEDBACK 53).
    @State private var barTopWindow: CGFloat?
    @Environment(\.dockTrailingReserve) private var trailingReserveOverride
    @Environment(\.dockLeadingReserve) private var leadingReserveOverride
    @Environment(\.layoutDirection) private var layoutDirection

    /// What the docked title keeps clear of at the trailing edge.
    private var trailReserve: CGFloat { trailingReserveOverride ?? measuredTrail }

    private var subtitle: String? {
        guard let barSubtitle else { return nil }
        if DockMath.barSubtitleAllowed(barSubtitle) { return barSubtitle }
        #if DEBUG
        print("[DockingTitle] barSubtitle \"\(barSubtitle)\" not shown: one line, at most \(PolishTokens.dockSubMaxChars) characters")
        #endif
        return nil
    }
    private var hasSub: Bool { subtitle != nil }

    init(title: String, description: String? = nil, barSubtitle: String? = nil, taller: Bool = false,
         chrome: DockChrome = .navigationBar, centered: Bool = false,
         options: DockPageOptions = DockPageOptions(),
         @ViewBuilder content: @escaping () -> Content) {
        self.centered = centered
        self.options = options
        self.title = title
        self.description = description
        self.barSubtitle = barSubtitle
        self.taller = taller
        self.chrome = chrome
        self.content = content
        _layout = State(initialValue: DockTitleLayout(text: title))
    }

    fileprivate init(listTitle title: String, description: String?, barSubtitle: String?, chrome: DockChrome,
                     grouped: Bool = false, centered: Bool = false, @ViewBuilder content: @escaping () -> Content) {
        self.init(title: title, description: description, barSubtitle: barSubtitle, chrome: chrome,
                  centered: centered, content: content)
        self.isList = true
        self.listGrouped = grouped
    }

    private var frame: DockMath.Frame {
        DockMath.frame(y: offset, n: layout.letters, reduced: reduceMotion)
    }

    private var usesNavBar: Bool { chrome == .navigationBar }

    /// The title has started leaving its rest spot (`DockPageOptions.onDocking`).
    /// Reduced motion crossfades at DOCK / 2, so the header swaps with it.
    private var dockingStarted: Bool {
        let f = frame
        return reduceMotion ? f.reducedDone : f.t > DockPageOptions.dockingStart
    }

    /// Backdrop pages: the page is fully clear down to this y (the title
    /// layer's space, unlifted): the bar, then the band's solid part.
    private func backdropClearEnd(f: DockMath.Frame, safeTop: CGFloat, layerTop: CGFloat) -> CGFloat {
        let g = barGeometry(safeTop: safeTop, layerTop: layerTop)
        let bandH = (layout.titleHeight + PolishTokens.bandPad) * f.bandFactor
        return g.barBottom - g.lift + bandH * 0.8
    }

    /// Smallest scale of the big title beside a rest-row control.
    private static var restTitleMinScale: CGFloat { 0.5 }

    /// The big title's scale beside a rest-row control: it ends 12 pt before
    /// the trailing reserve. 1 without a control or a reserve, or when it fits.
    private func restTitleScale(width: CGFloat) -> CGFloat {
        guard options.restTrailing != nil, trailReserve > 0, !centered,
              let cols = layout.lineCols.max(), cols > 0 else { return 1 }
        let natural = CGFloat(cols) * PolishTokens.bigHeight / 5
        let available = width - 14 - trailReserve - PolishTokens.dockLeadGap
        guard natural > available else { return 1 }
        return max(Self.restTitleMinScale, available / natural)
    }

    /// The fade under the clear part: the band's own fade, never under 12 pt.
    private func backdropFadeHeight(f: DockMath.Frame) -> CGFloat {
        let bandH = (layout.titleHeight + PolishTokens.bandPad) * f.bandFactor
        return max(bandH * 0.2, DockPageOptions.backdropEdgeFade)
    }

    /// Height the room actually adds to the scroll range: the ScrollView pads
    /// its content by `room`; the List adds a row at least `dockListRoomMinimum` tall.
    private var roomHeight: CGFloat {
        guard room > 0 else { return 0 }
        return isList ? max(room, dockListRoomMinimum) : room
    }

    /// `range` is the measured scroll range, room included.
    private func applyScrollRange(_ range: CGFloat) {
        setRoom(forMaxScroll: range - roomHeight)
    }

    private func setRoom(forMaxScroll maxScroll: CGFloat) {
        let r = DockMath.bottomRoom(maxScroll: maxScroll)
        if r != room { room = r }
    }

    var body: some View {
        GeometryReader { geo in
            let safeTop = geo.safeAreaInsets.top
            let f = frame
            let titleH = layout.titleHeight
            ZStack(alignment: .topLeading) {
                scroller(safeTop: safeTop, titleH: titleH, f: f)
                    .scrollBounceBehavior(.basedOnSize)
                    .modifier(DockScrollReader(offset: $offset, onRange: { applyScrollRange($0) }))
                    .onPreferenceChange(DockOffsetKey.self) { v in
                        if #unavailable(iOS 18.0) {
                            if usesNavBar { offset = v } else {
                                if baseline == nil { baseline = v }
                                offset = v - (baseline ?? 0)
                            }
                        }
                    }
                    .onPreferenceChange(DockContentHeightKey.self) { h in
                        if #unavailable(iOS 18.0) { contentH = h }
                    }
                    // iOS 17 ScrollView: the visible height is the safe-area
                    // frame (the scroll view insets itself by the safe area), so
                    // the page scrolls contentH - geo height without the room.
                    .onChange(of: contentH - geo.size.height, initial: true) { _, maxScroll in
                        if #unavailable(iOS 18.0), !isList, contentH > 0 {
                            setRoom(forMaxScroll: maxScroll)
                        }
                    }
                    .modifier(DockBackdropFade(
                        enabled: showsBackdrop,
                        clearEnd: backdropClearEnd(f: f, safeTop: safeTop, layerTop: geo.frame(in: .global).minY - safeTop),
                        fade: backdropFadeHeight(f: f)))

                titleLayer(frame: f, width: geo.size.width, safeTop: safeTop,
                           layerTop: geo.frame(in: .global).minY - safeTop)
                restRow(width: geo.size.width, safeTop: safeTop,
                        layerTop: geo.frame(in: .global).minY - safeTop)
            }
            .background((showsBackdrop ? Color.clear : Color("BgPrimary")).ignoresSafeArea())
            .preference(key: ScrollOffsetKey.self, value: max(0, offset))
        }
        .onChange(of: dockingStarted) { _, started in options.onDocking?(started) }
        .modifier(DockNavChrome(enabled: usesNavBar))
        .background {
            if usesNavBar {
                DockLeadProbe(onChange: { leadEnd = $0 }, onTrailing: { measuredTrail = $0 },
                              onBarTop: { barTopWindow = $0 })
            } else if case .overlayBelowStatusBar = chrome {
                DockWindowSafeTopProbe { windowSafeTop = $0 }
            }
        }
        .onChange(of: frame.landed) { old, new in
            if new == layout.letters, new > 0 { Haptics.soft() }
            else if new > old { Haptics.selection() }
        }
        // Letter-by-letter dock, then the coral shimmer sweeps the landed title.
        .onChange(of: frame.docked) { _, docked in
            guard docked, !reduceMotion else { flashStart = nil; return }
            let start = Date()
            flashStart = start
            let total = PolishTokens.flashDuration + Double(layout.smallCols) * PolishTokens.flashDelayPerColumn + 0.1
            Task { @MainActor in
                try? await Task.sleep(for: .seconds(total))
                if flashStart == start { flashStart = nil }
            }
        }
        .onChange(of: title) { _, new in layout = DockTitleLayout(text: new) }
    }

    /// Reads the offset on iOS 17: the first row's top relative to the screen.
    private func offsetReader(safeTop: CGFloat) -> some View {
        Color.clear.frame(height: 0).background(
            GeometryReader { m in
                Color.clear.preference(
                    key: DockOffsetKey.self,
                    value: (usesNavBar ? safeTop : 0) - m.frame(in: .global).minY)
            })
    }

    @ViewBuilder
    private func scroller(safeTop: CGFloat, titleH: CGFloat, f: DockMath.Frame) -> some View {
        let descView = Group {
            if let line = description ?? subtitle {
                Text(line)
                    .font(.system(size: 12.5))
                    .foregroundStyle(Color("TextSecondary"))
                    .lineSpacing(3)
                    .padding(.bottom, 14)
                    .dockDescription(frame: f)
            }
        }
        if isList {
            // List rows: the header row carries the title room and the iOS 17
            // reader; the content keeps its own row insets and swipe actions.
            List {
                VStack(alignment: .leading, spacing: 0) {
                    offsetReader(safeTop: safeTop)
                        .background {
                            // iOS 17 has no scroll geometry and List rows are
                            // lazy, so the range comes from the List's UIScrollView.
                            if #available(iOS 18.0, *) { EmptyView() } else {
                                DockScrollRangeProbe { applyScrollRange($0) }
                            }
                        }
                    Color.clear.frame(height: titleH + 8 + 12)
                    descView
                }
                .padding(.horizontal, 14)
                .listRowInsets(EdgeInsets())
                .listRowSeparator(.hidden)
                .listRowBackground(Color.clear)
                .onDisappear { if offset > 0 { offset = max(offset, PolishTokens.dock) } }
                // Plain rows default to the system background (pure black in dark
                // mode, not graphite), which drew black bands on Catalog and other
                // list pages. Rows sit on the page colour; a row's own
                // listRowBackground still wins.
                Group { content() }
                    .listRowBackground(listGrouped ? nil : Color("BgPrimary"))
                if room > 0 {
                    // Bottom room so the title can finish docking (DockMath.bottomRoom).
                    Color.clear.frame(height: roomHeight)
                        .listRowInsets(EdgeInsets())
                        .listRowSeparator(.hidden)
                        .listRowBackground(Color.clear)
                        .accessibilityHidden(true)
                }
            }
            .modifier(DockListStyle(grouped: listGrouped))
            .scrollContentBackground(.hidden)
        } else {
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    offsetReader(safeTop: safeTop)
                    // Room for the title the canvas draws.
                    Color.clear.frame(height: titleH + 8 + 12)
                    descView
                    content()
                }
                .background(GeometryReader { g in
                    Color.clear.preference(key: DockContentHeightKey.self, value: g.size.height)
                })
                .padding(.horizontal, 14)
                // Bottom room so the title can finish docking (DockMath.bottomRoom).
                .padding(.bottom, room)
            }
        }
    }

    /// Where the bar sits, in the title layer's space (before its `-lift`).
    private struct BarGeometry {
        /// Room above the layer for docked letters over a bar above the page.
        let lift: CGFloat
        /// The bar's centre, lifted.
        let hc: CGFloat
        /// The bar's bottom edge, lifted.
        let barBottom: CGFloat
        /// Top of the big title at rest, lifted.
        var titleTop: CGFloat { barBottom + 8 }
    }

    private func barGeometry(safeTop: CGFloat, layerTop: CGFloat) -> BarGeometry {
        // The layer starts at the top of the safe-area-extended frame
        // (`layerTop`, window y). The inline nav bar's controls sit in the
        // 44 pt row at the bar's top, so their centre is the bar's top + 22.
        // That equals safeTop - 22 only where the bar is exactly 44 pt tall
        // (iOS 17/18); on iOS 26 the bar is taller (FEEDBACK 53), so it is
        // measured, with safeTop - 22 until the probe reports.
        let barCenter: CGFloat = {
            if case .overlay(let c, _) = chrome { return c }
            if case .overlayBelowStatusBar(let offset, _) = chrome {
                return (windowSafeTop ?? DockWindowSafeTopProbe.lastTop) + offset
            }
            if let top = barTopWindow, top.isFinite { return top - layerTop + 22 }
            return safeTop - 22
        }()
        // A bar above the page's frame (ACI and Library headers, a sheet bar)
        // needs room above the layer for the docked letters and their hop, or
        // the Canvas would clip them.
        let lift = max(0, 38 - barCenter)
        let hc = barCenter + lift
        // The bar's bottom edge: the nav bar ends where the safe area does,
        // which can be below its 44 pt control row; an overlay bar is that row.
        let barBottom = usesNavBar ? max(hc + 22, safeTop + lift) : hc + 22
        return BarGeometry(lift: lift, hc: hc, barBottom: barBottom)
    }

    /// `DockPageOptions.restTrailing`, centred on the big title's rest row
    /// (same space as the title layer), scrolling with the page and fading out
    /// as the title starts to dock.
    @ViewBuilder
    private func restRow(width: CGFloat, safeTop: CGFloat, layerTop: CGFloat) -> some View {
        if let accessory = options.restTrailing {
            let g = barGeometry(safeTop: safeTop, layerTop: layerTop)
            let fade = 1 - DockMath.clamp(Double(offset / DockPageOptions.restFade))
            accessory
                .frame(width: width, height: layout.titleHeight * restTitleScale(width: width), alignment: .trailing)
                .offset(y: g.titleTop - g.lift - offset)
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                .ignoresSafeArea()
                .opacity(fade)
                .allowsHitTesting(fade > 0.5)
                .accessibilityHidden(fade < 0.5)
        }
    }

    @ViewBuilder
    private func titleLayer(frame f: DockMath.Frame, width: CGFloat, safeTop: CGFloat, layerTop: CGFloat) -> some View {
        let g = barGeometry(safeTop: safeTop, layerTop: layerTop)
        let rtl = layoutDirection == .rightToLeft
        // dockX(leadEnd:) is max(16, leadEnd + 12); an overlay's `leading` is already dockX.
        let leadEndForMath: CGFloat = {
            if let l = chrome.overlayLeading { return l - PolishTokens.dockLeadGap }
            return max(leadEnd, leadingReserveOverride ?? 0)
        }()
        let lift = g.lift
        let hc = g.hc
        let barBottom = g.barBottom
        let top = g.titleTop
        let titleH = layout.titleHeight
        // Beside a rest-row control the big title may shrink (restTitleScale).
        let bigH = PolishTokens.bigHeight * restTitleScale(width: width)
        ZStack(alignment: .topLeading) {
            // Over a backdrop (`DockPageOptions.showsBackdrop`) the page is
            // faded under the bar and the band instead (DockBackdropFade).
            if !showsBackdrop {
                // The bar's fill: content scrolling under the (transparent) bar
                // stays hidden behind the docked title. An overlay header (‹ and
                // the capsule, drawn above the page) gets the same fill over the
                // part of the bar inside the page, so cards never scroll through
                // the clock or under the title (FEEDBACK 47).
                Color("BgPrimary")
                    .frame(width: width, height: max(0, barBottom - lift))
                    .offset(y: lift)
                // Band holds the waiting letters and collapses over t .82 to 1.
                let bandH = (titleH + PolishTokens.bandPad) * f.bandFactor
                LinearGradient(stops: [.init(color: Color("BgPrimary"), location: 0.8),
                                       .init(color: Color("BgPrimary").opacity(0), location: 1)],
                               startPoint: .top, endPoint: .bottom)
                    .frame(width: width, height: max(0, bandH))
                    .offset(y: top - 8)
            }
            if reduceMotion {
                DockRaiseHost(raise: hasSub ? PolishTokens.dockSubRaise : 0) { raise in
                    letters(fixed: 0, f: f, width: width, top: top, hc: hc, bigH: bigH, flash: nil,
                            leadEnd: leadEndForMath, rtl: rtl, raise: raise)
                }
                .opacity(f.reducedDone ? 0 : 1)
                DockRaiseHost(raise: hasSub ? PolishTokens.dockSubRaise : 0) { raise in
                    letters(fixed: 1, f: f, width: width, top: top, hc: hc, bigH: bigH, flash: nil,
                            leadEnd: leadEndForMath, rtl: rtl, raise: raise)
                }
                .opacity(f.reducedDone ? 1 : 0)
            } else {
                TimelineView(.animation(paused: flashStart == nil)) { tl in
                    DockRaiseHost(raise: hasSub ? PolishTokens.dockSubRaise : 0) { raise in
                        letters(fixed: nil, f: f, width: width, top: top, hc: hc, bigH: bigH,
                                flash: flashStart.map { tl.date.timeIntervalSince($0) },
                                leadEnd: leadEndForMath, rtl: rtl, raise: raise)
                    }
                }
            }
            if let sub = subtitle {
                // Reduced motion crossfades with the title at DOCK / 2.
                let sf = DockMath.barSubtitleFrame(t: f.t)
                let op = reduceMotion ? (f.reducedDone ? 1.0 : 0.0) : sf.opacity
                let dx = DockMath.dockX(leadEnd: leadEndForMath)
                Text(sub)
                    .font(.system(size: PolishTokens.dockSubSize))
                    .foregroundStyle(Color("TextSecondary"))
                    .lineLimit(1)
                    .fixedSize()
                    .padding(rtl ? .trailing : .leading, dx)
                    .frame(width: width, alignment: rtl ? .topTrailing : .topLeading)
                    .offset(y: hc + PolishTokens.dockSubTop + (reduceMotion ? 0 : sf.rise))
                    .blur(radius: reduceMotion ? 0 : sf.blur)
                    .opacity(op)
                    .animation(.easeInOut(duration: 0.2), value: f.reducedDone)
                    .accessibilityHidden(true)
            }
        }
        .frame(width: width, alignment: .topLeading)
        .animation(.easeInOut(duration: 0.2), value: f.reducedDone)
        .ignoresSafeArea()
        .offset(y: -lift)
        .allowsHitTesting(false)
        .accessibilityElement()
        .accessibilityLabel(subtitle.map { "\(title), \($0)" } ?? title)
        .accessibilityAddTraits(f.docked ? .isHeader : [])
    }

    private func letters(fixed: Double?, f: DockMath.Frame, width: CGFloat,
                         top: CGFloat, hc: CGFloat, bigH: CGFloat, flash: TimeInterval?,
                         leadEnd: CGFloat, rtl: Bool, raise: CGFloat) -> some View {
        let n = layout.letters
        let pairs = layout.pairs
        let scrollY = offset
        let lineGap = bigH * 1.36
        return Canvas { ctx, _ in
            let bigB = bigH / 5
            // Batch 2: the docked title gets only the width left of the
            // trailing icons. It shrinks, then truncates (DockMath.dockFit).
            let dx = DockMath.dockX(leadEnd: leadEnd)
            let reserve = trailReserve
            // Centred: keep clear of both bar controls, so the room is symmetric.
            let sideClear = max(dx, reserve + PolishTokens.dockLeadGap)
            let available = reserve > 0 ? (centered ? width - 2 * sideClear : width - dx - reserve - PolishTokens.dockLeadGap) : .infinity
            let fit = DockMath.dockFit(cols: layout.smallCols, natural: PolishTokens.smallHeight / 5, available: available)
            let smallS = fit.cell
            let shownCols = fit.truncated ? fit.visibleCols + DockMath.dockDotsCols : layout.smallCols
            // A1: starts at the leading edge; rises by `raise` (0 to 7) with a subtitle.
            var sx0 = rtl ? width - dx - CGFloat(shownCols) * smallS : dx
            if centered { sx0 = max(dx, (width - CGFloat(shownCols) * smallS) / 2) }
            let sy0 = hc - smallS * 2.5 - raise
            // A letter is drawn docked only when all its cells fit.
            var letterEnd: [Int: Int] = [:]
            if fit.truncated {
                for p in pairs { letterEnd[p.letter] = max(letterEnd[p.letter] ?? 0, p.smallCol) }
            }
            var firstCut: Int? = nil
            let ratio = CGFloat(BlockGlyphs.block / BlockGlyphs.cell)
            let radius = CGFloat(BlockGlyphs.radius / BlockGlyphs.cell)
            let scroll = max(0, scrollY - PolishTokens.dock)
            let ink = PolishTokens.ink
            let coral = PolishTokens.coral
            for p in pairs {
                let pk = fixed ?? DockMath.progress(t: f.t, n: n, letter: p.letter)
                let lineStart: CGFloat = centered && p.line < layout.lineCols.count
                    ? max(14, (width - CGFloat(layout.lineCols[p.line]) * bigB) / 2) : 14
                let x0 = lineStart + CGFloat(p.bigCol) * bigB
                let y0 = top - scroll + CGFloat(p.line) * lineGap + CGFloat(p.bigRow) * bigB
                let x1 = sx0 + CGFloat(p.smallCol) * smallS
                let y1 = sy0 + CGFloat(p.smallRow) * smallS
                let k = CGFloat(pk)
                let hop = fixed == nil ? -CGFloat(sin(Double.pi * pk)) * CGFloat(8 + (p.letter % 3) * 3) : 0
                let tilt = fixed == nil ? sin(Double.pi * pk) * (p.letter % 2 == 1 ? 18 : -18) : 0
                let sz = bigB + (smallS - bigB) * k
                let cx = x0 + (x1 - x0) * k + sz / 2
                let cy = y0 + (y1 - y0) * k + hop + sz / 2
                var color = ink
                if fixed == nil {
                    if pk > 0 && pk < 1 { color = coral }
                    else if let flash, f.docked {
                        let u = flash - Double(p.smallCol) * PolishTokens.flashDelayPerColumn
                        let w = DockMath.clamp(u / PolishTokens.flashDuration)
                        if w > 0 && w < 1 { color = coral.opacity(sin(Double.pi * w)) }
                    }
                }
                let side = sz * ratio
                var c = ctx
                // Truncated: a letter that does not fit fades out as it docks.
                if fit.truncated, (letterEnd[p.letter] ?? 0) >= fit.visibleCols {
                    firstCut = min(firstCut ?? p.letter, p.letter)
                    c.opacity = max(0, 1 - Double(k))
                    if c.opacity <= 0.01 { continue }
                }
                c.translateBy(x: cx, y: cy)
                c.rotate(by: .degrees(tilt))
                let rect = CGRect(x: -side / 2, y: -side / 2, width: side, height: side)
                let path = Path(roundedRect: rect, cornerSize: CGSize(width: sz * radius, height: sz * radius))
                c.fill(path, with: .color(ink))
                if color != ink { c.fill(path, with: .color(color)) }
            }
            // The three ending dots, on the bottom row, appear as the cut letters dock.
            if fit.truncated, let cut = firstCut {
                let pk = fixed ?? DockMath.progress(t: f.t, n: n, letter: cut)
                if pk > 0.01 {
                    var c = ctx
                    c.opacity = pk
                    let side = smallS * ratio
                    for i in 0..<3 {
                        let col = fit.visibleCols + 1 + i * 2
                        let x = rtl ? sx0 + CGFloat(shownCols - col - 1) * smallS : sx0 + CGFloat(col) * smallS
                        let rect = CGRect(x: x + (smallS - side) / 2, y: sy0 + 4 * smallS + (smallS - side) / 2,
                                          width: side, height: side)
                        c.fill(Path(roundedRect: rect, cornerSize: CGSize(width: smallS * radius, height: smallS * radius)),
                               with: .color(ink))
                    }
                }
            }
        }
    }
}

/// A List page that docks its title like `DockingTitleScrollView` (T10).
/// `content` is List rows (ForEach, Section, ...), so swipe actions, edit mode
/// and separators keep working. The rows keep their own insets.
struct DockingTitleList<Content: View>: View {
    let title: String
    var description: String?
    var barSubtitle: String?
    var chrome: DockChrome = .navigationBar
    /// Form look (inset-grouped) for sheets that used a Form.
    var grouped = false
    /// Centre the title, at rest and docked (default: leading edge).
    var centered = false
    @ViewBuilder var content: () -> Content

    var body: some View {
        DockingTitleScrollView(listTitle: title, description: description, barSubtitle: barSubtitle,
                               chrome: chrome, grouped: grouped, centered: centered, content: content)
    }
}

/// Inline nav bar plus an empty principal item, only for `.navigationBar`.
/// The bar's background is hidden: UIKit draws it above this page, so its
/// material would cover the docked title. The page draws the bar's fill instead.
///
/// Night N5: on iOS 26 the bar's glass (☰, the capsule) and the status bar
/// adapt to what scrolls under the bar. Over a dark card (the MCP Apps hero)
/// they turned dark grey and the status bar went white on white. The hard
/// top scroll edge puts the page colour under the bar, so the glass stays
/// light; the bar's colour scheme is pinned to the app's, so the status bar
/// keeps its dark text in light mode.
private struct DockNavChrome: ViewModifier {
    let enabled: Bool
    @Environment(\.colorScheme) private var scheme
    func body(content: Content) -> some View {
        if enabled {
            content
                .navigationBarTitleDisplayMode(.inline)
                .toolbarBackground(.hidden, for: .navigationBar)
                .toolbarColorScheme(scheme, for: .navigationBar)
                .modifier(DockHardTopEdge())
                .toolbar {
                    ToolbarItem(placement: .principal) {
                        Color.clear.frame(width: 1, height: 22).accessibilityHidden(true)
                    }
                }
        } else {
            content
        }
    }
}

/// iOS 26: a hard top scroll edge (opaque page colour under the bar).
private struct DockHardTopEdge: ViewModifier {
    func body(content: Content) -> some View {
        if #available(iOS 26.0, *) {
            content.scrollEdgeEffectStyle(.hard, for: .top)
        } else {
            content
        }
    }
}

/// `DockPageOptions.showsBackdrop`: the page's content is clear down to
/// `clearEnd` (the bar, then the band behind the waiting letters) and fades
/// in over `fade` below it, so it never runs under the docked title or the
/// header, and the backdrop runs on under the bar with no edge. Measured from
/// the top of the safe-area-extended frame, like the title layer.
private struct DockBackdropFade: ViewModifier {
    let enabled: Bool
    let clearEnd: CGFloat
    let fade: CGFloat

    func body(content: Content) -> some View {
        if enabled {
            content.mask {
                VStack(spacing: 0) {
                    Color.clear.frame(height: max(0, clearEnd))
                    LinearGradient(colors: [.clear, .black], startPoint: .top, endPoint: .bottom)
                        .frame(height: max(1, fade))
                    Color.black
                }
                .ignoresSafeArea()
            }
        } else {
            content
        }
    }
}

private struct DockScrollMetrics: Equatable {
    var offset: CGFloat
    var range: CGFloat
}

/// Reads the scroll offset and scroll range: `onScrollGeometryChange` on iOS
/// 18+; on iOS 17 the page reports them through preference keys (ScrollView)
/// or `DockScrollRangeProbe` (List) instead.
private struct DockScrollReader: ViewModifier {
    @Binding var offset: CGFloat
    /// How far the page scrolls (content plus insets past the visible height).
    var onRange: (CGFloat) -> Void
    func body(content: Content) -> some View {
        if #available(iOS 18.0, *) {
            content.onScrollGeometryChange(for: DockScrollMetrics.self) { g in
                // The visible rect spans the whole scroll view, inset areas
                // included. containerSize does not always: on iOS 26 it leaves
                // out the bar insets (724 pt container, 874 pt visible on ACI
                // Computers), which made a 150 pt page read as 300 pt.
                DockScrollMetrics(
                    offset: g.contentOffset.y + g.contentInsets.top,
                    range: g.contentSize.height + g.contentInsets.top + g.contentInsets.bottom
                        - g.visibleRect.height)
            } action: { _, new in
                offset = max(0, new.offset)
                onRange(new.range)
            }
        } else {
            content
        }
    }
}

/// iOS 17, List pages: reports the scroll range of the UIScrollView the List
/// draws in. Before iOS 18 SwiftUI has no scroll geometry, and List rows below
/// the screen are not laid out, so a geometry preference cannot see where the
/// content ends. Sits in the List's header row; zero size, no touches.
private struct DockScrollRangeProbe: UIViewRepresentable {
    var onRange: (CGFloat) -> Void

    func makeUIView(context: Context) -> ProbeView {
        let v = ProbeView()
        v.isUserInteractionEnabled = false
        v.isAccessibilityElement = false
        v.onRange = onRange
        return v
    }

    func updateUIView(_ uiView: ProbeView, context: Context) {
        uiView.onRange = onRange
    }

    final class ProbeView: UIView {
        var onRange: ((CGFloat) -> Void)?
        private weak var scrollView: UIScrollView?
        private var observations: [NSKeyValueObservation] = []
        private var last: CGFloat = .nan

        override func didMoveToWindow() {
            super.didMoveToWindow()
            guard window != nil else { return }
            var v = superview
            while let s = v, !(s is UIScrollView) { v = s.superview }
            guard let sv = v as? UIScrollView, sv !== scrollView else { return }
            scrollView = sv
            last = .nan
            observations = [
                sv.observe(\.contentSize, options: [.initial, .new]) { [weak self] _, _ in
                    MainActor.assumeIsolated { self?.report() }
                },
                sv.observe(\.bounds, options: [.new]) { [weak self] _, _ in
                    MainActor.assumeIsolated { self?.report() }
                },
            ]
        }

        private func report() {
            guard let sv = scrollView else { return }
            let inset = sv.adjustedContentInset
            let range = sv.contentSize.height + inset.top + inset.bottom - sv.bounds.height
            guard range != last else { return }
            last = range
            // KVO fires inside UIKit layout, which can be inside a SwiftUI
            // update; hand the value to SwiftUI on the next turn.
            Task { @MainActor [weak self] in self?.onRange?(range) }
        }
    }
}

private struct DockDescriptionModifier: ViewModifier {
    let frame: DockMath.Frame
    func body(content: Content) -> some View {
        content
            .opacity(frame.descOpacity)
            .blur(radius: frame.descBlur)
            .offset(y: frame.descDrift)
            .accessibilityHidden(frame.descOpacity < 0.05)
    }
}

extension View {
    /// Fade, blur and drift for the grey line under a docking title.
    fileprivate func dockDescription(frame: DockMath.Frame) -> some View {
        modifier(DockDescriptionModifier(frame: frame))
    }
}

/// Animates the 7 pt subtitle raise over 0.2 s when `hasSub` changes while docked
/// (Canvas does not interpolate its own inputs; this re-runs the body per frame).
private struct DockRaiseHost<Content: View>: View, @preconcurrency Animatable {
    var raise: CGFloat
    let content: (CGFloat) -> Content
    init(raise: CGFloat, @ViewBuilder content: @escaping (CGFloat) -> Content) {
        self.raise = raise
        self.content = content
    }
    var animatableData: CGFloat {
        get { raise }
        set { raise = newValue }
    }
    var body: some View { content(raise) }
}

/// Reads the trailing edge of the nav bar's leading control (system back
/// button, a leading Close or menu item) so the docked title can start 12 pt
/// after it (A1, D2). 0 when the bar has none. Zero size, no touches. See
/// handoffs/dock-leading-2026-11-28/SPIKE-ios.md.
private struct DockLeadProbe: UIViewRepresentable {
    var onChange: (CGFloat) -> Void
    /// Width of the trailing items from the bar's trailing edge (0 = none).
    var onTrailing: (CGFloat) -> Void = { _ in }
    /// The bar's top edge in window y (FEEDBACK 53).
    var onBarTop: (CGFloat) -> Void = { _ in }

    func makeUIView(context: Context) -> ProbeView {
        let v = ProbeView()
        v.isUserInteractionEnabled = false
        v.isAccessibilityElement = false
        v.onChange = onChange
        v.onTrailing = onTrailing
        v.onBarTop = onBarTop
        return v
    }
    func updateUIView(_ uiView: ProbeView, context: Context) {
        uiView.onChange = onChange
        uiView.onTrailing = onTrailing
        uiView.onBarTop = onBarTop
        uiView.schedule()
    }

    final class ProbeView: UIView {
        var onChange: ((CGFloat) -> Void)?
        var onTrailing: ((CGFloat) -> Void)?
        var onBarTop: ((CGFloat) -> Void)?
        private var lastBarTop: CGFloat = -1
        private var last: CGFloat = -1
        private var lastTrail: CGFloat = -1
        private var pending = 0

        override func didMoveToWindow() {
            super.didMoveToWindow()
            schedule()
        }

        /// A push animates the bar, so measure again after it settles.
        func schedule() {
            guard window != nil else { return }
            pending += 1
            for delay in [0.0, 0.1, 0.45, 0.9] {
                DispatchQueue.main.asyncAfter(deadline: .now() + delay) { [weak self] in
                    self?.measure()
                }
            }
        }

        /// Trailing edge of the iOS 26 glass back button: 16 pt inset + 44 pt circle.
        static let fallbackLeadEnd: CGFloat = 60

        private func navController() -> UINavigationController? {
            var r: UIResponder? = self
            while let n = r {
                if let vc = n as? UIViewController, let nav = vc.navigationController { return nav }
                r = n.next
            }
            return nil
        }

        private func navBar() -> UINavigationBar? {
            var r: UIResponder? = self
            while let n = r {
                if let vc = n as? UIViewController, let bar = vc.navigationController?.navigationBar { return bar }
                r = n.next
            }
            return nil
        }

        private func measure() {
            guard window != nil, let bar = navBar() else { return }
            // The bar's top in window y: its controls sit in the 44 pt row there.
            // A hidden bar (a screen's top search hides it) has no top to
            // measure: report -infinity so the title falls back to the safe
            // area and starts at the content's top, not at a stale bar
            // position (FEEDBACK 63, title over content with search open).
            let barShown = !bar.isHidden && bar.window != nil && bar.alpha > 0.01
            let barTop: CGFloat = barShown ? (bar.convert(bar.bounds, to: nil).minY * 2).rounded() / 2 : -.infinity
            if barTop != lastBarTop {
                lastBarTop = barTop
                onBarTop?(barTop)
            }
            var edge: CGFloat = 0
            // Leftmost x of the trailing controls, in this view's x.
            var trailStart: CGFloat = .infinity
            func scan(_ v: UIView) {
                for s in v.subviews {
                    let name = String(describing: type(of: s))
                    let isControl = name.contains("BarButton") || name.contains("BackButton")
                        || name.contains("BackIndicator")
                    if isControl, !s.isHidden, s.alpha > 0.01, s.bounds.width > 1 {
                        let r = s.convert(s.bounds, to: bar)
                        // Leading side only; the centred principal placeholder and trailing items are ignored.
                        if r.minX < bar.bounds.width / 3, r.maxX < bar.bounds.width * 0.6 {
                            let mx = convert(s.convert(CGPoint(x: s.bounds.maxX, y: 0), to: nil), from: nil).x
                            edge = max(edge, mx)
                        } else if r.minX > bar.bounds.width * 0.4 {
                            let mn = convert(s.convert(CGPoint(x: s.bounds.minX, y: 0), to: nil), from: nil).x
                            trailStart = min(trailStart, mn)
                        }
                    } else {
                        scan(s)
                    }
                }
            }
            scan(bar)
            // Fallback through public API when the class-name scan finds nothing
            // (UIKit renames its private bar views between releases): a back
            // button or leading items exist, so dock after the iOS 26 glass
            // back circle (16 inset + 44 wide) instead of under it.
            if edge == 0, let nav = navController(), let item = nav.topViewController?.navigationItem {
                let hasBack = nav.viewControllers.count > 1 && !item.hidesBackButton
                let hasLeading = !(item.leftBarButtonItems ?? []).isEmpty
                if hasBack || hasLeading { edge = Self.fallbackLeadEnd }
            }
            // Trailing items: what the docked title keeps clear of (batch 2).
            // No control found but the bar has trailing items: assume a
            // two-icon capsule (the common header) rather than none.
            var trail: CGFloat = trailStart.isFinite ? max(0, bounds.width - trailStart) : 0
            if trail == 0, let item = navController()?.topViewController?.navigationItem,
               !(item.rightBarButtonItems ?? []).isEmpty {
                trail = 16 + 2 * 42 + 6
            }
            let t = trail.rounded()
            if t != lastTrail {
                lastTrail = t
                onTrailing?(t)
            }
            let v = edge.rounded()
            guard v != last else { return }
            last = v
            onChange?(v)
        }
    }
}


/// Reads the window's top safe-area inset for `.overlayBelowStatusBar`
/// from UIKit, outside any SwiftUI update, and hands it over on the next
/// turn. `lastTop` keeps the last value so the next page that opens is right
/// on its first frame. Zero size, no touches.
struct DockWindowSafeTopProbe: UIViewRepresentable {
    var onChange: (CGFloat) -> Void

    /// The last inset any page measured (0 before the first one).
    @MainActor static var lastTop: CGFloat = 0

    func makeUIView(context: Context) -> ProbeView {
        let v = ProbeView()
        v.isUserInteractionEnabled = false
        v.isAccessibilityElement = false
        v.onChange = onChange
        return v
    }

    func updateUIView(_ uiView: ProbeView, context: Context) {
        uiView.onChange = onChange
    }

    final class ProbeView: UIView {
        var onChange: ((CGFloat) -> Void)?
        private var last: CGFloat = .nan

        override func didMoveToWindow() {
            super.didMoveToWindow()
            report()
        }

        override func safeAreaInsetsDidChange() {
            super.safeAreaInsetsDidChange()
            report()
        }

        override func layoutSubviews() {
            super.layoutSubviews()
            report()
        }

        private func report() {
            guard let window else { return }
            let top = window.safeAreaInsets.top
            guard top != last else { return }
            last = top
            DockWindowSafeTopProbe.lastTop = top
            // UIKit can call these inside a SwiftUI commit; set state next turn.
            Task { @MainActor [weak self] in self?.onChange?(top) }
        }
    }
}

/// Inset-grouped (a former Form) or plain list style; a ternary can't mix the
/// two ListStyle types.
private struct DockListStyle: ViewModifier {
    let grouped: Bool
    func body(content: Content) -> some View {
        if grouped {
            content.listStyle(.insetGrouped)
        } else {
            content.listStyle(.plain)
        }
    }
}

// MARK: - Pinned tab row (Catalog tabs, Projects scope)

/// A tab row in a `LazyVStack(pinnedViews: [.sectionHeaders])` section header
/// pins under the docked title once the page scrolls past it (the MCP Apps
/// pattern). These keys tell the screen whether it is pinned right now: the
/// row's rest spot (a zero-height view just above the section) against the
/// header's drawn top. Picking a tab while pinned scrolls back to the rest
/// spot so the new tab shows from its start with the row still pinned.
private struct PinRestTopKey: PreferenceKey {
    static let defaultValue: CGFloat? = nil
    static func reduce(value: inout CGFloat?, nextValue: () -> CGFloat?) { value = nextValue() ?? value }
}

private struct PinHeaderTopKey: PreferenceKey {
    static let defaultValue: CGFloat? = nil
    static func reduce(value: inout CGFloat?, nextValue: () -> CGFloat?) { value = nextValue() ?? value }
}

extension View {
    /// Marks the spot the pinned row rests in (put it right above the section).
    func pinnedRowRest() -> some View {
        background(GeometryReader { g in
            Color.clear.preference(key: PinRestTopKey.self, value: g.frame(in: .global).minY)
        })
    }

    /// Marks the pinned section header itself.
    func pinnedRowHeader() -> some View {
        background(GeometryReader { g in
            Color.clear.preference(key: PinHeaderTopKey.self, value: g.frame(in: .global).minY)
        })
    }

    /// Reports whether the row is pinned (the header drawn below its rest spot).
    func onPinnedRowChange(_ pinned: Binding<Bool>) -> some View {
        modifier(PinnedRowWatch(pinned: pinned))
    }
}

private struct PinnedRowWatch: ViewModifier {
    @Binding var pinned: Bool
    @State private var rest: CGFloat?
    @State private var header: CGFloat?

    func body(content: Content) -> some View {
        content
            .onPreferenceChange(PinRestTopKey.self) { rest = $0; update() }
            .onPreferenceChange(PinHeaderTopKey.self) { header = $0; update() }
    }

    private func update() {
        guard let rest, let header else { return }
        let now = header > rest + 1
        if now != pinned { pinned = now }
    }
}

/// Enough room under a tab picked while pinned for the row to stay pinned
/// when that tab is short (a page's worth; the docking room covers the rest).
enum PinnedRow {
    static let pickedMinHeight: CGFloat = 900
    /// Scroll past the row's rest spot so the title finishes docking (the dock
    /// distance less what the pinned row already scrolled), as a UnitPoint.
    @MainActor static var jumpAnchor: UnitPoint {
        UnitPoint(x: 0, y: -150 / max(1, UIScreen.main.bounds.height))
    }
}
