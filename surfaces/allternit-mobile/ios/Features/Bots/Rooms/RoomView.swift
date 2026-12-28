import SwiftUI

/// Which trace the sheet shows: every member, or one.
struct RoomTraceTarget: Identifiable, Equatable {
    let postId: String
    var memberId: String?
    var id: String { postId }
}

/// One room. The group chat's own rows and composer, plus who got each post.
struct RoomView: View {
    let roomId: String

    @ObservedObject private var rooms = RoomsStore.shared
    @StateObject private var attachments = AttachmentStore()
    @EnvironmentObject private var modeStore: AppModeStore
    @EnvironmentObject private var agentModeStore: AgentModeStore
    @Environment(\.dynamicTypeSize) private var typeSize
    @State private var posts: [RoomPost] = []
    @State private var olderCount = 0
    @State private var draft = ""
    @State private var sending = false
    @State private var loaded = false
    @State private var error: String?
    /// Kept while a send fails, so a retry can't post twice.
    @State private var retry: (text: String, key: String)?
    @State private var trace: RoomTraceTarget?
    @State private var isManaging = false

    private var room: RoomDetail? { rooms.details[roomId] }

    var body: some View {
        VStack(spacing: 0) {
            log
            if room?.paused != nil { pausedBanner }
            composer
        }
        .background(Color("BgPrimary").ignoresSafeArea())
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .principal) { header }
            ToolbarItem(placement: .topBarTrailing) {
                Button { isManaging = true } label: { Image(systemName: "person.badge.plus") }
                    .disabled(room == nil)
                    .accessibilityLabel("Members")
            }
        }
        .sheet(item: $trace) { target in
            RoomTraceSheet(roomId: roomId, posts: posts, target: target)
                .environmentObject(modeStore)
                .environmentObject(agentModeStore)
                .presentationDetents([.large, .medium])
        }
        .sheet(isPresented: $isManaging) {
            if let room { RoomMembersSheet(room: room) }
        }
        .task(id: roomId) { await poll() }
    }

    private var header: some View {
        VStack(spacing: 1) {
            Text("# \(room?.name ?? "")")
                .font(.system(size: 15, weight: .semibold))
                .foregroundColor(Color("TextPrimary"))
                .lineLimit(1)
            if let room {
                Text(Self.cast(room))
                    .font(.system(size: 11.5))
                    .foregroundColor(Color("TextSecondary"))
                    .lineLimit(1)
                    .padding(.horizontal, 8).padding(.vertical, 2)
                    .overlay(Capsule().stroke(Color("BorderSubtle")))
            }
        }
        .accessibilityElement(children: .combine)
    }

    static func cast(_ room: RoomDetail) -> String {
        let bots = room.members.filter { $0.botId != nil }.count
        let agents = room.members.count - bots
        let people = room.people.filter { $0.status == "joined" }.count
        var parts = ["\(agents) \(agents == 1 ? "agent" : "agents")"]
        if bots > 0 { parts.append("\(bots) \(bots == 1 ? "bot" : "bots")") }
        parts.append(people > 1 ? "\(people) people" : "you")
        return parts.joined(separator: " · ")
    }

    private var log: some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 14) {
                    if olderCount > 0 {
                        Text("\(olderCount) older posts aren't shown.")
                            .font(.footnote).foregroundColor(Color("TextTertiary"))
                            .frame(maxWidth: .infinity)
                    }
                    if posts.isEmpty && loaded { empty }
                    if !loaded && error == nil { ProgressView().frame(maxWidth: .infinity).padding(.top, 40) }
                    ForEach(posts) { post in row(post).id(post.id) }
                    if let error {
                        Text(error).font(.caption).foregroundColor(Theme.statusError)
                    }
                }
                .padding(14)
            }
            .scrollDismissesKeyboard(.interactively)
            .defaultScrollAnchor(posts.isEmpty ? .top : .bottom)
            .onChange(of: posts.last?.id) { _, last in
                if let last { proxy.scrollTo(last, anchor: .bottom) }
            }
        }
    }

    private var empty: some View {
        let offline = room?.members.filter { !$0.online }.count ?? 0
        return VStack(spacing: 12) {
            EmptyBox(title: "No posts yet",
                     line: offline == 0 ? "One post reaches everyone here."
                         : "One post reaches everyone here. Copies for computers that are off are kept for \(RoomDefaults.keptDays) days.",
                     art: .envelope)
            HStack(spacing: 8) {
                ForEach(["Ask what everyone is working on", "Say hello"], id: \.self) { text in
                    StageChip(title: text) { send(text) }
                        .frame(minHeight: 44)
                }
            }
        }
        .padding(.top, 8)
    }

    private func row(_ post: RoomPost) -> some View {
        let mine = post.author.kind == "person" && post.author.userId == rooms.me
        let member = room?.members.first { $0.memberId == post.author.memberId }
        let name = post.author.kind == "agent"
            ? [post.author.display, member.flatMap { rooms.computerName($0.runtimeId) }].compactMap { $0 }.joined(separator: " · ")
            : post.author.display
        return VStack(alignment: mine ? .trailing : .leading, spacing: 6) {
            GroupMessageRow(message: GroupChatMessage(
                id: post.postId, from: mine ? "user" : "bot",
                botId: member?.botId ?? post.author.memberId ?? post.author.userId,
                displayName: name, text: post.text, timestamp: post.createdAt, threadId: nil))
            if let receipts = post.receipts, !receipts.isEmpty {
                receiptStrip(post, receipts)
                    .padding(.leading, mine ? 0 : 36)
            }
        }
        .frame(maxWidth: .infinity, alignment: mine ? .trailing : .leading)
    }

    private func receiptStrip(_ post: RoomPost, _ receipts: [RoomReceipt]) -> some View {
        let states = receipts.map { ($0, state($0, post)) }
        let layout = typeSize.isAccessibilitySize
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 0))
            : AnyLayout(HStackLayout(spacing: 0))
        return layout {
            HStack(spacing: 0) {
                ForEach(states.prefix(5), id: \.0.memberId) { receipt, state in
                    let member = room?.members.first { $0.memberId == receipt.memberId }
                    Button {
                        Haptics.light()
                        trace = RoomTraceTarget(postId: post.postId, memberId: receipt.memberId)
                    } label: {
                        RoomFace(member: member, seed: receipt.memberId, size: 24, state: state)
                            .frame(width: 34, height: 44)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("\(member?.display ?? "Member"): \(state.word). Open the trace")
                }
            }
            Button {
                Haptics.light()
                trace = RoomTraceTarget(postId: post.postId, memberId: nil)
            } label: {
                HStack(spacing: 4) {
                    Text(Self.summary(states.map(\.1)))
                    Image(systemName: "chevron.right").font(.system(size: 9, weight: .semibold))
                }
                .font(.caption)
                .foregroundColor(Color("TextSecondary"))
                .padding(.horizontal, 6)
                .frame(minHeight: 44)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Who got this message: \(Self.summary(states.map(\.1)))")
        }
    }

    static func summary(_ states: [RoomReceiptState]) -> String {
        let order: [RoomReceiptState] = [.answered, .working, .read, .delivered, .unconfirmed, .waiting,
                                         .sending, .notWoken, .needsUpdate, .kept, .held, .refused, .failed, .expired, .cancelled]
        let parts = order.compactMap { s -> (Int, String)? in
            let n = states.filter { $0 == s }.count
            return n == 0 ? nil : (n, "\(n) \(s.short)")
        }
        guard parts.count > 3 else { return parts.map(\.1).joined(separator: " · ") }
        return parts.prefix(2).map(\.1).joined(separator: " · ") + " · \(parts.dropFirst(2).reduce(0) { $0 + $1.0 }) more"
    }

    private func state(_ receipt: RoomReceipt, _ post: RoomPost) -> RoomReceiptState {
        Self.state(receipt, post: post, posts: posts, room: room)
    }

    /// Answered = that member replied to this post. Working = its session is
    /// busy and this is the newest post it has a receipt on.
    static func state(_ polled: RoomReceipt, post: RoomPost, posts: [RoomPost], room: RoomDetail?) -> RoomReceiptState {
        let member = room?.members.first { $0.memberId == polled.memberId }
        let receipt = RoomsStore.shared.current(polled, postId: post.postId)
        let answered = posts.contains { $0.replyTo == post.postId && $0.author.memberId == receipt.memberId }
        let newest = posts.last { $0.receipts?.contains { $0.memberId == receipt.memberId } ?? false }
        let busy = member.flatMap { RoomsStore.shared.session(for: $0)?.status } == "busy"
        return RoomReceiptState.of(receipt, post: post, member: member, answered: answered,
                                   working: busy && newest?.postId == post.postId)
    }

    private var pausedBanner: some View {
        HStack(spacing: 10) {
            Image(systemName: "pause.fill").accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text("Room paused").font(.subheadline.weight(.semibold))
                Text("Agents woke each other too often. Their posts wake nobody until you resume. Yours still do.")
                    .font(.caption).foregroundColor(Color("TextSecondary"))
            }
            Spacer(minLength: 0)
            Button {
                Haptics.light()
                Task {
                    do { rooms.set(try await RoomsClient.resume(roomId)) }
                    catch { self.error = error.localizedDescription }
                }
            } label: {
                Text("Resume")
                    .font(.system(size: 14, weight: .semibold))
                    .foregroundColor(Color("BgPrimary"))
                    .padding(.horizontal, 14)
                    .frame(minHeight: 44)
                    .background(Capsule().fill(Color("TextPrimary")))
            }
            .buttonStyle(.plain)
        }
        .foregroundColor(Color("TextPrimary"))
        .padding(12)
        .background(RoundedRectangle(cornerRadius: 16, style: .continuous).fill(Color("FillNeutral")))
        .padding(.horizontal, 14)
    }

    private var composer: some View {
        VStack(spacing: 4) {
            HStack {
                Menu {
                    Button("@everyone") { mention("everyone") }
                    ForEach(room?.members ?? []) { member in
                        Button("\(member.display)\(member.online ? "" : " (off)")") { mention(member.display) }
                    }
                } label: {
                    Label("Mention", systemImage: "at")
                        .font(.caption)
                        .foregroundColor(Color("TextSecondary"))
                        .frame(minHeight: 44)
                }
                Spacer()
                Text("Your posts wake everyone")
                    .font(.caption).foregroundColor(Color("TextTertiary"))
            }
            ComposerView(
                inputText: $draft,
                attachmentStore: attachments,
                isStreaming: false,
                isSendDisabled: sending,
                hasActiveSession: true,
                playGamesAnytime: true,
                deck: .compact,
                onSend: { _ in send(draft) },
                onStop: {},
                onVoiceMode: {},
                placeholderOverride: "Post to #\(room?.name ?? "")",
                showsPermission: false,
                showsVoice: false,
                showsAttach: false,
                showsComputerChip: false
            )
        }
        .padding(.horizontal, 14)
        .padding(.bottom, 8)
    }

    private func mention(_ name: String) {
        if !draft.isEmpty && !draft.hasSuffix(" ") { draft += " " }
        draft += "@\(name) "
    }

    /// Member ids named with "@display", plus "everyone".
    static func mentions(_ text: String, members: [RoomMember]) -> [String] {
        let lower = text.lowercased()
        func has(_ name: String) -> Bool {
            var from = lower.startIndex
            while let found = lower.range(of: "@" + name.lowercased(), range: from..<lower.endIndex) {
                let next = found.upperBound < lower.endIndex ? lower[found.upperBound] : " "
                if !(next.isLetter || next.isNumber || next == "-" || next == "_") { return true }
                from = found.upperBound
            }
            return false
        }
        var out = members.filter { has($0.display) }.map(\.memberId)
        if has("everyone") { out.append("everyone") }
        return out
    }

    private func send(_ raw: String) {
        let text = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty, !sending else { return }
        let key = retry?.text == text ? retry!.key : UUID().uuidString
        retry = (text, key)
        draft = ""
        error = nil
        sending = true
        let mentions = Self.mentions(text, members: room?.members ?? [])
        Task {
            defer { sending = false }
            do {
                let sent = try await RoomsClient.send(roomId, RoomCreatePost(text: text, mentions: mentions, idempotencyKey: key))
                retry = nil
                var post = sent.post
                post.receipts = sent.receipts
                merge([post])
            } catch {
                draft = text
                self.error = error.localizedDescription
            }
        }
    }

    private func merge(_ fresh: [RoomPost]) {
        var byId = Dictionary(posts.map { ($0.postId, $0) }, uniquingKeysWith: { _, b in b })
        for post in fresh { byId[post.postId] = post }
        posts = byId.values.sorted { $0.seq < $1.seq }
    }

    /// Recent posts, and any with an unfinished receipt, are fetched again each
    /// time: their receipts move and they can be deleted.
    private func poll() async {
        var tick = 0
        while !Task.isCancelled {
            do {
                if tick % 3 == 0 {
                    try await rooms.refreshRoom(roomId)
                    await rooms.refreshRoster()
                }
                let from = loaded ? posts.readFrom : 0
                var after = from
                var fresh: [RoomPost] = []
                var older: Int?
                for _ in 0..<40 {
                    let page = try await RoomsClient.posts(roomId, after: after)
                    fresh += page.posts
                    // Only the first page: later ones count the pages just read.
                    older = older ?? page.olderCount
                    guard !page.posts.isEmpty, page.nextAfter > after else { break }
                    after = page.nextAfter
                }
                posts.removeAll { $0.seq > from }
                merge(fresh)
                if !loaded { olderCount = older ?? 0 }
                loaded = true
                if tick % 3 == 0 { error = nil }
            } catch is CancellationError {
                return
            } catch let failure as RoomsClient.Failure where failure.status == 404 {
                error = "This room isn't available any more."
                return
            } catch {
                if !loaded { self.error = error.localizedDescription }
            }
            tick += 1
            try? await Task.sleep(nanoseconds: 4_000_000_000)
        }
    }
}
