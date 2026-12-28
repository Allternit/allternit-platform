import SwiftUI

/// "Needs you" state for the drawer's Inbox button and sheet (the web's
/// src/lib/inbox/inbox-store.ts). An action removes the row at once; a
/// failure puts it back with the reason.
@MainActor
final class InboxStore: ObservableObject {
    static let shared = InboxStore()

    @Published private(set) var items: [InboxItem] = []
    @Published private(set) var hasLoaded = false
    /// false when the computer's runtime has no inbox yet.
    @Published private(set) var isAvailable = true
    @Published private(set) var error: String?
    @Published private(set) var failures: [String: String] = [:]
    @Published private(set) var busy: Set<String> = []
    /// What became of an answer whose row has left the list (it may have gone out, or was decided before).
    @Published var notice: String?
    /// The item a link or notification tap asked for (`allternit://inbox/<id>`).
    @Published var focusedId: String?
    /// AllternitOS kernel approvals waiting on you (cloud relay).
    @Published private(set) var kernelItems: [KernelApproval] = []
    /// The kernel approval a `allternit://inbox/kernel/...` link asked for (`KernelApproval.id`).
    @Published var focusedKernel: String?
    /// Ready-for-you drafts (`scope=ready`), listed first and drawn as answer cards.
    @Published private(set) var readyItems: [InboxItem] = []
    /// Shell IA D2-16e: the cloud receipt chain, newest first (the "Done" section).
    @Published private(set) var receipts: [KernelReceipt] = []
    @Published private(set) var receiptsLoaded = false
    @Published private(set) var receiptsNext: Int?
    @Published private(set) var receiptsLoading = false
    @Published private(set) var receiptsError: String?
    @Published private(set) var receiptVerify: KernelVerify?
    @Published private(set) var receiptVerifying = false
    /// A receipt for the approval you just answered; the Island strip shows it once, then clears it.
    @Published private(set) var receiptNotice: ReceiptNotice?
    func clearReceiptNotice() { receiptNotice = nil }

    /// First page (replaces the list) or, with `more`, the next page. A failure keeps what is shown and says why.
    func loadReceipts(more: Bool = false) async {
        guard !receiptsLoading else { return }
        receiptsLoading = true
        defer { receiptsLoading = false }
        do {
            let page = try await KernelReceiptClient.shared.list(before: more ? receiptsNext : nil)
            let seen = more ? Set(receipts.map(\.receiptId)) : []
            receipts = more ? receipts + page.receipts.filter { !seen.contains($0.receiptId) } : page.receipts
            receiptsNext = page.nextBefore
            receiptsError = nil
        } catch is CancellationError {
        } catch {
            receiptsError = (error as? ReceiptError)?.message ?? "That didn't load. Try again."
        }
        receiptsLoaded = true
    }

    /// "Check the record": on demand only.
    func verifyReceipts() async {
        guard !receiptVerifying else { return }
        receiptVerifying = true
        receiptVerify = await KernelReceiptClient.shared.verify()
        receiptVerifying = false
    }

    /// After an approve or deny: a receipt for this request, only if the list returns a row for it; otherwise the strip stays quiet.
    func noteReceipt(requestId: String) async {
        guard let page = try? await KernelReceiptClient.shared.list(limit: 20) else { return }
        receiptNotice = receiptFor(page, requestId: requestId)
        if receiptNotice != nil { receipts = page.receipts; receiptsNext = page.nextBefore; receiptsLoaded = true }
    }

    /// Bumped when the new-chat sequence ends with a skip: the Inbox badge pulses once.
    @Published private(set) var badgePulse = 0

    func pulseBadge() { badgePulse += 1 }

    /// The rows under the ready cards: a ready item is shown once.
    var plainItems: [InboxItem] {
        let ready = Set(readyItems.map(\.id))
        return items.filter { !ready.contains($0.id) && !$0.isReady }
    }

    /// Answers one kernel approval. The row leaves only after the relay accepts;
    /// a failure returns the plain reason to the detail sheet.
    func resolveKernel(_ approval: KernelApproval, approve: Bool) async -> String? {
        do {
            try await client.resolveKernel(approval, approve: approve)
            ProductActivity.track("approval.answered", ["decision": approve ? "approve" : "deny"])
            kernelItems.removeAll { $0.id == approval.id }
            await noteReceipt(requestId: approval.requestId)
            return nil
        } catch is CancellationError {
            return "The answer wasn't confirmed. Refresh the Inbox before trying again."
        } catch {
            if let known = error as? KernelResolveError, known == .tokenExpired {
                kernelItems.removeAll { $0.id == approval.id }
            }
            return (error as? KernelResolveError)?.errorDescription ?? FriendlyErrorMessage.from(error.localizedDescription)
        }
    }

    /// A notification button already answered this item in the background.
    func removeLocally(_ id: String) {
        guard !id.isEmpty else { return }
        items.removeAll { $0.id == id }
        readyItems.removeAll { $0.id == id }
    }

    private let client = InboxClient.shared

    /// Only the kernel approvals (the Island strip's poll): no ready drafts, no runtime inbox.
    func refreshKernel() async {
        if let kernel = try? await client.kernelApprovals() { kernelItems = kernel }
    }

    func refresh() async {
        // Kernel approvals come from the cloud, not the computer's runtime inbox;
        // a failure here leaves the last list rather than hiding the rest.
        if let kernel = try? await client.kernelApprovals() { kernelItems = kernel }
        // Ready drafts (an older runtime has none: nil).
        if let ready = try? await client.fetchReady() {
            readyItems = ready.items.filter { $0.isReady && $0.answerCard != nil }
        } else {
            readyItems = []
        }
        do {
            if let list = try await client.list() {
                items = list
                isAvailable = true
                AppGroupStore.hasComputer = true
            } else {
                items = []
                isAvailable = false
            }
            error = nil
        } catch is CancellationError {
        } catch RuntimeRelayError.noComputer {
            items = []
            isAvailable = false
            error = nil
            AppGroupStore.hasComputer = false
        } catch {
            self.error = FriendlyErrorMessage.from(error.localizedDescription)
        }
        hasLoaded = true
    }

    func act(_ item: InboxItem, _ run: @escaping @Sendable (InboxClient) async throws -> Void) {
        guard !busy.contains(item.id) else { return }
        busy.insert(item.id)
        failures[item.id] = nil
        let index = items.firstIndex(of: item)
        items.removeAll { $0.id == item.id }
        let client = self.client
        Task {
            do {
                try await run(client)
                Task { @MainActor in await StatusSnapshotWriter.refreshFromCloud() }
            } catch {
                let problem = error as? SendProblem
                if problem?.isClosed != true {
                    if let index { items.insert(item, at: min(index, items.count)) } else { items.append(item) }
                    failures[item.id] = problem?.message ?? FriendlyErrorMessage.from(error.localizedDescription)
                }
                if let problem { await reload(item.id, after: problem) }
            }
            busy.remove(item.id)
        }
    }

    /// Reads the list again after an answer that did not end as asked. The
    /// message stays on the row; a row that is gone shows it as an alert.
    func reload(_ id: String, after problem: SendProblem) async {
        if problem.isClosed { removeLocally(id) }
        await refresh()
        let listed = items.contains { $0.id == id }
        failures[id] = listed ? problem.message : nil
        if problem.isClosed || !listed { notice = problem.message }
    }
}

/// The drawer's Inbox: everything across the bots that waits on you, with
/// the main action on the row. Swipe right for it, left to snooze or dismiss.
struct InboxSheet: View {
    @ObservedObject private var store = InboxStore.shared
    @Environment(\.dismiss) private var dismiss
    /// A phone hold open in its Review pane (Review only, never approved from the row).
    @State private var reviewing: InboxItem?
    @State private var isConnectOpen = false
    @State private var showAssignedTasks = false
    /// A kernel approval open in its detail (the exact action, whole).
    @State private var kernelDetail: KernelApproval?
    /// A text hold open on its full review sheet (Native Bridge; Send only there).
    @State private var textReview: InboxItem?
    @State private var deviceReview: InboxItem?
    /// A held email, text or call (or anything not marked `approveInline`), read whole before Approve.
    @State private var sendReview: InboxItem?
    /// An outside app's Messages access request, answered on this iPhone.
    @State private var accessRequest: MessageAccessRequest?
    @State private var accessNote: String?
    /// The linked item when it is still waiting but was dismissed or snoozed, so the list leaves it out.
    @State private var hiddenItem: InboxItem?
    @State private var focusChecked = false

    var body: some View {
        NavigationStack {
            content
                .sheet(isPresented: $showAssignedTasks) { CoworkTasksListView() }
                .toolbar {
                    ToolbarItem(placement: .topBarTrailing) {
                        Button("Done") { dismiss() }
                    }
                }
                .background(Color("BgPrimary").ignoresSafeArea())
        }
        .task {
            async let done: Void = store.loadReceipts()
            await store.refresh()
            await done
            // A hold's notification Review action lands here: open its pane.
            if let id = store.focusedId {
                if let item = store.items.first(where: { $0.id == id }) {
                    if item.needsReviewScreen { review(item) }
                } else {
                    await openHidden(id)
                }
            }
            // A KERNEL_APPROVAL push lands here: open its detail to read the action.
            if let key = store.focusedKernel {
                kernelDetail = store.kernelItems.first { $0.id == key }
            }
        }
        .sheet(item: $kernelDetail) { KernelApprovalSheet(approval: $0) }
        .sheet(item: $reviewing) { PhoneHoldReviewSheet(item: $0) }
        .sheet(item: $textReview) { TextSendReviewSheet(item: $0) }
        .sheet(item: $deviceReview) { DeviceWriteReviewSheet(item: $0) }
        .sheet(item: $sendReview) { SendReviewSheet(item: $0) }
        .sheet(item: $accessRequest) { MessagesAccessRequestSheet(request: $0) }
        .alert("Messages access", isPresented: Binding(get: { accessNote != nil }, set: { if !$0 { accessNote = nil } })) {
            Button("OK", role: .cancel) {}
        } message: {
            Text(accessNote ?? "")
        }
        .alert("Needs you", isPresented: Binding(get: { store.notice != nil }, set: { if !$0 { store.notice = nil } })) {
            Button("OK", role: .cancel) {}
        } message: {
            Text(store.notice ?? "")
        }
        .sheet(isPresented: $isConnectOpen) { ConnectComputerSheet() }
        .onDisappear { store.focusedId = nil; store.focusedKernel = nil }
    }

    /// The linked item is no longer waiting (answered elsewhere, or gone).
    private var focusedIsGone: Bool {
        guard store.hasLoaded, store.error == nil else { return false }
        if let key = store.focusedKernel { return !store.kernelItems.contains { $0.id == key } }
        guard let id = store.focusedId else { return false }
        return focusChecked && hiddenItem == nil && !store.items.contains { $0.id == id }
    }

    /// A linked item the list leaves out: open its review when it is still waiting.
    private func openHidden(_ id: String) async {
        do {
            if !id.hasPrefix("kernel:") { hiddenItem = try await InboxClient.shared.waiting(id) }
        } catch {
            // Not known: say nothing rather than "Already handled".
            return
        }
        focusChecked = true
        if let item = hiddenItem, item.needsReviewScreen || item.approvesInline { review(item) }
    }

    @ViewBuilder
    private var content: some View {
        if store.hasLoaded, store.isAvailable, !(store.error != nil && store.items.isEmpty && store.readyItems.isEmpty && store.kernelItems.isEmpty), !(store.items.isEmpty && store.readyItems.isEmpty && store.kernelItems.isEmpty) {
            list
        } else if store.hasLoaded, !store.receipts.isEmpty {
            // Nothing needs you, but the Done record has rows: keep the list so they show.
            list
        } else {
            DockingTitleScrollView(title: "Needs you", barSubtitle: barSubtitle, chrome: .navigationBar) { state }
        }
    }

    /// "N waiting" in the bar (regular and kernel rows); nil while loading, unavailable, errored or empty.
    private var barSubtitle: String? {
        let waiting = store.items.count + store.kernelItems.count + store.readyItems.filter { r in !store.items.contains { $0.id == r.id } }.count
        guard store.hasLoaded, store.isAvailable, store.error == nil, waiting > 0 else { return nil }
        return "\(waiting) waiting"
    }

    /// Loading, no computer, error and all-caught-up under the docking title.
    @ViewBuilder
    private var state: some View {
        if !store.hasLoaded {
            ProgressView("Checking what needs you…")
                .frame(maxWidth: .infinity, minHeight: 360)
        } else if !store.isAvailable, store.kernelItems.isEmpty {
            FriendlyStateView(
                style: .offline,
                icon: "laptopcomputer",
                title: "No inbox on this computer yet",
                message: "The inbox comes from your computer. Connect one, or update Allternit on it, to see what needs you.",
                actionTitle: "Connect",
                action: { isConnectOpen = true },
                scene: .asleep
            )
            .frame(maxWidth: .infinity, minHeight: 360)
        } else if let error = store.error, store.items.isEmpty, store.readyItems.isEmpty, store.kernelItems.isEmpty {
            FriendlyStateView(
                style: .error,
                icon: "exclamationmark.triangle",
                title: "Couldn't load the inbox",
                message: error,
                actionTitle: "Retry",
                action: { Task { await store.refresh() } }
            )
            .frame(maxWidth: .infinity, minHeight: 360)
        } else if store.items.isEmpty, store.readyItems.isEmpty, store.kernelItems.isEmpty {
            FriendlyStateView(
                style: .empty,
                icon: "bell.slash",
                title: focusedIsGone ? NotificationStrings.alreadyHandled : "You're all caught up",
                message: "Approvals, held messages, missed calls, unanswered people and anything that failed show up here.",
                art: .bell
            )
            .frame(maxWidth: .infinity, minHeight: 360)
        }
    }

    private var list: some View {
        Group {
            ScrollViewReader { proxy in
            DockingTitleList(title: "Needs you", barSubtitle: barSubtitle) {
                if focusedIsGone { alreadyHandledNote }
                ForEach(store.readyItems) { item in
                    ReadyInboxRow(item: item)
                        .id(item.id)
                        .listRowBackground(Color("BgPrimary"))
                        .swipeActions(edge: .trailing) {
                            Button("Dismiss", role: .destructive) {
                                store.removeLocally(item.id)
                                Task { try? await InboxClient.shared.dismiss(item.id) }
                            }
                            Button("Snooze") {
                                store.removeLocally(item.id)
                                Task { try? await InboxClient.shared.snooze(item.id) }
                            }
                            .tint(.gray)
                        }
                }
                ForEach(store.kernelItems) { approval in
                    KernelApprovalRow(approval: approval) { kernelDetail = approval }
                        .id(approval.id)
                        .listRowBackground(approval.id == store.focusedKernel ? Color("AccentPrimary").opacity(0.12) : Color("BgPrimary"))
                }
                ForEach(store.plainItems) { item in
                    InboxRow(item: item, onOpen: { open(item) }, onReview: { review(item) })
                        .id(item.id)
                        .listRowBackground(item.id == store.focusedId ? Color("AccentPrimary").opacity(0.12) : Color("BgPrimary"))
                        .swipeActions(edge: .leading) {
                            if !item.isDenyOnly {
                                Button(item.needsReviewScreen ? "Review" : item.primary.label) { primary(item) }
                                    .tint(Color("AccentPrimary"))
                            }
                        }
                        .swipeActions(edge: .trailing) {
                            Button("Dismiss", role: .destructive) {
                                store.act(item) { try await $0.dismiss(item.id) }
                            }
                            Button("Snooze") {
                                store.act(item) { try await $0.snooze(item.id) }
                            }
                            .tint(.gray)
                        }
                }
                DoneSectionRows(store: store)
            }
            .refreshable { await store.refresh(); await store.loadReceipts() }
            .onAppear {
                if let id = store.focusedId, store.items.contains(where: { $0.id == id }) {
                    proxy.scrollTo(id, anchor: .center)
                }
            }
            }
        }
    }

    private var alreadyHandledNote: some View {
        Text(NotificationStrings.alreadyHandled)
            .font(.footnote)
            .foregroundColor(Color.lookSecondary)
            .frame(maxWidth: .infinity, alignment: .center)
            .listRowBackground(Color("BgPrimary"))
            .listRowSeparator(.hidden)
            .accessibilityLabel("That item was already handled")
    }

    private func primary(_ item: InboxItem) {
        if item.needsReviewScreen {
            review(item)
        } else if item.primary.action == "approve", item.approvesInline {
            store.act(item) { try await $0.approveInline(item) }
        } else if item.primary.action == "retry", item.canRetry {
            store.act(item) { try await $0.retry(item.id) }
        } else {
            open(item)
        }
    }

    /// Review-only items, never answered with Approve from the row: a phone
    /// hold, a text hold and a Messages access request on their own sheets,
    /// everything else on the full send review.
    private func review(_ item: InboxItem) {
        // A task's approval has its own review, the only one that can say yes to it.
        if AutomationApprovalReview.opened(inboxItem: item.id, subkind: item.subkind) { return }
        if item.isDenyOnly {
            sendReview = item
        } else if item.isTextSend, item.detail?.textSend != nil {
            textReview = item
        } else if item.isDeviceWrite {
            deviceReview = item
        } else if item.isMessagesAccess {
            let model = MessagesSettingsModel.shared
            model.reload()
            let principal = item.detail?.messagesAccess?.principal ?? ""
            if let request = model.adoptInboxRequest(principal: principal, scopes: item.detail?.messagesAccess?.scopes ?? []) {
                accessRequest = request
            } else if model.grant(for: principal) != nil {
                accessNote = "You already answered this app. Change its access in Settings > Device Access > Messages on your iPhone."
            } else {
                accessNote = "Open this on the iPhone that has your messages: Settings > Device Access > Messages on your iPhone."
            }
        } else if item.isPhoneAction, item.detail?.phone != nil {
            reviewing = item
        } else {
            sendReview = item
        }
    }

    /// Opens where the item lives: the bot's page (its threads and channels),
    /// or Settings for memories waiting to move to the Memory Drive. The
    /// sheet closes first so the link's own sheet can present.
    private func open(_ item: InboxItem) {
        if item.kind == "assigned_task" { showAssignedTasks = true; return }
        let link: DeepLink = item.kind == "memory_import" ? .settings("memory") : .bot(item.botId)
        dismiss()
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.45) {
            DeepLinkRouter.shared.enqueue(link)
        }
    }
}

/// A ready draft as its answer card; the card's buttons run through the inbox
/// (approve pinned by the content hash, later = snooze, dismiss).
private struct ReadyInboxRow: View {
    let item: InboxItem

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(item.person.map { "\(item.botName) · \($0)" } ?? item.botName)
                .font(.footnote)
                .foregroundColor(Color.lookSecondary)
            if let card = item.answerCard {
                AnswerCardView(card: card)
                    .environment(\.answerCardHost, host)
            }
        }
        .padding(.vertical, 6)
    }

    private var host: AnswerCardHost {
        let item = item
        return AnswerCardHost(
            sendPrompt: nil,
            runMutation: { action in
                do {
                    let line = try await InboxClient.shared.approveReviewed(item.id, contentHash: action.contentHash ?? item.contentHash)
                    InboxStore.shared.removeLocally(item.id)
                    return line
                } catch let problem as SendProblem {
                    if problem.isClosed { await InboxStore.shared.reload(item.id, after: problem) }
                    throw problem
                }
            },
            inbox: { action in
                if action.role == .later { try await InboxClient.shared.snooze(item.id) } else { try await InboxClient.shared.dismiss(item.id) }
                InboxStore.shared.removeLocally(item.id)
            }
        )
    }
}

extension InboxItem {
    /// This request on the web (`?allternit_inbox=<id>`, web push-links).
    var webReviewURL: URL? {
        var link = URLComponents(string: "https://ai.allternit.com/")
        link?.queryItems = [URLQueryItem(name: "allternit_inbox", value: id)]
        return link?.url
    }
}

private extension InboxItem {
    var denyLabel: String {
        if isDenyOnly { return "Deny" }
        if isMailSend { return "Decline" }
        switch kind {
        case "email_draft": return "Don't send"
        case "suggestion": return "Not now"
        default:
            if isTextSend { return "Don't send" }
            if isDeviceWrite { return "Deny" }
            if isMessagesAccess { return "Don't Allow" }
            return isPeerHeld ? "Refuse" : "Deny"
        }
    }
}

/// The whole message before it goes out (docs/contracts/CONTRACT-need-you.md
/// sections 2 and 3): every recipient, the full text and each file name.
/// Approve sends `surface: "ios_sheet"` with the hash of what is on screen; a
/// message that changed is loaded again to be read again, never approved
/// again by itself. With no whole message on file only Deny is offered.
struct SendReviewSheet: View {
    private enum Outcome {
        case approved, denied, handled, expired
        /// Decided before, or the outcome is unknown: the computer's message.
        case closed(String)
    }

    @State private var item: InboxItem
    @State private var outcome: Outcome?
    @State private var busy = false
    @State private var notice: String?
    @Environment(\.dismiss) private var dismiss

    init(item: InboxItem) { _item = State(initialValue: item) }

    /// Only a text, call or email is "sent"; everything else is approved.
    private var isSend: Bool { item.review?.review != nil }
    private var canApprove: Bool {
        item.canApprove && !item.isDenyOnly && !item.isMailSend && (!isSend || item.contentHash?.isEmpty == false)
    }

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 16) {
                    Text(item.botName.isEmpty ? "Waiting for your OK" : "\(item.botName) is waiting for your OK")
                        .font(.footnote)
                        .foregroundColor(Color("TextSecondary"))
                    content
                }
                .padding(16)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .background(Color("BgPrimary").ignoresSafeArea())
            .safeAreaInset(edge: .bottom, spacing: 0) { footer }
            .navigationTitle(title)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) { Button("Done") { dismiss() } }
            }
        }
        .presentationDetents([.large])
    }

    private var title: String {
        switch item.review?.review?.kind ?? (item.kind == "email_draft" ? "email" : "") {
        case "email": return "Review email"
        case "text": return "Review text"
        case "call": return "Review call"
        default: return "Review"
        }
    }

    @ViewBuilder private var content: some View {
        if let review = item.review?.review, !item.isMailSend {
            SendReviewBody(review: review)
        } else {
            Text(AutomationScheduleLogic.displayName(item.summary))
                .font(.system(size: 17, weight: .semibold))
                .foregroundColor(Color("TextPrimary"))
                .fixedSize(horizontal: false, vertical: true)
            if item.isMailSend {
                Text("This app can't show the mail yet. Open this request in Allternit on the web or your computer to read and approve it.")
                    .font(.subheadline)
                    .foregroundColor(Color("TextSecondary"))
                    .fixedSize(horizontal: false, vertical: true)
                if let web = item.webReviewURL {
                    Link(destination: web) { Text("Open on the web").frame(minHeight: 44) }
                        .font(.subheadline.weight(.semibold))
                        .accessibilityIdentifier("send-review-web")
                }
            } else if item.isDenyOnly {
                Text(item.denyOnlyReason)
                    .font(.subheadline)
                    .foregroundColor(Color("TextSecondary"))
                    .fixedSize(horizontal: false, vertical: true)
            } else if let whole = item.full?.text ?? item.text, !whole.isEmpty, whole != item.summary {
                Text(verbatim: whole)
                    .font(.system(size: 14))
                    .foregroundColor(Color("TextPrimary"))
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private var footer: some View {
        VStack(alignment: .leading, spacing: 10) {
            if let outcome {
                Text(line(for: outcome))
                    .font(.subheadline)
                    .foregroundColor(Color("TextPrimary"))
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(12)
                    .background(Color("FillNeutral"), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
            } else {
                if let notice {
                    Text(notice)
                        .font(.footnote)
                        .foregroundColor(.red)
                        .fixedSize(horizontal: false, vertical: true)
                }
                HStack(spacing: 10) {
                    Button { Task { await deny() } } label: {
                        Text(item.denyLabel)
                            .font(.system(size: 15, weight: .semibold))
                            .frame(maxWidth: .infinity, minHeight: 44)
                            .foregroundColor(Color("TextPrimary"))
                            .background(Color("FillNeutral"), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
                            .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(Color("BorderSubtle")))
                    }
                    .accessibilityIdentifier("send-review-deny")
                    if canApprove {
                        Button { Task { await approve() } } label: {
                            Text(busy ? "Working…" : approveLabel)
                                .font(.system(size: 15, weight: .semibold))
                                .frame(maxWidth: .infinity, minHeight: 44)
                                .foregroundColor(Color("BgPrimary"))
                                .background(Color("TextPrimary"), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
                        }
                        .accessibilityIdentifier("send-review-approve")
                    }
                }
                .buttonStyle(.plain)
                .disabled(busy)
            }
        }
        .padding(16)
        .background(Color("BgPrimary"))
        .overlay(alignment: .top) { Rectangle().fill(Color("BorderSubtle")).frame(height: 1) }
    }

    private var approveLabel: String {
        switch item.review?.review?.kind {
        case "call": return "Approve call"
        case .some: return "Approve and send"
        case nil: return item.primary.label.isEmpty || item.primary.label == "Review" ? "Approve" : item.primary.label
        }
    }

    private func line(for outcome: Outcome) -> String {
        switch outcome {
        case .approved: return isSend && item.review?.review?.kind != "call" ? "Approved. It is being sent." : "Approved."
        case .denied: return isSend || item.isDenyOnly || item.isMailSend ? "Denied. Nothing was sent." : "Denied."
        case .handled: return NotificationStrings.alreadyHandled
        case .expired: return SendRefusal.expired.errorDescription ?? ""
        case .closed(let message): return message
        }
    }

    private func finish(_ result: Outcome) {
        outcome = result
        notice = nil
        InboxStore.shared.removeLocally(item.id)
    }

    private func approve() async {
        guard !busy, canApprove else { return }
        busy = true
        notice = nil
        defer { busy = false }
        do {
            try await InboxClient.shared.approveFromReview(item.id, contentHash: item.contentHash)
            finish(.approved)
        } catch SendRefusal.expired {
            finish(.expired)
        } catch let refusal as SendRefusal {
            await reload(after: refusal)
        } catch let problem as SendProblem {
            await settle(problem)
        } catch APIError.httpError(let status, _) where status == 404 {
            finish(.handled)
        } catch {
            notice = FriendlyErrorMessage.from(error.localizedDescription)
        }
    }

    /// The computer refused: show what is waiting now, to be read again.
    private func reload(after refusal: SendRefusal) async {
        await InboxStore.shared.refresh()
        do {
            guard let fresh = try await InboxClient.shared.waiting(item.id) else { return finish(.handled) }
            item = fresh
            notice = refusal.errorDescription
        } catch {
            notice = "This changed, and the new version didn't load. Close this and open it again."
        }
    }

    /// The answer did not end as asked: say what the computer said, and never the decision just tapped.
    private func settle(_ problem: SendProblem) async {
        if problem.isClosed {
            finish(.closed(problem.message))
            await InboxStore.shared.refresh()
            return
        }
        if case .notSent = problem {
            await InboxStore.shared.refresh()
            do {
                guard let fresh = try await InboxClient.shared.waiting(item.id) else { return finish(.closed(problem.message)) }
                item = fresh
            } catch {
                // Not known: the item stays, with its message.
            }
        }
        notice = problem.message
    }

    private func deny() async {
        guard !busy else { return }
        busy = true
        notice = nil
        defer { busy = false }
        do {
            if item.isPeerHeld { try await InboxClient.shared.dismiss(item.id) } else { try await InboxClient.shared.deny(item.id) }
            finish(.denied)
        } catch let problem as SendProblem {
            await settle(problem)
        } catch {
            notice = FriendlyErrorMessage.from(error.localizedDescription)
        }
    }
}

private struct InboxRow: View {
    let item: InboxItem
    let onOpen: () -> Void
    var onReview: () -> Void = {}

    @ObservedObject private var store = InboxStore.shared

    private static let words: [String: String] = [
        "email_draft": "Email", "approval": "Approval", "held_send": "Held message", "thread": "Waiting",
        "missed_call": "Missed call", "unanswered": "Unanswered", "failed_send": "Not delivered",
        "assigned_task": "Assigned to you", "vendor_result": "Vendor result", "memory_import": "Memory", "attention": "Needs fixing",
        "suggestion": "Suggested", "factory_approval": "Factory approval", "gizzi_permission": "Permission",
    ]

    private static let trust: [String: String] = [
        "owner": "you", "team": "your team", "contact": "a contact", "vendorbot": "a Connected bot",
        "vendor_bot": "a Connected bot", "tooloutput": "a tool result", "tool_output": "a tool result",
        "web": "a web page", "stranger": "someone you do not know",
    ]

    var body: some View {
        let busy = store.busy.contains(item.id)
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                Text((item.isPeerHeld ? "Other agent" : item.isTextSend ? "Text · iPhone" : item.isMessagesAccess ? "Messages access"
                      : item.isPhoneAction ? "Approval · Phone" : Self.words[item.kind] ?? "Needs you").uppercased()
                     + (item.isCritical ? " · URGENT" : ""))
                    .font(.system(size: 11, weight: .semibold))
                    .foregroundColor(item.isCritical ? .red : Color.lookSecondary)
                Text(item.botName + (item.person.map { " · \($0)" } ?? ""))
                    .font(.system(size: 11))
                    .foregroundColor(Color.lookSecondary)
                    .lineLimit(1)
                Spacer(minLength: 4)
                Text(Self.ago(item.at))
                    .font(.system(size: 11))
                    .foregroundColor(Color.lookSecondary)
            }
            Text(AutomationScheduleLogic.displayName(item.summary))
                .font(.subheadline)
                .foregroundColor(Color("TextPrimary"))
            if item.isPeerHeld, let text = item.text, !text.isEmpty {
                Text(text)
                    .font(.footnote)
                    .foregroundColor(Color.lookSecondary)
                    .padding(.leading, 8)
                    .overlay(alignment: .leading) {
                        Rectangle().fill(Color("BorderSubtle")).frame(width: 2)
                    }
            }
            if let why = whyLine {
                Text(why)
                    .font(.footnote)
                    .foregroundColor(Color.lookSecondary)
            }
            if item.isDenyOnly {
                Text(item.denyOnlyReason)
                    .font(.footnote)
                    .foregroundColor(Color("TextSecondary"))
                    .fixedSize(horizontal: false, vertical: true)
            }
            if item.isDenyOnly {
                Text(item.denyOnlyReason)
                    .font(.footnote)
                    .foregroundColor(Color("TextSecondary"))
                    .fixedSize(horizontal: false, vertical: true)
            }
            if let failure = store.failures[item.id] {
                Text(failure)
                    .font(.footnote)
                    .foregroundColor(.red)
            }
            HStack(spacing: 8) {
                if !item.isDenyOnly {
                    Button { primaryTapped() } label: {
                        Text(busy ? "Working…" : (item.needsReviewScreen ? "Review" : item.primary.label))
                            .font(.subheadline.weight(.medium))
                            // The accent is near white in dark mode, where the system's white label vanished.
                            .foregroundColor(Color("BgPrimary"))
                            .frame(minHeight: 34)
                    }
                        .buttonStyle(.borderedProminent)
                        .buttonBorderShape(.capsule)
                        .tint(Color("AccentPrimary"))
                        .disabled(busy)
                }
                if item.needsReviewScreen || (item.canApprove && item.primary.action == "approve") {
                    Button {
                        store.act(item) { client in
                            if item.isPeerHeld { try await client.dismiss(item.id) } else { try await client.deny(item.id) }
                        }
                    } label: {
                        Text(denyLabel)
                            .font(.subheadline.weight(.medium))
                            .foregroundColor(Color("TextPrimary"))
                            .padding(.horizontal, 14)
                            .frame(minWidth: 44, minHeight: 48)
                            .background(Color("FillNeutral"), in: Capsule())
                            .overlay(Capsule().stroke(Color("BorderSubtle")))
                            .contentShape(Capsule())
                    }
                    .buttonStyle(.plain)
                    .disabled(busy)
                }
            }
            .padding(.top, 2)
        }
        .padding(.vertical, 6)
    }

    private var denyLabel: String { item.denyLabel }

    private var whyLine: String? {
        guard let trust = item.provenance?.trust else { return nil }
        let who = Self.trust[trust.lowercased()] ?? trust
        let kind = item.provenance?.sourceKind.map { " (\($0))" } ?? ""
        return "Why: this came from \(who)\(kind)."
    }

    private func primaryTapped() {
        if item.needsReviewScreen {
            onReview()
        } else if item.primary.action == "approve", item.approvesInline {
            store.act(item) { try await $0.approveInline(item) }
        } else if item.primary.action == "retry", item.canRetry {
            store.act(item) { try await $0.retry(item.id) }
        } else {
            onOpen()
        }
    }

    static func ago(_ iso: String, now: Date = Date()) -> String {
        let formatter = ISO8601DateFormatter()
        formatter.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        guard let date = formatter.date(from: iso) ?? ISO8601DateFormatter().date(from: iso) else { return "" }
        let minutes = max(0, Int(now.timeIntervalSince(date) / 60))
        if minutes < 1 { return "now" }
        if minutes < 60 { return "\(minutes)m" }
        let hours = Int((Double(minutes) / 60).rounded())
        return hours < 24 ? "\(hours)h" : "\(Int((Double(hours) / 24).rounded()))d"
    }
}


// MARK: - AllternitOS kernel approvals

/// Shell IA D2-16i: Face ID / Touch ID / the iPhone passcode before a kernel
/// approval is sent (Android twin D2-16j, KernelApproveAuth). Never a silent
/// pass: an iPhone with no passcode keeps Approve off and says why
/// (`noPasscode`); a cancelled or failed check approves nothing and the request
/// stays (`cancelled`). Deny stays a plain tap. The check is the app lock's own
/// (`AppLockStore.confirmOwner`), so the lock cover does not fire for it.
enum KernelApproveAuth {
    static let noPasscode = "Set a passcode on this iPhone to approve. Deny still works."
    static let cancelled = "Not approved. It's still waiting for you."
    private static let actionChars = 60

    enum Result: Equatable { case passed, cancelled, noPasscode }

    /// The prompt's reason, "Approve: <action>" (the action on one line, cut at `actionChars`).
    static func reason(actionSummary: String?, actionClass: String?) -> String {
        let flat = (actionSummary ?? "").split(whereSeparator: \.isWhitespace).joined(separator: " ")
        let action = flat.isEmpty ? KernelText.classLabel(actionClass) : flat
        let short = action.count > actionChars
            ? String(action.prefix(actionChars - 1)).trimmingCharacters(in: .whitespaces) + "…"
            : action
        return "Approve: \(short)"
    }

    /// One owner check for one approval. Only `.passed` may send the approval.
    @MainActor static func confirm(reason: String) async -> Result {
        switch await AppLockStore.shared.confirmOwner(reason: reason) {
        case .success: return .passed
        case .unavailable: return .noPasscode
        case .cancelled, .failed: return .cancelled
        }
    }
}

enum KernelText {
    static func classLabel(_ raw: String?) -> String {
        guard let raw, !raw.isEmpty else { return "Action" }
        let spaced = raw.replacingOccurrences(of: "_", with: " ").replacingOccurrences(of: "-", with: " ")
        return spaced.prefix(1).uppercased() + spaced.dropFirst()
    }

    /// "12 min left", "Ran out of time", or nil when the kernel gave no deadline.
    static func timeLeft(_ deadline: Date?, now: Date = Date()) -> String? {
        guard let deadline else { return nil }
        let seconds = Int(deadline.timeIntervalSince(now))
        if seconds <= 0 { return "Ran out of time" }
        if seconds < 90 { return "\(seconds) sec left" }
        let minutes = Int((Double(seconds) / 60).rounded())
        if minutes < 60 { return "\(minutes) min left" }
        let hours = Int((Double(minutes) / 60).rounded())
        return hours < 24 ? "\(hours) hr left" : "\(Int((Double(hours) / 24).rounded())) d left"
    }
}

/// A kernel approval in the Needs-you list: the action in a few lines; the
/// whole text and the buttons are in the detail.
private struct KernelApprovalRow: View {
    let approval: KernelApproval
    let onOpen: () -> Void

    var body: some View {
        let k = approval.kernel
        Button(action: onOpen) {
            VStack(alignment: .leading, spacing: 6) {
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    Text("APPROVAL · \(KernelText.classLabel(k.actionClass).uppercased())")
                        .font(.system(size: 11, weight: .semibold))
                        .foregroundColor(Color.lookSecondary)
                    if let who = k.assignee, !who.isEmpty {
                        Text(who)
                            .font(.system(size: 11))
                            .foregroundColor(Color.lookSecondary)
                            .lineLimit(1)
                    }
                    Spacer(minLength: 4)
                    if let left = KernelText.timeLeft(k.deadline) {
                        Text(left)
                            .font(.system(size: 11))
                            .foregroundColor(Color.lookSecondary)
                    }
                }
                Text(k.actionSummary ?? "An action is waiting for your answer.")
                    .font(.subheadline)
                    .foregroundColor(Color("TextPrimary"))
                    .lineLimit(3)
                    .multilineTextAlignment(.leading)
                HStack(spacing: 8) {
                    if k.humanOnly {
                        Label("Only you can approve", systemImage: "person.fill.checkmark")
                            .font(.footnote)
                            .foregroundColor(Color.lookSecondary)
                    }
                    Spacer(minLength: 4)
                    Text("Review")
                        .font(.footnote.weight(.semibold))
                        .foregroundColor(Color("AccentPrimary"))
                }
            }
            .padding(.vertical, 6)
            .frame(maxWidth: .infinity, alignment: .leading)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityHint("Opens the full action to approve or deny")
    }
}

/// The exact action, never truncated, with Approve and Deny. Both call the
/// relay with the signed-in session; neither is offered on a lock screen.
/// Approve asks Face ID / passcode first (D2-16i); Deny is a plain tap.
private struct KernelApprovalSheet: View {
    let approval: KernelApproval

    @ObservedObject private var store = InboxStore.shared
    @ObservedObject private var appLock = AppLockStore.shared
    @Environment(\.dismiss) private var dismiss
    /// nil = idle, true = approving (owner check, then the call), false = denying.
    @State private var working: Bool?
    @State private var failure: String?
    /// The owner check was cancelled or failed: not approved, the request stays.
    @State private var authCancelled = false
    @State private var trustTarget: TrustedHostsClient.Target?
    @State private var approved = false
    @State private var trustResult: String?
    @ObservedObject private var environment = EnvironmentStore.shared
    @ObservedObject private var relay = RuntimeRelayStore.shared
    @ObservedObject private var auth = AuthManager.shared

    private var trustScope: String {
        "\(auth.currentUserId ?? ""):\(auth.isSignedIn):\(environment.environment.rawValue):\(environment.pairedRuntimeId ?? ""):\(relay.activeRuntimeId ?? "")"
    }

    private var stillPending: Bool { store.kernelItems.contains { $0.id == approval.id } }

    var body: some View {
        let k = approval.kernel
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    Text("Exactly what will happen")
                        .font(.footnote.weight(.semibold))
                        .foregroundColor(Color.lookSecondary)
                    Text(k.actionSummary ?? "No description came with this request. Deny it unless you know what it is.")
                        .font(.body)
                        .foregroundColor(Color("TextPrimary"))
                        .textSelection(.enabled)
                        .fixedSize(horizontal: false, vertical: true)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    VStack(alignment: .leading, spacing: 8) {
                        fact("Kind", KernelText.classLabel(k.actionClass))
                        if let who = k.assignee, !who.isEmpty { fact("Asked by", who) }
                        if let left = KernelText.timeLeft(k.deadline) { fact("Time", left) }
                        if let hash = k.actionHash, !hash.isEmpty { fact("Action ID", String(hash.prefix(12))) }
                    }
                    if k.humanOnly {
                        Label("Only you can approve this. An agent cannot approve it for you.", systemImage: "person.fill.checkmark")
                            .font(.footnote)
                            .foregroundColor(Color.lookSecondary)
                    }
                    if let failure {
                        Text(failure)
                            .font(.footnote)
                            .foregroundColor(.red)
                            .accessibilityLabel("Could not answer: \(failure)")
                    }
                    if let trustResult {
                        Text(trustResult).font(.footnote).foregroundColor(Color("TextPrimary"))
                            .accessibilityIdentifier("kernel-trust-result")
                    }
                    if !stillPending && !approved && working == nil {
                        Text(NotificationStrings.alreadyHandled)
                            .font(.footnote)
                            .foregroundColor(Color.lookSecondary)
                    }
                    if stillPending && !appLock.deviceSecure {
                        Text(KernelApproveAuth.noPasscode)
                            .font(.footnote)
                            .foregroundColor(Color.lookSecondary)
                            .accessibilityIdentifier("kernel-no-passcode")
                    } else if stillPending && authCancelled {
                        Text(KernelApproveAuth.cancelled)
                            .font(.footnote)
                            .foregroundColor(Color.lookSecondary)
                            .accessibilityIdentifier("kernel-auth-cancelled")
                    }
                    if let host = k.trustHost, !host.isEmpty, trustTarget != nil, !approved {
                        Text(TrustedHostsClient.askFirstNote)
                            .font(.footnote).foregroundColor(Color.lookSecondary)
                        Button("Approve and trust \(host)") { answer(approve: true, trust: true) }
                            .buttonStyle(.bordered)
                            .disabled(working != nil || !stillPending || !appLock.deviceSecure)
                            .accessibilityIdentifier("kernel-approve-trust")
                    }
                    HStack(spacing: 10) {
                        Button(working == false ? "Denying…" : "Deny") { answer(approve: false) }
                            .buttonStyle(.bordered)
                        Button { answer(approve: true) } label: {
                            Text(working == true ? "Approving…" : "Approve").foregroundColor(Color("BgPrimary"))
                        }
                            .buttonStyle(.borderedProminent)
                            .tint(Color("AccentPrimary"))
                            .disabled(!appLock.deviceSecure)
                    }
                    .controlSize(.large)
                    .disabled(working != nil || !stillPending || approved)
                    .padding(.top, 4)
                }
                .padding(20)
            }
            .background(Color("BgPrimary").ignoresSafeArea())
            .navigationTitle("Approval")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) { Button("Close") { dismiss() } }
            }
        }
        .presentationDetents([.medium, .large])
        .onAppear { appLock.refreshDeviceSecure() }
        .task(id: trustScope) {
            trustTarget = nil
            trustTarget = await TrustedHostsClient().approvalTarget(approval)
        }
    }

    private func fact(_ label: String, _ value: String) -> some View {
        HStack(alignment: .firstTextBaseline) {
            Text(label)
                .font(.footnote)
                .foregroundColor(Color.lookSecondary)
                .frame(width: 76, alignment: .leading)
            Text(value)
                .font(.footnote)
                .foregroundColor(Color("TextPrimary"))
        }
    }

    private func answer(approve: Bool, trust: Bool = false) {
        guard working == nil, !approved else { return }
        let picked = trustTarget
        if trust && picked == nil { return }
        if approve && !appLock.deviceSecure { return }
        working = approve
        failure = nil
        authCancelled = false
        Task {
            if approve {
                let reason = KernelApproveAuth.reason(actionSummary: approval.kernel.actionSummary,
                                                      actionClass: approval.kernel.actionClass)
                switch await KernelApproveAuth.confirm(reason: reason) {
                case .passed: break
                case .cancelled: working = nil; authCancelled = true; return
                // confirmOwner refreshed deviceSecure: Approve turns off with the reason.
                case .noPasscode: working = nil; return
                }
                // Answered elsewhere while the prompt was up: send nothing.
                guard stillPending else { working = nil; return }
            }
            if trust {
                guard let picked, await TrustedHostsClient().approvalTarget(approval) == picked else {
                    working = nil
                    failure = "Your active computer changed. Review the request again."
                    return
                }
            }
            let error = await store.resolveKernel(approval, approve: approve)
            if let error { working = nil; failure = error; return }
            if trust, let picked {
                approved = true
                let host = approval.kernel.trustHost ?? "this host"
                do {
                    try await TrustedHostsClient().trust(approval, on: picked)
                    trustResult = "Approved and trusted \(host)."
                } catch {
                    trustResult = "Approved. Couldn't trust \(host): \(error.localizedDescription)"
                }
                working = nil
            } else {
                working = nil
                dismiss()
            }
        }
    }
}
