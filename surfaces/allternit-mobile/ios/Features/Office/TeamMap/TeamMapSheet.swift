import SwiftUI

/// Pages inside "Access and rules".
enum TeamMapRoute: Hashable {
    /// A person or bot (`p:` / `b:` / `v:` id).
    case node(String)
    /// The one-sentence rule editor, scoped to "org" or a node id.
    case newRule(scope: String)
    /// The same editor on an existing rule, prefilled.
    case editRule(id: String, scope: String)
}

/// "Access and rules" (flag `team.map`): the asks waiting, the rules in force,
/// and each person and bot, who open on their levels, reporting line and rules
/// (`TeamNodeDetailView`). Opened as a sheet from a bot in People and teams, a
/// bot project page or an approval row. The company's chart is People and teams.
struct TeamMapSheet: View {
    /// Open straight on this node (bot page → the bot, approval → approver).
    var focus: String?

    @StateObject private var store = TeamMapStore()
    @State private var path: [TeamMapRoute] = []
    @State private var focused = false
    @State private var ruleError: String?
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack(path: $path) {
            content
                .navigationTitle("Access and rules")
                .navigationBarTitleDisplayMode(.inline)
                .toolbar {
                    ToolbarItem(placement: .topBarTrailing) {
                        Button { dismiss() } label: {
                            Image(systemName: "xmark")
                                .font(.footnote.weight(.semibold))
                                .frame(width: 30, height: 30)
                                .background(Circle().fill(Color("FillNeutral")))
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel("Close")
                    }
                }
                .navigationDestination(for: TeamMapRoute.self) { route in
                    switch route {
                    case .node(let id):
                        TeamNodeDetailView(store: store, nodeId: id, path: $path)
                    case .newRule(let scope):
                        TeamRuleEditorView(store: store, scope: scope)
                    case .editRule(let id, let scope):
                        TeamRuleEditorView(store: store, scope: scope, ruleId: id)
                    }
                }
        }
        .background(Color("BgPanel"))
        .task {
            await store.load()
            if !focused, let id = focusedNodeId {
                focused = true
                path = [.node(id)]
            }
        }
    }

    @ViewBuilder
    private var content: some View {
        switch store.phase {
        case .loading:
            ProgressView("Loading access and rules…")
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        case .failed(let error):
            TeamMapFailedView(error: error) { Task { await store.load() } }
        case .loaded:
            if let map = store.map {
                loaded(map)
            }
        }
    }

    /// `focus` on the map; a bot page passes `b:<id>`, which is `v:<id>` for a connected bot.
    private var focusedNodeId: String? {
        guard let focus, let map = store.map else { return nil }
        if map.node(focus) != nil { return focus }
        if focus.hasPrefix("b:"), map.node("v:" + focus.dropFirst(2)) != nil { return "v:" + focus.dropFirst(2) }
        return nil
    }

    private func loaded(_ map: TeamMap) -> some View {
        List {
            if let note = TeamPartial.note(map.partial) {
                Text(note).font(.footnote).foregroundStyle(Color("TextSecondary"))
            }
            if !map.asks.isEmpty {
                Section("Asks (\(map.asks.count) waiting)") {
                    ForEach(map.asks) { ask in
                        TeamAskRow(ask: ask, map: map,
                                   onDecide: { await store.decide(ask, approve: $0) },
                                   onWhoApproves: ask.approverUserId.map { user in { path.append(.node("p:\(user)")) } })
                    }
                }
            }
            rules(map)
            nodes("People", map.ordered(map.people), map, none: "Nobody here yet.")
            nodes("Bots", map.ordered(map.bots), map, none: "No bots yet.")
        }
        .listStyle(.insetGrouped)
        .refreshable { await store.load() }
    }

    private func rules(_ map: TeamMap) -> some View {
        Section {
            if map.rules.isEmpty {
                Text("No rules yet. Each bot's level decides what it may do.")
                    .font(.footnote)
                    .foregroundStyle(Color("TextSecondary"))
            }
            ForEach(map.rules) { rule in
                TeamRuleRow(rule: rule,
                            onDelete: map.viewerIsAdmin ? { deleteRule(rule) } : nil,
                            onEdit: map.viewerIsAdmin ? { path.append(.editRule(id: rule.id, scope: rule.scopeKey)) } : nil,
                            onToggle: map.viewerIsAdmin ? { toggleRule(rule, $0) } : nil)
            }
            if let ruleError {
                Text(ruleError).font(.footnote).foregroundStyle(.red)
            }
            if map.viewerIsAdmin {
                Button { path.append(.newRule(scope: "org")) } label: {
                    Label("New rule", systemImage: "plus")
                }
            }
        } header: {
            Text("Rules")
        } footer: {
            Text(map.viewerIsAdmin ? "Rules win over the level." : "Only the owner or an admin can change rules.")
        }
    }

    private func nodes(_ title: String, _ list: [TeamNode], _ map: TeamMap, none: String) -> some View {
        Section(title) {
            if list.isEmpty {
                Text(none).font(.footnote).foregroundStyle(Color("TextSecondary"))
            }
            ForEach(list) { node in
                NavigationLink(value: TeamMapRoute.node(node.id)) { TeamNodeSummary(map: map, node: node) }
            }
        }
    }

    private func toggleRule(_ rule: TeamRule, _ enabled: Bool) {
        ruleError = nil
        Task { ruleError = await store.setRuleEnabled(id: rule.id, enabled: enabled) }
    }

    private func deleteRule(_ rule: TeamRule) {
        ruleError = nil
        Task { ruleError = await store.deleteRule(id: rule.id) }
    }
}

/// A person or bot in a line: avatar, name, role or kind, and state.
struct TeamNodeSummary: View {
    let map: TeamMap
    let node: TeamNode

    var body: some View {
        let waits = map.waitingOn(node.id) != nil
        HStack(spacing: 12) {
            TeamNodeAvatar(node: node, ring: TeamMapPalette.ring(node.state, waiting: waits))
            VStack(alignment: .leading, spacing: 2) {
                Text(node.id == map.me ? "\(node.name) (you)" : node.name)
                    .font(.headline)
                    .foregroundStyle(Color("TextPrimary"))
                Text(node.subtitle)
                    .font(.subheadline)
                    .foregroundStyle(Color("TextSecondary"))
                Text(map.stateText(node))
                    .font(.footnote)
                    .foregroundStyle(waits ? TeamMapPalette.waiting : Color("TextSecondary"))
            }
        }
        .accessibilityElement(children: .combine)
    }
}

// MARK: - States

/// No computer / signed out / team store down: one plain sentence and a retry.
struct TeamMapFailedView: View {
    let error: TeamMapError
    let retry: () -> Void

    var body: some View {
        ContentUnavailableView {
            Label(title, systemImage: symbol)
        } description: {
            Text(error.errorDescription ?? "")
        } actions: {
            if error != .signedOut {
                Button("Try again", action: retry)
                    .buttonStyle(.borderedProminent)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private var title: String {
        switch error {
        case .noRuntime: return "Connect a computer to see your team"
        case .signedOut: return "Sign in to see your team"
        default: return "Couldn't load access and rules"
        }
    }

    private var symbol: String {
        switch error {
        case .noRuntime: return "desktopcomputer.trianglebadge.exclamationmark"
        case .signedOut: return "person.crop.circle.badge.questionmark"
        default: return "exclamationmark.triangle"
        }
    }
}
