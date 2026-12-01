import SwiftUI

/// Projects hero A-H, "Start a project" (design hybrids 2026-12-01, mockup A.jsx).
///
/// Beat 1 (0 to 1.6 s): the A:// cells spring into a pixel folder (spring
/// 180/20) while Files, Chats, Tasks and Artifacts fly in and land under it.
/// Beat 2 (2.4 s): the folder shrinks into the header and each part chip
/// stretches into its row. Beat 3: the prompt types project ideas and the
/// folder tab takes the typed name; this is the resting state. Start makes the
/// project through the page's existing create path (`onStart`). Reduce Motion
/// shows beat 3 only, with the first idea typed in.
///
/// "Start from a template" shows the 5 real built-in pad templates
/// (`PadTemplate.builtIns`); a tap puts the template's name in the field.
struct MakeAProjectHero: View {
    let busy: Bool
    /// The name, and the built-in pad template id when one was picked.
    let onStart: (String, String?) -> Void

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @FocusState private var focused: Bool
    @Namespace private var ns
    @State private var live = false
    @State private var own: String? = nil
    @State private var typed = ""
    @State private var pickedTemplate: String? = nil

    private static let ideas = [
        "Launch the new pricing page by Friday",
        "Research local models for the phone app",
        "Client work: rebuild the booking site",
        "Build a weekly report bot",
    ]
    private static let parts: [(name: String, icon: String, empty: String)] = [
        ("Files", "doc.text", "No files yet"),
        ("Chats", "bubble.left.and.bubble.right", "No chats yet"),
        ("Tasks", "checklist", "No tasks yet"),
        ("Artifacts", "square.on.circle", "No artifacts yet"),
    ]
    /// Chip start offsets before they land (A.jsx `from`).
    private static let from: [CGSize] = [
        CGSize(width: -160, height: -40), CGSize(width: 160, height: -40),
        CGSize(width: -160, height: 50), CGSize(width: 160, height: 50),
    ]
    private static let modeDefault = ["research": "Chat", "build": "Code", "client": "Design", "launchpad": "Bots"]

    private var name: String { own ?? typed }

    var body: some View {
        VStack(alignment: .leading, spacing: 20) {
            card
            templates
        }
        .task(id: reduceMotion) { await runSequence() }
        .task(id: live && own == nil && !reduceMotion) { await typeLoop() }
    }

    // MARK: Card

    private var card: some View {
        VStack(alignment: .leading, spacing: 0) {
            if live { liveBody } else { stage }
        }
        .padding(16)
        .frame(maxWidth: .infinity)
        .background(live ? Color.clear : Color("FillNeutral"))
        .clipShape(RoundedRectangle(cornerRadius: 18, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 18, style: .continuous).stroke(Color("BorderStrong"), lineWidth: live ? 1 : 0))
    }

    /// Beat 1: folder, then the parts flying in under it.
    private var stage: some View {
        VStack(spacing: 16) {
            HeroPixelMorph(cells: Self.folder, coreTo: (7, 4), cols: 15, rows: 8, dy: 2, reduce: reduceMotion)
                .frame(width: 120, height: 64)
                .matchedGeometryEffect(id: "folder", in: ns)
            FlowRow(spacing: 8) {
                ForEach(Array(Self.parts.enumerated()), id: \.offset) { i, part in
                    PartChip(name: part.name, icon: part.icon)
                        .matchedGeometryEffect(id: "part-" + part.name, in: ns)
                        .modifier(FlyIn(from: Self.from[i], rotate: i % 2 == 0 ? -8 : 8, delay: 1.0 + Double(i) * 0.12, reduce: reduceMotion))
                }
            }
            Text("Start a project")
                .font(.system(size: 17, weight: .semibold))
                .foregroundColor(Color("TextPrimary"))
                .matchedGeometryEffect(id: "title", in: ns)
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, 8)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Start a project: Files, Chats, Tasks and Artifacts in one folder")
    }

    /// Beat 3 (resting state): header, name field, live preview.
    private var liveBody: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack(spacing: 12) {
                HeroPixelMorph(cells: Self.folder, coreTo: (7, 4), cols: 15, rows: 8, dy: 2, reduce: true)
                    .frame(width: 64, height: 34)
                    .matchedGeometryEffect(id: "folder", in: ns)
                VStack(alignment: .leading, spacing: 2) {
                    Text("Start a project")
                        .font(.system(size: 17, weight: .semibold))
                        .foregroundColor(Color("TextPrimary"))
                        .matchedGeometryEffect(id: "title", in: ns)
                    Text("One folder for its files, chats, tasks and artifacts.")
                        .font(.system(size: 12.5))
                        .foregroundColor(Color("TextSecondary"))
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            promptRow
            preview
        }
    }

    private var promptRow: some View {
        HStack(spacing: 8) {
            TextField("Project name", text: Binding(get: { name }, set: { own = $0; pickedTemplate = nil }))
                .font(.system(size: 14))
                .foregroundColor(Color("TextPrimary"))
                .focused($focused)
                .submitLabel(.go)
                .onSubmit(start)
                .padding(.horizontal, 12)
                .frame(minHeight: 40)
                .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).stroke(focused ? Color("BorderStrong") : Color("BorderSubtle"), lineWidth: 1))
                .accessibilityLabel("Project name")
            Button(action: start) {
                Group {
                    if busy { ProgressView().controlSize(.small).tint(Color("BgPanel")) } else { Text("Start") }
                }
                .font(.system(size: 14, weight: .medium))
                .foregroundColor(Color("BgPanel"))
                .padding(.horizontal, 18)
                .frame(minHeight: 40)
                .background(RoundedRectangle(cornerRadius: 10, style: .continuous).fill(Color("TextPrimary")))
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .disabled(busy || name.trimmingCharacters(in: .whitespaces).isEmpty)
            .accessibilityHint("Creates the project")
        }
    }

    private var preview: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 8) {
                HeroPixelMorph(cells: [], coreTo: (2, 2), cols: 15, rows: 5, dy: 0, reduce: true, staticMark: true)
                    .frame(width: 27, height: 9)
                (Text(name.isEmpty ? " " : name) + Text(reduceMotion ? "" : "|").foregroundColor(Color("TextTertiary")))
                    .font(.system(size: 12, weight: .medium))
                    .foregroundColor(Color("TextPrimary"))
                    .lineLimit(1)
            }
            .padding(.horizontal, 12).padding(.vertical, 6)
            .background(UnevenRoundedRectangle(topLeadingRadius: 12, topTrailingRadius: 12).fill(Color("FillNeutral")))
            .containerRelativeFrame(.horizontal) { w, _ in w * 0.55 }
            VStack(spacing: 6) {
                ForEach(Array(Self.parts.enumerated()), id: \.offset) { i, part in
                    HStack(spacing: 8) {
                        Image(systemName: part.icon).font(.system(size: 13)).foregroundColor(Color("TextPrimary"))
                        Text(part.name).font(.system(size: 13, weight: .medium)).foregroundColor(Color("TextPrimary"))
                        Spacer(minLength: 4)
                        Text(part.empty).font(.system(size: 11.5)).foregroundColor(Color("TextTertiary"))
                    }
                    .padding(.horizontal, 12).padding(.vertical, 9)
                    .background(RoundedRectangle(cornerRadius: 8, style: .continuous).fill(Color("BgPanel")))
                    .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
                    .matchedGeometryEffect(id: "part-" + part.name, in: ns)
                    .modifier(SlideIn(delay: 0.4 + Double(i) * 0.12, reduce: reduceMotion))
                }
            }
            .padding(8)
            .background(UnevenRoundedRectangle(topLeadingRadius: 0, bottomLeadingRadius: 12, bottomTrailingRadius: 12, topTrailingRadius: 12).fill(Color("FillNeutral")))
        }
        .accessibilityElement(children: .combine)
        .accessibilityLabel("Preview: \(name), with Files, Chats, Tasks and Artifacts")
    }

    private func start() {
        let value = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !busy, !value.isEmpty else { return }
        Haptics.light()
        focused = false
        onStart(value, pickedTemplate)
    }

    // MARK: Sequence

    private func runSequence() async {
        if reduceMotion {
            live = true
            typed = Self.ideas[0]
            return
        }
        guard !live else { return }
        try? await Task.sleep(nanoseconds: 2_400_000_000)
        if Task.isCancelled { return }
        withAnimation(.spring(response: 0.45, dampingFraction: 0.9)) { live = true }
    }

    /// useTypeLoop: 38 ms a letter, hold 1.8 s, delete at 14 ms, 350 ms between ideas.
    private func typeLoop() async {
        if reduceMotion { typed = Self.ideas[0]; return }
        guard live, own == nil else { return }
        try? await Task.sleep(nanoseconds: 700_000_000)
        var idea = 0
        while !Task.isCancelled {
            let text = Array(Self.ideas[idea % Self.ideas.count])
            for n in 1...text.count {
                if Task.isCancelled { return }
                typed = String(text[0..<n])
                try? await Task.sleep(nanoseconds: 38_000_000)
            }
            try? await Task.sleep(nanoseconds: 1_800_000_000)
            for n in stride(from: text.count - 1, through: 0, by: -1) {
                if Task.isCancelled { return }
                typed = String(text[0..<n])
                try? await Task.sleep(nanoseconds: 14_000_000)
            }
            try? await Task.sleep(nanoseconds: 350_000_000)
            idea += 1
        }
    }

    // MARK: Templates

    private var templates: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("Start from a template")
                .font(.system(size: 12, weight: .medium))
                .foregroundColor(Color("TextTertiary"))
            LazyVGrid(columns: [GridItem(.flexible(), spacing: 12), GridItem(.flexible(), spacing: 12)], spacing: 12) {
                ForEach(Array(PadTemplate.builtIns.enumerated()), id: \.element.id) { i, tpl in
                    templateCard(tpl, index: i)
                }
            }
        }
    }

    private func templateCard(_ tpl: PadTemplate, index: Int) -> some View {
        let picked = pickedTemplate == tpl.id
        let mode = Self.modeDefault[tpl.id].map { " · \($0) default" } ?? ""
        return Button {
            Haptics.light()
            pickedTemplate = tpl.id
            own = tpl.name
        } label: {
            VStack(alignment: .leading, spacing: 8) {
                PadMini(tiles: tpl.tiles, delay: 0.9 + Double(index) * 0.08, reduce: reduceMotion)
                VStack(alignment: .leading, spacing: 2) {
                    Text(tpl.name).font(.system(size: 13, weight: .medium)).foregroundColor(Color("TextPrimary"))
                    Text(tpl.blurb ?? "").font(.system(size: 11.5)).foregroundColor(Color("TextSecondary"))
                        .multilineTextAlignment(.leading).fixedSize(horizontal: false, vertical: true)
                    Text("\(tpl.tiles.count) tiles\(mode)").font(.system(size: 11)).foregroundColor(Color("TextTertiary")).padding(.top, 2)
                }
                .padding(.horizontal, 4)
                Spacer(minLength: 0)
            }
            .padding(8)
            .frame(maxWidth: .infinity, minHeight: 150, alignment: .topLeading)
            .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(picked ? Color("TextPrimary") : Color("BorderStrong"), lineWidth: picked ? 1.5 : 1))
            .contentShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(tpl.name) template, \(tpl.blurb ?? ""), \(tpl.tiles.count) tiles")
        .accessibilityHint("Puts the template name in the project field")
        .accessibilityAddTraits(picked ? [.isButton, .isSelected] : .isButton)
    }

    /// Folder outline on the pixel grid (cols 2-12, rows 0-7), as in A.jsx FOLDER.
    static let folder: [(Int, Int)] = {
        var c: [(Int, Int)] = [(2, 0), (3, 0), (4, 0), (5, 0)]
        c += (2...12).map { ($0, 1) }
        for y in 2...6 { c += [(2, y), (12, y)] }
        c += (4...10).map { ($0, 3) }
        c += (2...12).map { ($0, 7) }
        return c
    }()
}

extension ProjectPadStore {
    /// Web `padFromTemplate` + the hero's seed: writes the built-in template as
    /// this device's pad for a new project (same key the pad store reads first;
    /// the runtime syncs it on the pad's first save).
    @MainActor
    static func seedPad(templateId: String, projectId: String, defaults: UserDefaults = .standard) {
        guard let tpl = PadTemplate.builtIn(id: templateId) else { return }
        var data = PadData.empty
        if !tpl.actions.isEmpty { data.actions = tpl.actions }
        let pad = ProjectPad(view: .pad, layout: .pad, colors: "quiet", hidden: [], template: tpl.id, tiles: tpl.tiles,
                             data: data, updatedAt: Int64(Date().timeIntervalSince1970 * 1000))
        let scope = scope(mode: "cowork", id: projectId)
        if let encoded = try? JSONEncoder().encode(pad) { defaults.set(encoded, forKey: localPrefix + scope) }
    }
}

// MARK: - Pieces

private struct PartChip: View {
    let name: String
    let icon: String
    var body: some View {
        HStack(spacing: 6) {
            Image(systemName: icon).font(.system(size: 12))
            Text(name).font(.system(size: 12, weight: .medium))
        }
        .foregroundColor(Color("TextPrimary"))
        .padding(.horizontal, 10).padding(.vertical, 5)
        .background(Capsule().fill(Color("BgPanel")))
        .overlay(Capsule().stroke(Color("BorderStrong"), lineWidth: 1))
    }
}

/// Spring 180/20 from an offset, rotated and shrunk, to rest.
private struct FlyIn: ViewModifier {
    let from: CGSize
    let rotate: Double
    let delay: Double
    let reduce: Bool
    @State private var landed = false
    func body(content: Content) -> some View {
        content
            .offset(landed || reduce ? .zero : from)
            .rotationEffect(.degrees(landed || reduce ? 0 : rotate))
            .opacity(landed || reduce ? 1 : 0)
            .onAppear {
                guard !reduce else { return }
                withAnimation(HeroMotion.spring.delay(delay)) { landed = true }
            }
    }
}

/// Rows slide in from the right (ease-out .16,1,.3,1, 0.45 s).
private struct SlideIn: ViewModifier {
    let delay: Double
    let reduce: Bool
    @State private var shown = false
    func body(content: Content) -> some View {
        content
            .offset(x: shown || reduce ? 0 : 24)
            .opacity(shown || reduce ? 1 : 0)
            .onAppear {
                guard !reduce else { return }
                withAnimation(HeroMotion.ease(0.45).delay(delay)) { shown = true }
            }
    }
}

/// A template's real tiles on the 4-column grid, popping in (A.jsx PadMini).
private struct PadMini: View {
    let tiles: [PadTile]
    let delay: Double
    let reduce: Bool
    @State private var shown = false

    private static let rowHeight: CGFloat = 12
    private static let gap: CGFloat = 4

    /// CSS "sparse" auto-placement on 4 columns.
    private var placed: [(col: Int, row: Int, w: Int, h: Int)] {
        var used = Set<Int>()
        var cursor = 0
        var out: [(Int, Int, Int, Int)] = []
        for tile in tiles {
            let (w, h) = tile.size.span
            var pos = cursor
            while true {
                let c = pos % 4, r = pos / 4
                if c + w <= 4, (0..<h).allSatisfy({ dr in (0..<w).allSatisfy { !used.contains((r + dr) * 4 + c + $0) } }) {
                    for dr in 0..<h { for dc in 0..<w { used.insert((r + dr) * 4 + c + dc) } }
                    out.append((c, r, w, h))
                    cursor = pos
                    break
                }
                pos += 1
            }
        }
        return out
    }

    var body: some View {
        GeometryReader { geo in
            let layout = placed
            let cell = (geo.size.width - 16 - Self.gap * 3) / 4
            ZStack(alignment: .topLeading) {
                ForEach(Array(layout.enumerated()), id: \.offset) { i, p in
                    RoundedRectangle(cornerRadius: 4, style: .continuous)
                        .fill(Color("BgPanel"))
                        .overlay(RoundedRectangle(cornerRadius: 4, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
                        .frame(width: cell * CGFloat(p.w) + Self.gap * CGFloat(p.w - 1),
                               height: Self.rowHeight * CGFloat(p.h) + Self.gap * CGFloat(p.h - 1))
                        .offset(x: CGFloat(p.col) * (cell + Self.gap), y: CGFloat(p.row) * (Self.rowHeight + Self.gap))
                        .scaleEffect(shown || reduce ? 1 : 0.85)
                        .opacity(shown || reduce ? 1 : 0)
                        .animation(reduce ? nil : HeroMotion.ease(0.3).delay(delay + Double(i) * 0.06), value: shown)
                }
            }
            .padding(8)
        }
        .frame(height: Self.height(for: tiles))
        .background(RoundedRectangle(cornerRadius: 8, style: .continuous).fill(Color("FillNeutral")))
        .accessibilityHidden(true)
        .onAppear { shown = true }
    }

    private static func height(for tiles: [PadTile]) -> CGFloat {
        var used = Set<Int>(); var cursor = 0; var rows = 0
        for tile in tiles {
            let (w, h) = tile.size.span
            var pos = cursor
            while true {
                let c = pos % 4, r = pos / 4
                if c + w <= 4, (0..<h).allSatisfy({ dr in (0..<w).allSatisfy { !used.contains((r + dr) * 4 + c + $0) } }) {
                    for dr in 0..<h { for dc in 0..<w { used.insert((r + dr) * 4 + c + dc) } }
                    rows = max(rows, r + h); cursor = pos; break
                }
                pos += 1
            }
        }
        return CGFloat(rows) * rowHeight + CGFloat(max(rows - 1, 0)) * gap + 16
    }
}

/// Wrapping row for the part chips.
private struct FlowRow: Layout {
    var spacing: CGFloat = 8
    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        arrange(subviews, width: proposal.width ?? 320).size
    }
    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let a = arrange(subviews, width: bounds.width)
        for (i, f) in a.frames.enumerated() {
            subviews[i].place(at: CGPoint(x: bounds.minX + f.minX, y: bounds.minY + f.minY), proposal: ProposedViewSize(f.size))
        }
    }
    private func arrange(_ subviews: Subviews, width: CGFloat) -> (frames: [CGRect], size: CGSize) {
        var rows: [[(Int, CGSize)]] = [[]]
        var x: CGFloat = 0
        for (i, s) in subviews.enumerated() {
            let size = s.sizeThatFits(.unspecified)
            if x + size.width > width, !rows[rows.count - 1].isEmpty { rows.append([]); x = 0 }
            rows[rows.count - 1].append((i, size)); x += size.width + spacing
        }
        var frames = [CGRect](repeating: .zero, count: subviews.count)
        var y: CGFloat = 0
        for row in rows {
            let rowW = row.reduce(0) { $0 + $1.1.width } + spacing * CGFloat(max(row.count - 1, 0))
            var cx = max((width - rowW) / 2, 0)
            let h = row.map { $0.1.height }.max() ?? 0
            for (i, size) in row { frames[i] = CGRect(x: cx, y: y, width: size.width, height: size.height); cx += size.width + spacing }
            y += h + spacing
        }
        return (frames, CGSize(width: width, height: max(y - spacing, 0)))
    }
}

// MARK: - Shared hero pieces (also used by AutomateTaskHero)

enum HeroMotion {
    /// common.jsx SPRING (stiffness 180, damping 20, mass 1).
    static let spring = Animation.interpolatingSpring(mass: 1, stiffness: 180, damping: 20)
    /// common.jsx EASE [0.16, 1, 0.3, 1].
    static func ease(_ duration: Double) -> Animation { .timingCurve(0.16, 1, 0.3, 1, duration: duration) }

    /// The A:// mark's 23 cells (common.jsx MARK_CELLS); the coral core starts at (2, 2).
    static let markCells: [(Int, Int)] = [(2, 0), (1, 1), (3, 1), (0, 2), (1, 2), (3, 2), (4, 2), (0, 3), (4, 3), (0, 4), (4, 4), (6, 1), (6, 3), (8, 3), (8, 4), (9, 2), (10, 0), (10, 1), (12, 3), (12, 4), (13, 2), (14, 0), (14, 1)]
    static let core: (Int, Int) = (2, 2)
}

/// common.jsx MarkMorph: the mark's cells spring (stagger 12 ms) onto `cells`;
/// extra target cells fade in after; the coral core lands on `coreTo`.
struct HeroPixelMorph: View {
    let cells: [(Int, Int)]
    let coreTo: (Int, Int)
    var cols = 15
    var rows = 9
    var dy = 2
    var reduce = false
    /// Draw the mark itself (no morph), for small glyphs.
    var staticMark = false
    var delay = 0.25

    @State private var landed = false
    private static let cell: CGFloat = 10
    private static let block: CGFloat = 8.5
    private static let off: CGFloat = 0.75

    var body: some View {
        GeometryReader { geo in
            let s = geo.size.width / (CGFloat(cols) * Self.cell)
            ZStack(alignment: .topLeading) {
                if staticMark {
                    ForEach(Array(HeroMotion.markCells.enumerated()), id: \.offset) { _, c in
                        block(c.0, c.1, s, Color("TextPrimary"))
                    }
                    block(HeroMotion.core.0, HeroMotion.core.1, s, PolishTokens.coral)
                } else {
                    let from = HeroMotion.markCells.map { ($0.0, $0.1 + dy) }
                    let n = min(from.count, cells.count)
                    ForEach(Array(cells.enumerated()), id: \.offset) { i, t in
                        if i < n {
                            let pos = landed || reduce ? t : from[i]
                            block(pos.0, pos.1, s, Color("TextPrimary"))
                                .animation(reduce ? nil : HeroMotion.spring.delay(delay + Double(i) * 0.012), value: landed)
                        } else {
                            block(t.0, t.1, s, Color("TextPrimary"))
                                .scaleEffect(landed || reduce ? 1 : 0.4, anchor: .center)
                                .opacity(landed || reduce ? 1 : 0)
                                .animation(reduce ? nil : HeroMotion.ease(0.3).delay(delay + 0.55 + Double(i - n) * 0.02), value: landed)
                        }
                    }
                    let corePos = landed || reduce ? coreTo : (HeroMotion.core.0, HeroMotion.core.1 + dy)
                    block(corePos.0, corePos.1, s, PolishTokens.coral)
                        .animation(reduce ? nil : HeroMotion.spring.delay(delay), value: landed)
                }
            }
        }
        .aspectRatio(CGFloat(cols) / CGFloat(rows), contentMode: .fit)
        .accessibilityHidden(true)
        .onAppear { landed = true }
    }

    private func block(_ x: Int, _ y: Int, _ s: CGFloat, _ color: Color) -> some View {
        RoundedRectangle(cornerRadius: 1.5 * s, style: .continuous)
            .fill(color)
            .frame(width: Self.block * s, height: Self.block * s)
            .offset(x: (CGFloat(x) * Self.cell + Self.off) * s, y: (CGFloat(y) * Self.cell + Self.off) * s)
    }
}
