import SwiftUI

/// Agent Activity thread detail — pushed from `AgentActivityListView`'s
/// internal `NavigationStack` (a native push, never a `.sheet`; see
/// `AgentActivityListView`'s doc comment for why that matters here).
/// Structural pattern from `AutomationTaskDetailView`: header, then a
/// scrollable body — but unlike a cron job's fixed run-history list, this is
/// full message history with NO height cap (item 5's explicit constraint;
/// the web phase's whole reason for existing was fixing a height-capped
/// drill-down), a typed review card when the ledger-tail heuristic finds a
/// pending review, read-only guard/reservation cards, and a reply box.
struct AgentActivityDetailView: View {
    let thread: AgentActivityThreadSummary

    @StateObject private var store = AgentActivityStore.shared
    @Environment(\.dismiss) private var dismiss

    @State private var messages: [AgentActivityMessage] = []
    @State private var isLoadingMessages = false
    @State private var messagesError: String? = nil

    @State private var replyText = ""
    @State private var isSending = false
    @State private var isDeciding = false
    @State private var actionError: String? = nil

    /// The email this thread holds, read from the Needs you list.
    private enum HeldEmail: Equatable {
        case loading, ready(HeldSendReview), gone, failed(String)
    }
    @State private var held: HeldEmail = .loading
    private var emailId: String? { AgentActivityClient.heldEmailId(threadId: thread.threadId) }

    private var threadState: AgentActivityThreadState {
        store.state(for: thread.threadId)
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 20) {
                if let actionError {
                    Text(actionError)
                        .font(.caption)
                        .foregroundColor(Theme.statusWarning)
                }

                headerSection
                contextCards
                if threadState.hasPendingReview {
                    reviewCard
                }
                messagesSection
                replyRow
            }
            .padding(.horizontal, 20)
            .padding(.vertical, 20)
        }
        .background(Color("BgPrimary").edgesIgnoringSafeArea(.all))
        .navigationTitle(thread.threadId)
        .navigationBarTitleDisplayMode(.inline)
        .task {
            store.markViewed(thread.threadId)
            await loadHeld()
            await loadMessages()
        }
    }

    // MARK: - Header

    private var headerSection: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                Text(thread.messageCount == 1 ? "1 message" : "\(thread.messageCount) messages")
                    .font(.caption)
                    .foregroundColor(Color.lookSecondary)
                Spacer()
                if let relativeText = AgentActivityListView.relativeText(thread.lastActivityAt) {
                    Text("Last activity \(relativeText)")
                        .font(.caption)
                        .foregroundColor(Color.lookSecondary)
                }
            }
        }
    }

    // MARK: - Guard / reservation context (read-only)

    /// The same last-4-relevant-events window `AgentActivityStore` derived
    /// its tags from — rendered honestly as raw `event_type` + relative
    /// time. There's no documented payload schema to summarize further
    /// (no "N paths reserved, Nm left"-style structured reservation object
    /// exists in the real data, matching the web phase's own finding), so
    /// this deliberately stays a plain read-only log rather than inventing
    /// richer copy the backend doesn't support.
    @ViewBuilder
    private var contextCards: some View {
        let events = store.relevantEvents(for: thread.threadId).filter {
            $0.eventType.range(of: "guard", options: .caseInsensitive) != nil
                || $0.eventType.range(of: "reserve", options: .caseInsensitive) != nil
        }
        if !events.isEmpty {
            VStack(alignment: .leading, spacing: 8) {
                Text("Guard & reservation activity")
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundColor(Color.lookSecondary)
                ForEach(events) { event in
                    HStack(spacing: 10) {
                        Image(systemName: event.eventType.range(of: "guard", options: .caseInsensitive) != nil
                              ? "lock.shield" : "lock")
                            .font(.system(size: 13, weight: .medium))
                            .foregroundColor(.red)
                        Text(event.eventType)
                            .font(.caption)
                            .foregroundColor(Color("TextPrimary"))
                        Spacer()
                        if let relativeText = AgentActivityListView.relativeText(event.timestamp) {
                            Text(relativeText)
                                .font(.caption2)
                                .foregroundColor(Color.lookSecondary)
                        }
                    }
                    .padding(.horizontal, 12)
                    .padding(.vertical, 8)
                    .background(Color("BgPanel"))
                    .clipShape(RoundedRectangle(cornerRadius: Theme.radiusSM))
                    .overlay(
                        RoundedRectangle(cornerRadius: Theme.radiusSM)
                            .stroke(Theme.borderWarmDefault, lineWidth: 1)
                    )
                }
            }
        }
    }

    // MARK: - Review card

    /// `decide()` is strictly boolean server-side (`MailDecideRequest`
    /// resolves to `"accepted"`/`"rejected"` either way — no N-way
    /// decisions), so this is Approve/Reject, not a richer decision UI. The
    /// heuristic that surfaces this card has no structured "what's being
    /// asked" payload to show (see `AgentActivityStore`'s derivation doc
    /// comment), so the card points at the message history above instead of
    /// fabricating a summary. A thread that holds an email is different: the
    /// card shows the whole email, and Approve sends the hash of what it showed.
    private var reviewCard: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("REVIEW REQUESTED")
                .font(.caption2)
                .fontWeight(.bold)
                .foregroundColor(Theme.statusWarning)
            if emailId == nil {
                Text("Recent ledger activity on this thread includes a review request with no matching decision yet.")
                    .font(.caption)
                    .foregroundColor(Color("TextPrimary"))
                decisionButtons(canApprove: true)
            } else {
                switch held {
                case .loading:
                    reviewLine("Loading the full email…")
                    decisionButtons(canApprove: false)
                case .gone:
                    reviewLine("This email is no longer waiting for you.")
                case .failed(let message):
                    reviewLine("\(message) Approve turns on when you can read all of it.")
                    Button { held = .loading; Task { await loadHeld() } } label: { Text("Try again").frame(minHeight: 44) }
                        .font(.footnote.weight(.semibold))
                    decisionButtons(canApprove: false)
                case .ready(let item):
                    if let review = item.review {
                        SendReviewBody(review: review)
                        decisionButtons(canApprove: item.approvableHash != nil)
                    } else {
                        reviewLine(item.reviewUnavailable?.message ?? "The whole email isn't on file, so it can only be rejected.")
                        reviewButton(label: "Reject", color: .red) { decide(approve: false) }
                    }
                }
            }
        }
        .padding(12)
        .background(Theme.statusWarning.opacity(0.08))
        .clipShape(RoundedRectangle(cornerRadius: Theme.radiusMD))
        .overlay(
            RoundedRectangle(cornerRadius: Theme.radiusMD)
                .stroke(Theme.statusWarning.opacity(0.3), lineWidth: 1)
        )
        .disabled(isDeciding)
    }

    private func reviewLine(_ text: String) -> some View {
        Text(text)
            .font(.footnote)
            .foregroundColor(Color("TextPrimary"))
            .fixedSize(horizontal: false, vertical: true)
    }

    private func decisionButtons(canApprove: Bool) -> some View {
        HStack(spacing: 10) {
            reviewButton(label: "Approve", color: Theme.statusSuccess) { decide(approve: true) }
                .disabled(!canApprove)
                .opacity(canApprove ? 1 : 0.4)
            reviewButton(label: "Reject", color: .red) { decide(approve: false) }
        }
    }

    private func loadHeld() async {
        guard let emailId else { return }
        do {
            held = try await store.heldReview(itemId: emailId).map(HeldEmail.ready) ?? .gone
        } catch {
            held = .failed(FriendlyErrorMessage.from(error))
        }
    }

    private func reviewButton(label: String, color: Color, action: @escaping () -> Void) -> some View {
        Button(action: {
            Haptics.light()
            action()
        }) {
            Text(label)
                .font(.system(size: 13, weight: .semibold))
                .foregroundColor(color)
                .frame(maxWidth: .infinity)
                .frame(height: 44)
                .background(Color("BgPanel"))
                .clipShape(RoundedRectangle(cornerRadius: Theme.radiusSM))
                .overlay(
                    RoundedRectangle(cornerRadius: Theme.radiusSM)
                        .stroke(color.opacity(0.4), lineWidth: 1)
                )
        }
        .buttonStyle(.plain)
    }

    // MARK: - Messages (full history, no height cap)

    private var messagesSection: some View {
        VStack(alignment: .leading, spacing: 10) {
            if isLoadingMessages && messages.isEmpty {
                HStack {
                    Spacer()
                    ProgressView()
                    Spacer()
                }
                .padding(.vertical, 12)
            } else if let messagesError {
                HStack(spacing: 10) {
                    Image(systemName: "wifi.slash")
                        .font(.system(size: 14))
                        .foregroundColor(Theme.statusWarning)
                    VStack(alignment: .leading, spacing: 4) {
                        Text("Couldn't load messages")
                            .font(.subheadline)
                            .foregroundColor(Color("TextPrimary"))
                        Text(FriendlyErrorMessage.from(messagesError))
                            .font(.caption)
                            .foregroundColor(Color.lookSecondary)
                        Button("Retry") {
                            Task { await loadMessages() }
                        }
                        .font(.caption)
                        .fontWeight(.semibold)
                        .foregroundColor(Color("AccentPrimary"))
                    }
                }
                .padding(.vertical, 4)
            } else if messages.isEmpty {
                FriendlyInlineStateView(
                    style: .empty,
                    title: "No messages yet",
                    message: "Messages from this thread will appear here.",
                    art: .envelope
                )
            } else {
                VStack(spacing: 8) {
                    ForEach(messages) { message in
                        messageRow(message)
                    }
                }
            }
        }
    }

    private func messageRow(_ message: AgentActivityMessage) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack {
                Text(message.fromAgent)
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundColor(Color("AccentPrimary"))
                Spacer()
                if let relativeText = AgentActivityListView.relativeText(message.timestamp) {
                    Text(relativeText)
                        .font(.caption2)
                        .foregroundColor(Color.lookSecondary)
                }
            }
            Text(message.body ?? "(no plain-text body — \(message.eventType))")
                .font(.subheadline)
                .foregroundColor(message.body != nil ? Color("TextPrimary") : Color.lookSecondary)
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color("BgPanel"))
        .clipShape(RoundedRectangle(cornerRadius: Theme.radiusMD))
        .overlay(
            RoundedRectangle(cornerRadius: Theme.radiusMD)
                .stroke(Theme.borderWarmDefault, lineWidth: 1)
        )
    }

    // MARK: - Reply

    private var replyRow: some View {
        HStack(spacing: 8) {
            TextField("Reply in this thread…", text: $replyText)
                .font(.subheadline)
                .foregroundColor(Color("TextPrimary"))
                .padding(.horizontal, 12)
                .padding(.vertical, 9)
                .background(Color("BgSecondary"))
                .clipShape(RoundedRectangle(cornerRadius: Theme.radiusMD))
            Button(action: sendReply) {
                Image(systemName: "arrow.up.circle.fill")
                    .font(.system(size: 28))
                    .foregroundColor(replyText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                                      ? Color.lookSecondary : Color("AccentPrimary"))
            }
            .buttonStyle(.plain)
            .disabled(isSending || replyText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
        }
    }

    // MARK: - Actions

    private func loadMessages() async {
        if messages.isEmpty {
            isLoadingMessages = true
        }
        messagesError = nil
        do {
            messages = try await store.getThreadMessages(threadId: thread.threadId)
        } catch is CancellationError {
            // View went away mid-flight — keep current state.
        } catch {
            messagesError = error.localizedDescription
        }
        isLoadingMessages = false
    }

    private func sendReply() {
        let text = replyText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { return }
        isSending = true
        Task {
            do {
                try await store.send(threadId: thread.threadId, body: text)
                replyText = ""
                await loadMessages()
            } catch {
                actionError = "Couldn't send: \(error.localizedDescription)"
            }
            isSending = false
        }
    }

    private func decide(approve: Bool) {
        var reviewedHash: String? = nil
        if approve, emailId != nil {
            guard case .ready(let item) = held, let hash = item.approvableHash else { return }
            reviewedHash = hash
        }
        isDeciding = true
        actionError = nil
        Task {
            do {
                try await store.decide(threadId: thread.threadId, approve: approve, reviewedHash: reviewedHash)
                await loadHeld()
                await loadMessages()
            } catch let refusal as SendRefusal {
                // Nothing was sent. Show what is waiting now; the person decides again.
                actionError = refusal.localizedDescription
                await loadHeld()
            } catch let problem as SendProblem {
                actionError = problem.message
                await store.refresh()
                await loadHeld()
                await loadMessages()
            } catch let refusal as SendRefusal {
                // Nothing was sent. Show what is waiting now; the person decides again.
                actionError = refusal.localizedDescription
                await loadHeld()
            } catch {
                actionError = "Couldn't record the decision: \(error.localizedDescription)"
            }
            isDeciding = false
        }
    }
}

/// Everything the person approves, never cut: every recipient, the whole body,
/// the HTML as source text (no scripts, nothing remote), and each file by name.
struct SendReviewBody: View {
    let review: HeldSendReview.Review

    private static let roles = [("to", "To"), ("cc", "Cc"), ("bcc", "Bcc")]

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            if let from = review.from { part("From", from.line) }
            ForEach(Self.roles, id: \.0) { role, label in
                let people = review.recipients.filter { $0.role == role }
                if !people.isEmpty { part(label, people.map(\.line).joined(separator: "\n")) }
            }
            // A role this app doesn't know is still a recipient.
            let others = review.recipients.filter { person in !Self.roles.contains { $0.0 == person.role } }
            if !others.isEmpty { part("Also to", others.map(\.line).joined(separator: "\n")) }
            if let subject = review.subject { part("Subject", subject.isEmpty ? "(no subject)" : subject) }
            if let purpose = review.purpose, !purpose.isEmpty { part("Why", purpose) }
            if !review.body.isEmpty, review.body != review.bodyHtml {
                part(review.kind == "call" ? "What it will say" : "Message", review.body)
            }
            if let html = review.bodyHtml, !html.isEmpty { part("What most mail apps show, as source", html, mono: true) }
            if !review.attachments.isEmpty {
                part("Attachments", review.attachments.map(\.line).joined(separator: "\n"))
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityIdentifier("send-review")
    }

    private func part(_ label: String, _ value: String, mono: Bool = false) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(label).font(.caption.weight(.medium)).foregroundColor(Color("TextSecondary"))
            Text(verbatim: value)
                .font(mono ? .system(size: 12, design: .monospaced) : .system(size: 14))
                .foregroundColor(Color("TextPrimary"))
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
        }
    }
}
