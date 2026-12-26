import SwiftUI

/// Artifacts › "Make an app" (FEEDBACK 71; Desktop mockup panel G,
/// handoffs/desktop-ui-feedback-2026-11-29/page-real.md "Make an app" after).
///
/// The hero: the A:// mark's blocks fly into an app window (about 1.2 s
/// spring), the prompt types a sample idea, Build presses, the window
/// shimmers while "Gizzi is building…", then the finished app appears. The
/// ideas loop (Flashcards, Budget, Quiz, Customer FAQ). Typing in the field,
/// or picking a template, stops the demo. Build starts App mode with the
/// prompt (`onBuild`, the Artifacts page's existing app launch).
///
/// Under it, "Start from a template": All · Everyday · Learning · Business ·
/// Fun, one card per AppTemplates row with a live mini preview. A tap fills
/// the prompt. Reduce Motion shows every final frame, nothing moves.
struct MakeAnAppView: View {
    let busy: Bool
    let onBuild: (String) -> Void

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @FocusState private var focused: Bool
    @State private var text = ""
    @State private var pickedTemplate: String?
    @State private var category: AppTemplate.Category?

    // Demo state.
    @State private var assembled = false
    @State private var chromeOn = false
    @State private var ideaIndex = 0
    @State private var typed = ""
    @State private var buildPressed = false
    @State private var stage: StageContent = .empty

    enum StageContent: Equatable {
        case empty, building, app(String)
    }

    /// The demo pauses while the person is typing or has picked a template.
    private var demoPaused: Bool { focused || !text.isEmpty || pickedTemplate != nil }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            hero
            templates
        }
    }

    // MARK: Hero

    private var hero: some View {
        VStack(alignment: .leading, spacing: 12) {
            VStack(alignment: .leading, spacing: 3) {
                Text("Make an app")
                    .font(.system(size: 20, weight: .semibold))
                    .foregroundColor(Color("TextPrimary"))
                Text("Describe it. Gizzi builds a working app you can use and share.")
                    .font(.system(size: 13))
                    .foregroundColor(Color("TextSecondary"))
                    .fixedSize(horizontal: false, vertical: true)
            }
            AppBuildStage(assembled: assembled, chromeOn: chromeOn, content: stageContent, address: stageAddress)
                .frame(height: 176)
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(stageAccessibilityLabel)
            promptField
        }
        .padding(14)
        .background(Color("BgPanel"))
        .clipShape(RoundedRectangle(cornerRadius: 18, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 18, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
        .task(id: reduceMotion) { await runDemo() }
    }

    /// A picked template shows its own finished app; otherwise the demo's stage.
    private var stageContent: StageContent {
        if let pickedTemplate { return .app(pickedTemplate) }
        return stage
    }

    private var stageAddress: String {
        if let pickedTemplate { return "\(pickedTemplate).app" }
        return AppTemplates.heroIdeas[ideaIndex % AppTemplates.heroIdeas.count].address
    }

    private var stageAccessibilityLabel: String {
        switch stageContent {
        case .empty: return "App preview"
        case .building: return "App preview: Gizzi is building"
        case .app(let id): return "App preview: \(AppTemplates.template(id: id)?.name ?? "your app")"
        }
    }

    private var promptField: some View {
        HStack(spacing: 8) {
            ZStack(alignment: .leading) {
                if text.isEmpty && !focused {
                    // The demo's typed idea, drawn over the empty field.
                    HStack(spacing: 1) {
                        Text(typed)
                            .font(.system(size: 15))
                            .foregroundColor(Color("TextPrimary"))
                            .lineLimit(1)
                        Capsule().fill(Color("TextPrimary")).frame(width: 1.5, height: 17)
                            .opacity(typed.isEmpty ? 0.5 : 1)
                    }
                    .accessibilityHidden(true)
                    .allowsHitTesting(false)
                }
                TextField(focused ? "Describe your app" : "", text: $text, axis: .vertical)
                    .font(.system(size: 15))
                    .foregroundColor(Color("TextPrimary"))
                    .lineLimit(1...3)
                    .focused($focused)
                    .submitLabel(.go)
                    .onChange(of: text) { _, new in
                        // Vertical fields take Return as a newline: treat it as Build.
                        if new.contains("\n") {
                            text = new.replacingOccurrences(of: "\n", with: "")
                            build()
                        } else if new.isEmpty {
                            pickedTemplate = nil
                        }
                    }
                    .accessibilityLabel("Describe your app")
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            Button(action: build) {
                HStack(spacing: 4) {
                    if busy {
                        ProgressView().controlSize(.small).tint(Color("BgPanel"))
                    } else {
                        Text("Build")
                        Image(systemName: "arrow.right").font(.system(size: 12, weight: .semibold))
                    }
                }
                .font(.system(size: 14, weight: .semibold))
                .foregroundColor(Color("BgPanel"))
                .padding(.horizontal, 14)
                .frame(minWidth: 76, minHeight: 36)
                .background(Capsule().fill(Color("TextPrimary")))
                .scaleEffect(buildPressed ? PolishTokens.pressPill : 1)
                .contentShape(Capsule())
            }
            .buttonStyle(MakeAppPressStyle())
            .disabled(busy)
            .accessibilityLabel("Build")
            .accessibilityHint("Starts an app from your description")
        }
        .padding(.leading, 14)
        .padding(.trailing, 5)
        .padding(.vertical, 5)
        .frame(minHeight: 46)
        .background(RoundedRectangle(cornerRadius: 23, style: .continuous).fill(Color("BgPrimary")))
        .overlay(RoundedRectangle(cornerRadius: 23, style: .continuous).stroke(focused ? Color("BorderStrong") : Color("BorderSubtle"), lineWidth: 1))
        .contentShape(RoundedRectangle(cornerRadius: 23, style: .continuous))
        .onTapGesture { focused = true }
    }

    /// The field's text; else the picked template's prompt; else the idea the
    /// demo is showing (it is on screen in the field).
    private func build() {
        guard !busy else { return }
        let typedText = text.trimmingCharacters(in: .whitespacesAndNewlines)
        let prompt: String
        if !typedText.isEmpty {
            prompt = typedText
        } else if let id = pickedTemplate, let template = AppTemplates.template(id: id) {
            prompt = template.prompt
        } else {
            prompt = AppTemplates.heroIdeas[ideaIndex % AppTemplates.heroIdeas.count].text
        }
        Haptics.light()
        focused = false
        onBuild(prompt)
    }

    // MARK: Demo loop

    private func runDemo() async {
        let ideas = AppTemplates.heroIdeas
        if reduceMotion {
            assembled = true
            chromeOn = true
            typed = ideas[0].text
            stage = .app(ideas[0].templateId)
            return
        }
        // The mark assembles into the window once per visit.
        if !assembled {
            if !(await pause(0.35)) { return }
            withAnimation(Self.assemble) { assembled = true }
            if !(await pause(0.85)) { return }
            withAnimation(.easeOut(duration: 0.22)) { chromeOn = true }
            if !(await pause(0.3)) { return }
        }
        while !Task.isCancelled {
            let idea = ideas[ideaIndex % ideas.count]
            withAnimation(.easeOut(duration: 0.18)) { stage = .empty }
            typed = ""
            for ch in idea.text {
                if !(await waitIfPaused()) { return }
                typed.append(ch)
                if !(await pause(0.045)) { return }
            }
            if !(await pause(0.45)) { return }
            if !(await waitIfPaused()) { return }
            withAnimation(PolishTokens.press) { buildPressed = true }
            if !(await pause(0.12)) { return }
            withAnimation(PolishTokens.press) { buildPressed = false }
            withAnimation(.easeOut(duration: 0.18)) { stage = .building }
            if !(await pause(1.3)) { return }
            withAnimation(.easeOut(duration: 0.2)) { stage = .app(idea.templateId) }
            if !(await pause(2.6)) { return }
            if !(await waitIfPaused()) { return }
            ideaIndex += 1
        }
    }

    /// About 1.2 s with the per-block stagger; settles without overshoot.
    static let assemble = Animation.spring(response: 0.8, dampingFraction: 0.82)

    private func pause(_ seconds: Double) async -> Bool {
        try? await Task.sleep(nanoseconds: UInt64(seconds * 1_000_000_000))
        return !Task.isCancelled
    }

    private func waitIfPaused() async -> Bool {
        while demoPaused {
            if !(await pause(0.25)) { return false }
        }
        return !Task.isCancelled
    }

    // MARK: Templates

    private var templates: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("Start from a template")
                .font(.system(size: 15, weight: .semibold))
                .foregroundColor(Color("TextPrimary"))
            GlassCategoryPicker(title: "Template groups", categories:
                [GlassCategory(id: "all", label: "All", symbol: "square.grid.2x2")] +
                AppTemplate.Category.allCases.map {
                    GlassCategory(id: $0.rawValue, label: $0.rawValue, symbol: $0.symbol,
                                  count: AppTemplates.templates(in: $0).count)
                }, selection: Binding(get: { category?.rawValue ?? "all" }, set: {
                    category = AppTemplate.Category(rawValue: $0)
                }))
            TimelineView(.periodic(from: .now, by: 1.4)) { context in
                let step = reduceMotion ? 0 : Int(context.date.timeIntervalSinceReferenceDate / 1.4)
                ScrollView(.horizontal, showsIndicators: false) {
                    LazyHStack(alignment: .top, spacing: 10) {
                        ForEach(AppTemplates.templates(in: category)) { template in
                            templateCard(template, step: step)
                        }
                    }
                    .scrollTargetLayout()
                }
                .scrollTargetBehavior(.viewAligned)
            }
        }
    }

    private func templateCard(_ template: AppTemplate, step: Int) -> some View {
        let picked = pickedTemplate == template.id
        return Button {
            Haptics.light()
            pickedTemplate = template.id
            text = template.prompt
        } label: {
            VStack(alignment: .leading, spacing: 0) {
                AppTemplatePreview(id: template.id, step: step)
                    .padding(.horizontal, 12)
                    .padding(.top, 10)
                    .frame(height: 104, alignment: .top)
                    .frame(maxWidth: .infinity)
                    .background(Color("FillNeutral"))
                    .clipped()
                VStack(alignment: .leading, spacing: 3) {
                    HStack(alignment: .firstTextBaseline, spacing: 6) {
                        Text(template.name)
                            .font(.system(size: 13.5, weight: .semibold))
                            .foregroundColor(Color("TextPrimary"))
                            .lineLimit(1)
                        Spacer(minLength: 0)
                        gizziTag(template.usesGizzi)
                    }
                    Text(template.blurb)
                        .font(.system(size: 12))
                        .foregroundColor(Color("TextSecondary"))
                        .lineLimit(1)
                }
                .padding(.horizontal, 11)
                .padding(.vertical, 9)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .frame(width: 216)
            .frame(minHeight: 172, alignment: .top)
            .background(Color("BgPanel"))
            .clipShape(RoundedRectangle(cornerRadius: 16, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous)
                .stroke(picked ? Color("TextPrimary") : Color("BorderSubtle"), lineWidth: picked ? 1.5 : 1))
            .contentShape(RoundedRectangle(cornerRadius: 16, style: .continuous))
        }
        .buttonStyle(MakeAppPressStyle())
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(cardAccessibilityLabel(template))
        .accessibilityHint("Fills the prompt with this template")
        .accessibilityAddTraits(picked ? [.isButton, .isSelected] : .isButton)
    }

    private func cardAccessibilityLabel(_ template: AppTemplate) -> String {
        var parts = [template.name, template.blurb]
        if template.usesGizzi == .yes { parts.append("Uses Gizzi") }
        if template.usesGizzi == .optional { parts.append("Can use Gizzi") }
        return parts.joined(separator: ", ")
    }

    @ViewBuilder
    private func gizziTag(_ uses: AppTemplate.UsesGizzi) -> some View {
        switch uses {
        case .yes:
            Text("Uses Gizzi")
                .font(.system(size: 10.5, weight: .medium))
                .foregroundColor(PolishTokens.coral)
                .padding(.horizontal, 7).padding(.vertical, 2)
                .background(Capsule().fill(PolishTokens.coral.opacity(0.12)))
        case .optional:
            Text("Can use Gizzi")
                .font(.system(size: 10.5, weight: .medium))
                .foregroundColor(Color("TextSecondary"))
                .padding(.horizontal, 7).padding(.vertical, 2)
                .background(Capsule().fill(Color("FillNeutral")))
        case .no:
            EmptyView()
        }
    }
}

/// Cards and Build shrink a little on press (polish contract, pressPill 0.94).
private struct MakeAppPressStyle: ButtonStyle {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .scaleEffect(configuration.isPressed ? PolishTokens.pressPill : 1)
            .animation(reduceMotion ? nil : PolishTokens.press, value: configuration.isPressed)
    }
}

// MARK: - Build stage

/// The hero's stage: the 24 blocks of the A:// mark (Assets AProtocol.svg,
/// 150 x 50 grid, coral core block) move onto the outline of an app window,
/// then the window's chrome fades in over them and the blocks fade out.
private struct AppBuildStage: View {
    let assembled: Bool
    let chromeOn: Bool
    let content: MakeAnAppView.StageContent
    let address: String

    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    /// Block origins in the mark's 150 x 50 units (AProtocol.svg); index 23 is coral.
    private static let mark: [CGPoint] = [
        (20.75, 0.75), (10.75, 10.75), (30.75, 10.75), (0.75, 20.75), (10.75, 20.75), (30.75, 20.75),
        (40.75, 20.75), (0.75, 30.75), (40.75, 30.75), (0.75, 40.75), (40.75, 40.75), (60.75, 10.75),
        (60.75, 30.75), (80.75, 30.75), (80.75, 40.75), (90.75, 20.75), (100.75, 0.75), (100.75, 10.75),
        (120.75, 30.75), (120.75, 40.75), (130.75, 20.75), (140.75, 0.75), (140.75, 10.75), (20.75, 20.75),
    ].map { CGPoint(x: $0.0, y: $0.1) }

    private static let markBlock: CGFloat = 8.5
    private static let frameBlock: CGFloat = 6
    private static let titleBar: CGFloat = 24

    var body: some View {
        GeometryReader { geo in
            let size = geo.size
            let window = CGRect(x: 0, y: 0, width: size.width, height: size.height)
            let targets = Self.targets(in: window)
            ZStack(alignment: .topLeading) {
                windowChrome
                    .frame(width: size.width, height: size.height)
                    .opacity(chromeOn ? 1 : 0)
                ForEach(0..<Self.mark.count, id: \.self) { i in
                    let coral = i == Self.mark.count - 1
                    let side = assembled ? Self.frameBlock : Self.markBlock
                    RoundedRectangle(cornerRadius: 1.5, style: .continuous)
                        .fill(coral ? PolishTokens.coral : Color("TextPrimary"))
                        .frame(width: side, height: side)
                        .position(assembled ? targets[i] : Self.markPoint(i, in: size))
                        .opacity(chromeOn ? 0 : 1)
                        .animation(reduceMotion ? nil : MakeAnAppView.assemble.delay(Double(i) * 0.008), value: assembled)
                }
            }
        }
    }

    private var windowChrome: some View {
        VStack(spacing: 0) {
            HStack(spacing: 5) {
                Circle().fill(PolishTokens.coral).frame(width: 7, height: 7)
                Circle().fill(Color("BorderStrong")).frame(width: 7, height: 7)
                Circle().fill(Color("BorderStrong")).frame(width: 7, height: 7)
                Text(address)
                    .font(.system(size: 10.5))
                    .foregroundColor(Color("TextTertiary"))
                    .lineLimit(1)
                    .padding(.leading, 6)
                    .contentTransition(.opacity)
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 10)
            .frame(height: Self.titleBar)
            Rectangle().fill(Color("BorderSubtle")).frame(height: 1)
            ZStack(alignment: .bottomTrailing) {
                contentView
                    .padding(12)
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                if content == .building {
                    HStack(spacing: 5) {
                        Circle().fill(Color(hex: "#15803D")).frame(width: 6, height: 6)
                        Text("Gizzi is building…")
                            .font(.system(size: 10.5, weight: .medium))
                            .foregroundColor(Color("TextSecondary"))
                    }
                    .padding(.horizontal, 8).padding(.vertical, 4)
                    .background(Capsule().fill(Color("BgPanel")))
                    .overlay(Capsule().stroke(Color("BorderSubtle"), lineWidth: 1))
                    .padding(8)
                    .transition(.opacity)
                }
            }
        }
        .background(Color("BgPrimary"))
        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
    }

    @ViewBuilder
    private var contentView: some View {
        switch content {
        case .empty:
            Color.clear
        case .building:
            ShimmerLines()
                .transition(.opacity)
        case .app(let id):
            TimelineView(.periodic(from: .now, by: 1.4)) { context in
                AppTemplatePreview(id: id, step: reduceMotion ? 0 : Int(context.date.timeIntervalSinceReferenceDate / 1.4))
            }
            .transition(.opacity.combined(with: .scale(scale: 0.98, anchor: .top)))
            .id(id)
        }
    }

    /// The mark, centred.
    private static func markPoint(_ i: Int, in size: CGSize) -> CGPoint {
        let origin = CGPoint(x: (size.width - 150) / 2, y: (size.height - 50) / 2)
        let p = mark[i]
        return CGPoint(x: origin.x + p.x + markBlock / 2, y: origin.y + p.y + markBlock / 2)
    }

    /// 24 points around the window: 10 along the top, 10 along the bottom,
    /// 2 down each side. Paired with the mark's blocks in x order, so each
    /// block travels mostly up or down; the coral core lands top-left.
    private static func targets(in rect: CGRect) -> [CGPoint] {
        let inset = frameBlock / 2 + 1
        let left = rect.minX + inset, right = rect.maxX - inset
        let top = rect.minY + inset, bottom = rect.maxY - inset
        var spots: [CGPoint] = []
        for k in 0..<10 {
            let x = left + (right - left) * CGFloat(k) / 9
            spots.append(CGPoint(x: x, y: top))
            spots.append(CGPoint(x: x, y: bottom))
        }
        for k in 1...2 {
            let y = top + (bottom - top) * CGFloat(k) / 3
            spots.append(CGPoint(x: left, y: y))
            spots.append(CGPoint(x: right, y: y))
        }
        // Coral first to the top-left spot, the rest by x order.
        let coralIndex = mark.count - 1
        var result = Array(repeating: CGPoint.zero, count: mark.count)
        result[coralIndex] = spots.removeFirst()
        let order = mark.indices.filter { $0 != coralIndex }.sorted { mark[$0].x < mark[$1].x }
        let sortedSpots = spots.sorted { $0.x < $1.x }
        for (n, index) in order.enumerated() { result[index] = sortedSpots[n] }
        return result
    }
}

/// Skeleton lines with a light sweep (linear, looping: the one place a
/// linear curve belongs).
private struct ShimmerLines: View {
    @State private var sweep = false

    var body: some View {
        VStack(alignment: .leading, spacing: 9) {
            ForEach([0.62, 0.9, 0.8, 0.45], id: \.self) { w in
                GeometryReader { geo in
                    Capsule().fill(Color("FillNeutral")).frame(width: geo.size.width * w)
                }
                .frame(height: 9)
            }
        }
        .overlay {
            GeometryReader { geo in
                LinearGradient(colors: [.clear, Color.white.opacity(0.7), .clear], startPoint: .leading, endPoint: .trailing)
                    .frame(width: geo.size.width * 0.45)
                    .offset(x: sweep ? geo.size.width : -geo.size.width * 0.45)
            }
            .blendMode(.plusLighter)
            .allowsHitTesting(false)
        }
        .clipped()
        .onAppear {
            withAnimation(.linear(duration: 1.1).repeatForever(autoreverses: false)) { sweep = true }
        }
    }
}

// MARK: - Mini previews

/// A small native drawing of each template's finished app. `step` advances
/// every 1.4 s (TimelineView) and each drawing moves one beat on it; with
/// Reduce Motion the caller passes a fixed step, so it holds still.
struct AppTemplatePreview: View {
    let id: String
    let step: Int

    private let green = Color(hex: "#15803D")
    private let blue = Color(hex: "#6E8BF5")
    private let violet = Color(hex: "#8B6FE0")
    private let line = Color("BorderSubtle")

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            drawing
        }
        .padding(8)
        .frame(maxWidth: .infinity, alignment: .topLeading)
        .background(RoundedRectangle(cornerRadius: 8, style: .continuous).fill(Color("BgPanel")))
        .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).stroke(line, lineWidth: 1))
        .animation(PolishTokens.base, value: step)
    }

    private func title(_ text: String, trailing: String? = nil, trailingColor: Color? = nil) -> some View {
        HStack {
            Text(text).font(.system(size: 10, weight: .semibold)).foregroundColor(Color("TextPrimary")).lineLimit(1)
            Spacer(minLength: 4)
            if let trailing {
                Text(trailing).font(.system(size: 10, weight: .semibold).monospacedDigit())
                    .foregroundColor(trailingColor ?? Color("TextSecondary"))
                    .contentTransition(.numericText())
            }
        }
    }

    private func bar(_ fraction: CGFloat, _ color: Color = Color("BorderStrong"), height: CGFloat = 4) -> some View {
        GeometryReader { geo in
            Capsule().fill(color).frame(width: max(4, geo.size.width * fraction))
        }
        .frame(height: height)
    }

    @ViewBuilder
    private var drawing: some View {
        switch id {
        case "flashcards": flashcards
        case "budget": budget
        case "habits": habits
        case "meals": meals
        case "quiz": quiz
        case "translator": translator
        case "tutor": tutor
        case "data-explorer": dataExplorer
        case "faq": faq
        case "quote": quote
        case "booking": booking
        case "cafe": cafe
        case "board": board
        case "map": map
        case "story": story
        case "art": art
        default: bar(0.6)
        }
    }

    private var booking: some View {
        let day = 8 + step % 4
        return VStack(alignment: .leading, spacing: 6) {
            title("Haircut", trailing: "45 min")
            VStack(spacing: 3) {
                ForEach(0..<2, id: \.self) { row in
                    HStack(spacing: 3) {
                        ForEach(0..<7, id: \.self) { col in
                            let n = row * 7 + col
                            Text("\(n + 1)").font(.system(size: 7).monospacedDigit())
                                .foregroundColor(n == day ? Color("BgPanel") : Color("TextSecondary"))
                                .frame(maxWidth: .infinity, minHeight: 12)
                                .background(RoundedRectangle(cornerRadius: 2).fill(n == day ? Color("TextPrimary") : Color("FillNeutral")))
                        }
                    }
                }
            }
            HStack(spacing: 5) {
                pill("9:00", filled: step % 2 == 0)
                pill("10:30", filled: step % 2 == 1)
            }
        }
    }

    private var cafe: some View {
        let count = 1 + step % 3
        return VStack(alignment: .leading, spacing: 6) {
            title("Menu", trailing: "Cart \(count)")
            ForEach(Array([("Latte", "$4"), ("Bagel", "$3")].enumerated()), id: \.offset) { _, item in
                HStack {
                    Text(item.0).font(.system(size: 9.5)).foregroundColor(Color("TextPrimary"))
                    Spacer(minLength: 4)
                    Text(item.1).font(.system(size: 9.5).monospacedDigit()).foregroundColor(Color("TextSecondary"))
                }
            }
            pill("Order · $\(count * 4)", filled: true)
        }
    }

    private var board: some View {
        let moved = step % 3
        return VStack(alignment: .leading, spacing: 6) {
            title("Launch", trailing: "4 cards")
            HStack(alignment: .top, spacing: 5) {
                ForEach(0..<3, id: \.self) { col in
                    VStack(alignment: .leading, spacing: 3) {
                        bar(0.6, Color("TextTertiary"), height: 3)
                        ForEach(0..<(1 + (col == moved ? 1 : 0)), id: \.self) { i in
                            RoundedRectangle(cornerRadius: 3)
                                .fill(i == 1 ? blue.opacity(0.4) : Color("FillNeutral"))
                                .frame(height: 14)
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .top)
                }
            }
            .frame(height: 40, alignment: .top)
        }
    }

    private var map: some View {
        let picked = step % 3
        let pins: [CGPoint] = [CGPoint(x: 0.2, y: 0.35), CGPoint(x: 0.55, y: 0.7), CGPoint(x: 0.82, y: 0.25)]
        return VStack(alignment: .leading, spacing: 6) {
            title("Near me", trailing: ["$1,450", "$1,700", "$1,320"][picked])
            GeometryReader { geo in
                let w = geo.size.width, h = geo.size.height
                Path { p in
                    p.move(to: CGPoint(x: 0, y: h * 0.7)); p.addLine(to: CGPoint(x: w, y: h * 0.3))
                    p.move(to: CGPoint(x: w * 0.35, y: 0)); p.addLine(to: CGPoint(x: w * 0.42, y: h))
                    p.move(to: CGPoint(x: w * 0.7, y: 0)); p.addLine(to: CGPoint(x: w * 0.66, y: h))
                }
                .stroke(Color("BorderStrong"), lineWidth: 1.5)
                ForEach(0..<3, id: \.self) { i in
                    Circle().fill(i == picked ? PolishTokens.coral : Color("TextSecondary"))
                        .frame(width: i == picked ? 10 : 7, height: i == picked ? 10 : 7)
                        .position(x: w * pins[i].x, y: h * pins[i].y)
                }
            }
            .frame(height: 44)
            .background(RoundedRectangle(cornerRadius: 5).fill(Color("FillNeutral")))
        }
    }

    private var flashcards: some View {
        let back = step % 2 == 1
        return VStack(alignment: .leading, spacing: 6) {
            title("Flashcards", trailing: "\(3 + step % 9)/12")
            ZStack {
                RoundedRectangle(cornerRadius: 6, style: .continuous)
                    .fill(PolishTokens.coral.opacity(0.08))
                    .overlay(RoundedRectangle(cornerRadius: 6, style: .continuous).stroke(PolishTokens.coral.opacity(0.35), lineWidth: 1))
                Text(back ? "the station" : "la estación")
                    .font(.system(size: 11, weight: .medium))
                    .foregroundColor(Color("TextPrimary"))
                    .scaleEffect(x: back ? -1 : 1)
            }
            .frame(height: 34)
            .rotation3DEffect(.degrees(back ? 180 : 0), axis: (x: 0, y: 1, z: 0), perspective: 0.5)
            HStack(spacing: 5) {
                pill("Again", filled: false)
                pill("Got it", filled: true)
            }
        }
    }

    private func pill(_ text: String, filled: Bool) -> some View {
        Text(text)
            .font(.system(size: 9, weight: .medium))
            .foregroundColor(filled ? Color("BgPanel") : Color("TextSecondary"))
            .padding(.horizontal, 7).padding(.vertical, 2)
            .background(Capsule().fill(filled ? Color("TextPrimary") : Color("FillNeutral")))
    }

    private var budget: some View {
        let base: [CGFloat] = [0.55, 0.75, 0.4, 0.5, 0.25, 0.3]
        let left = [412, 388, 431, 405][step % 4]
        return VStack(alignment: .leading, spacing: 6) {
            title("Budget", trailing: "$\(left) left", trailingColor: green)
            HStack(alignment: .bottom, spacing: 5) {
                ForEach(0..<base.count, id: \.self) { i in
                    let wobble = CGFloat((step + i) % 3) * 0.08
                    RoundedRectangle(cornerRadius: 2)
                        .fill(blue.opacity(i < 2 ? 0.55 : 0.3))
                        .frame(height: 40 * min(1, base[i] + wobble))
                }
            }
            .frame(height: 40, alignment: .bottom)
        }
    }

    private var habits: some View {
        let filled = 12 + step % 6
        return VStack(alignment: .leading, spacing: 6) {
            title("Habits · \(filled)-day streak")
            VStack(spacing: 3) {
                ForEach(0..<3, id: \.self) { row in
                    HStack(spacing: 3) {
                        ForEach(0..<10, id: \.self) { col in
                            let n = row * 10 + col
                            RoundedRectangle(cornerRadius: 1.5)
                                .fill(n < filled + row * 2 && n % 7 != 3 ? green.opacity(0.55) : Color("BorderSubtle"))
                                .frame(height: 8)
                        }
                    }
                }
            }
        }
    }

    private var meals: some View {
        let items = ["Lentil soup", "Salmon + rice", "Veg tacos"]
        let ticked = step % 4
        return VStack(alignment: .leading, spacing: 5) {
            title("This week", trailing: "7 dinners")
            ForEach(0..<items.count, id: \.self) { i in
                HStack(spacing: 5) {
                    Image(systemName: i < ticked ? "checkmark.square.fill" : "square")
                        .font(.system(size: 9))
                        .foregroundColor(i < ticked ? green : Color("TextTertiary"))
                    Text(items[i]).font(.system(size: 9.5)).foregroundColor(Color("TextPrimary"))
                        .strikethrough(i < ticked, color: Color("TextTertiary"))
                }
            }
        }
    }

    private var quiz: some View {
        let right = step % 3
        return VStack(alignment: .leading, spacing: 5) {
            title("Q\(3 + step % 8) of 10", trailing: "Level 2")
            Text("Capital of Canada?").font(.system(size: 10)).foregroundColor(Color("TextPrimary"))
            ForEach(Array(["Toronto", "Ottawa", "Montréal"].enumerated()), id: \.offset) { i, answer in
                Text(answer)
                    .font(.system(size: 9))
                    .foregroundColor(Color("TextPrimary"))
                    .padding(.horizontal, 6).frame(maxWidth: .infinity, minHeight: 13, alignment: .leading)
                    .background(RoundedRectangle(cornerRadius: 3).fill(i == 1 && right > 0 ? green.opacity(0.18) : Color("FillNeutral")))
            }
        }
    }

    private var translator: some View {
        let spanish = step % 2 == 1
        return VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 4) {
                pill("English", filled: false)
                Image(systemName: "arrow.right").font(.system(size: 8)).foregroundColor(Color("TextTertiary"))
                pill("Spanish", filled: true)
                Spacer(minLength: 0)
                Text("Friendly").font(.system(size: 9)).foregroundColor(Color("TextTertiary"))
            }
            Text(spanish ? "Buenos días, ¿cómo estás?" : "Good morning, how are you?")
                .font(.system(size: 10.5, weight: .medium))
                .foregroundColor(Color("TextPrimary"))
                .contentTransition(.opacity)
                .padding(7)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(RoundedRectangle(cornerRadius: 6).fill(Color("FillNeutral")))
            Label("Saved phrases · 8", systemImage: "star")
                .font(.system(size: 9)).foregroundColor(Color("TextSecondary"))
        }
    }

    private var tutor: some View {
        let checked = step % 3
        return VStack(alignment: .leading, spacing: 5) {
            title("Fractions · your level")
            bar(0.9); bar(0.7)
            ForEach(0..<3, id: \.self) { i in
                HStack(spacing: 5) {
                    Text("\(i + 1).").font(.system(size: 9).monospacedDigit()).foregroundColor(Color("TextSecondary"))
                    bar([0.5, 0.65, 0.4][i])
                    Image(systemName: i < checked ? "checkmark.circle.fill" : "circle")
                        .font(.system(size: 9)).foregroundColor(i < checked ? green : Color("TextTertiary"))
                }
            }
        }
    }

    private var dataExplorer: some View {
        let sets: [[CGFloat]] = [[0.3, 0.45, 0.4, 0.7, 0.6, 0.85], [0.5, 0.35, 0.6, 0.55, 0.8, 0.7], [0.2, 0.5, 0.45, 0.6, 0.9, 0.75]]
        let values = sets[step % sets.count]
        return VStack(alignment: .leading, spacing: 6) {
            title("sales.csv", trailing: "1,204 rows")
            SparkLine(values: values)
                .stroke(violet, style: StrokeStyle(lineWidth: 1.8, lineCap: .round, lineJoin: .round))
                .frame(height: 38)
        }
    }

    private var faq: some View {
        let answered = step % 2 == 1
        return VStack(alignment: .leading, spacing: 5) {
            title("Sunrise Bakery · FAQ")
            Text("Are you open Sunday?")
                .font(.system(size: 9.5)).foregroundColor(Color("BgPanel"))
                .padding(.horizontal, 7).padding(.vertical, 3)
                .background(Capsule().fill(Color("TextPrimary")))
                .frame(maxWidth: .infinity, alignment: .trailing)
            Text(answered ? "Yes, 8 to 2. Pre-order by Saturday." : "…")
                .font(.system(size: 9.5)).foregroundColor(Color("TextPrimary"))
                .padding(.horizontal, 7).padding(.vertical, 3)
                .background(RoundedRectangle(cornerRadius: 8).fill(Color("FillNeutral")))
                .contentTransition(.opacity)
        }
    }

    private var quote: some View {
        let rows: [(String, Int)] = [("Design", 600), ("Build", 1200), ("Support", 150)]
        let shown = 1 + step % 3
        let total = rows.prefix(shown).reduce(0) { $0 + $1.1 }
        return VStack(alignment: .leading, spacing: 4) {
            title("Quote · draft")
            ForEach(0..<rows.count, id: \.self) { i in
                HStack {
                    Text(rows[i].0).font(.system(size: 9.5)).foregroundColor(Color("TextPrimary"))
                    Spacer()
                    Text("$\(rows[i].1)").font(.system(size: 9.5).monospacedDigit()).foregroundColor(Color("TextSecondary"))
                }
                .opacity(i < shown ? 1 : 0.3)
            }
            Rectangle().fill(line).frame(height: 1)
            HStack {
                Text("Total").font(.system(size: 9.5, weight: .semibold)).foregroundColor(Color("TextPrimary"))
                Spacer()
                Text("$\(total)").font(.system(size: 9.5, weight: .semibold).monospacedDigit()).foregroundColor(Color("TextPrimary"))
                    .contentTransition(.numericText())
            }
        }
    }

    private var story: some View {
        let pick = step % 3
        return VStack(alignment: .leading, spacing: 5) {
            Text("The lantern flickers. Mira waves you over.")
                .font(.system(size: 9.5)).foregroundColor(Color("TextPrimary")).lineLimit(2)
            ForEach(Array(["Follow Mira", "Check the map", "Wait"].enumerated()), id: \.offset) { i, choice in
                Text(choice)
                    .font(.system(size: 9, weight: .medium))
                    .foregroundColor(i == pick ? Color("BgPanel") : Color("TextPrimary"))
                    .padding(.horizontal, 7).frame(maxWidth: .infinity, minHeight: 13, alignment: .leading)
                    .background(RoundedRectangle(cornerRadius: 3).fill(i == pick ? Color("TextPrimary") : Color("FillNeutral")))
            }
        }
    }

    private var art: some View {
        let palette = [PolishTokens.coral, blue, violet, green, Color(hex: "#E0B341")]
        return VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 3) {
                ForEach(0..<14, id: \.self) { i in
                    let seed = (i * 7 + step * 3) % 11
                    Circle()
                        .fill(palette[(i + step) % palette.count].opacity(0.75))
                        .frame(width: 5 + CGFloat(seed), height: 5 + CGFloat(seed))
                        .frame(width: 9, height: 16)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .clipped()
            HStack(spacing: 6) {
                bar(0.3 + CGFloat(step % 4) * 0.15, Color("TextSecondary"), height: 3)
                pill("Randomize", filled: true)
            }
            bar(0.6, Color("BorderStrong"), height: 3)
        }
    }
}

/// A line through evenly spaced values (0...1, bottom to top).
private struct SparkLine: Shape {
    var values: [CGFloat]

    var animatableData: AnimatableVector {
        get { AnimatableVector(values: values) }
        set { values = newValue.values }
    }

    func path(in rect: CGRect) -> Path {
        var path = Path()
        guard values.count > 1 else { return path }
        for (i, v) in values.enumerated() {
            let p = CGPoint(x: rect.minX + rect.width * CGFloat(i) / CGFloat(values.count - 1),
                            y: rect.maxY - rect.height * v)
            if i == 0 { path.move(to: p) } else { path.addLine(to: p) }
        }
        return path
    }
}

/// Lets SparkLine animate between sets of the same length.
private struct AnimatableVector: VectorArithmetic {
    var values: [CGFloat]

    static var zero: AnimatableVector { AnimatableVector(values: []) }

    static func + (lhs: AnimatableVector, rhs: AnimatableVector) -> AnimatableVector {
        AnimatableVector(values: combine(lhs.values, rhs.values, +))
    }

    static func - (lhs: AnimatableVector, rhs: AnimatableVector) -> AnimatableVector {
        AnimatableVector(values: combine(lhs.values, rhs.values, -))
    }

    private static func combine(_ a: [CGFloat], _ b: [CGFloat], _ op: (CGFloat, CGFloat) -> CGFloat) -> [CGFloat] {
        let n = max(a.count, b.count)
        return (0..<n).map { op($0 < a.count ? a[$0] : 0, $0 < b.count ? b[$0] : 0) }
    }

    mutating func scale(by rhs: Double) {
        values = values.map { $0 * CGFloat(rhs) }
    }

    var magnitudeSquared: Double {
        values.reduce(0) { $0 + Double($1 * $1) }
    }
}
