import SwiftUI

/// Tap a face: that member's trace, thread and a box that reaches only them.
/// Tap the summary: every member.
struct RoomTraceSheet: View {
    let roomId: String
    let posts: [RoomPost]
    let target: RoomTraceTarget

    @ObservedObject private var rooms = RoomsStore.shared
    @Environment(\.dismiss) private var dismiss
    @State private var memberId: String?
    @StateObject private var attachments = AttachmentStore()
    @State private var draft = ""
    @State private var sending = false
    @State private var error: String?
    /// Why a cancel didn't happen, by member.
    @State private var copyNotes: [String: String] = [:]
    /// Private messages sent from this sheet (the server lists no bodies).
    @State private var sent: [Direct] = []

    private struct Direct: Identifiable {
        let id = UUID()
        let memberId: String
        let text: String
        var state: String
        var note: String
        let messageId: String?
        var kept: Bool
    }

    private var room: RoomDetail? { rooms.details[roomId] }
    private var post: RoomPost? { posts.first { $0.postId == target.postId } }

    var body: some View {
        NavigationStack {
            Group {
                if let post {
                    if let memberId, let receipt = post.receipts?.first(where: { $0.memberId == memberId }) {
                        one(post, rooms.current(receipt, postId: post.postId))
                    } else {
                        everyone(post)
                    }
                } else {
                    Text("This post was deleted.").foregroundColor(Color("TextSecondary"))
                }
            }
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                if memberId != nil {
                    ToolbarItem(placement: .topBarLeading) {
                        Button { memberId = nil } label: { Image(systemName: "chevron.left") }
                            .accessibilityLabel("All members")
                    }
                }
                ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } }
            }
        }
        .onAppear { memberId = target.memberId }
    }

    private func member(_ id: String) -> RoomMember? { room?.members.first { $0.memberId == id } }

    private func quote(_ post: RoomPost) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text("\(post.author.display) · \(Self.time(post.createdAt))")
                .font(.caption.weight(.semibold)).foregroundColor(Color("TextSecondary"))
            Text(post.text).font(.subheadline).foregroundColor(Color("TextPrimary")).lineLimit(6)
        }
    }

    private func everyone(_ post: RoomPost) -> some View {
        List {
            Section("Message") { quote(post) }
            Section("Members") {
                ForEach(post.receipts ?? []) { receipt in
                    let state = RoomView.state(receipt, post: post, posts: posts, room: room)
                    let m = member(receipt.memberId)
                    Button { memberId = receipt.memberId } label: {
                        HStack(spacing: 10) {
                            RoomFace(member: m, seed: receipt.memberId, size: 30, state: state)
                            VStack(alignment: .leading, spacing: 1) {
                                Text(m?.display ?? "Removed member").foregroundColor(Color("TextPrimary"))
                                Text(place(m)).font(.caption).foregroundColor(Color("TextSecondary"))
                            }
                            Spacer()
                            Text(state.word).font(.caption).foregroundColor(Color("TextSecondary"))
                                .multilineTextAlignment(.trailing)
                        }
                        .frame(minHeight: 44)
                    }
                    .accessibilityElement(children: .combine)
                }
            }
        }
        .navigationTitle("Who got this")
    }

    private func place(_ member: RoomMember?) -> String {
        guard let member else { return "" }
        if member.needsUpdate { return member.note ?? "Update Allternit on this computer" }
        if member.botId != nil { return "Bot" }
        return rooms.computerName(member.runtimeId) ?? member.address
    }

    private func one(_ post: RoomPost, _ receipt: RoomReceipt) -> some View {
        let m = member(receipt.memberId)
        let state = RoomView.state(receipt, post: post, posts: posts, room: room)
        let name = m?.display ?? "Removed member"
        let replies = posts.filter { $0.replyTo == post.postId && $0.author.memberId == receipt.memberId }
        let direct = sent.filter { $0.memberId == receipt.memberId }
        return VStack(spacing: 0) {
            List {
                Section {
                    HStack(spacing: 10) {
                        RoomFace(member: m, seed: receipt.memberId, size: 32, state: state)
                        VStack(alignment: .leading, spacing: 1) {
                            Text(name).font(.headline)
                            Text("\(place(m)) · \(state.word)").font(.caption).foregroundColor(Color("TextSecondary"))
                        }
                    }
                    .accessibilityElement(children: .combine)
                }
                Section("Message") { quote(post) }
                Section("Trace") {
                    step("Sent", at: post.createdAt, note: "By \(post.author.display)")
                    let steps = receipt.trace ?? [RoomTraceStep(state: receipt.state, stage: receipt.stage,
                                                                at: receipt.at, note: receipt.note)]
                    ForEach(Array(steps.enumerated()), id: \.offset) { _, s in
                        step(Self.stepTitle(s), at: s.at, note: s.note)
                    }
                    if let reply = replies.first { step("Answered", at: reply.createdAt, note: nil) }
                    if state == .working { step("Working", at: nil, note: nil) }
                    if state == .kept {
                        step("Kept for \(RoomDefaults.keptDays) days", at: nil, note: "That computer is off.")
                    }
                    if state == .notWoken {
                        step("Not woken", at: nil, note: "This post did not name \(name). It reads it at its next turn.")
                    }
                }
                cancelSection(post, receipt.memberId, name: name, kept: receipt.keptInCloud)
                Section("Thread with \(name)") {
                    if replies.isEmpty && direct.isEmpty {
                        Text("No reply yet.").foregroundColor(Color("TextSecondary"))
                    }
                    ForEach(replies) { reply in quote(reply) }
                    ForEach(direct) { d in
                        VStack(alignment: .leading, spacing: 4) {
                            Text("You, only to \(name)")
                                .font(.caption.weight(.semibold)).foregroundColor(Color("TextSecondary"))
                            Text(d.text).font(.subheadline)
                            Text(d.note).font(.caption).foregroundColor(Color("TextSecondary"))
                            if d.kept, d.messageId != nil {
                                Button("Cancel") { cancel(d) }
                                    .buttonStyle(.borderless)
                                    .frame(minHeight: 44)
                                    .accessibilityLabel("Cancel the kept message")
                            }
                        }
                    }
                    if let error { Text(error).font(.caption).foregroundColor(Theme.statusError) }
                }
            }
            if let m {
                VStack(spacing: 4) {
                    Text("Goes to this member only")
                        .font(.caption).foregroundColor(Color("TextTertiary"))
                    ComposerView(
                        inputText: $draft,
                        attachmentStore: attachments,
                        isStreaming: false,
                        isSendDisabled: sending,
                        hasActiveSession: true,
                        onSend: { _ in send(to: m) },
                        onStop: {},
                        onVoiceMode: {},
                        placeholderOverride: "Message only \(m.display)",
                        showsPermission: false,
                        showsVoice: false,
                        showsAttach: false,
                        showsComputerChip: false
                    )
                }
                .padding(.horizontal, 14)
                .padding(.bottom, 8)
            }
        }
        .navigationTitle(name)
    }

    /// The post's author or the room owner can cancel a copy only the cloud still has.
    @ViewBuilder
    private func cancelSection(_ post: RoomPost, _ memberId: String, name: String, kept: Bool) -> some View {
        let allowed = rooms.me.map { $0 == post.author.userId || $0 == room?.ownerId } ?? false
        let note = copyNotes[RoomsStore.copyKey(post.postId, memberId)]
        let pending = rooms.cancelling.contains(RoomsStore.copyKey(post.postId, memberId))
        if (kept && allowed) || note != nil {
            Section {
                if kept && allowed {
                    Button { cancelCopy(post, memberId) } label: {
                        HStack(spacing: 8) {
                            Text("Cancel this copy")
                            if pending { ProgressView() }
                        }
                        .frame(maxWidth: .infinity, minHeight: 44)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.borderless)
                    .disabled(pending)
                    .accessibilityHint("\(name) won't get this post. Everyone else still does.")
                }
                if let note { Text(note).font(.caption).foregroundColor(Theme.statusError) }
            }
        }
    }

    private func cancelCopy(_ post: RoomPost, _ memberId: String) {
        let key = RoomsStore.copyKey(post.postId, memberId)
        copyNotes[key] = nil
        Task { copyNotes[key] = await rooms.cancelCopy(roomId, post: post, memberId: memberId) }
    }

    private func step(_ title: String, at: String?, note: String?) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            Text(at.map(Self.time) ?? "")
                .font(.caption.monospacedDigit()).foregroundColor(Color("TextTertiary"))
                .frame(minWidth: 46, alignment: .leading)
            VStack(alignment: .leading, spacing: 1) {
                Text(title).font(.subheadline)
                if let note, !note.isEmpty {
                    Text(note).font(.caption).foregroundColor(Color("TextSecondary"))
                }
            }
        }
        .accessibilityElement(children: .combine)
    }

    static func stepTitle(_ s: RoomTraceStep) -> String {
        switch s.state {
        case "queued":
            switch s.stage {
            case "cloud": return "Held by Allternit"
            case "computer": return "Reached the computer"
            default: return "Waiting for the session"
            }
        case "pushed": return "Written to the session"
        case "delivered": return "Delivered to the session"
        case "read": return "Read"
        case "held": return "Held for approval"
        default: return s.state.prefix(1).uppercased() + s.state.dropFirst()
        }
    }

    static func time(_ iso: String) -> String {
        guard let date = RoomsStore.date(iso) else { return "" }
        return date.formatted(date: Calendar.current.isDateInToday(date) ? .omitted : .abbreviated, time: .shortened)
    }

    private func send(to member: RoomMember) {
        let text = draft.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty, !sending else { return }
        draft = ""
        error = nil
        sending = true
        Task {
            defer { sending = false }
            do {
                let out = try await RoomsClient.teamSend(
                    TeamSendBody(to: member.address, message: text, idempotencyKey: UUID().uuidString))
                if out.state == "failed" || out.state == "refused" {
                    draft = text
                    error = out.note
                } else {
                    sent.append(Direct(memberId: member.memberId, text: text, state: out.state,
                                       note: out.note, messageId: out.messageId, kept: out.kept == true))
                }
            } catch {
                draft = text
                self.error = error.localizedDescription
            }
        }
    }

    private func cancel(_ direct: Direct) {
        guard let messageId = direct.messageId else { return }
        error = nil
        Task {
            do {
                try await RoomsClient.cancelMessage(messageId)
                if let i = sent.firstIndex(where: { $0.id == direct.id }) {
                    sent[i].kept = false
                    sent[i].note = "Cancelled. It won't be sent."
                }
            } catch let failure as RoomsClient.Failure where failure.status == 409 {
                if let i = sent.firstIndex(where: { $0.id == direct.id }) { sent[i].kept = false }
                self.error = "It's already on its way, so it can't be cancelled."
            } catch {
                self.error = error.localizedDescription
            }
        }
    }
}
