import SwiftUI

/// Automation hero B-H, "Automate a task" (design hybrids 2026-12-01, mockup B.jsx).
///
/// B1's card on top: the A:// mark becomes a ticking clock (the hand steps
/// once a second, a coral arc turns every 4 s) with a prompt and Create.
/// B3's week grid is the core and lights each run on the real schedule.
/// B2's pulse runs Trigger, Steps, Result beside (phone: under) it; each
/// time the pulse reaches Result the newest run cell flashes. All words are
/// from the wizard (TASK_TEMPLATES, PRESET_SCHEDULES, default prompts); the
/// card follows the typing loop. Reduce Motion shows the final frame.
///
/// Templates are the 10 TASK_TEMPLATES, word for word. A pick opens the
/// new-task wizard pre-filled (`onTemplate`), Create opens it with the typed
/// text (`onCreate`).
struct AutomateTaskHero: View {
    let onCreate: (String) -> Void
    let onTemplate: (String) -> Void

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @FocusState private var focused: Bool
    @State private var own: String? = nil
    @State private var typed = ""
    @State private var idx = 0
    @State private var category = "all"
    @State private var showAll = false

    struct Routine {
        let example: String
        let trigger: String
        let days: [Int]
        let hours: [Int]
        let steps: [String]
        let result: String
    }

    /// B.jsx ROUTINES, built only from wizard strings.
    static let routines: [Routine] = [
        Routine(example: "Daily code review", trigger: "Every day at 9am", days: [0, 1, 2, 3, 4, 5, 6], hours: [9],
                steps: ["Review the recent code changes and provide constructive feedback:", "Review Period: Last 24 hours"], result: "Output Format: Brief summary"),
        Routine(example: "Weekly team update", trigger: "Weekly on Monday", days: [0], hours: [9],
                steps: ["Summarize the recent project activity for stakeholders:", "Time Period: This week", "Audience: Development team"], result: "Output Format: Slack message"),
        Routine(example: "Error log monitoring", trigger: "Every hour", days: [0, 1, 2, 3, 4, 5, 6], hours: [8, 9, 10, 11],
                steps: ["Monitor the specified metrics and report any issues:", "Alert Condition: Any errors found"], result: "Notification Method: Log only (no alert)"),
    ]

    struct TaskTemplate: Identifiable {
        let id: String, name: String, description: String, icon: String, category: String, examples: [String]
    }

    /// TASK_TEMPLATES from CronJobWizard.tsx, word for word.
    static let templates: [TaskTemplate] = [
        .init(id: "code-review", name: "Review Recent Code", description: "Review recent commits and provide feedback", icon: "chevron.left.forwardslash.chevron.right", category: "development", examples: ["Daily code review", "Weekly team review", "Pre-release review"]),
        .init(id: "generate-docs", name: "Update Documentation", description: "Generate or update docs from code changes", icon: "doc.text", category: "development", examples: ["Auto-update API docs", "Keep README in sync", "Generate changelogs"]),
        .init(id: "dependency-check", name: "Check Dependencies", description: "Check for outdated or vulnerable dependencies", icon: "gearshape", category: "maintenance", examples: ["Weekly security audit", "Dependency health check", "Pre-release verification"]),
        .init(id: "summarize-activity", name: "Summarize Activity", description: "Summarize recent project activity for stakeholders", icon: "doc.text", category: "communication", examples: ["Daily standup summary", "Weekly team update", "Sprint retrospective prep"]),
        .init(id: "monitor-alerts", name: "Monitor & Alert", description: "Monitor metrics/logs and alert on conditions", icon: "terminal", category: "operations", examples: ["Error log monitoring", "Performance tracking", "Failed test detection"]),
        .init(id: "organize-files", name: "Organize Files", description: "Auto-organize files based on rules", icon: "doc.text", category: "maintenance", examples: ["Organize downloads folder", "Archive old project files", "Clean up temp directories"]),
        .init(id: "content-curation", name: "Content Curation", description: "Find and summarize relevant content", icon: "globe", category: "research", examples: ["Weekly tech news digest", "Research on new tools", "Stay updated on frameworks"]),
        .init(id: "pr-prep", name: "Prepare PR Summary", description: "Generate PR description from branch changes", icon: "chevron.left.forwardslash.chevron.right", category: "development", examples: ["Auto-generate PR descriptions", "Standardize PR format", "Ensure nothing is missed"]),
        .init(id: "smart-backup", name: "Smart Project Backup", description: "Intelligent backup of important project files", icon: "externaldrive", category: "maintenance", examples: ["Daily incremental backup", "Pre-deployment snapshot", "Archive milestones"]),
        .init(id: "custom-task", name: "Custom Task", description: "Create your own recurring AI task", icon: "cpu", category: "custom", examples: ["Any custom workflow you need", "Unique business process", "Creative recurring tasks"]),
    ]
    private static let categories = ["all", "development", "maintenance", "communication", "operations", "research", "custom"]
    private static let days = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]
    private static let hours = [8, 9, 10, 11]
    /// Clock ring on the pixel grid (24 cells, centre 7,4).
    static let ring: [(Int, Int)] = [(6, 0), (7, 0), (8, 0), (4, 1), (5, 1), (9, 1), (10, 1), (4, 2), (10, 2), (3, 3), (11, 3), (3, 4), (11, 4), (3, 5), (11, 5), (4, 6), (10, 6), (4, 7), (5, 7), (9, 7), (10, 7), (6, 8), (7, 8), (8, 8)]

    private var text: String { own ?? typed }
    private var routine: Routine { Self.routines[idx] }
    /// "day-hour" ids of every run, in grid order (hours down, days across).
    private var runs: [String] {
        Self.hours.flatMap { h in Self.days.indices.compactMap { d in routine.days.contains(d) && routine.hours.contains(h) ? "\(h)-\(d)" : nil } }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 20) {
            card
            templatesSection
        }
        .task(id: reduceMotion || own != nil) { await typeLoop() }
    }

    // MARK: Card

    private var card: some View {
        VStack(alignment: .leading, spacing: 12) {
            VStack(spacing: 12) {
                ClockMark(reduce: reduceMotion)
                    .frame(width: 96, height: 58)
                    .frame(maxWidth: .infinity)
                VStack(alignment: .leading, spacing: 2) {
                    Text("Automate a task").font(.system(size: 15, weight: .medium)).foregroundColor(Color("TextPrimary"))
                    Text("Say what to do and when. Gizzi runs it on schedule.")
                        .font(.system(size: 12.5)).foregroundColor(Color.lookSecondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                createRow
            }
            // 2.4 s beat shared by the pulse and the flash.
            TimelineView(.animation(minimumInterval: reduceMotion ? nil : 1.0 / 30, paused: reduceMotion)) { ctx in
                let t = ctx.date.timeIntervalSinceReferenceDate
                let beat = Int(t / 2.4)
                let p = reduceMotion ? 0 : (t.truncatingRemainder(dividingBy: 2.4)) / 2.4
                VStack(spacing: 12) {
                    weekGrid(beat: beat, phase: p)
                    runLine(phase: p)
                }
                .padding(8)
                .background(RoundedRectangle(cornerRadius: 16, style: .continuous).fill(Color("FillNeutral")))
            }
            .id(idx)
        }
        .padding(16)
        .frame(maxWidth: .infinity)
        .overlay(RoundedRectangle(cornerRadius: 18, style: .continuous).stroke(Color("BorderStrong"), lineWidth: 1))
    }

    private var createRow: some View {
        HStack(spacing: 8) {
            TextField("Describe the task", text: Binding(get: { text }, set: { own = $0 }), prompt: Text("Describe the task").foregroundColor(Color.lookPlaceholder))
                .font(.system(size: 14))
                .foregroundColor(Color("TextPrimary"))
                .focused($focused)
                .submitLabel(.go)
                .onSubmit(create)
                .padding(.horizontal, 12)
                .frame(minHeight: 40)
                .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).stroke(focused ? Color("BorderStrong") : Color("BorderSubtle"), lineWidth: 1))
                .accessibilityLabel("Describe the task")
            Button(action: create) {
                Text("Create")
                    .font(.system(size: 14, weight: .medium))
                    .foregroundColor(Color("BgPanel"))
                    .padding(.horizontal, 18)
                    .frame(minHeight: 40)
                    .background(RoundedRectangle(cornerRadius: 10, style: .continuous).fill(Color("TextPrimary")))
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .disabled(text.trimmingCharacters(in: .whitespaces).isEmpty)
            .accessibilityHint("Opens the new task form with this description")
        }
    }

    private func create() {
        let value = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !value.isEmpty else { return }
        Haptics.light()
        focused = false
        onCreate(value)
    }

    // MARK: Week grid (B3)

    private func weekGrid(beat: Int, phase: Double) -> some View {
        let runs = self.runs
        let hot = runs.isEmpty || reduceMotion ? nil : runs[beat % runs.count]
        return VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 6) {
                Image(systemName: "clock").font(.system(size: 11))
                Text("RUNS THIS WEEK").font(.system(size: 11, weight: .medium)).tracking(0.5)
                Spacer(minLength: 0)
                Text("\(runs.count) \(runs.count == 1 ? "run" : "runs")")
                    .font(.system(size: 11)).foregroundColor(Color("TextPrimary"))
            }
            .foregroundColor(Color.lookTertiary)
            Grid(horizontalSpacing: 4, verticalSpacing: 4) {
                GridRow {
                    Color.clear.frame(width: 34, height: 1)
                    ForEach(Self.days, id: \.self) { d in
                        Text(d).font(.system(size: 10.5)).foregroundColor(Color.lookTertiary).frame(maxWidth: .infinity)
                    }
                }
                ForEach(Self.hours, id: \.self) { h in
                    GridRow {
                        Text("\(h):00").font(.system(size: 10.5)).foregroundColor(Color.lookTertiary).frame(width: 34, alignment: .leading)
                        ForEach(Self.days.indices, id: \.self) { d in
                            let id = "\(h)-\(d)"
                            runCell(on: runs.firstIndex(of: id), flash: id == hot ? phase : nil)
                        }
                    }
                }
            }
        }
        .padding(12)
        .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Color("BgPanel")))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Runs this week: \(routine.trigger), \(runs.count) \(runs.count == 1 ? "run" : "runs")")
    }

    private func runCell(on k: Int?, flash: Double?) -> some View {
        RoundedRectangle(cornerRadius: 6, style: .continuous)
            .fill(Color("FillNeutral"))
            .frame(height: 28)
            .overlay {
                if let k {
                    RunCheck(delay: 0.9 + Double(k) * 0.09, reduce: reduceMotion).id("\(idx)-\(k)")
                }
            }
            .overlay {
                // pk-flash: hidden to 70 %, in at 85 % (from 1.25x), gone at 100 %.
                if let p = flash, p > 0.7 {
                    let o = p < 0.85 ? (p - 0.7) / 0.15 : (1 - p) / 0.15
                    RoundedRectangle(cornerRadius: 6, style: .continuous)
                        .stroke(PolishTokens.coral, lineWidth: 2)
                        .scaleEffect(p < 0.85 ? 1.25 - 0.25 * (p - 0.7) / 0.15 : 1)
                        .opacity(max(0, min(1, o)))
                }
            }
    }

    // MARK: Run line (B2)

    private func runLine(phase: Double) -> some View {
        let nodes: [(label: String, icon: String, lines: [String])] = [
            ("Trigger", "clock", [routine.trigger]),
            ("Steps", "checklist", routine.steps),
            ("Result", "checkmark.circle", [routine.result]),
        ]
        // top 0 to 100 %, ease-in-out; opacity in by 10 %, out from 90 %.
        let eased = phase < 0.5 ? 2 * phase * phase : 1 - pow(-2 * phase + 2, 2) / 2
        let opacity = reduceMotion ? 0 : (phase < 0.1 ? phase / 0.1 : (phase > 0.9 ? (1 - phase) / 0.1 : 1))
        return ZStack(alignment: .topLeading) {
            GeometryReader { geo in
                let h = max(geo.size.height - 36, 0)
                ZStack(alignment: .topLeading) {
                    Rectangle().fill(Color("BorderStrong")).frame(width: 2, height: h)
                        .offset(x: 17, y: 18)
                    Circle().fill(PolishTokens.coral).frame(width: 10, height: 10)
                        .shadow(color: PolishTokens.coral.opacity(0.25), radius: 0, x: 0, y: 0)
                        .background(Circle().fill(PolishTokens.coral.opacity(0.25)).frame(width: 18, height: 18))
                        .offset(x: 13, y: 18 + h * eased - 5)
                        .opacity(opacity)
                }
            }
            .accessibilityHidden(true)
            VStack(spacing: 12) {
                ForEach(Array(nodes.enumerated()), id: \.offset) { i, node in
                    HStack(alignment: .top, spacing: 10) {
                        Image(systemName: node.icon).font(.system(size: 15))
                            .foregroundColor(Color("TextPrimary"))
                            .frame(width: 36, height: 36)
                            .background(Circle().fill(Color("BgPanel")))
                            .overlay(Circle().stroke(Color("BorderStrong"), lineWidth: 1))
                        VStack(alignment: .leading, spacing: 0) {
                            Text(node.label.uppercased()).font(.system(size: 11, weight: .medium)).tracking(0.5).foregroundColor(Color.lookTertiary)
                            ForEach(Array(node.lines.enumerated()), id: \.offset) { j, line in
                                Text(line).font(.system(size: 12.5)).foregroundColor(j == 0 ? Color("TextPrimary") : Color.lookSecondary)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                        }
                        .padding(.horizontal, 12).padding(.vertical, 8)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Color("BgPanel")))
                        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
                    }
                    .modifier(NodeIn(delay: 0.3 + Double(i) * 0.15, reduce: reduceMotion))
                }
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Trigger: \(routine.trigger). Steps: \(routine.steps.joined(separator: ", ")). Result: \(routine.result)")
    }

    // MARK: Typing loop (the card follows it)

    private func typeLoop() async {
        if reduceMotion { typed = Self.routines[0].example; idx = 0; return }
        guard own == nil else { return }
        try? await Task.sleep(nanoseconds: 700_000_000)
        var i = 0
        while !Task.isCancelled {
            let s = Array(Self.routines[i % Self.routines.count].example)
            for n in 1...s.count {
                if Task.isCancelled { return }
                typed = String(s[0..<n])
                if n > 2 { follow() }
                try? await Task.sleep(nanoseconds: 38_000_000)
            }
            try? await Task.sleep(nanoseconds: 1_800_000_000)
            for n in stride(from: s.count - 1, through: 0, by: -1) {
                if Task.isCancelled { return }
                typed = String(s[0..<n])
                try? await Task.sleep(nanoseconds: 14_000_000)
            }
            try? await Task.sleep(nanoseconds: 350_000_000)
            i += 1
        }
    }

    /// The routine whose example the typed text is a prefix of.
    private func follow() {
        let lower = typed.lowercased()
        if let i = Self.routines.firstIndex(where: { $0.example.lowercased().hasPrefix(lower) }), i != idx {
            idx = i
        }
    }

    // MARK: Templates

    private var templatesSection: some View {
        let all = Self.templates.filter { category == "all" || $0.category == category }
        let shown = showAll ? all : Array(all.prefix(4))
        return VStack(alignment: .leading, spacing: 10) {
            Text("Start from a template").font(.system(size: 12, weight: .medium)).foregroundColor(Color.lookTertiary)
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 4) {
                    ForEach(Self.categories, id: \.self) { c in
                        let active = category == c
                        Button {
                            Haptics.light()
                            category = c
                            showAll = false
                        } label: {
                            Text(c.capitalized)
                                .font(.system(size: 12, weight: active ? .medium : .regular))
                                .foregroundColor(active ? Color("TextPrimary") : Color.lookSecondary)
                                .padding(.horizontal, 10).frame(minHeight: 32)
                                .background(Capsule().fill(active ? Color("FillNeutral") : Color.clear))
                                .contentShape(Capsule())
                        }
                        .buttonStyle(.plain)
                        .accessibilityAddTraits(active ? [.isButton, .isSelected] : .isButton)
                    }
                }
            }
            VStack(spacing: 10) {
                ForEach(shown) { t in
                    Button {
                        Haptics.light()
                        onTemplate(t.id)
                    } label: {
                        HStack(alignment: .top, spacing: 12) {
                            Image(systemName: t.icon).font(.system(size: 15))
                                .foregroundColor(Color("TextPrimary"))
                                .frame(width: 32, height: 32)
                                .background(RoundedRectangle(cornerRadius: 8, style: .continuous).fill(Color("FillNeutral")))
                            VStack(alignment: .leading, spacing: 1) {
                                Text(t.name).font(.system(size: 13, weight: .medium)).foregroundColor(Color("TextPrimary"))
                                Text(t.description).font(.system(size: 12)).foregroundColor(Color.lookSecondary)
                                Text(t.examples.joined(separator: " · ")).font(.system(size: 11)).foregroundColor(Color.lookTertiary).padding(.top, 3)
                            }
                            .multilineTextAlignment(.leading)
                            Spacer(minLength: 0)
                        }
                        .padding(12)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(Color("BorderStrong"), lineWidth: 1))
                        .contentShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("\(t.name), template. \(t.description)")
                    .accessibilityHint("Opens the new task form filled in")
                }
            }
            if !showAll && all.count > 4 {
                Button {
                    Haptics.light()
                    showAll = true
                } label: {
                    Text("All \(all.count) templates")
                        .font(.system(size: 13, weight: .medium)).foregroundColor(Color("TextPrimary"))
                        .frame(maxWidth: .infinity, minHeight: 40)
                        .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Color("FillNeutral")))
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
        }
    }
}

// MARK: - Pieces

/// A lit run: a ink dot with a check that springs in.
private struct RunCheck: View {
    let delay: Double
    let reduce: Bool
    @State private var on = false
    var body: some View {
        Image(systemName: "checkmark")
            .font(.system(size: 9, weight: .heavy))
            .foregroundColor(Color("BgPanel"))
            .frame(width: 16, height: 16)
            .background(Circle().fill(Color("TextPrimary")))
            .scaleEffect(on || reduce ? 1 : 0)
            .opacity(on || reduce ? 1 : 0)
            .onAppear {
                guard !reduce else { return }
                withAnimation(HeroMotion.spring.delay(delay)) { on = true }
            }
    }
}

private struct NodeIn: ViewModifier {
    let delay: Double
    let reduce: Bool
    @State private var shown = false
    func body(content: Content) -> some View {
        content
            .offset(x: shown || reduce ? 0 : 14)
            .opacity(shown || reduce ? 1 : 0)
            .onAppear {
                guard !reduce else { return }
                withAnimation(HeroMotion.ease(0.4).delay(delay)) { shown = true }
            }
    }
}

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
