import SwiftUI

// Shared parts of the memory pages (Shell IA 2I1-5; web allternit-ai
// src/views/settings/memory/*). Settings › Memory and the bot Memory page are
// built from these:
// - MemoryCapsuleBar: the top-right capsule, Search · Summary | Saved · Ask/Add (M7 pick a).
// - MemoryStatusStrip: status lines on top (Sleep, Memory Drive, plus page lines
//   such as Behavior and Reflect); a line opens its full card in a sheet.
// - MemorySummaryModel + MemorySummaryBody + MemoryAskBar: SUMMARY.md and
//   "Ask or update" → "Changed N · Undo".
// - SavedMemoriesModel + SavedMemoriesList: GET /memory/saved, edit in place,
//   forget with an in-row OK; optional groups (the bot page).
// - UserBehaviorModel + MemoryBehaviorSheet: Settings › Memory › Behavior.
// Every empty state uses the animated EmptyArt; loading uses shimmer bars.

enum MemoryHubTab: String, CaseIterable, Identifiable {
    case summary, saved
    var id: String { rawValue }
    var label: String { self == .summary ? "Summary" : "Saved" }
}

// MARK: - Capsule

/// The memory pages' top-right capsule, for a `.topBarTrailing` toolbar item.
/// Search opens the page's top search; the segment switches the view; the
/// round action is Ask on Summary and Add on Saved.
struct MemoryCapsuleBar: View {
    @Binding var tab: MemoryHubTab
    var searchLabel: String = "Search memory"
    var busy = false
    let onSearch: () -> Void
    let onAction: () -> Void

    /// What the docked title keeps clear of: search 44 + segment ~132 + action 44 + gaps.
    static let reserve: CGFloat = 16 + 44 + 8 + 132 + 8 + 44 + 8

    var body: some View {
        HStack(spacing: 8) {
            icon("magnifyingglass", searchLabel, action: onSearch)
            HStack(spacing: 2) {
                ForEach(MemoryHubTab.allCases) { option in
                    Button {
                        Haptics.light()
                        withAnimation(.easeOut(duration: 0.16)) { tab = option }
                    } label: {
                        Text(option.label)
                            .font(.footnote.weight(tab == option ? .semibold : .regular))
                            .foregroundColor(Color(tab == option ? "TextPrimary" : "TextSecondary"))
                            .padding(.horizontal, 10)
                            .frame(height: 30)
                            .background(Capsule().fill(tab == option ? Color("FillNeutral") : .clear))
                            .contentShape(Capsule())
                    }
                    .buttonStyle(.plain)
                    .accessibilityAddTraits(tab == option ? .isSelected : [])
                }
            }
            .padding(2)
            .accessibilityElement(children: .contain)
            .accessibilityLabel("Memory view")
            icon(tab == .summary ? "bubble.left" : "plus", tab == .summary ? "Ask or update memory" : "Add a memory", action: onAction)
        }
        .opacity(busy ? 0.5 : 1)
        .disabled(busy)
    }

    private func icon(_ name: String, _ label: String, action: @escaping () -> Void) -> some View {
        Button {
            Haptics.light()
            action()
        } label: {
            Image(systemName: name)
                .font(.system(size: 17))
                .foregroundColor(Color("TextPrimary"))
                .frame(width: 44, height: 44)
                .contentShape(Circle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
    }
}

// MARK: - Shimmer

/// Loading / rewriting bars: neutral fills only; still under Reduce Motion.
struct MemoryShimmer: View {
    var widths: [CGFloat] = [1, 0.94, 0.97, 0.62]
    var label: String? = nil
    @ReducedMotion private var reduceMotion
    @State private var lit = false

    var body: some View {
        VStack(alignment: .leading, spacing: 9) {
            ForEach(Array(widths.enumerated()), id: \.offset) { _, w in
                GeometryReader { geo in
                    RoundedRectangle(cornerRadius: 4)
                        .fill(Color("FillNeutral"))
                        .frame(width: geo.size.width * w, height: 10)
                }
                .frame(height: 10)
            }
        }
        .opacity(reduceMotion ? 0.8 : (lit ? 0.45 : 1))
        .onAppear {
            guard !reduceMotion else { return }
            withAnimation(.easeInOut(duration: 0.9).repeatForever(autoreverses: true)) { lit = true }
        }
        .accessibilityElement()
        .accessibilityLabel(label ?? "Loading")
    }
}

// MARK: - Status strip

struct MemoryStatusLine: Identifiable {
    let id: String
    let name: String
    let icon: String
    /// Empty while loading (a short shimmer shows).
    let text: String
    var attention = false
    var live = false
    let open: () -> Void
}

/// Status lines on top of the memory pages (M7 option 2). Each line opens its card.
struct MemoryStatusStrip: View {
    let lines: [MemoryStatusLine]
    var title: String? = nil

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            if let title {
                Text(title.uppercased())
                    .font(.caption2.weight(.semibold))
                    .tracking(0.5)
                    .foregroundColor(Color("TextTertiary"))
                    .padding(.horizontal, 4)
            }
            VStack(spacing: 0) {
                ForEach(Array(lines.enumerated()), id: \.element.id) { i, line in
                    row(line)
                    if i < lines.count - 1 { Divider().background(Color("BorderSubtle")).padding(.leading, 46) }
                }
            }
            .background(RoundedRectangle(cornerRadius: 14, style: .continuous).fill(Color("BgPanel")))
            .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).stroke(Color("BorderSubtle")))
        }
    }

    private func row(_ line: MemoryStatusLine) -> some View {
        Button {
            Haptics.light()
            line.open()
        } label: {
            HStack(spacing: 10) {
                Image(systemName: line.icon)
                    .font(.system(size: 15))
                    .foregroundColor(Color("TextSecondary"))
                    .frame(width: 22)
                Text(line.name)
                    .font(.subheadline.weight(.medium))
                    .foregroundColor(Color("TextPrimary"))
                Spacer(minLength: 8)
                if line.text.isEmpty {
                    RoundedRectangle(cornerRadius: 4).fill(Color("FillNeutral")).frame(width: 70, height: 10)
                } else {
                    HStack(spacing: 6) {
                        if line.live { ProgressView().controlSize(.mini) }
                        if line.attention { Circle().fill(Theme.statusWarning).frame(width: 7, height: 7) }
                        Text(line.text)
                            .font(.footnote)
                            .foregroundColor(Color("TextSecondary"))
                            .lineLimit(1)
                    }
                }
                Image(systemName: "chevron.right")
                    .font(.system(size: 11, weight: .bold))
                    .foregroundColor(Color("TextTertiary"))
            }
            .padding(.horizontal, 14)
            .frame(minHeight: 48)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(line.text.isEmpty ? line.name : "\(line.name), \(line.text)")
        .accessibilityHint("Opens \(line.name)")
    }
}

/// "12 min ago", "2 h ago", "yesterday", "3 days ago" (web agoText).
func memoryAgoText(_ iso: String?) -> String {
    guard let iso, let date = BotTime.date(iso) else { return "" }
    let min = max(0, Int((Date().timeIntervalSince(date) / 60).rounded()))
    if min < 1 { return "just now" }
    if min < 60 { return "\(min) min ago" }
    let h = Int((Double(min) / 60).rounded())
    if h < 24 { return "\(h) h ago" }
    let d = Int((Double(h) / 24).rounded())
    return d == 1 ? "yesterday" : "\(d) days ago"
}

/// The Sleep and Memory Drive lines (web useSleepLine / useDriveLine).
@MainActor
final class MemoryUpkeepModel: ObservableObject {
    @Published private(set) var sleep = ""
    @Published private(set) var sleepAttention = false
    @Published private(set) var sleeping = false
    @Published private(set) var drive = ""
    @Published private(set) var driveAttention = false
    /// The Sleep sheet is open: it loads and polls itself, so the line waits.
    var paused = false

    private let client = MemoryClient()

    func load() async {
        async let s: Void = loadSleep()
        async let d: Void = loadDrive()
        _ = await (s, d)
    }

    /// Re-checks every 15 s while a sleep runs and the Sleep sheet is closed.
    func pollWhileSleeping() async {
        while !Task.isCancelled {
            try? await Task.sleep(nanoseconds: 15_000_000_000)
            if sleeping && !paused { await loadSleep() }
        }
    }

    func loadSleep() async {
        do {
            let status = try await client.sleepStatus()
            var disputes = 0
            if MemorySleep.isOn(status) {
                let open = (try? await client.memoryDisputes(state: "needs_user")) ?? []
                disputes = open.count
            }
            let last = status.lastCycle
            sleeping = last?.state == "running"
            sleepAttention = false
            switch MemorySleep.shown(status, disputesNeedingYou: disputes) {
            case .off: sleep = "Off"
            case .sleeping: sleep = "Sleeping now"
            case .disputes:
                sleep = disputes == 1 ? "1 waits for your OK" : "\(disputes) wait for your OK"
                sleepAttention = true
            case .error:
                sleep = "Last sleep failed"
                sleepAttention = true
            case .debt: sleep = "Due for a sleep"
            case .report:
                let ago = memoryAgoText(last?.finishedAt ?? last?.startedAt)
                sleep = ago.isEmpty ? "Slept" : "Slept \(ago)"
            case .empty: sleep = "Not slept yet"
            }
        } catch is CancellationError {
        } catch {
            sleeping = false
            sleepAttention = false
            switch MemorySleep.unavailable(from: error) {
            case .noComputer, .computerOffline: sleep = "Needs a computer"
            case .oldRuntime: sleep = "Needs an update"
            case .signedOut: sleep = "Sign in"
            case .error: sleep = "Couldn't load"
            }
        }
    }

    func loadDrive() async {
        do {
            let drive = MemoryDriveAPI.personal
            async let info = MemoryDriveAPI.info(drive)
            async let tree = MemoryDriveAPI.tree(drive)
            async let commits = MemoryDriveAPI.history("", drive: drive, limit: 1)
            let i = try await info
            let files = (try? await tree)?.count
            let ago = memoryAgoText((try? await commits)?.first?.timestamp)
            let count = files.map { $0 == 1 ? "1 file" : "\($0) files" }
            self.drive = [count, ago.isEmpty ? nil : ago].compactMap { $0 }.joined(separator: " · ")
            if self.drive.isEmpty { self.drive = "Ready" }
            driveAttention = (i.pendingWrites ?? 0) > 0
        } catch is CancellationError {
        } catch {
            driveAttention = false
            switch MemoryHubFailure.from(error) {
            case .noEngine: drive = "Needs a computer"
            case .signedOut: drive = "Sign in"
            case .oldRuntime: drive = "Needs an update"
            case .failed: drive = "Couldn't load"
            }
        }
    }
}

/// Sleep's full card (MemorySleepSection) in a sheet.
struct MemorySleepSheet: View {
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            ScrollView {
                MemorySleepSection(refreshToken: 0)
                    .padding(.bottom, 24)
            }
            .background(Color("BgPrimary"))
            .navigationTitle("Sleep")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .topBarTrailing) { Button("Done") { dismiss() } } }
        }
    }
}

/// The Memory Drive screen in a sheet.
struct MemoryDriveSheet: View {
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            MemoryDriveView()
                .toolbar { ToolbarItem(placement: .topBarLeading) { Button("Done") { dismiss() } } }
        }
    }
}

// MARK: - Summary

@MainActor
final class MemorySummaryModel: ObservableObject {
    enum State: Equatable { case loading, ready, failure(MemoryHubFailure) }
    struct Outcome: Equatable {
        var changed: Int
        var token: String?
        var undone = false
        var undoError: String? = nil
    }

    let botId: String?
    @Published private(set) var state: State = .loading
    @Published private(set) var summary: MemorySummary? = nil
    @Published private(set) var regenerating = false
    @Published private(set) var regenerateError: String? = nil
    @Published private(set) var asking = false
    @Published private(set) var askError: String? = nil
    @Published var outcome: Outcome? = nil
    /// Runs after an ask or undo changed memories.
    var onChanged: (@MainActor () -> Void)? = nil

    init(botId: String? = nil) { self.botId = botId }

    func reload() async {
        if summary == nil { state = .loading }
        do {
            summary = try await MemoryHubClient.summary(botId: botId)
            state = .ready
        } catch is CancellationError {
        } catch {
            state = .failure(MemoryHubFailure.from(error))
        }
    }

    func regenerate() async {
        regenerating = true
        regenerateError = nil
        defer { regenerating = false }
        do {
            summary = try await MemoryHubClient.regenerate(botId: botId)
            state = .ready
        } catch {
            let failure = MemoryHubFailure.from(error)
            // Keep the old text on a failed refresh; say so beside it.
            if summary != nil, case .failed = failure { regenerateError = "Couldn't rewrite the summary. Try again." }
            else { state = .failure(failure) }
        }
    }

    func ask(_ text: String) async -> Bool {
        let t = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !t.isEmpty else { return false }
        asking = true
        askError = nil
        defer { asking = false }
        do {
            let r = try await MemoryHubClient.ask(t, botId: botId)
            outcome = Outcome(changed: r.changes.count, token: r.changes.isEmpty ? nil : r.undoToken)
            if !r.changes.isEmpty {
                onChanged?()
                await reload()
            }
            return true
        } catch {
            askError = MemoryHubFailure.editText(error)
            return false
        }
    }

    func undo() async {
        guard let token = outcome?.token else { return }
        asking = true
        defer { asking = false }
        do {
            try await MemoryHubClient.undo(token: token, botId: botId)
            outcome?.token = nil
            outcome?.undone = true
            onChanged?()
            await reload()
        } catch {
            outcome?.token = nil
            if case APIError.httpError(let status, _) = error, status == 404 {
                outcome?.undoError = "Undo has expired (it lasts 15 minutes)."
            } else {
                outcome?.undoError = MemoryHubFailure.editText(error)
            }
        }
    }
}

/// Plain words for a failure that has no Try again.
func memoryFailureText(_ failure: MemoryHubFailure, oldRuntime: String) -> String {
    switch failure {
    case .signedOut: return "Sign in to Allternit to see and change your memory."
    case .noEngine: return "Memory needs a running computer or Allternit Cloud. Start one and try again."
    case .oldRuntime: return oldRuntime
    case .failed(let message): return message
    }
}

struct MemorySummaryBody: View {
    @ObservedObject var model: MemorySummaryModel
    var query: String = ""
    var emptyHint = "Things you ask Allternit to remember show up here as a short summary. Use Ask to tell it something."

    var body: some View {
        switch model.state {
        case .loading:
            MemoryShimmer(widths: [0.55, 1, 0.94, 0.97, 0.62], label: "Loading the summary")
                .padding(.vertical, 8)
        case .failure(let failure):
            if case .failed(let message) = failure {
                FriendlyInlineStateView(style: .error, icon: "exclamationmark.triangle", title: "Couldn't load the summary",
                                        message: message, actionTitle: "Try again", action: { Task { await model.reload() } })
            } else {
                Text(memoryFailureText(failure, oldRuntime: "Memory summaries need a newer Allternit. Update Allternit to see one."))
                    .font(.footnote).foregroundColor(Color("TextSecondary"))
            }
        case .ready:
            if let s = model.summary, !s.isEmpty {
                written(s)
            } else {
                let none = (model.summary?.entryCount ?? 0) == 0
                FriendlyStateView(
                    style: .empty, icon: "brain",
                    title: none ? "Nothing to summarise yet." : "No summary yet.",
                    message: none ? emptyHint : "Allternit can write a short summary of your \(model.summary?.entryCount ?? 0) saved memories.",
                    actionTitle: none ? nil : "Write summary",
                    action: none ? nil : { Task { await model.regenerate() } },
                    art: .memory, size: .panel
                )
                .frame(maxWidth: .infinity)
            }
        }
    }

    @ViewBuilder
    private func written(_ s: MemorySummary) -> some View {
        let q = query.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let sections = s.sections.filter { !$0.body.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
        let overviewHit = q.isEmpty || "overview \(s.overview)".lowercased().contains(q)
        let shown = q.isEmpty ? sections : sections.filter { "\($0.title) \($0.body)".lowercased().contains(q) }
        VStack(alignment: .leading, spacing: 14) {
            if model.regenerating { MemoryShimmer(widths: [1, 0.9, 0.7], label: "Rewriting the summary") }
            if let err = model.regenerateError {
                Text(err).font(.caption).foregroundColor(Theme.statusError)
            }
            if overviewHit, !s.overview.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                paragraphs(s.overview)
            }
            ForEach(Array(shown.enumerated()), id: \.offset) { _, section in
                VStack(alignment: .leading, spacing: 6) {
                    if !section.title.isEmpty {
                        Text(section.title).font(.subheadline.weight(.semibold)).foregroundColor(Color("TextPrimary"))
                    }
                    paragraphs(section.body)
                }
            }
            if !q.isEmpty && !overviewHit && shown.isEmpty {
                FriendlyInlineStateView(title: "Nothing in the summary mentions “\(query.trimmingCharacters(in: .whitespaces))”.", art: .search)
            }
            let updated = memoryAgoText(s.updatedAt)
            let meta = [
                updated.isEmpty ? nil : "Updated \(updated)",
                s.entryCount > 0 ? "from \(s.entryCount == 1 ? "1 saved memory" : "\(s.entryCount) saved memories")" : nil,
                s.stale ? "memories changed since" : nil,
            ].compactMap { $0 }.joined(separator: " · ")
            if !meta.isEmpty || s.stale {
                HStack(spacing: 8) {
                    Text(meta).font(.caption).foregroundColor(Color("TextTertiary"))
                    if s.stale && !model.regenerating {
                        // Regenerate spends model tokens: only from this tap.
                        Button("Regenerate") { Task { await model.regenerate() } }
                            .font(.caption.weight(.semibold))
                    }
                }
            }
        }
        .opacity(model.regenerating ? 0.6 : 1)
    }

    private func paragraphs(_ text: String) -> some View {
        let parts = text.components(separatedBy: "\n\n")
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
        return VStack(alignment: .leading, spacing: 8) {
            ForEach(Array(parts.enumerated()), id: \.offset) { _, p in
                Text(p.replacingOccurrences(of: "\n- ", with: "\n• ").replacingOccurrences(of: "\n* ", with: "\n• ")
                        .replacingOccurrences(of: "^[-*] ", with: "• ", options: .regularExpression))
                    .font(.subheadline)
                    .foregroundColor(Color("TextPrimary"))
                    .fixedSize(horizontal: false, vertical: true)
                    .textSelection(.enabled)
            }
        }
    }
}

/// The pinned "Ask or update" box with its "Changed N · Undo" line.
struct MemoryAskBar: View {
    @ObservedObject var model: MemorySummaryModel
    var focused: FocusState<Bool>.Binding
    var placeholder = "Ask or update: “forget my old address”"
    @State private var draft = ""

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            if let line = outcomeLine {
                HStack(spacing: 6) {
                    Text(line.text).font(.caption).foregroundColor(line.error ? Theme.statusError : Color("TextSecondary"))
                    if model.outcome?.token != nil {
                        Text("·").font(.caption).foregroundColor(Color("TextTertiary"))
                        Button("Undo") { Task { await model.undo() } }
                            .font(.caption.weight(.semibold))
                            .disabled(model.asking)
                    }
                }
                .padding(.horizontal, 4)
            }
            MemoryInputRow(text: $draft, placeholder: placeholder, label: "Ask or update memory",
                           sendLabel: "Send to memory", busy: model.asking,
                           disabled: model.state != .ready || model.regenerating, focused: focused) {
                Task { if await model.ask(draft) { draft = "" } }
            }
            .onChange(of: draft) { _, _ in
                if let o = model.outcome, o.token == nil { model.outcome = nil }
            }
        }
    }

    private var outcomeLine: (text: String, error: Bool)? {
        if let e = model.askError { return (e, true) }
        guard let o = model.outcome else { return nil }
        if let e = o.undoError { return (e, true) }
        if o.undone { return ("Undone.", false) }
        if o.changed == 0 { return ("Nothing needed to change.", false) }
        return (o.changed == 1 ? "Changed 1" : "Changed \(o.changed)", false)
    }
}

/// One pinned text field with a round send button (Ask bar, Add bar).
struct MemoryInputRow: View {
    @Binding var text: String
    let placeholder: String
    let label: String
    let sendLabel: String
    var busy = false
    var disabled = false
    var focused: FocusState<Bool>.Binding
    let onSubmit: () -> Void

    var body: some View {
        HStack(spacing: 8) {
            TextField(placeholder, text: $text, axis: .vertical)
                .lineLimit(1...4)
                .font(.subheadline)
                .foregroundColor(Color("TextPrimary"))
                .focused(focused)
                .submitLabel(.send)
                .onSubmit(send)
                .onChange(of: text) { _, new in if new.count > 2000 { text = String(new.prefix(2000)) } }
                .disabled(disabled)
                .accessibilityLabel(label)
            Button(action: send) {
                Group {
                    if busy { ProgressView().controlSize(.small) }
                    else { Image(systemName: "arrow.up").font(.system(size: 15, weight: .semibold)) }
                }
                .foregroundColor(Color("BgPrimary"))
                .frame(width: 32, height: 32)
                .background(Circle().fill(Color("TextPrimary")))
            }
            .buttonStyle(.plain)
            .disabled(disabled || busy || text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            .opacity(disabled || text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? 0.4 : 1)
            .accessibilityLabel(sendLabel)
        }
        .padding(.leading, 14)
        .padding(.trailing, 6)
        .padding(.vertical, 6)
        .background(RoundedRectangle(cornerRadius: 22, style: .continuous).fill(Color("BgPanel")))
        .overlay(RoundedRectangle(cornerRadius: 22, style: .continuous).stroke(Color("BorderSubtle")))
    }

    private func send() {
        guard !disabled, !busy, !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return }
        onSubmit()
    }
}

/// The bottom pin of a memory page: the bar plus a short notice above it.
struct MemoryPinnedBar<Content: View>: View {
    var notice: String? = nil
    @ViewBuilder var content: () -> Content

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            if let notice {
                Text(notice).font(.caption).foregroundColor(Color("TextSecondary")).padding(.horizontal, 4)
            }
            content()
        }
        .padding(.horizontal, 16)
        .padding(.top, 8)
        .padding(.bottom, 8)
        .background(Color("BgPrimary").opacity(0.96).ignoresSafeArea(edges: .bottom))
    }
}

// MARK: - Saved

@MainActor
final class SavedMemoriesModel: ObservableObject {
    enum State: Equatable { case loading, ready, failure(MemoryHubFailure) }

    let botId: String?
    @Published private(set) var state: State = .loading
    @Published var rows: [SavedMemory] = []
    var onChanged: (@MainActor () -> Void)? = nil

    init(botId: String? = nil) { self.botId = botId }

    func reload() async {
        if state != .ready { state = .loading }
        do {
            rows = try await MemoryHubClient.listSaved(botId: botId)
            state = .ready
        } catch is CancellationError {
        } catch {
            state = .failure(MemoryHubFailure.from(error))
        }
    }

    /// Returns an error line, or nil when it saved.
    func edit(_ row: SavedMemory, text: String) async -> String? {
        do {
            let ref = try await MemoryHubClient.editEntry(ref: row.ref, text: text)
            if let i = rows.firstIndex(where: { $0.ref == row.ref }) {
                rows[i].text = text
                rows[i].ref = ref
                if let parsed = MemoryHubClient.parseRef(ref) { rows[i].id = parsed.id }
            }
            onChanged?()
            return nil
        } catch {
            return MemoryHubFailure.editText(error)
        }
    }

    func forget(_ row: SavedMemory) async -> String? {
        do {
            try await MemoryHubClient.deleteEntry(ref: row.ref)
        } catch {
            // Already gone counts as forgotten.
            if case APIError.httpError(let status, _) = error, status == 404 {} else { return MemoryHubFailure.editText(error) }
        }
        rows.removeAll { $0.ref == row.ref }
        onChanged?()
        return nil
    }
}

struct SavedMemoryGroup {
    let id: String
    let label: String
    let match: (SavedMemory) -> Bool
}

struct SavedMemoriesList: View {
    @ObservedObject var model: SavedMemoriesModel
    var query: String = ""
    /// Labelled groups (the bot page); a row goes in the first group it matches.
    var groups: [SavedMemoryGroup]? = nil
    var emptyHint = "Things you ask Allternit to remember are saved here. Use Add to save one yourself."
    /// One more button per row, before Edit (the bot page: Share with every bot).
    var rowAction: ((SavedMemory) -> AnyView?)? = nil

    var body: some View {
        switch model.state {
        case .loading:
            MemoryShimmer(widths: [0.72, 0.58, 0.84, 0.46], label: "Loading saved memories").padding(.vertical, 8)
        case .failure(let failure):
            if case .failed(let message) = failure {
                FriendlyInlineStateView(style: .error, icon: "exclamationmark.triangle", title: "Couldn't load saved memories",
                                        message: message, actionTitle: "Try again", action: { Task { await model.reload() } })
            } else {
                Text(memoryFailureText(failure, oldRuntime: "Saved memories need a newer Allternit. Update Allternit to see them here."))
                    .font(.footnote).foregroundColor(Color("TextSecondary"))
            }
        case .ready:
            if model.rows.isEmpty {
                FriendlyStateView(style: .empty, icon: "brain", title: "No saved memories yet.", message: emptyHint, art: .memory, size: .panel)
                    .frame(maxWidth: .infinity)
            } else {
                list
            }
        }
    }

    @ViewBuilder private var list: some View {
        let q = query.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let shown = q.isEmpty ? model.rows : model.rows.filter { $0.text.lowercased().contains(q) }
        if shown.isEmpty {
            FriendlyInlineStateView(title: "No saved memory mentions “\(query.trimmingCharacters(in: .whitespaces))”.", art: .search)
        } else if let groups {
            VStack(alignment: .leading, spacing: 18) {
                ForEach(Array(groups.enumerated()), id: \.element.id) { gi, group in
                    let rows = shown.filter { r in group.match(r) && !groups.prefix(gi).contains { $0.match(r) } }
                    if !rows.isEmpty {
                        VStack(alignment: .leading, spacing: 4) {
                            Text("\(group.label) · \(rows.count)")
                                .font(.caption.weight(.semibold))
                                .foregroundColor(Color("TextTertiary"))
                            rowsView(rows)
                        }
                        .id("memory-group-\(group.id)")
                    }
                }
            }
        } else {
            rowsView(shown)
        }
    }

    private func rowsView(_ rows: [SavedMemory]) -> some View {
        VStack(spacing: 0) {
            ForEach(rows) { row in
                SavedMemoryRow(row: row, model: model, extra: rowAction?(row))
                    .id(row.ref)
                Divider().background(Color("BorderSubtle"))
            }
        }
    }
}

private struct SavedMemoryRow: View {
    let row: SavedMemory
    @ObservedObject var model: SavedMemoriesModel
    let extra: AnyView?

    private enum Mode { case view, edit, forget }
    @State private var mode: Mode = .view
    @State private var draft = ""
    @State private var busy = false
    @State private var error: String? = nil
    @FocusState private var editing: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            if mode == .edit {
                TextField("Edit memory", text: $draft, axis: .vertical)
                    .lineLimit(1...8)
                    .font(.subheadline)
                    .focused($editing)
                    .padding(10)
                    .background(RoundedRectangle(cornerRadius: 10).fill(Color("BgSecondary")))
                    .accessibilityLabel("Edit memory")
                HStack(spacing: 8) {
                    Spacer()
                    Button("Cancel") { cancel() }.buttonStyle(.bordered).disabled(busy)
                    Button(busy ? "Saving…" : "Save") { Task { await save() } }
                        .buttonStyle(.bordered)
                        .fontWeight(.semibold)
                        .disabled(busy || draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
                .font(.footnote.weight(.medium))
            } else {
                HStack(alignment: .top, spacing: 6) {
                    Text(row.text)
                        .font(.subheadline)
                        .foregroundColor(Color("TextPrimary"))
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .textSelection(.enabled)
                    if mode == .view {
                        if let extra { extra }
                        iconButton("pencil", "Edit memory") {
                            draft = row.text
                            mode = .edit
                            editing = true
                        }
                        iconButton("trash", "Forget memory") { mode = .forget }
                    }
                }
                if mode == .forget {
                    HStack(spacing: 8) {
                        Text("Forget this?").font(.footnote).foregroundColor(Color("TextSecondary"))
                        Spacer()
                        Button("Keep") { mode = .view }.buttonStyle(.bordered).disabled(busy)
                        Button(busy ? "Forgetting…" : "Forget", role: .destructive) { Task { await forget() } }
                            .buttonStyle(.bordered)
                            .disabled(busy)
                    }
                    .font(.footnote.weight(.medium))
                }
            }
            if let error {
                Text(error).font(.caption).foregroundColor(Theme.statusError)
            }
        }
        .padding(.vertical, 10)
    }

    private func iconButton(_ name: String, _ label: String, action: @escaping () -> Void) -> some View {
        Button {
            Haptics.light()
            error = nil
            action()
        } label: {
            Image(systemName: name)
                .font(.system(size: 14))
                .foregroundColor(Color("TextTertiary"))
                .frame(width: 32, height: 32)
                .contentShape(Circle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
    }

    private func cancel() {
        mode = .view
        error = nil
    }

    private func save() async {
        let t = draft.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !t.isEmpty else { return }
        if t == row.text { cancel(); return }
        busy = true
        defer { busy = false }
        if let e = await model.edit(row, text: t) { error = e } else { cancel() }
    }

    private func forget() async {
        busy = true
        defer { busy = false }
        if let e = await model.forget(row) { error = e; mode = .view }
    }
}

// MARK: - Behavior (yours)

@MainActor
final class UserBehaviorModel: ObservableObject {
    enum State: Equatable { case loading, ready, oldRuntime, failure(MemoryHubFailure) }
    @Published private(set) var state: State = .loading
    @Published private(set) var style = UserBehaviorStyle(stops: [:], instructions: "")
    @Published private(set) var saveError: String? = nil
    @Published private(set) var saved = false
    private var stored = UserBehaviorStyle(stops: [:], instructions: "")

    /// The status strip's Behavior line.
    var line: String {
        switch state {
        case .loading: return ""
        case .ready: return style.line
        case .oldRuntime: return "Needs an update"
        case .failure(.signedOut): return "Sign in"
        case .failure: return "Couldn't load"
        }
    }

    func reload() async {
        do {
            if let s = try await MemoryHubClient.userBehavior() {
                style = s
                stored = s
                state = .ready
            } else {
                state = .oldRuntime
            }
        } catch is CancellationError {
        } catch {
            let f = MemoryHubFailure.from(error)
            state = f == .oldRuntime ? .oldRuntime : .failure(f)
        }
    }

    func save(_ patch: [String: String]) async {
        saveError = nil
        saved = false
        for (k, v) in patch {
            if let f = BehaviorField(rawValue: k), let s = BehaviorStop(rawValue: v) { style.stops[f] = s }
            if k == "instructions" { style.instructions = v }
        }
        do {
            let s = try await MemoryHubClient.saveUserBehavior(patch) ?? style
            style = s
            stored = s
            saved = true
        } catch {
            style = stored
            saveError = MemoryHubFailure.from(error) == .signedOut ? "Sign in to Allternit to change Behavior." : "Couldn't save. Try again."
        }
    }
}

/// Settings › Memory › Behavior: how Gizzi responds. Four three-stop sliders
/// and instructions; no scope picker (M8). A bot's own Behavior is on its page.
struct MemoryBehaviorSheet: View {
    @ObservedObject var model: UserBehaviorModel
    @Environment(\.dismiss) private var dismiss
    @State private var draft: String? = nil
    @FocusState private var editing: Bool

    var body: some View {
        NavigationStack {
            Form {
                switch model.state {
                case .ready:
                    Section {
                        ForEach(BehaviorField.allCases) { field in slider(field) }
                    } footer: {
                        Text("How Gizzi sounds in every chat. A bot that sets its own Behavior uses its own; anything it leaves at Default follows these.")
                    }
                    Section {
                        TextField("Anything Gizzi should always do or avoid when it answers",
                                  text: Binding(get: { draft ?? model.style.instructions }, set: { draft = String($0.prefix(4000)) }),
                                  axis: .vertical)
                            .lineLimit(4...10)
                            .focused($editing)
                            .accessibilityLabel("Instructions for Gizzi")
                    } header: {
                        Text("Instructions")
                    } footer: {
                        if let e = model.saveError { Text(e).foregroundColor(Theme.statusError) }
                        else if model.saved { Text("Saved") }
                    }
                case .loading:
                    Section { MemoryShimmer(widths: [0.6, 1, 0.8], label: "Loading Behavior").padding(.vertical, 6) }
                case .oldRuntime:
                    Section { Text("Behavior needs a newer Allternit. Update Allternit to change how Gizzi responds.").foregroundColor(Color("TextSecondary")) }
                case .failure(let f):
                    Section {
                        if case .failed(let m) = f {
                            FriendlyInlineStateView(style: .error, icon: "exclamationmark.triangle", title: "Couldn't load Behavior",
                                                    message: m, actionTitle: "Try again", action: { Task { await model.reload() } })
                        } else {
                            Text(memoryFailureText(f, oldRuntime: "")).foregroundColor(Color("TextSecondary"))
                        }
                    }
                }
            }
            .scrollContentBackground(.hidden)
            .background(Color("BgPrimary"))
            .navigationTitle("Behavior")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .topBarTrailing) { Button("Done") { commit(); dismiss() } } }
            .onChange(of: editing) { _, now in if !now { commit() } }
            .task { if model.state != .ready { await model.reload() } }
        }
        .presentationDetents([.medium, .large])
    }

    private func slider(_ field: BehaviorField) -> some View {
        let stop = model.style.stop(field)
        let index = Double(BehaviorStop.allCases.firstIndex(of: stop) ?? 1)
        return VStack(alignment: .leading, spacing: 4) {
            HStack {
                Text(field.label).font(.subheadline.weight(.medium)).foregroundColor(Color("TextPrimary"))
                Spacer()
                Text(field.word(stop)).font(.footnote).foregroundColor(Color("TextSecondary"))
            }
            Slider(value: Binding(get: { index }, set: { v in
                let next = BehaviorStop.allCases[Int(v.rounded())]
                if next != stop { Task { await model.save([field.rawValue: next.rawValue]) } }
            }), in: 0...2, step: 1)
            .tint(Color("TextPrimary"))
            .accessibilityLabel(field.label)
            .accessibilityValue(field.word(stop))
            HStack { Text(field.less); Spacer(); Text("Default"); Spacer(); Text(field.more) }
                .font(.caption2)
                .foregroundColor(Color("TextTertiary"))
        }
        .padding(.vertical, 4)
    }

    private func commit() {
        guard let draft, draft != model.style.instructions else { self.draft = nil; return }
        Task { await model.save(["instructions": draft]); self.draft = nil }
    }
}
