import SwiftUI

struct NativeProjectThreadsView: View {
    let scope: String
    let threads: [BotThread]
    let artifacts: [ArtifactV2Summary]
    var extra: AnyView? = nil
    var onReopen: ((BotThread) -> Void)? = nil
    var onChanged: (() async -> Void)? = nil
    @AppStorage private var grouping: String
    @AppStorage private var sorting: String
    @AppStorage private var showArtifacts: Bool
    @AppStorage private var showResolved: Bool
    @State private var openedThread: BotThread?
    @State private var openedArtifact: ArtifactV2Summary?
    @State private var seen: [String: Double] = [:]

    init(scope: String, threads: [BotThread], artifacts: [ArtifactV2Summary], extra: AnyView? = nil, onReopen: ((BotThread) -> Void)? = nil, onChanged: (() async -> Void)? = nil) {
        self.scope = scope; self.threads = threads; self.artifacts = artifacts; self.extra = extra; self.onReopen = onReopen; self.onChanged = onChanged
        let key = "projects.h2.\(AuthManager.shared.currentUserId ?? "signed-out").\(scope)."
        _grouping = AppStorage(wrappedValue: "Status", key + "group")
        _sorting = AppStorage(wrappedValue: "Last update", key + "sort")
        _showArtifacts = AppStorage(wrappedValue: true, key + "artifacts")
        _showResolved = AppStorage(wrappedValue: false, key + "resolved")
    }
    private var rows: [BotThread] {
        threads.filter { !$0.incognito && (showResolved || $0.group != "resolved") }.sorted { a, b in
            switch sorting {
            case "Name": return a.displayTitle.localizedStandardCompare(b.displayTitle) == .orderedAscending
            case "Date created": return (a.createdAt ?? "") > (b.createdAt ?? "")
            default: return a.lastActivityAt > b.lastActivityAt
            }
        }
    }
    private func group(_ thread: BotThread) -> String {
        switch grouping {
        case "Status": return thread.isWaitingOnYou ? "Waiting on you" : thread.group.capitalized
        case "Date": return String(thread.lastActivityAt.prefix(10))
        case "Worker": return thread.workerKind ?? "Bot"
        default: return "Threads"
        }
    }
    private var groups: [String] {
        Set(rows.map(group)).sorted {
            if $0 == $1 { return false }
            if $0 == "Waiting on you" { return true }
            if $1 == "Waiting on you" { return false }
            return $0 < $1
        }
    }
    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack {
                Text("Threads").font(.headline)
                Spacer()
                Menu {
                    Picker("Group", selection: $grouping) { ForEach(["Status", "Date", "Worker", "None"], id: \.self) { Text($0) } }
                    Picker("Sort", selection: $sorting) { ForEach(["Last update", "Date created", "Name"], id: \.self) { Text($0) } }
                    Toggle("Artifacts strip", isOn: $showArtifacts)
                    Toggle("Resolved", isOn: $showResolved)
                } label: { Label("Group / Sort / Show", systemImage: "line.3.horizontal.decrease").font(.caption).frame(minHeight: 44) }
            }
            if sorting == "Date created", rows.contains(where: { $0.createdAt == nil }) {
                Text("Creation date is unavailable for some older threads.").font(.caption).foregroundStyle(.secondary)
            }
            if showArtifacts {
                VStack(alignment: .leading, spacing: 8) {
                    Text("Artifacts").font(.subheadline.weight(.semibold))
                    if artifacts.isEmpty { Text("No artifacts from these threads yet.").font(.footnote).foregroundStyle(.secondary) }
                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack {
                            ForEach(artifacts) { item in
                                Button {
                                    seen[item.id] = (item.updatedDate ?? Date()).timeIntervalSince1970
                                    UserDefaults.standard.set(seen, forKey: seenKey)
                                    openedArtifact = item
                                } label: {
                                    VStack(alignment: .leading) {
                                        Text(item.title).lineLimit(2)
                                        if (item.updatedDate?.timeIntervalSince1970 ?? 0) > (seen[item.id] ?? 0) {
                                            Text("New").font(.caption.weight(.semibold))
                                        }
                                    }.frame(width: 132, alignment: .leading).frame(minHeight: 56).padding(8)
                                        .background(Color("FillNeutral"), in: RoundedRectangle(cornerRadius: 10))
                                }.buttonStyle(.plain)
                            }
                        }
                    }
                }
            }
            if rows.isEmpty { Text("No threads to show. Start one with Al, or turn on Resolved.").font(.footnote).foregroundStyle(.secondary) }
            ForEach(groups, id: \.self) { groupName in
                VStack(alignment: .leading, spacing: 8) {
                    Text(groupName).font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                    ForEach(rows.filter { group($0) == groupName }) { thread in
                        Button { openedThread = thread } label: {
                            VStack(alignment: .leading, spacing: 6) {
                                Text(thread.awaitsApproval ? "Approval needed: \(thread.statusLine ?? thread.displayTitle)" : (thread.statusLine?.isEmpty == false ? thread.statusLine! : thread.displayTitle))
                                    .font(.subheadline.weight(.semibold)).foregroundStyle(thread.isWaitingOnYou ? Theme.statusWarning : Color("TextPrimary"))
                                    .fixedSize(horizontal: false, vertical: true)
                                BotThreadRow(thread: thread)
                            }.frame(maxWidth: .infinity, minHeight: 52, alignment: .leading).contentShape(Rectangle())
                        }.buttonStyle(.plain)
                        if thread.awaitsApproval {
                            if thread.resultKind == "document" {
                                Button("Review result") { openedThread = thread }.frame(minHeight: 44)
                            } else {
                                ThreadApprovalBar(thread: thread, siblings: threads) { if let onChanged { await onChanged() } }
                            }
                        }
                        if thread.group == "resolved", let onReopen {
                            Button("Reopen") { onReopen(thread) }.frame(minHeight: 44)
                        }
                    }
                }
            }
            if let extra { extra }
        }
        .onAppear { seen = UserDefaults.standard.dictionary(forKey: seenKey) as? [String: Double] ?? [:] }
        .fullScreenCover(item: $openedThread, onDismiss: { if let onChanged { Task { await onChanged() } } }) { thread in
            NativeProjectThreadWindow(thread: thread)
        }
        .fullScreenCover(item: $openedArtifact) { artifact in
            NavigationStack {
                V2ArtifactView(artifactId: artifact.id, initialTitle: artifact.title)
                    .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { openedArtifact = nil } } }
            }
        }
    }
    private var seenKey: String { "projects.artifacts.seen.\(AuthManager.shared.currentUserId ?? "signed-out").\(scope)" }
}
private struct NativeProjectThreadWindow: View {
    let thread: BotThread
    @StateObject private var navigator = BotNavigator()
    @Environment(\.dismiss) private var dismiss
    var body: some View {
        NavigationStack(path: $navigator.path) {
            BotRouteDestination(route: thread.currentSessionId.map { .chat(botId: thread.botId, sessionId: $0) } ?? .projectThread(thread))
                .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
                .navigationDestination(for: BotRoute.self) { BotRouteDestination(route: $0) }
        }.environmentObject(navigator)
    }
}

/// Code/design retain their native session list and membership controls under
/// Threads, while the same runtime coordinator remains under Al.
struct NativeWorkspaceThreadsView: View {
    let projectId: String
    var extra: AnyView? = nil
    @State private var threads: [BotThread] = []
    @State private var artifacts: [ArtifactV2Summary] = []
    @State private var loading = false
    @State private var error: String?
    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            if loading { ProgressView("Loading threads…") }
            if let error { Text(error).font(.footnote).foregroundStyle(Theme.statusError) }
            Button("Refresh threads") { Task { await load() } }.frame(minHeight: 44).disabled(loading)
            NativeProjectThreadsView(scope: projectId, threads: threads, artifacts: artifacts, extra: extra, onChanged: { await load() })
        }.task(id: projectId) { await load() }
    }
    private func load() async {
        guard !loading else { return }
        loading = true; defer { loading = false }
        do {
            threads = try await BotModeClient.shared.listProjectThreads(projectId: projectId)
            let membership = try await ProjectsClient().sessions(projectId: projectId)
            let ids = Set(membership.map(\.sessionId)).union(threads.compactMap(\.currentSessionId))
            var query = ArtifactV2ListQuery(); query.limit = 100
            var found: [ArtifactV2Summary] = []
            repeat {
                let page = try await ArtifactsV2Client.shared.list(query)
                found += page.items.filter { $0.origin?.sessionId.map(ids.contains) ?? false }
                query.cursor = page.nextCursor
            } while query.cursor != nil && !Task.isCancelled
            artifacts = found; error = nil
        } catch { self.error = FriendlyErrorMessage.from(error) }
    }
}


struct NativeProjectStatusTable: View {
    let data: ProjectBoardData
    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("Where everything stands").font(.headline)
            if data.work.isEmpty { Text("No work threads yet.").font(.footnote).foregroundStyle(.secondary) }
            ForEach(data.work) { item in
                Button { item.open?() } label: {
                    HStack(alignment: .firstTextBaseline) {
                        Text(item.title).frame(maxWidth: .infinity, alignment: .leading)
                        Text(item.column.rawValue).foregroundStyle(item.column == .needsYou ? Theme.statusWarning : Color("TextSecondary"))
                    }.font(.footnote).frame(minHeight: 44).contentShape(Rectangle())
                }.buttonStyle(.plain).disabled(item.open == nil)
            }
        }
    }
}
