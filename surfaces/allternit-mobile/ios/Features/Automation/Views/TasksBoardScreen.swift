import SwiftUI

/// The phone Tasks screen (allternit-ai src/views/tasks/TasksBoardScreen.tsx):
/// the cowork Tasks board as a list grouped by column, with the status
/// filter row and "Scheduled ↗" to Automation Tasks. Tasks are Factory
/// nodes; this reads `/api/factory/tasks/board` (the personal list).
///
/// Team board (vendor bot cards, contract 4e): three views over the same cards,
/// Board (columns), Needs you and By bot; a Blocked badge; Pause chain / Resume;
/// "Open live card"; and Approve / Request changes, which only the owner sees and only in In
/// review (a bot's `report_result` never closes a task). Cards flow into a
/// grid on iPad widths (regular size class).
struct TasksBoardScreen: View {
    @Binding var isSidebarOpen: Bool
    @EnvironmentObject private var modeStore: AppModeStore
    @Environment(\.horizontalSizeClass) private var sizeClass

    @State private var cards: [TaskBoardCard]? = nil
    @State private var viewerIsOwner = false
    @State private var error: String? = nil
    @State private var status: TaskBoardColumn? = nil
    @State private var view: TasksBoardView = .board
    @State private var busyId: String? = nil
    @State private var actionError: String? = nil

    private var isWide: Bool { sizeClass == .regular }

    var body: some View {
        VStack(spacing: 0) {
            LibraryPlainHeader(onMenu: { openLibraryDrawer($isSidebarOpen) })
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    content
                }
                .padding(.horizontal, 16)
                .padding(.top, 12)
                .padding(.bottom, 24)
                .frame(maxWidth: 1100, alignment: .leading)
                .frame(maxWidth: .infinity)
            }
            .refreshable { await load() }
        }
        .background(Color("BgPrimary").ignoresSafeArea())
        .task { await load() }
    }

    @ViewBuilder
    private var content: some View {
        if let cards {
            viewTabs(cards)
            if let actionError {
                Text(actionError)
                    .font(.system(size: 13))
                    .foregroundColor(Color("TextSecondary"))
                    .padding(.top, 10)
            }
            switch view {
            case .board: boardView(cards)
            case .needsYou: needsYouView(cards)
            case .byBot: byBotView(cards)
            }
        } else if let error {
            FriendlyInlineStateView(
                style: .offline,
                icon: "wifi.slash",
                title: "Couldn't load your tasks",
                message: FriendlyErrorMessage.from(error)
            )
            .padding(.top, 24)
        } else {
            ProgressView().frame(maxWidth: .infinity).padding(.top, 40)
        }
    }

    /// Board | Needs you | By bot, with the Needs you count. Each tab is a 44pt target.
    private func viewTabs(_ cards: [TaskBoardCard]) -> some View {
        let needs = TaskBoardCard.needsYou(cards).count
        return HStack(spacing: 4) {
            ForEach(TasksBoardView.allCases, id: \.self) { tab in
                let selected = view == tab
                Button {
                    Haptics.selection()
                    view = tab
                } label: {
                    HStack(spacing: 4) {
                        Text(tab.label)
                        if tab == .needsYou && needs > 0 {
                            Text("\(needs)")
                                .font(.system(size: 11, weight: .semibold))
                                .padding(.horizontal, 6)
                                .frame(minHeight: 18)
                                .background(Capsule().fill(Color("TextPrimary")))
                                .foregroundColor(Color("BgPrimary"))
                        }
                    }
                    .font(.system(size: 13, weight: selected ? .semibold : .regular))
                    .foregroundColor(selected ? Color("TextPrimary") : Color("TextSecondary"))
                    .padding(.horizontal, 12)
                    .frame(minHeight: 44)
                    .background(RoundedRectangle(cornerRadius: 10).fill(selected ? Color("FillNeutral") : Color.clear))
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(selected ? .isSelected : [])
            }
            Spacer(minLength: 0)
        }
    }

    // MARK: Views

    @ViewBuilder
    private func boardView(_ cards: [TaskBoardCard]) -> some View {
        filters(cards)
        if cards.isEmpty {
            FriendlyInlineStateView(title: "No tasks yet. Tasks you or your bots add in a chat show up here.", art: .envelope)
                .padding(.top, 14)
        }
        ForEach(TaskBoardColumn.allCases, id: \.self) { column in
            let inColumn = cards.filter { $0.column == column }
            if (status == nil || status == column) && !inColumn.isEmpty {
                VStack(alignment: .leading, spacing: 8) {
                    Text("\(column.label) · \(inColumn.count)".uppercased())
                        .font(.system(size: 13, weight: .semibold))
                        .tracking(0.4)
                        .foregroundColor(Color("TextSecondary"))
                    cardGrid(inColumn)
                }
                .padding(.top, 16)
            }
        }
        if let status, !cards.isEmpty, !cards.contains(where: { $0.column == status }) {
            Text("No tasks in this state.")
                .font(.system(size: 14))
                .foregroundColor(Color("TextSecondary"))
                .padding(.top, 14)
        }
    }

    @ViewBuilder
    private func needsYouView(_ cards: [TaskBoardCard]) -> some View {
        let needs = TaskBoardCard.needsYou(cards)
        if needs.isEmpty {
            FriendlyInlineStateView(title: "Nothing needs you right now.", art: .envelope)
                .padding(.top, 14)
        } else {
            cardGrid(needs).padding(.top, 16)
        }
    }

    @ViewBuilder
    private func byBotView(_ cards: [TaskBoardCard]) -> some View {
        let groups = TaskBoardCard.groupByBot(cards)
        if groups.isEmpty {
            FriendlyInlineStateView(title: "No tasks yet. Tasks you or your bots add in a chat show up here.", art: .envelope)
                .padding(.top, 14)
        }
        ForEach(groups) { group in
            VStack(alignment: .leading, spacing: 8) {
                Text("\(group.name) · \(group.cards.count)".uppercased())
                    .font(.system(size: 13, weight: .semibold))
                    .tracking(0.4)
                    .foregroundColor(Color("TextSecondary"))
                cardGrid(group.cards)
            }
            .padding(.top, 16)
        }
    }

    /// An adaptive grid by real width: one column on a phone, two or three across when the window is wide enough
    /// (iPad, including the iPhone-only app's compatibility window, where the size class stays compact).
    private func cardGrid(_ items: [TaskBoardCard]) -> some View {
        LazyVGrid(columns: [GridItem(.adaptive(minimum: 290), spacing: 10, alignment: .top)], alignment: .leading, spacing: 10) {
            ForEach(items) { card($0) }
        }
    }

    /// TaskStatusFilters: All + each column with its count, then Scheduled ↗.
    private func filters(_ cards: [TaskBoardCard]) -> some View {
        HStack(spacing: 8) {
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 4) {
                    filterChip("All", count: cards.count, selected: status == nil) { status = nil }
                    ForEach(TaskBoardColumn.allCases, id: \.self) { column in
                        filterChip(column.label, count: cards.filter { $0.column == column }.count, selected: status == column) {
                            status = column
                        }
                    }
                }
                .padding(.bottom, 4)
            }
            Button("Scheduled ↗") { modeStore.selectBarItem(.automation) }
                .font(.system(size: 12))
                .foregroundColor(Color("TextSecondary"))
                .frame(minHeight: 44)
                .padding(.horizontal, 8)
        }
    }

    private func filterChip(_ title: String, count: Int, selected: Bool, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 4) {
                Text(title).foregroundColor(selected ? Color("TextPrimary") : Color("TextSecondary"))
                Text("\(count)").foregroundColor(Color("TextTertiary"))
            }
            .font(.system(size: 12))
            .padding(.horizontal, 12)
            .frame(minHeight: 44)
            .background(RoundedRectangle(cornerRadius: 8).fill(selected ? Color("FillNeutral") : Color.clear))
            .overlay(RoundedRectangle(cornerRadius: 8).stroke(Color("BorderSubtle"), lineWidth: 1))
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(selected ? .isSelected : [])
    }

    private func card(_ card: TaskBoardCard) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(card.title)
                .font(.system(size: 15, weight: .medium))
                .foregroundColor(Color("TextPrimary"))
                .fixedSize(horizontal: false, vertical: true)
            Text(card.detailLine)
                .font(.system(size: 12))
                .foregroundColor(Color("TextSecondary"))
                .fixedSize(horizontal: false, vertical: true)
            if card.isBlocked {
                BlockedBadge(text: card.blockedLabel)
            }
            if hasActions(card) {
                TaskActionRow(spacing: 6) { cardActions(card) }
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 12)
        .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Color("FillNeutral")))
        .accessibilityElement(children: .contain)
    }

    private func hasActions(_ card: TaskBoardCard) -> Bool {
        card.runtimeSessionId != nil
            || (viewerIsOwner && card.chain != nil)
            || (viewerIsOwner && card.column == .inReview && card.status != "failed")
    }

    /// Open live card, Pause chain / Resume, Approve, Request changes. Pause, Resume, Approve and Request changes are the owner's tap only.
    @ViewBuilder
    private func cardActions(_ card: TaskBoardCard) -> some View {
        if let sessionId = card.runtimeSessionId {
            actionButton("Open live card", systemImage: "arrow.up.forward.app") { Task { await openLiveCard(sessionId) } }
        }
        if viewerIsOwner, let chain = card.chain {
            actionButton(chain.paused ? "Resume chain" : "Pause chain", systemImage: chain.paused ? "play.circle" : "pause.circle") {
                Task { await run(card) { try await TaskBoardClient.setChainPaused(chain.id, paused: !chain.paused) } }
            }
            .disabled(busyId == card.id)
        }
        if viewerIsOwner, card.column == .inReview, card.status != "failed" {
            actionButton("Approve", systemImage: "checkmark.circle") {
                Task { await run(card) { try await TaskBoardClient.markDone(nodeId: card.taskNode) } }
            }
            .disabled(busyId == card.id)
            actionButton("Request changes", systemImage: "arrow.uturn.backward.circle") {
                Task { await run(card) { try await TaskBoardClient.requestChanges(nodeId: card.taskNode) } }
            }
            .disabled(busyId == card.id)
        }
    }

    private func actionButton(_ title: String, systemImage: String, action: @escaping () -> Void) -> some View {
        Button(action: { Haptics.selection(); action() }) {
            Label(title, systemImage: systemImage)
                .font(.system(size: 12, weight: .medium))
                .foregroundColor(Color("TextPrimary"))
                .lineLimit(1)
                .padding(.horizontal, 10)
                .frame(minHeight: 44)
                .background(RoundedRectangle(cornerRadius: 10, style: .continuous).fill(Color("BgPrimary")))
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }

    private func run(_ card: TaskBoardCard, _ work: () async throws -> Void) async {
        busyId = card.id
        actionError = nil
        defer { busyId = nil }
        do {
            try await work()
            Haptics.success()
            await load()
        } catch {
            actionError = "That didn’t work. Try again."
        }
    }

    /// Opens the chat that holds the card's runtime session.
    private func openLiveCard(_ sessionId: String) async {
        actionError = nil
        guard let session = try? await RuntimeSessionsClient().get(id: sessionId),
              let chat = session.host?.sessionId, !chat.isEmpty else {
            actionError = "Couldn’t open that card."
            return
        }
        DeepLinkRouter.shared.enqueue(.session(chat))
    }

    private func load() async {
        #if DEBUG
        if let data = RuntimeCardGallery.teamBoardData, let board = try? TaskBoardClient.decode(data) {
            cards = board.cards
            viewerIsOwner = true
            if let start = RuntimeCardGallery.tasksView { view = start }
            return
        }
        #endif
        do {
            let board = try await TaskBoardClient.board()
            cards = board.cards
            viewerIsOwner = board.viewerIsOwner
            error = nil
        } catch {
            if cards == nil { self.error = error.localizedDescription }
        }
    }
}

// MARK: - Data

/// The three views of the board (contract 4e).
enum TasksBoardView: CaseIterable {
    case board, needsYou, byBot

    var label: String {
        switch self {
        case .board: return "Board"
        case .needsYou: return "Needs you"
        case .byBot: return "By bot"
        }
    }
}

/// The board's columns (TASK_STATUS_COLUMNS), in display order.
enum TaskBoardColumn: String, CaseIterable {
    case inReview = "in-review", inProgress = "in-progress", todo, backlog, done

    var label: String {
        switch self {
        case .inReview: return "In review"
        case .inProgress: return "In progress"
        case .todo: return "To do"
        case .backlog: return "Backlog"
        case .done: return "Done"
        }
    }
}

/// "Blocked: hop limit reached" and its siblings: a badge, never a column.
struct BlockedBadge: View {
    let text: String

    var body: some View {
        Label(text, systemImage: "exclamationmark.octagon")
            .font(.system(size: 12, weight: .medium))
            .foregroundColor(Color("TextPrimary"))
            .padding(.horizontal, 8)
            .frame(minHeight: 24)
            .background(Capsule().fill(Color("BgPrimary")))
            .overlay(Capsule().stroke(Color("BorderSubtle"), lineWidth: 1))
            .fixedSize(horizontal: false, vertical: true)
            .accessibilityLabel(text)
    }
}

/// A Factory node card (lib/factory/types.ts NodeCard, the fields shown) plus the
/// Team board fields (contract 4e). Every extra is optional: an older server sends none.
struct TaskBoardCard: Decodable, Identifiable, Hashable {
    struct Proof: Decodable, Hashable {
        let proven: Int
        let total: Int
    }
    struct Owner: Decodable, Hashable {
        let kind: String?
        let id: String
        let name: String
    }
    struct Blocked: Decodable, Hashable {
        /// hop_limit | injection_hold | owner
        let reason: String
        let note: String?
    }
    struct Chain: Decodable, Hashable {
        let id: String
        let hops: Int?
        let limit: Int?
        let paused: Bool
    }

    let dagId: String
    let nodeId: String
    let title: String
    let status: String
    let assignee: String?
    let proof: Proof?
    let needsYou: Bool?
    let taskId: String?
    /// The server's column id, when it sends one.
    let serverColumn: String?
    let owner: Owner?
    let blocked: Blocked?
    let runtimeSessionId: String?
    let chain: Chain?

    private enum CodingKeys: String, CodingKey {
        case dagId, nodeId, title, status, assignee, proof, needsYou, taskId, owner, blocked, runtimeSessionId, chain
        case serverColumn = "column"
    }

    var id: String { "\(dagId)/\(nodeId)" }

    /// The id the node routes take (`task-<id>` or the bare id).
    var taskNode: String { nodeId }

    /// columnForCard; the server's own `column` wins when it is one we know.
    var column: TaskBoardColumn {
        if let serverColumn, let known = TaskBoardColumn(rawValue: serverColumn) { return known }
        switch status {
        case "new": return .backlog
        case "working": return .inProgress
        case "checking", "needs_you": return .inReview
        case "done", "failed": return .done
        default: return .todo
        }
    }

    /// Blocked is a badge: the explicit `blocked` field, or the node status.
    var isBlocked: Bool { blocked != nil || status == "blocked" }

    var blockedLabel: String {
        switch blocked?.reason {
        case "hop_limit": return "Blocked: hop limit reached"
        case "injection_hold": return "Blocked: held for your review"
        case "owner": return "Blocked: on hold"
        default: return "Blocked"
        }
    }

    /// The bot or person that owns the card.
    var ownerName: String? {
        owner?.name ?? assignee.map { $0.replacingOccurrences(of: #"^(user|bot|agent):"#, with: "", options: .regularExpression) }
    }

    var detailLine: String {
        [
            needsYou == true ? "Needs you" : nil,
            status == "failed" ? "Failed" : nil,
            owner?.name ?? assignee.map { $0.hasPrefix("user:") ? String($0.dropFirst(5)) : $0 } ?? "Unassigned",
            (proof?.total ?? 0) > 0 ? "proof \(proof?.proven ?? 0)/\(proof?.total ?? 0)" : nil,
            chain.flatMap { c in c.limit.map { "chain \(c.hops ?? 0)/\($0)\(c.paused ? " paused" : "")" } },
        ].compactMap { $0 }.joined(separator: " · ")
    }

    /// Needs you: the card says so, or it is blocked on the owner (hop limit, held handoff).
    static func needsYou(_ cards: [TaskBoardCard]) -> [TaskBoardCard] {
        cards.filter { $0.needsYou == true || $0.blocked?.reason == "hop_limit" || $0.blocked?.reason == "injection_hold" }
    }

    struct BotGroup: Identifiable {
        let id: String
        let name: String
        var cards: [TaskBoardCard]
    }

    /// Cards grouped by the bot (or person) that owns them; unclaimed ones last.
    static func groupByBot(_ cards: [TaskBoardCard]) -> [BotGroup] {
        var groups: [String: BotGroup] = [:]
        var unassigned: [TaskBoardCard] = []
        for card in cards {
            guard let key = card.owner?.id ?? card.assignee.map({ "a:\($0)" }), let name = card.ownerName else {
                unassigned.append(card)
                continue
            }
            groups[key, default: BotGroup(id: key, name: name, cards: [])].cards.append(card)
        }
        var out = groups.values.sorted { $0.name.localizedCaseInsensitiveCompare($1.name) == .orderedAscending }
        if !unassigned.isEmpty { out.append(BotGroup(id: "unassigned", name: "Unassigned", cards: unassigned)) }
        return out
    }
}

/// `GET /api/factory/tasks/board` — mounted beside `/api/v1`, not under
/// it, so the URL is built from the API base's parent.
enum TaskBoardClient {
    struct Result {
        let cards: [TaskBoardCard]
        /// `viewer.isOwner` (or `canReview`): only the owner sees Approve, Request changes and Pause chain.
        let viewerIsOwner: Bool
    }

    private struct Board: Decodable {
        struct Wave: Decodable { let nodes: [TaskBoardCard] }
        struct Viewer: Decodable { let isOwner: Bool?; let canReview: Bool? }
        let waves: [Wave]
        let viewer: Viewer?
    }

    private static func apiBase() -> URL {
        let client = APIClient.shared
        return client.baseURL.lastPathComponent == "v1" ? client.baseURL.deletingLastPathComponent() : client.baseURL
    }

    static func board() async throws -> Result {
        let client = APIClient.shared
        let url = apiBase().appendingPathComponent("factory/tasks/board")
        let request = try await client.authorizedRequest(url: url)
        let (data, response) = try await client.send(request)
        try client.validate(response, data: data)
        return try decode(data)
    }

    static func decode(_ data: Data) throws -> Result {
        let board = try JSONDecoder().decode(Board.self, from: data)
        // A card can appear in more than one wave: keep each once.
        var seen = Set<String>()
        let cards = board.waves.flatMap(\.nodes).filter { seen.insert($0.id).inserted }
        return Result(cards: cards, viewerIsOwner: board.viewer?.isOwner == true || board.viewer?.canReview == true)
    }

    private static func post(_ path: String, body: Data? = nil) async throws {
        let client = APIClient.shared
        var request = try await client.authorizedRequest(url: apiBase().appendingPathComponent(path), method: "POST")
        request.httpBody = body
        let (data, response) = try await client.send(request)
        try client.validate(response, data: data)
    }

    /// Pause chain / Resume: the owner's tap (`POST /tasks/chains/:chain/pause|resume`).
    static func setChainPaused(_ chainId: String, paused: Bool) async throws {
        let escaped = chainId.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? chainId
        try await post("factory/tasks/chains/\(escaped)/\(paused ? "pause" : "resume")")
    }

    /// In review to Done, the one place a task closes (`POST /tasks/nodes/:node/move { column: "done" }`).
    static func markDone(nodeId: String) async throws {
        let escaped = nodeId.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? nodeId
        try await post("factory/tasks/nodes/\(escaped)/move", body: try JSONEncoder().encode(["column": "done"]))
    }

    /// In review back to In progress with the note "Changes requested" (same `move` route Android calls).
    static func requestChanges(nodeId: String) async throws {
        let escaped = nodeId.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? nodeId
        try await post("factory/tasks/nodes/\(escaped)/move", body: try JSONEncoder().encode(["column": "in-progress", "note": "Changes requested"]))
    }
}


/// Buttons side by side, wrapping to the next line only when a button does not fit in the row.
private struct TaskActionRow: Layout {
    var spacing: CGFloat = 6

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        arrange(width: proposal.width ?? .infinity, subviews: subviews).size
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let result = arrange(width: bounds.width, subviews: subviews)
        for (index, origin) in result.origins.enumerated() {
            subviews[index].place(at: CGPoint(x: bounds.minX + origin.x, y: bounds.minY + origin.y), proposal: .unspecified)
        }
    }

    private func arrange(width: CGFloat, subviews: Subviews) -> (size: CGSize, origins: [CGPoint]) {
        var origins: [CGPoint] = []
        var x: CGFloat = 0, y: CGFloat = 0, rowHeight: CGFloat = 0, maxX: CGFloat = 0
        for subview in subviews {
            let size = subview.sizeThatFits(.unspecified)
            if x > 0, x + size.width > width {
                x = 0
                y += rowHeight + spacing
                rowHeight = 0
            }
            origins.append(CGPoint(x: x, y: y))
            x += size.width + spacing
            rowHeight = max(rowHeight, size.height)
            maxX = max(maxX, x - spacing)
        }
        return (CGSize(width: maxX, height: y + rowHeight), origins)
    }
}
