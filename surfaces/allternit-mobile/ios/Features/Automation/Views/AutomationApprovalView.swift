import SwiftUI

/// Opens the full review from outside Automation Tasks.
@MainActor
enum AutomationApprovalReview {
    /// The Inbox's hook, the first line of `InboxSheet.review(_:)`:
    /// `if AutomationApprovalReview.opened(inboxItem: item.id, subkind: item.subkind) { return }`
    /// True when the item was one of these, so nothing else may answer it.
    static func opened(inboxItem id: String, subkind: String?) -> Bool {
        guard subkind == "flow_step" else { return false }
        open(id.hasPrefix("approval:") ? String(id.dropFirst("approval:".count)) : id)
        return true
    }

    /// Over whatever is on screen.
    static func open(_ approvalId: String, closed: (() -> Void)? = nil) {
        let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
        let window = (scenes.first { $0.activationState == .foregroundActive } ?? scenes.first)?.windows.first(where: \.isKeyWindow)
        guard var top = window?.rootViewController else { return }
        while let next = top.presentedViewController, !next.isBeingDismissed { top = next }
        weak var shown: UIViewController?
        let close: () -> Void = {
            shown?.dismiss(animated: true)
            Task { await InboxStore.shared.refresh() }
            closed?()
        }
        let host = UIHostingController(rootView: NavigationStack {
            AutomationApprovalView(approvalId: approvalId, done: close)
                .toolbar { ToolbarItem(placement: .topBarTrailing) { Button("Close", action: close) } }
        })
        shown = host
        top.present(host, animated: true)
    }
}

// MARK: - The review

/// The one screen of this app that can say yes to a task's texts, calls, emails
/// or other changes. Every item is shown whole, unknown fields too. Approve is
/// not there until all of it has loaded, and it sends the hash that was shown.
struct AutomationApprovalView: View {
    let approvalId: String
    let done: () -> Void

    @State private var approval: AutomationApproval?
    @State private var failed: String?
    @State private var message: String?
    @State private var busy: String?
    /// After new words came in, so a second tap can't land on them.
    @State private var held = false
    @State private var note: String?

    var body: some View {
        ScrollViewReader { scroll in
            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    if let approval {
                        heading(approval).id("top")
                        ForEach(Array(approval.items.enumerated()), id: \.offset) { index, item in
                            AutomationApprovalItemCard(item: item, index: index, total: approval.items.count)
                        }
                        if !approval.extra.isEmpty {
                            ReviewCard { ForEach(Array(approval.extra.enumerated()), id: \.offset) { ReviewRow(field: $1) } }
                        }
                        answerArea(approval, scroll)
                    } else if let failed {
                        FriendlyStateView(style: .error, icon: "exclamationmark.triangle", title: "Couldn't open this",
                                          message: failed, actionTitle: "Try again", action: { Task { await load() } })
                    } else {
                        ProgressView("Loading what will go out")
                            .font(.system(.footnote))
                            .frame(maxWidth: .infinity)
                            .padding(.vertical, 60)
                    }
                }
                .padding(16)
            }
            .scrollDismissesKeyboard(.interactively)
        }
        .background(Color("BgPrimary"))
        .navigationTitle("Review")
        .navigationBarTitleDisplayMode(.inline)
        .interactiveDismissDisabled(busy != nil)
        .task(id: approvalId) { await load() }
    }

    private func load() async {
        failed = nil
        do {
            approval = try await AutomationFlowClient.shared.openApproval(approvalId)
        } catch is CancellationError {
        } catch {
            approval = nil
            failed = AutomationItemsStore.message(error)
        }
    }

    /// Asks again who a chat is, and keeps what is on screen meanwhile.
    private func checkAgain() {
        guard busy == nil else { return }
        busy = "check"
        message = nil
        Task {
            defer { busy = nil }
            do {
                let read = try await AutomationFlowClient.shared.openApproval(approvalId)
                // The name may have just come in: a second tap must not land on Approve.
                held = true
                approval = read
                if read.isPending, read.hasUnnamedChat { message = "Still no name for this chat." }
                Task {
                    try? await Task.sleep(for: .milliseconds(1200))
                    held = false
                }
            } catch is CancellationError {
            } catch {
                message = AutomationItemsStore.message(error)
            }
        }
    }

    private func heading(_ approval: AutomationApproval) -> some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(ReviewWords.visible(approval.title)).font(.system(.title2, weight: .semibold)).foregroundColor(Color("TextPrimary"))
            Text(ReviewWords.visible(approval.taskName) + (approval.isTest ? " · Test run, nothing goes out" : ""))
                .font(.system(.subheadline)).foregroundColor(Color("TextSecondary"))
        }
        .fixedSize(horizontal: false, vertical: true)
        .accessibilityElement(children: .combine)
    }

    // MARK: Answering

    private func answerArea(_ approval: AutomationApproval, _ scroll: ScrollViewProxy) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            // Without an Approve there is no yes to keep.
            ForEach(Array(approval.notices.filter { approval.canApprove || !$0.contains("this yes is kept") }.enumerated()), id: \.offset) { _, notice in
                line(notice)
            }
            if let message { Label(message, systemImage: "exclamationmark.circle").foregroundColor(Color("TextPrimary")) }
            if approval.isPending {
                if let until = approval.expiresAt { line("Answer before \(AutomationWords.when(until)).") }
                if approval.hasUnnamedChat {
                    line("Approve is off because this chat has no name yet, so you can't see who gets the text. "
                        + (approval.fromAccount ? "Turn your computer on, open Allternit on that phone, then check again. " : "Open Allternit on that phone, then check again. ")
                        + (approval.canSendBack ? "Don't send and Send back still work." : "Don't send still works."))
                    if note == nil { button("Check again", strong: false, doing: "check") { checkAgain() } }
                }
                if approval.hasChangedProfile {
                    line("Approve is off because your business profile changed since this was asked. Change it back and open this again, or say no and run the task again.")
                }
                if approval.hasUnreadable {
                    line("A part of this can't be shown here, so it can't be approved here. Update Allternit, or answer it on your computer.")
                }
                if let note { sendBack(approval, note, scroll) } else { choices(approval, scroll) }
            } else {
                line(ReviewWords.ended(approval.state) + (approval.note.map { " \"\($0)\"" } ?? ""))
                if approval.fromAccount, ["approved", "rejected", "sent_back"].contains(approval.state) {
                    line("Your computer is off. Your answer is kept for 24 hours and is used when the computer is back on.")
                }
                button("Close", strong: false) { done() }
            }
        }
        .font(.system(.footnote))
        .foregroundColor(Color("TextSecondary"))
        .padding(.top, 4)
    }

    @ViewBuilder
    private func choices(_ approval: AutomationApproval, _ scroll: ScrollViewProxy) -> some View {
        if approval.canApprove {
            button(ReviewWords.approve(approval), strong: true, doing: "approve", off: held) { decide(approval, "approve", nil, scroll) }
        }
        button("Don't send", strong: false, doing: "reject") { decide(approval, "reject", nil, scroll) }
        if approval.canSendBack { button("Send back", strong: false) { note = "" } }
    }

    @ViewBuilder
    private func sendBack(_ approval: AutomationApproval, _ words: String, _ scroll: ScrollViewProxy) -> some View {
        let trimmed = words.trimmingCharacters(in: .whitespacesAndNewlines)
        TextField("What should change?", text: Binding(get: { words }, set: { note = String($0.prefix(2000)) }), axis: .vertical)
            .lineLimit(3...8)
            .padding(12)
            .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Color("FillNeutral")))
        button("Send back", strong: true, doing: "send_back", off: trimmed.isEmpty) { decide(approval, "send_back", trimmed, scroll) }
        button("Cancel", strong: false) { note = nil }
    }

    private func line(_ words: String) -> some View {
        Text(words).fixedSize(horizontal: false, vertical: true)
    }

    private func button(_ title: String, strong: Bool, doing: String? = nil, off: Bool = false, _ action: @escaping () -> Void) -> some View {
        FlowFootButton(title: title, icon: nil, strong: strong, busy: doing != nil && busy == doing, action: action)
            .disabled(busy != nil || off)
            .opacity(off ? 0.45 : 1)
    }

    /// `shown` is the approval the tapped button was drawn with.
    private func decide(_ shown: AutomationApproval, _ decision: String, _ words: String?, _ scroll: ScrollViewProxy) {
        guard busy == nil, shown == approval, shown.isPending, decision != "approve" || (shown.canApprove && !held) else { return }
        busy = decision
        message = nil
        Task {
            defer { busy = nil }
            do {
                let answered = try await AutomationFlowClient.shared.decide(shown, decision, note: words)
                approval = answered
                note = nil
                Haptics.light()
                // An answer that waits for the computer stays on screen, so the person reads that it waits.
                if !answered.fromAccount { done() }
            } catch {
                // What is on screen may be old, or the answer may have gone through: read it again.
                let unnamed = (error as? FlowFailure)?.code == "recipient_unnamed"
                message = (unnamed ? "Your yes wasn't sent. " : "") + AutomationItemsStore.message(error)
                held = true
                note = nil
                await load()
                scroll.scrollTo("top", anchor: .top)
                try? await Task.sleep(for: .milliseconds(1200))
                held = false
            }
        }
    }
}

// MARK: - One item

private struct AutomationApprovalItemCard: View {
    let item: AutomationApproval.Item
    let index: Int
    let total: Int

    private var isIPhone: Bool { item.connectorId == "iphone" }
    private var isReplay: Bool { item.connectorId == "replay" }
    private var kind: String {
        switch item.type {
        case "text": return "Text"
        case "call": return "Call"
        case "app": return isIPhone ? "iPhone action" : (isReplay ? "Recorded task" : AutomationWords.appName(item.connectorId))
        default: return "Something newer than this app"
        }
    }
    private var icon: String {
        switch item.type {
        case "text": return "message"
        case "call": return "phone"
        case "app": return isIPhone ? "iphone" : (isReplay ? "record.circle" : "square.grid.2x2")
        default: return "questionmark.circle"
        }
    }

    /// The address is the one in the action; `display` only adds a name.
    private var to: [String] {
        if item.reply != nil { return [] }
        guard let target = item.to else {
            return item.recipients.map { [$0.name ?? "", $0.address].filter { !$0.isEmpty }.joined(separator: ", ") }
        }
        let names = item.recipients.filter { item.isChat || $0.address == target }.compactMap(\.name).filter { !$0.isEmpty }
        // A chat is only an id until the phone it is on says who it is.
        if item.isChat { return names.isEmpty ? ["A chat with no name yet"] : names }
        return [(names + [target]).joined(separator: ", ")]
    }

    private var from: String? {
        guard let from = item.from, !from.isEmpty else { return nil }
        if let phone = item.phoneName, !phone.isEmpty, from.contains(phone) { return nil }
        return from
    }

    var body: some View {
        ReviewCard {
            HStack(spacing: 8) {
                Image(systemName: icon).accessibilityHidden(true)
                Text(kind).fontWeight(.semibold)
                Spacer(minLength: 0)
                if total > 1 { Text("\(index + 1) of \(total)").font(.system(.footnote)).foregroundColor(Color("TextSecondary")) }
            }
            .font(.system(.callout))
            .foregroundColor(Color("TextPrimary"))
            .accessibilityElement(children: .combine)
            .accessibilityAddTraits(.isHeader)
            who
            what
            if let reply = item.reply { ForEach(Array(reply.rows.enumerated()), id: \.offset) { ReviewRow(field: $1) } }
            ForEach(Array((item.args + item.extra).enumerated()), id: \.offset) { ReviewRow(field: $1) }
            if !item.profile.isEmpty { profile }
            if !item.isKnown {
                Text("This app doesn't know this kind of step yet, so it shows it as it came.")
                    .font(.system(.footnote)).foregroundColor(Color("TextSecondary"))
            }
        }
    }

    /// What a recorded task types from the business profile, never its hash.
    @ViewBuilder
    private var profile: some View {
        Text("From your business profile").font(.system(.footnote, weight: .semibold)).foregroundColor(Color("TextPrimary"))
            .accessibilityAddTraits(.isHeader)
        ForEach(item.profile, id: \.name) { value in
            switch value.state {
            case .now(let words): ReviewRow(value.name, words)
            case .changed: ReviewRow(value.name, "It changed since this was asked")
            case .unseen: Text(ReviewWords.visible(value.name)).font(.system(.callout)).foregroundColor(Color("TextPrimary"))
            }
        }
        if item.profile.contains(where: { $0.state == .unseen }) {
            Text("The values show when that computer is on.").font(.system(.footnote)).foregroundColor(Color("TextSecondary"))
        }
    }

    @ViewBuilder
    private var who: some View {
        ForEach(Array(to.enumerated()), id: \.offset) { _, person in ReviewRow(item.type == "call" ? "Who" : "To", person) }
        if let phone = item.phoneName { ReviewRow("iPhone", phone.isEmpty ? "Your iPhone" : phone) }
        if let from { ReviewRow("From", from) }
        if let account = item.accountName { ReviewRow("Account", account) }
    }

    @ViewBuilder
    private var what: some View {
        if let words = item.words { ReviewRow(item.type == "call" ? "Why" : "Says", words) }
        if let minutes = item.maxMinutes { ReviewRow("Longest call", "\(minutes) \(minutes == 1 ? "minute" : "minutes")") }
        if let tries = item.tries {
            ReviewRow("If nobody answers", tries > 1 ? "Calls again, up to \(tries) tries in all" : "Goes on without calling again")
        }
        if let reply = item.reply {
            ReviewRow("Does", reply.isDraft ? "Send a saved draft" : "Reply to an email")
        } else if isReplay {
            // The recording's id says nothing to a person; its title is in the rows below.
            ReviewRow("Does", "Repeats what you showed")
        } else if let tool = item.tool { ReviewRow("Does", "\(ReviewWords.label(tool)) (\(tool))") }
    }
}

private struct ReviewCard<Content: View>: View {
    @ViewBuilder let content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: 12) { content }
            .padding(14)
            .frame(maxWidth: .infinity, alignment: .leading)
            .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous).stroke(Color("BorderStrong"), lineWidth: 1))
    }
}

/// A label over its whole value. Nothing here has a line limit.
private struct ReviewRow: View {
    let label: String
    let value: String

    init(_ label: String, _ value: String) {
        self.label = label
        self.value = value
    }

    init(field: ReviewField) {
        self.init(ReviewWords.label(field.key), ReviewWords.lines(field.value))
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(label).font(.system(.caption)).foregroundColor(Color("TextSecondary"))
            Text(value.isEmpty ? "(empty)" : ReviewWords.visible(value))
                .font(.system(.callout))
                .foregroundColor(Color("TextPrimary"))
                .fixedSize(horizontal: false, vertical: true)
                .textSelection(.enabled)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .combine)
    }
}

enum ReviewWords {
    /// "calendar_id" as "Calendar id".
    static func label(_ key: String) -> String {
        let spaced = key.replacingOccurrences(of: "([a-z0-9])([A-Z])", with: "$1 $2", options: .regularExpression)
            .replacingOccurrences(of: "[._-]+", with: " ", options: .regularExpression)
            .trimmingCharacters(in: .whitespaces).lowercased()
        return spaced.isEmpty ? key : spaced.prefix(1).uppercased() + spaced.dropFirst()
    }

    static func lines(_ value: ReviewValue, indent: String = "") -> String {
        switch value {
        case .text(let text), .plain(let text):
            return text
        case .list(let list):
            if list.isEmpty { return "(none)" }
            return list.map { "\(indent)• \(lines($0, indent: indent + "  "))" }.joined(separator: "\n")
        case .fields(let fields):
            if fields.isEmpty { return "(none)" }
            return fields.map { field -> String in
                switch field.value {
                case .text, .plain: return "\(indent)\(field.key): \(lines(field.value))"
                default: return "\(indent)\(field.key):\n\(lines(field.value, indent: indent + "  "))"
                }
            }.joined(separator: "\n")
        }
    }

    /// Characters that turn the reading direction around could make the screen
    /// say something else than what goes out, so they are drawn as a mark.
    static func visible(_ text: String) -> String {
        guard text.unicodeScalars.contains(where: turns) else { return text }
        return text.unicodeScalars.map { turns($0) ? "[U+\(String($0.value, radix: 16, uppercase: true))]" : String($0) }.joined()
    }

    private static func turns(_ scalar: Unicode.Scalar) -> Bool {
        (0x202A...0x202E).contains(scalar.value) || (0x2066...0x2069).contains(scalar.value)
    }

    static func approve(_ approval: AutomationApproval) -> String {
        let count = approval.items.count
        let kinds = Set(approval.items.map(\.type))
        if kinds == ["text"] { return count == 1 ? "Approve and send" : "Approve and send \(count) texts" }
        if kinds == ["call"] { return count == 1 ? "Approve the call" : "Approve \(count) calls" }
        return count == 1 ? "Approve" : "Approve all \(count)"
    }

    static func ended(_ state: String) -> String {
        switch state {
        case "approved": return "You said yes to this."
        case "rejected": return "You said no. Nothing was sent, and the run stopped."
        case "sent_back": return "You sent this back with a note."
        case "expired": return "This ran out before it was answered. Nothing was sent."
        case "cancelled": return "This was cancelled. Nothing was sent."
        default: return "This was already answered."
        }
    }
}

// MARK: - A question

/// A plain question of the run, or a send nobody can vouch for. Neither
/// approves anything.
struct AutomationQuestionView: View {
    @ObservedObject var store: AutomationItemsStore
    let request: AutomationReviewRequest
    let done: () -> Void

    @State private var note = ""
    @State private var busy = false
    @State private var problem: String?

    private var isUnknown: Bool { request.reason == "result_unknown" }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                Text(request.message)
                    .font(.system(.title3, weight: .medium)).foregroundColor(Color("TextPrimary"))
                    .fixedSize(horizontal: false, vertical: true)
                if isUnknown {
                    Text("Check whether it went out before you answer. It is never sent again by itself.")
                        .font(.system(.footnote)).foregroundColor(Color("TextSecondary"))
                } else {
                    TextField("Add a note (optional)", text: $note, axis: .vertical)
                        .lineLimit(1...6)
                        .padding(12)
                        .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Color("FillNeutral")))
                }
                if let problem { Text(problem).font(.system(.footnote)).foregroundColor(Theme.statusError) }
                FlowFootButton(title: isUnknown ? "It went out" : "Yes", icon: nil, busy: busy) { answer(true) }
                FlowFootButton(title: isUnknown ? "It didn't go out" : "No", icon: nil, strong: false, busy: busy) { answer(false) }
            }
            .padding(16)
        }
        .background(Color("BgPrimary"))
        .navigationTitle(isUnknown ? "Did it go out?" : "Your answer")
        .navigationBarTitleDisplayMode(.inline)
    }

    private func answer(_ yes: Bool) {
        busy = true
        Task {
            problem = await store.answer(request, yes: yes, note: note.trimmingCharacters(in: .whitespacesAndNewlines))
            busy = false
            if problem == nil { done() }
        }
    }
}
