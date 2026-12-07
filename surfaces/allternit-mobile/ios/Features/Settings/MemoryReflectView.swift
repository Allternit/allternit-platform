import SwiftUI

// Settings › Memory › Reflect (Shell IA M9 A, story first; web ReflectView.tsx).
// Pushed from the status strip's Reflect line. A look back at how you used
// Gizzi over a period: the written reflection (title, story, topics, prompts)
// leads, the API's own numbers follow.
// - GET /reflect reads stats and the stored reflection (no model call).
// - POST /reflect/generate writes one and spends model tokens: only the
//   capsule's refresh or "Write reflection" does it, never on open or on a
//   period change.
// - DELETE /reflect removes every stored reflection (asked first, in place).
// States: Ready; Generating (the 'writing' drawing); Refreshing (old story
// stays under shimmer, the capsule dims and spins); Empty (envelope art);
// No engine (the sleeping computer scene + Add a computer).

@MainActor
final class ReflectModel: ObservableObject {
    enum State: Equatable { case loading, ready, noEngine, failure(MemoryHubFailure) }

    @Published var period: ReflectPeriod = .month
    @Published private(set) var state: State = .loading
    @Published private(set) var data: ReflectData? = nil
    @Published private(set) var generating = false
    @Published private(set) var generateError: String? = nil
    @Published private(set) var deleting = false
    @Published private(set) var deleteError: String? = nil
    private var seq = 0

    var hasStory: Bool { data?.hasStory ?? false }

    func load() async {
        seq += 1
        let n = seq
        state = .loading
        generateError = nil
        do {
            let d = try await MemoryHubClient.reflect(period)
            guard n == seq else { return }
            data = d
            state = .ready
        } catch is CancellationError {
        } catch {
            guard n == seq else { return }
            let f = MemoryHubFailure.from(error)
            state = f == .noEngine ? .noEngine : .failure(f)
        }
    }

    /// Spends model tokens: only from a tap.
    func generate() async {
        seq += 1
        let n = seq
        generating = true
        generateError = nil
        deleteError = nil
        defer { if n == seq { generating = false } }
        do {
            let d = try await MemoryHubClient.generateReflect(period)
            guard n == seq else { return }
            data = d
            state = .ready
        } catch {
            guard n == seq else { return }
            switch MemoryHubFailure.from(error) {
            case .noEngine: state = .noEngine
            case .signedOut: state = .failure(.signedOut)
            case .oldRuntime: generateError = "Writing a reflection needs a newer Gizzi. Update Gizzi on your computer and try again."
            case .failed: generateError = "Couldn't write your reflection. Try again."
            }
        }
    }

    func deleteAll() async -> Bool {
        deleting = true
        deleteError = nil
        defer { deleting = false }
        do {
            try await MemoryHubClient.deleteReflections()
            if let d = data { data = ReflectData(stats: d.stats, series: d.series, reflection: nil) }
            return true
        } catch {
            deleteError = MemoryHubFailure.from(error) == .noEngine
                ? "Your reflections are kept on your computer. Connect Gizzi on a computer to delete them."
                : "Couldn't delete your reflections. Try again."
            return false
        }
    }
}

struct MemoryReflectView: View {
    @StateObject private var model = ReflectModel()
    @State private var isConnectPresented = false
    @State private var confirmDelete = false

    var body: some View {
        DockingTitleScrollView(title: "Reflect", chrome: .navigationBar) {
            content
                .padding(.horizontal, 20)
                .padding(.top, 12)
                .padding(.bottom, 32)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        .background(Color("BgPrimary"))
        .navigationTitle("Reflect")
        .navigationBarTitleDisplayMode(.inline)
        .phoneToolbarDock(icons: 3)
        .toolbar { ToolbarItem(placement: .topBarTrailing) { capsule } }
        .task(id: model.period) { await model.load() }
        .sheet(isPresented: $isConnectPresented, onDismiss: { Task { await model.load() } }) {
            ConnectComputerSheet()
        }
    }

    // MARK: Capsule: the period chip and the one refresh.

    private var capsule: some View {
        // Both dim while writing and with no engine; the period stays open on Empty.
        let dim = model.generating || model.state == .noEngine
        return HStack(spacing: 8) {
            Menu {
                ForEach(ReflectPeriod.allCases) { p in
                    Button { model.period = p } label: {
                        if p == model.period { Label(p.label, systemImage: "checkmark") } else { Text(p.label) }
                    }
                }
            } label: {
                HStack(spacing: 4) {
                    Text(model.period.label).font(.footnote.weight(.medium))
                    Image(systemName: "chevron.down").font(.system(size: 10, weight: .semibold))
                }
                .foregroundColor(Color("TextPrimary"))
                .padding(.horizontal, 10)
                .frame(height: 44)
                .contentShape(Rectangle())
            }
            .accessibilityLabel("Period, \(model.period.label)")
            Button {
                Haptics.light()
                Task { await model.generate() }
            } label: {
                Group {
                    if model.generating { ProgressView().controlSize(.small) }
                    else { Image(systemName: "arrow.clockwise").font(.system(size: 17)) }
                }
                .foregroundColor(Color("TextPrimary"))
                .frame(width: 44, height: 44)
                .contentShape(Circle())
            }
            .buttonStyle(.plain)
            .disabled(dim || model.state == .loading)
            .accessibilityLabel(model.generating ? "Writing your reflection" : "Refresh reflection")
        }
        .opacity(dim ? 0.5 : 1)
        .disabled(dim)
    }

    // MARK: Body

    @ViewBuilder private var content: some View {
        switch model.state {
        case .loading:
            VStack(alignment: .leading, spacing: 18) {
                MemoryShimmer(widths: [0.55], label: "Loading your reflection")
                MemoryShimmer(widths: [1, 0.94, 0.97, 0.62])
            }
        case .failure(let f):
            if case .failed(let m) = f {
                FriendlyInlineStateView(style: .error, icon: "exclamationmark.triangle", title: "Couldn't load Reflect",
                                        message: m, actionTitle: "Try again", action: { Task { await model.load() } })
            } else {
                Text(memoryFailureText(f, oldRuntime: "Reflect needs a newer Allternit. Update Allternit to see it."))
                    .font(.footnote).foregroundColor(Color("TextSecondary"))
            }
        case .noEngine:
            centered {
                EmptyArt(kind: .connectScene, size: 90)
                Text("Connect Gizzi on a computer to write your reflection.")
                    .font(.subheadline.weight(.medium)).foregroundColor(Color("TextPrimary"))
                Text("Reflect runs on your computer, the same as Memory and Sleep.")
                    .font(.footnote).foregroundColor(Color("TextSecondary"))
                Button("Add a computer") { isConnectPresented = true }
                    .buttonStyle(.bordered)
                    .frame(minHeight: 44)
            }
        case .ready:
            if model.generating && !model.hasStory {
                centered {
                    EmptyArt(kind: .writing, size: 88)
                    Text("Surfacing themes and patterns…")
                        .font(.subheadline).foregroundColor(Color("TextSecondary"))
                    Text("This should only take a minute or so.")
                        .font(.caption).foregroundColor(Color("TextTertiary"))
                }
                .accessibilityElement(children: .combine)
            } else if model.data?.isEmptyPeriod ?? true {
                centered {
                    FriendlyStateView(style: .empty, icon: "envelope", title: "Nothing to reflect on yet.",
                                      message: "Your reflection starts after your first few chats. Come back once you have talked with Gizzi this \(model.period.word).",
                                      art: .envelope, size: .full)
                }
            } else if let d = model.data {
                ready(d)
            }
        }
    }

    private func centered<C: View>(@ViewBuilder _ c: () -> C) -> some View {
        VStack(spacing: 10) { c() }
            .multilineTextAlignment(.center)
            .frame(maxWidth: .infinity)
            .padding(.top, 40)
    }

    @ViewBuilder
    private func ready(_ d: ReflectData) -> some View {
        let r = d.reflection
        let refreshing = model.generating && model.hasStory
        let paras = (r?.text ?? "").components(separatedBy: "\n\n")
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
        let topics = (r?.topics ?? []).filter { !$0.label.trimmingCharacters(in: .whitespaces).isEmpty }
        let prompts = (r?.prompts ?? []).filter { !$0.trimmingCharacters(in: .whitespaces).isEmpty }

        VStack(alignment: .leading, spacing: 0) {
            if let e = model.generateError {
                Text(e).font(.caption).foregroundColor(Theme.statusError).padding(.bottom, 10)
            }
            if model.hasStory, let r {
                Text(r.title?.trimmingCharacters(in: .whitespaces).isEmpty == false ? r.title! : "Your past \(model.period.word)")
                    .font(.title3.weight(.semibold))
                    .foregroundColor(Color("TextPrimary"))
                if let first = paras.first {
                    Text(first).font(.subheadline).foregroundColor(Color("TextPrimary")).padding(.top, 10)
                        .fixedSize(horizontal: false, vertical: true)
                }
                if refreshing {
                    MemoryShimmer(widths: [1, 0.94, 0.97, 0.62], label: "Rewriting your reflection").padding(.top, 12)
                } else {
                    ForEach(Array(paras.dropFirst().enumerated()), id: \.offset) { _, p in
                        Text(p).font(.subheadline).foregroundColor(Color("TextPrimary")).padding(.top, 10)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                let written = memoryAgoText(r.generatedAt)
                Text("Based on your chats and saved memories. Chats you deleted are left out.\(written.isEmpty ? "" : " Written \(written).")")
                    .font(.caption).foregroundColor(Color("TextTertiary")).padding(.top, 10)
            } else {
                Text("Gizzi can write a short look back from your chats and saved memories. It runs on your computer and uses your model.")
                    .font(.subheadline).foregroundColor(Color("TextSecondary"))
                if model.generateError == nil {
                    Button("Write reflection") { Task { await model.generate() } }
                        .buttonStyle(.bordered)
                        .frame(minHeight: 44)
                        .padding(.top, 8)
                }
            }

            heading("Your time with Gizzi")
            HStack(spacing: 10) {
                stat(d.stats?.mostActiveDay ?? "None yet", "Most active day")
                stat(hourText(d.stats?.peakHour), "Peak hour")
                stat(String(d.stats?.conversations ?? 0), "Chats")
            }
            ReflectActivityChart(points: d.series?.conversationsPerDay ?? []).padding(.top, 12)

            if model.hasStory && (!topics.isEmpty || refreshing) {
                heading("What you used Gizzi for")
                if refreshing {
                    MemoryShimmer(widths: [1, 0.7, 0.88, 0.64, 0.8])
                } else {
                    topicBar(topics)
                    VStack(alignment: .leading, spacing: 8) {
                        ForEach(Array(topics.enumerated()), id: \.offset) { i, t in
                            HStack(alignment: .top, spacing: 8) {
                                Circle().fill(tone(i)).frame(width: 8, height: 8).padding(.top, 5)
                                VStack(alignment: .leading, spacing: 2) {
                                    HStack {
                                        Text(t.label).font(.subheadline.weight(.medium)).foregroundColor(Color("TextPrimary"))
                                        Spacer()
                                        Text("\(Int(t.percent.rounded()))%").font(.footnote).foregroundColor(Color("TextSecondary"))
                                    }
                                    if let desc = t.description, !desc.isEmpty {
                                        Text(desc).font(.footnote).foregroundColor(Color("TextSecondary"))
                                    }
                                }
                            }
                        }
                    }
                    .padding(.top, 10)
                }
            }

            if model.hasStory && !prompts.isEmpty && !refreshing {
                heading("A moment to reflect")
                VStack(alignment: .leading, spacing: 8) {
                    ForEach(Array(prompts.enumerated()), id: \.offset) { _, q in
                        Text(q).font(.subheadline).foregroundColor(Color("TextPrimary"))
                            .padding(12)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .background(RoundedRectangle(cornerRadius: 12).fill(Color("BgPanel")))
                    }
                }
            }

            deleteRow.padding(.top, 28)
        }
    }

    private var deleteRow: some View {
        VStack(alignment: .leading, spacing: 6) {
            if confirmDelete {
                HStack(spacing: 8) {
                    Text("Delete every stored reflection?").font(.footnote).foregroundColor(Color("TextSecondary"))
                    Spacer()
                    Button("Cancel") { confirmDelete = false }.buttonStyle(.bordered).disabled(model.deleting)
                    Button(model.deleting ? "Deleting…" : "Delete", role: .destructive) {
                        Task { if await model.deleteAll() { confirmDelete = false } }
                    }
                    .buttonStyle(.bordered)
                    .disabled(model.deleting)
                }
                .font(.footnote.weight(.medium))
            } else {
                Button("Delete stored reflections") { confirmDelete = true }
                    .font(.footnote)
                    .foregroundColor(Color("TextSecondary"))
            }
            if let e = model.deleteError { Text(e).font(.caption).foregroundColor(Theme.statusError) }
        }
    }

    private func heading(_ text: String) -> some View {
        Text(text)
            .font(.subheadline.weight(.semibold))
            .foregroundColor(Color("TextPrimary"))
            .padding(.top, 24)
            .padding(.bottom, 8)
    }

    private func stat(_ value: String, _ label: String) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(value).font(.headline).foregroundColor(Color("TextPrimary")).lineLimit(1).minimumScaleFactor(0.7)
            Text(label).font(.caption2).foregroundColor(Color("TextSecondary"))
        }
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: 12).fill(Color("BgPanel")))
    }

    private func hourText(_ h: Int?) -> String {
        guard let h else { return "None yet" }
        return "\(h % 12 == 0 ? 12 : h % 12):00 \(h < 12 ? "AM" : "PM")"
    }

    /// Neutral tones only (no tan), as the web TONES.
    private func tone(_ i: Int) -> Color {
        let tones: [Color] = [Color("TextPrimary"), Color("TextSecondary"), Color("TextTertiary"), Color("FillNeutral"), Color("BorderSubtle")]
        return tones[i % tones.count]
    }

    private func topicBar(_ topics: [ReflectTopic]) -> some View {
        GeometryReader { geo in
            let total = topics.reduce(0) { $0 + max(1, $1.percent) }
            HStack(spacing: 2) {
                ForEach(Array(topics.enumerated()), id: \.offset) { i, t in
                    tone(i).frame(width: max(2, (geo.size.width - CGFloat(topics.count - 1) * 2) * CGFloat(max(1, t.percent) / total)))
                }
            }
        }
        .frame(height: 10)
        .clipShape(Capsule())
    }
}

/// Chats per day: a line in the text colour on a hairline base.
private struct ReflectActivityChart: View {
    let points: [ReflectPoint]

    var body: some View {
        VStack(spacing: 4) {
            Canvas { ctx, size in
                var base = Path()
                base.move(to: CGPoint(x: 0, y: size.height - 1))
                base.addLine(to: CGPoint(x: size.width, y: size.height - 1))
                ctx.stroke(base, with: .color(Color("BorderSubtle")), lineWidth: 1)
                guard points.count > 1 else { return }
                let maxV = max(1, points.map(\.value).max() ?? 1)
                let step = size.width / CGFloat(points.count - 1)
                var line = Path()
                for (i, p) in points.enumerated() {
                    let pt = CGPoint(x: CGFloat(i) * step, y: size.height - 4 - CGFloat(p.value / maxV) * (size.height - 10))
                    if i == 0 { line.move(to: pt) } else { line.addLine(to: pt) }
                }
                ctx.stroke(line, with: .color(Color("TextPrimary")), style: StrokeStyle(lineWidth: 1.6, lineCap: .round, lineJoin: .round))
            }
            .frame(height: 64)
            if let first = points.first, let last = points.last {
                HStack {
                    Text(dayLabel(first.day)); Spacer()
                    Text(dayLabel(points[points.count / 2].day)); Spacer()
                    Text(dayLabel(last.day))
                }
                .font(.caption2)
                .foregroundColor(Color("TextTertiary"))
            }
        }
        .accessibilityElement()
        .accessibilityLabel("Chats per day")
    }

    private func dayLabel(_ day: String) -> String {
        let f = DateFormatter()
        f.dateFormat = "yyyy-MM-dd"
        guard let d = f.date(from: String(day.prefix(10))) else { return day }
        let out = DateFormatter()
        out.setLocalizedDateFormatFromTemplate("MMMd")
        return out.string(from: d)
    }
}
