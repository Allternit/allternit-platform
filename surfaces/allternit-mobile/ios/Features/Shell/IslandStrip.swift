import SwiftUI

// The Island strip at the top of the phone shell, under the status bar (Shell IA D2-15h; the Android twin is
// IslandStrip.kt, D2-15i/16j). Idle draws nothing. Working shows the job title and its four steps. Needs you is a
// card; a tap opens the Inbox (the existing Needs-you list or that kernel approval's detail). The strip never
// approves: Approve lives in the detail, behind Face ID (D2-16i).
//
// Sources, in Android's order:
//  - A pending kernel approval (`InboxStore.kernelItems`) wins and shows whether or not `bar.island` is on:
//    the flag gates the bar job system, not approvals.
//  - Otherwise the bar's active jobs (`GET bar/jobs?state=active`), only when `bar.island` is on (default off, D19).
// Polled while the app is in front, stopped in the background. No stream.

/// What the strip shows for a job.
enum IslandStripKind: Equatable { case working, waiting, needsYou, done, failed }

func islandStripKind(state: String) -> IslandStripKind {
    switch state {
    case "waiting_approval": return .needsYou
    case "input_required", "review": return .waiting
    case "completed": return .done
    case "failed", "cancelled": return .failed
    default: return .working
    }
}

/// What one strip draws: a bar job or the top kernel approval (one renderer for both).
struct IslandStripContent: Equatable {
    var kind: IslandStripKind
    /// The header word: the job title, or "Needs you".
    var head: String
    /// The quiet text beside the header.
    var side: String?
    /// Needs you only: the big line and the line under it.
    var title: String?
    var line: String?
    var steps: Int?
    var spoken: String
    var link: DeepLink?
}

/// "Needs you" lines for pending kernel approvals: the count and the top item, as the Inbox lists them.
func kernelStripLines(_ items: [KernelApproval]) -> (side: String, title: String, line: String)? {
    guard let top = items.first else { return nil }
    let who = top.kernel.assignee.flatMap { $0.isEmpty ? nil : $0 }
    let side = items.count > 1 ? "\(items.count) approvals" : (who ?? "Approval")
    let title = top.kernel.actionSummary.flatMap { $0.isEmpty ? nil : $0 } ?? "An action is waiting for your answer."
    let line = [KernelText.classLabel(top.kernel.actionClass), KernelText.timeLeft(top.kernel.deadline), "tap to review"]
        .compactMap { $0 }.joined(separator: " · ")
    return (side, title, line)
}

@MainActor
final class IslandStripStore: ObservableObject {
    static let shared = IslandStripStore()

    /// The bar's active jobs, most important first.
    @Published private(set) var jobs: [BotLiveActivityManager.BarJobSnapshot] = []
    /// A job that just left the active list, shown for `finishedShown` with its end state.
    @Published private(set) var finished: BotLiveActivityManager.BarJobSnapshot?

    static let pollSeconds: UInt64 = 30
    static let finishedShown: UInt64 = 2_600_000_000
    /// How long the receipt line stays up after you answer an approval (D2-16e).
    static let receiptShown: UInt64 = 5_000_000_000

    private var poll: Task<Void, Never>?
    private var hide: Task<Void, Never>?
    private let client = IslandBarClient()

    /// Starts the foreground poll (idempotent).
    func start() {
        guard poll == nil else { return }
        poll = Task { [weak self] in
            while !Task.isCancelled {
                await self?.refresh()
                try? await Task.sleep(nanoseconds: Self.pollSeconds * 1_000_000_000)
            }
        }
    }

    /// Stops it (the app went to the background).
    func stop() {
        poll?.cancel(); poll = nil
        hide?.cancel(); hide = nil
    }

    func refresh() async {
        await InboxStore.shared.refreshKernel()
        guard IslandBarFlag.isOn else {
            if !jobs.isEmpty { jobs = [] }
            return
        }
        // No computer, signed out or any refusal: no jobs, and the strip stays quiet.
        let rows = ((try? await BarWire.call(APIClient.shared, "GET", "bar/jobs?state=active"))?["jobs"] as? [[String: Any]]) ?? []
        let next = rows.compactMap { BarWire.snapshot($0, approverName: nil) }
            .sorted { ($0.state == "waiting_approval" ? 0 : 1) < ($1.state == "waiting_approval" ? 0 : 1) }
        let gone = jobs.filter { old in !next.contains { $0.jobId == old.jobId } }
        jobs = next
        // A job that left the list finished: read it once for its receipt or failure.
        if let last = gone.first, let end = try? await client.job(last.jobId, approverName: last.approverName),
           let snap = end.snapshot, islandStripKind(state: snap.state) == .done || islandStripKind(state: snap.state) == .failed {
            finished = snap
            hide?.cancel()
            hide = Task { [weak self] in
                try? await Task.sleep(nanoseconds: Self.finishedShown)
                if !Task.isCancelled { self?.finished = nil }
            }
        }
    }

    /// The strip's content, or nil when idle.
    func content(kernel: [KernelApproval], receipt: ReceiptNotice? = nil) -> IslandStripContent? {
        if let (side, title, line) = kernelStripLines(kernel), let top = kernel.first {
            let waiting = kernel.count > 1 ? "\(kernel.count) approvals waiting" : "An approval is waiting"
            return IslandStripContent(
                kind: .needsYou, head: "Needs you", side: side, title: title, line: line, steps: nil,
                spoken: "Needs you. \(waiting). \(title). Opens the approval",
                link: .kernelApproval(runtimeId: top.runtimeId, requestId: top.requestId))
        }
        // D2-16e: the record of the answer you just gave (Done look, no tap), only when a receipt row matched it.
        if let receipt {
            return IslandStripContent(
                kind: .done, head: "Recorded", side: KernelReceiptText.stripSide(receipt), title: nil, line: nil, steps: nil,
                spoken: "Recorded. \(receipt.line)", link: nil)
        }
        guard IslandBarFlag.isOn, let job = jobs.first ?? finished else { return nil }
        let kind = islandStripKind(state: job.state)
        let title = job.title.isEmpty ? job.appName : job.title
        var cs = TaskActivityAttributes.ContentState(state: job.state)
        cs.approverName = job.approverName
        cs.receipt = job.receipt
        cs.error = job.error
        let line = cs.stateLine
        if kind == .needsYou {
            return IslandStripContent(kind: kind, head: "Needs you", side: job.botName, title: title, line: "\(line) · tap to review",
                                      steps: nil, spoken: "\(title). \(line). Opens your Inbox", link: .inbox)
        }
        let live = kind == .working || kind == .waiting
        return IslandStripContent(kind: kind, head: title, side: line, title: nil, line: nil,
                                  steps: live ? cs.stepsReached : nil, spoken: "\(title). \(line)", link: nil)
    }
}

struct IslandStrip: View {
    @ObservedObject private var store = IslandStripStore.shared
    @ObservedObject private var inbox = InboxStore.shared
    @ObservedObject private var bar = IslandBarModel.shared
    @AppStorage(IslandBarFlag.key) private var flag = false
    @ReducedMotion private var reduceMotion
    let topInset: CGFloat

    var body: some View {
        // The bar's own capsule (open, or following its job) already owns the top: no second strip over it.
        let content = (bar.isOpen || (bar.jobId != nil && (bar.step == .live || bar.step == .done)))
            ? nil : store.content(kernel: inbox.kernelItems, receipt: inbox.receiptNotice)
        VStack {
            if let content {
                pill(content)
                    .transition(reduceMotion ? .opacity : .opacity.combined(with: .move(edge: .top)))
            }
            Spacer(minLength: 0)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .padding(.top, top)
        .animation(reduceMotion ? nil : .spring(response: 0.35, dampingFraction: 0.85), value: content)
        .onChange(of: content?.kind) { _, kind in
            if kind == .needsYou { Haptics.light() }
        }
        .task(id: inbox.receiptNotice?.receiptId) {
            guard inbox.receiptNotice != nil else { return }
            try? await Task.sleep(nanoseconds: IslandStripStore.receiptShown)
            if !Task.isCancelled { inbox.clearReceiptNotice() }
        }
    }

    /// Under the status bar, and under the bar's own idle capsule when `bar.island` shows it.
    private var top: CGFloat {
        let island = IslandBarMetrics.hasIsland(topInset: topInset)
        let capsule = (flag || launchArgumentEnabled("bar-island")) && !island ? IslandBarMetrics.handleSize.height + 6 : 0
        return topInset + 4 + capsule
    }

    @ViewBuilder private func pill(_ c: IslandStripContent) -> some View {
        let tappable = c.link != nil
        // App tokens only: the ink colour as the surface, the page colour as its text (both themes).
        let ink = Color("BgPrimary")
        let quiet = ink.opacity(0.62)
        let dot: Color = {
            switch c.kind {
            case .needsYou: return Color("AccentPrimary")
            case .done: return .green
            case .failed: return .orange
            default: return ink
            }
        }()
        let body = VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 8) {
                StripDot(color: dot, pulse: !reduceMotion && (c.kind == .working || c.kind == .waiting))
                Text(c.head)
                    .font(.system(size: 12.5, weight: .semibold))
                    .foregroundColor(c.kind == .needsYou ? dot : ink)
                    .lineLimit(1)
                    .frame(maxWidth: c.kind == .needsYou ? 78 : 120, alignment: .leading)
                if let side = c.side { Text(side).font(.system(size: 12)).foregroundColor(quiet).lineLimit(1) }
                if let steps = c.steps {
                    HStack(spacing: 3) {
                        ForEach(1...4, id: \.self) { i in
                            Capsule().fill(ink.opacity(i <= steps ? 1 : 0.28)).frame(width: 10, height: 3)
                        }
                    }
                }
            }
            if let title = c.title {
                Text(title).font(.system(size: 15, weight: .semibold)).foregroundColor(ink)
                    .lineLimit(2).padding(.top, 6).padding(.bottom, 2)
            }
            if let line = c.line { Text(line).font(.system(size: 12)).foregroundColor(quiet).lineLimit(1) }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, tappable ? 12 : 9)
        .frame(maxWidth: 360, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: tappable ? 24 : 18, style: .continuous).fill(Color("TextPrimary")))
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(c.spoken)
        .accessibilityIdentifier("islandStrip")
        if let link = c.link {
            Button {
                Haptics.light()
                DeepLinkRouter.shared.enqueue(link)
            } label: { body }
                .buttonStyle(.plain)
                .accessibilityHint("Opens it")
                .accessibilityAddTraits(.isButton)
        } else {
            body
        }
    }
}

private struct StripDot: View {
    let color: Color
    let pulse: Bool
    @State private var on = false

    var body: some View {
        Circle().fill(color).frame(width: 8, height: 8)
            .opacity(pulse ? (on ? 1 : 0.35) : 1)
            .onAppear {
                guard pulse else { return }
                withAnimation(.easeInOut(duration: 0.9).repeatForever(autoreverses: true)) { on = true }
            }
    }
}

struct IslandStripHost: ViewModifier {
    @Environment(\.scenePhase) private var scenePhase

    func body(content: Content) -> some View {
        content
            .overlay { GeometryReader { geo in IslandStrip(topInset: geo.safeAreaInsets.top).ignoresSafeArea(edges: .top) } }
            .onAppear { if scenePhase == .active { IslandStripStore.shared.start() } }
            .onChange(of: scenePhase) { _, phase in
                if phase == .active { IslandStripStore.shared.start() } else { IslandStripStore.shared.stop() }
            }
            .onDisappear { IslandStripStore.shared.stop() }
    }
}

extension View {
    func islandStrip() -> some View { modifier(IslandStripHost()) }
}
