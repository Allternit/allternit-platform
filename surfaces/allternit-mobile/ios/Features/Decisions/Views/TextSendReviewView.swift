import SwiftUI

/// Where the text review sheet sends its answer. `live` goes to the runtime's
/// inbox route; tests and the debug gallery pass their own.
struct TextSendSource: Sendable {
    var approve: @Sendable (_ itemId: String, _ payloadHash: String) async throws -> Void
    var deny: @Sendable (_ itemId: String) async throws -> Void

    static let live = TextSendSource(
        approve: { try await InboxClient.shared.approveTextSend($0, payloadHash: $1) },
        deny: { try await InboxClient.shared.denyTextSend($0) }
    )
}

/// The full review screen for a text an agent wants to send from this
/// iPhone (Native Bridge, `subkind: "text_send"`; contract §2, §5.1).
///
/// It shows the exact recipient, the group label, the whole text, how long is
/// left, and "Written after reading your messages" when the agent read the
/// owner's messages first. Send posts `surface: "ios_sheet"` with the hash it
/// showed; Don't Send always works. A text is never approved from a row,
/// notification, widget, Live Activity, Siri or a shortcut.
struct TextSendReviewView: View {
    enum Phase: Equatable {
        case ready, sent, denied, changed, expired, reviewRequired, rateLimited, alreadyHandled
    }

    let item: InboxItem
    var source: TextSendSource = .live
    var fixedPhase: Phase? = nil
    var now: () -> Date = Date.init

    @State private var phase: Phase = .ready
    @State private var busy = false
    @State private var error: String?

    private var detail: TextSendDetail? { item.detail?.textSend }
    private var text: String? { detail?.text?.isEmpty == false ? detail?.text : nil }
    private var payloadHash: String? { item.payloadHash ?? detail?.payloadHash }
    private var deadline: Date? { TextSendReview.date(item.expiresAt ?? detail?.expiresAt) }
    private var recipient: String {
        let title = detail?.conversationTitle?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        return title.isEmpty ? "A chat on your iPhone" : title
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            header
            recipientCard
            bodyCard
            if item.provenance?.tainted == true {
                provenanceLine
            }
            outcomeOrButtons
        }
        .padding(16)
        .background(Color("BgPrimary"))
    }

    // MARK: Parts

    private var header: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text("TEXT · FROM YOUR IPHONE")
                .font(.system(size: 11, weight: .semibold))
                .foregroundColor(Color("TextSecondary"))
            Text("\(item.botName) wants to send this text")
                .font(.system(size: 17, weight: .semibold))
                .foregroundColor(Color("TextPrimary"))
                .fixedSize(horizontal: false, vertical: true)
            countdown
        }
        .accessibilityElement(children: .combine)
    }

    @ViewBuilder
    private var countdown: some View {
        if let deadline {
            TimelineView(.periodic(from: .now, by: 1)) { context in
                Text(TextSendReview.timeLeft(until: deadline, now: context.date))
                    .font(.system(size: 12).monospacedDigit())
                    .foregroundColor(Color("TextSecondary"))
            }
        }
    }

    private var recipientCard: some View {
        VStack(alignment: .leading, spacing: 6) {
            row("To", recipient)
            if detail?.isGroup == true {
                row("Group", detail?.groupLabel?.isEmpty == false ? detail!.groupLabel! : "Group chat")
            }
            row("Via", detail?.channel == "sms" ? "SMS" : "iMessage")
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color("FillNeutral"), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
    }

    private var bodyCard: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("Message")
                .font(.system(size: 12, weight: .medium))
                .foregroundColor(Color("TextSecondary"))
            if let text {
                Text(text)
                    .font(.system(size: 15))
                    .foregroundColor(Color("TextPrimary"))
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
            } else {
                Text("The text could not be loaded, so Send stays off. Open the inbox on your computer, or tap Don't Send.")
                    .font(.footnote)
                    .foregroundColor(Color("TextSecondary"))
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
    }

    private var provenanceLine: some View {
        HStack(alignment: .top, spacing: 8) {
            Image(systemName: "text.bubble")
                .foregroundColor(.orange)
                .accessibilityHidden(true)
            Text(item.provenance?.trust == "contact"
                 ? "Written after reading your messages."
                 : "Written after reading your messages, including ones from people not in your contacts. Check it says what you mean.")
                .font(.footnote)
                .foregroundColor(Color("TextPrimary"))
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private func row(_ title: String, _ value: String) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            Text(title)
                .font(.system(size: 12, weight: .medium))
                .foregroundColor(Color("TextSecondary"))
                .frame(width: 52, alignment: .leading)
            Text(value)
                .font(.system(size: 15, weight: .medium))
                .foregroundColor(Color("TextPrimary"))
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    @ViewBuilder
    private var outcomeOrButtons: some View {
        switch currentPhase {
        case .ready:
            VStack(alignment: .leading, spacing: 8) {
                if let error {
                    Text(error).font(.footnote).foregroundColor(.red)
                }
                buttons
            }
        case .sent:
            outcome("checkmark.circle.fill", .green, "Approved. Your iPhone sends it next. If the Allternit app is closed, you'll get a notice to open it.")
        case .denied:
            outcome("xmark.circle.fill", .red, "Not sent. The agent was told you said no.")
        case .changed:
            outcome("arrow.triangle.2.circlepath", .orange, TextSendApproveError.changed.errorDescription ?? "")
        case .expired:
            outcome("clock.badge.xmark", Color("TextSecondary"), TextSendApproveError.expired.errorDescription ?? "")
        case .reviewRequired:
            outcome("exclamationmark.triangle", .orange, TextSendApproveError.reviewRequired.errorDescription ?? "")
        case .rateLimited:
            VStack(alignment: .leading, spacing: 10) {
                outcome("hourglass", .orange, TextSendApproveError.rateLimited.errorDescription ?? "")
                buttons
            }
        case .alreadyHandled:
            outcome("checkmark.circle", Color("TextSecondary"), TextSendApproveError.alreadyHandled.errorDescription ?? "")
        }
    }

    private var sendEnabled: Bool {
        guard text != nil, payloadHash != nil, currentPhase == .ready else { return false }
        if let deadline, deadline <= now() { return false }
        return true
    }

    private var buttons: some View {
        HStack(spacing: 10) {
            Button { Task { await decide(send: false) } } label: {
                Text("Don't Send")
                    .font(.system(size: 15, weight: .semibold))
                    .frame(maxWidth: .infinity, minHeight: 44)
                    .foregroundColor(Color("TextPrimary"))
                    .background(Color("FillNeutral"), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
                    .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(Color("BorderSubtle")))
            }
            .buttonStyle(.plain)
            .disabled(busy)
            Button { Task { await decide(send: true) } } label: {
                Text(busy ? "Working…" : "Send")
                    .font(.system(size: 15, weight: .semibold))
                    .frame(maxWidth: .infinity, minHeight: 44)
                    .foregroundColor(Color("BgPrimary"))
                    .background(Color("TextPrimary").opacity(sendEnabled ? 1 : 0.28),
                                in: RoundedRectangle(cornerRadius: 12, style: .continuous))
            }
            .buttonStyle(.plain)
            .disabled(!sendEnabled || busy)
            .accessibilityHint(sendEnabled ? "Sends this exact text from your iPhone" : "Not available for this text")
        }
    }

    private func outcome(_ icon: String, _ tint: Color, _ text: String) -> some View {
        HStack(alignment: .top, spacing: 8) {
            Image(systemName: icon).foregroundColor(tint)
            Text(text)
                .font(.subheadline)
                .foregroundColor(Color("TextPrimary"))
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color("FillNeutral"), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
    }

    // MARK: Deciding

    private var currentPhase: Phase { fixedPhase ?? phase }

    private func decide(send: Bool) async {
        guard fixedPhase == nil, !busy else { return }
        if send, !sendEnabled {
            if let deadline, deadline <= now() { phase = .expired }
            return
        }
        busy = true
        error = nil
        defer { busy = false }
        do {
            if send, let payloadHash {
                try await source.approve(item.id, payloadHash)
                phase = .sent
            } else {
                try await source.deny(item.id)
                phase = .denied
            }
            InboxStore.shared.removeLocally(item.id)
        } catch let refusal as TextSendApproveError {
            if let next = TextSendReview.phase(for: refusal) {
                phase = next
                if next != .rateLimited { InboxStore.shared.removeLocally(item.id) }
            } else {
                error = refusal.errorDescription
            }
        } catch {
            self.error = FriendlyErrorMessage.from(error.localizedDescription)
        }
    }
}

/// Pure rules of the text review sheet (tested).
enum TextSendReview {
    /// The sheet's state after a refused Send. nil = stay ready and show the message.
    static func phase(for error: TextSendApproveError) -> TextSendReviewView.Phase? {
        switch error {
        case .changed: return .changed
        case .expired: return .expired
        case .reviewRequired: return .reviewRequired
        case .rateLimited: return .rateLimited
        case .alreadyHandled: return .alreadyHandled
        case .other: return nil
        }
    }

    /// "12:04 left to answer", "Ran out of time".
    static func timeLeft(until deadline: Date, now: Date) -> String {
        let seconds = Int(deadline.timeIntervalSince(now).rounded(.down))
        guard seconds > 0 else { return "Ran out of time. Nothing will be sent." }
        return String(format: "%d:%02d left to answer", seconds / 60, seconds % 60)
    }

    static func date(_ iso: String?) -> Date? {
        guard let iso, !iso.isEmpty else { return nil }
        let fractional = ISO8601DateFormatter()
        fractional.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return fractional.date(from: iso) ?? ISO8601DateFormatter().date(from: iso)
    }
}

/// The text review as a sheet over the inbox.
struct TextSendReviewSheet: View {
    let item: InboxItem
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            ScrollView { TextSendReviewView(item: item) }
                .background(Color("BgPrimary").ignoresSafeArea())
                .navigationTitle("Review text")
                .navigationBarTitleDisplayMode(.inline)
                .toolbar {
                    ToolbarItem(placement: .topBarTrailing) { Button("Done") { dismiss() } }
                }
        }
        .presentationDetents([.large])
    }
}
