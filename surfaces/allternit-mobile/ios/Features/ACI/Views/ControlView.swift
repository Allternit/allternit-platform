import SwiftUI
import UIKit

/*
 * Control on the iPhone (Control plan step C1, mockup phone.jsx). No rail tab:
 * it opens from the Computers header (ACIComputersPane). Requests sit on top
 * with Allow / Decline, then the health tiles, the 24-hour health strip,
 * places and the kinds. People, Subs and Tools are native lists; the role
 * editor (a place tree by kind matrix) opens web Control in a sheet.
 * Every read goes through ControlClient; until the backend is live a route
 * answers 404 and the screen shows a plain "on its way" line with Try again.
 */

// MARK: - Screen

struct ControlView: View {
    @Environment(\.dismiss) private var dismiss
    @ObservedObject private var relay = RuntimeRelayStore.shared
    @StateObject private var model = ControlScreenModel()
    @State private var webOpen = false
    @State private var toast: ACIToast.Message? = nil
    /// DEBUG `-ControlDemoAsk`: opens the Ask sheet for Simulator screenshots.
    @State private var demoAsk = false
    /// DEBUG `-ControlDemoWake` opens Control › Computers for the wake host picker.
    @State private var path: [ControlRoute] = []

    var body: some View {
        NavigationStack(path: $path) {
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    if !model.requests.isEmpty { requestsSection }
                    tiles
                    content
                    kinds
                }
                .padding(.horizontal, 16)
                .padding(.top, 4)
                .padding(.bottom, 32)
            }
            .background(Color("BgPrimary"))
            .refreshable { await model.load() }
            .navigationTitle("Control")
            .navigationBarTitleDisplayMode(.large)
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    Button("Done") { dismiss() }
                }
            }
            .navigationDestination(for: ControlRoute.self) { route in destination(route) }
        }
        .tint(Color("TextPrimary"))
        .overlay(alignment: .bottom) { ACIToast(message: $toast) }
        .sheet(isPresented: $webOpen) { ControlWebSheet() }
        .sheet(isPresented: $demoAsk) { ControlAskSheet(computerId: "c1", name: "Studio Mac") }
        .task {
            #if DEBUG
            if launchArgumentEnabled("ControlDemoAsk") { demoAsk = true }
            if launchArgumentEnabled("ControlDemoWake") { path = [.computers] }
            #endif
            await model.load()
        }
        .accessibilityIdentifier("controlScreen")
    }

    // MARK: Requests

    private var requestsSection: some View {
        VStack(alignment: .leading, spacing: 10) {
            sectionLabel("Requests")
            ForEach(model.requests) { item in
                ControlRequestCard(item: item, state: model.answers[item.id] ?? .open,
                                   onAllow: { Task { await answer(item, allow: true) } },
                                   onDecline: { Task { await answer(item, allow: false) } },
                                   onStop: { grant in Task { await stop(item, grant) } })
            }
        }
        .padding(.bottom, 16)
    }

    private func answer(_ item: ControlRequestItem, allow: Bool) async {
        Haptics.light()
        switch await model.answer(item, allow: allow) {
        case .some(let message):
            Haptics.error()
            withAnimation { toast = .init(kind: .error, title: allow ? "Couldn’t allow" : "Couldn’t decline", detail: message) }
        case .none:
            Haptics.success()
        }
    }

    private func stop(_ item: ControlRequestItem, _ grant: ControlGrant) async {
        if let message = await model.stop(item, grant) {
            withAnimation { toast = .init(kind: .error, title: "Couldn’t stop", detail: message) }
        } else {
            withAnimation { toast = .init(kind: .success, title: "Stopped. Control is back with you.") }
        }
    }

    // MARK: Tiles (2 by 2, the phone mockup)

    /// The paired computers the relay knows (DEBUG `-ControlDemo` fills an empty list).
    private var devices: [RelayRuntimeDevice] {
        #if DEBUG
        if launchArgumentEnabled("ControlDemo") && relay.devices.isEmpty { return ControlDemo.devices }
        #endif
        return relay.devices
    }

    /// "1 of 2 online" from the relay; the overview's count while the relay list is empty.
    private var computersLine: String {
        if !devices.isEmpty { return "\(devices.filter(\.isOnline).count) of \(devices.count) online" }
        let n = model.overview?.total("computer") ?? 0
        return n == 0 ? "None paired yet" : (n == 1 ? "1 computer" : "\(n) computers")
    }

    private var tiles: some View {
        let need = model.requests.count + (model.overview?.needsAttention.count ?? 0)
        let flagged = model.overview?.needsAttention.first
        return LazyVGrid(columns: [GridItem(.flexible(), spacing: 10), GridItem(.flexible(), spacing: 10)], spacing: 10) {
            ControlTile(icon: "tray", title: need == 0 ? "All clear" : "\(need) need you",
                        line: model.requests.first.map { "\($0.requesterName) wants \($0.place ?? "a computer")" }
                            ?? flagged?.title ?? "Nothing waiting",
                        warn: need > 0)
            ControlTile(icon: "desktopcomputer", title: "Computers",
                        line: computersLine,
                        detail: flagged.flatMap { $0.kind == "computer" ? $0.title : nil })
            ControlTile(icon: "cpu", title: "Bots", line: model.botsLine)
            ControlTile(icon: "creditcard", title: "Subscriptions", line: model.subsLine)
        }
        .padding(.bottom, 16)
    }

    // MARK: Overview body

    @ViewBuilder
    private var content: some View {
        switch model.phase {
        case .loading:
            Text("Loading Control…")
                .font(.system(size: 14)).foregroundColor(Color("TextSecondary"))
                .frame(maxWidth: .infinity).padding(.vertical, 24)
        case .notLive:
            consoleCard {
                Text("Places and live health")
                    .font(.system(size: 15, weight: .semibold)).foregroundColor(Color("TextPrimary"))
                Text(ControlCopy.notLive)
                    .font(.system(size: 14)).foregroundColor(Color("TextSecondary"))
                    .fixedSize(horizontal: false, vertical: true)
                ACIPillButton(title: "Try again") { Task { await model.load() } }
                    .accessibilityIdentifier("controlNotLiveRetry")
            }
            .padding(.bottom, 16)
            .accessibilityIdentifier("controlNotLive")
        case .failed(let message):
            VStack(spacing: 8) {
                consoleNote(message)
                ACIPillButton(title: "Try again") { Task { await model.load() } }
            }
            .frame(maxWidth: .infinity)
            .padding(.bottom, 16)
        case .ready(let overview):
            if !overview.needsAttention.isEmpty { attention(overview.needsAttention) }
            if !overview.health.isEmpty { healthStrip(overview.health) }
            places(overview.places)
        }
    }

    private func attention(_ items: [ControlAttention]) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            sectionLabel("Needs attention")
            ForEach(items) { a in
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    Circle().fill(Theme.statusWarning).frame(width: 8, height: 8)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(a.title).font(.system(size: 14, weight: .semibold)).foregroundColor(Color("TextPrimary"))
                        Text(a.detail).font(.system(size: 13)).foregroundColor(Color("TextSecondary"))
                    }
                    Spacer(minLength: 0)
                }
                .padding(12)
                .background(Color("FillNeutral"))
                .clipShape(RoundedRectangle(cornerRadius: 12))
                .accessibilityElement(children: .combine)
            }
        }
        .padding(.bottom, 16)
    }

    /// The 48 health buckets of the last day, one bar each; amber where health dipped.
    private func healthStrip(_ health: [Double]) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            sectionLabel("Last 24 hours")
            HStack(spacing: 2) {
                ForEach(Array(health.enumerated()), id: \.offset) { _, v in
                    RoundedRectangle(cornerRadius: 2)
                        .fill(v >= 0.95 ? Theme.statusSuccess : (v >= 0.6 ? Theme.statusWarning : Theme.statusError))
                        .opacity(0.85)
                        .frame(height: 12)
                }
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(ControlScreenModel.healthSummary(health))
        }
        .padding(.bottom, 16)
    }

    private func places(_ places: [ControlPlace]) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            sectionLabel("Places")
            if places.isEmpty {
                Text("No places yet. Group computers, bots and people into places in Control on the web.")
                    .font(.system(size: 14)).foregroundColor(Color("TextSecondary"))
                    .fixedSize(horizontal: false, vertical: true)
            }
            ForEach(places) { place in
                HStack(spacing: 10) {
                    Image(systemName: ControlScreenModel.placeIcon(place.name))
                        .font(.system(size: 15)).foregroundColor(Color("TextPrimary"))
                        .frame(width: 32, height: 32)
                        .background(RoundedRectangle(cornerRadius: 8).fill(Color("BgPrimary")))
                    VStack(alignment: .leading, spacing: 2) {
                        Text(place.name).font(.system(size: 15, weight: .semibold)).foregroundColor(Color("TextPrimary"))
                        Text(place.countsLine).font(.system(size: 12.5)).foregroundColor(Color("TextTertiary"))
                    }
                    Spacer(minLength: 0)
                }
                .padding(12)
                .background(RoundedRectangle(cornerRadius: 18, style: .continuous).fill(Color("FillNeutral")))
                .overlay(RoundedRectangle(cornerRadius: 18, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
                .accessibilityElement(children: .combine)
            }
        }
        .padding(.bottom, 16)
    }

    // MARK: Kinds

    private var kinds: some View {
        VStack(alignment: .leading, spacing: 0) {
            sectionLabel("Kinds").padding(.bottom, 8)
            VStack(spacing: 0) {
                kindRow(.computers, icon: "desktopcomputer", title: "Computers", line: devices.isEmpty ? "None paired" : "\(devices.count)")
                Divider().padding(.leading, 48)
                kindRow(.people, icon: "person.2", title: "People", line: model.peopleLine)
                Divider().padding(.leading, 48)
                kindRow(.subs, icon: "creditcard", title: "Subscriptions", line: model.subsShort)
                Divider().padding(.leading, 48)
                kindRow(.tools, icon: "wrench.and.screwdriver", title: "Tools and connections", line: nil)
                Divider().padding(.leading, 48)
                Button { Haptics.light(); webOpen = true } label: {
                    rowLabel(icon: "person.badge.key", title: "Roles and rights", line: "Opens on the web", trailing: "arrow.up.right")
                }
                .buttonStyle(.plain)
                .accessibilityHint("Opens Control on ai.allternit.com")
            }
            .background(RoundedRectangle(cornerRadius: 16).fill(Color("FillNeutral")))
            .overlay(RoundedRectangle(cornerRadius: 16).stroke(Color("BorderSubtle"), lineWidth: 1))
        }
    }

    private func kindRow(_ route: ControlRoute, icon: String, title: String, line: String?) -> some View {
        NavigationLink(value: route) { rowLabel(icon: icon, title: title, line: line, trailing: "chevron.right") }
            .buttonStyle(.plain)
    }

    private func rowLabel(icon: String, title: String, line: String?, trailing: String) -> some View {
        HStack(spacing: 12) {
            Image(systemName: icon).font(.system(size: 16)).foregroundColor(Color("TextSecondary")).frame(width: 24)
            Text(title).font(.system(size: 15)).foregroundColor(Color("TextPrimary"))
            Spacer(minLength: 8)
            if let line { Text(line).font(.system(size: 14)).foregroundColor(Color("TextTertiary")) }
            Image(systemName: trailing).font(.system(size: 12, weight: .semibold)).foregroundColor(Color("TextTertiary"))
        }
        .padding(.horizontal, 12)
        .frame(minHeight: 50)
        .contentShape(Rectangle())
    }

    @ViewBuilder
    private func destination(_ route: ControlRoute) -> some View {
        switch route {
        case .computers: ControlComputersList()
        case .computer(let id, let name): ControlComputerPage(computerId: id, name: name)
        case .people: ControlPeopleList(model: model)
        case .subs: ControlSubsList(model: model)
        case .tools: ControlToolsList()
        }
    }
}

enum ControlRoute: Hashable {
    case computers
    case computer(id: String, name: String)
    case people, subs, tools
}

private func sectionLabel(_ text: String) -> some View {
    Text(text.uppercased())
        .font(.system(size: 12, weight: .semibold))
        .tracking(0.6)
        .foregroundColor(Color("TextTertiary"))
        .accessibilityAddTraits(.isHeader)
}

// MARK: - Model

@MainActor
final class ControlScreenModel: ObservableObject {
    enum Phase: Equatable { case loading, notLive, failed(String), ready(ControlOverview) }
    enum Answer: Equatable { case open, busy, allowed(ControlGrant), declined, paired }

    @Published var phase: Phase = .loading
    @Published var requests: [ControlRequestItem] = []
    @Published var answers: [String: Answer] = [:]
    @Published var team: TeamMap? = nil
    @Published var teamError: String? = nil
    @Published var subs: [SetupFabricAccount]? = nil
    @Published var subsError: String? = nil

    var overview: ControlOverview? { if case .ready(let o) = phase { return o } else { return nil } }

    func load() async {
        #if DEBUG
        if launchArgumentEnabled("ControlDemo") { seedDemo(); return }
        #endif
        if overview == nil { phase = .loading }
        async let overviewRead = Self.read { try await ControlClient.shared.overview() }
        async let requestsRead = Self.read { try await ControlClient.shared.requests() }
        async let teamRead: TeamMap? = try? await TeamMapClient.shared.map()
        async let subsRead: [SetupFabricAccount]? = try? await SetupAPI.fabricAccounts()
        let (o, r, t, s) = await (overviewRead, requestsRead, teamRead, subsRead)
        switch o {
        case .success(let value): phase = .ready(value)
        case .failure(.notLive): phase = .notLive
        case .failure(let failure): phase = .failed(failure.errorDescription ?? "Couldn’t load Control. Try again.")
        }
        if case .success(let list) = r {
            // Keep answered cards on screen until the next pull, so "Allowed until" stays visible.
            let answered = requests.filter { answers[$0.id] != nil && answers[$0.id] != .open && !list.contains($0) }
            requests = list + answered
        }
        team = t
        teamError = t == nil ? "People and bots show here once your computer answers." : nil
        subs = s
        subsError = s == nil ? "Subscriptions show here once your computer answers." : nil
    }

    nonisolated private static func read<T: Sendable>(_ work: @Sendable () async throws -> T) async -> Result<T, ControlClient.Failure> {
        do { return .success(try await work()) }
        catch let f as ControlClient.Failure { return .failure(f) }
        catch { return .failure(.server((error as? LocalizedError)?.errorDescription ?? "Couldn’t load Control.")) }
    }

    /// nil on success, else the plain reason.
    func answer(_ item: ControlRequestItem, allow: Bool) async -> String? {
        if item.kind == "pairing" { return await answerPairing(item, allow: allow) }
        guard let computer = item.computerId else { return "Answer this one where it was asked." }
        #if DEBUG
        if launchArgumentEnabled("ControlDemo") {
            answers[item.id] = allow ? .allowed(ControlDemo.grant(for: item)) : .declined
            if !allow { withAnimation { requests.removeAll { $0.id == item.id } } }
            return nil
        }
        #endif
        answers[item.id] = .busy
        do {
            if allow {
                let result = try await ControlClient.shared.accept(computerId: computer, handoffId: item.id)
                if let grant = result.grant { answers[item.id] = .allowed(grant) } else { answers[item.id] = .declined }
            } else {
                _ = try await ControlClient.shared.decline(computerId: computer, handoffId: item.id)
                answers[item.id] = .declined
                withAnimation { requests.removeAll { $0.id == item.id } }
            }
            return nil
        } catch {
            answers[item.id] = .open
            return (error as? LocalizedError)?.errorDescription ?? "Try again."
        }
    }

    /// A phone waiting to pair: the same decision the Phones screen sends
    /// (`AndroidPairing.decide`, cloud-api `app-phones/:id/pair/decision`), never the computer-code route.
    private func answerPairing(_ item: ControlRequestItem, allow: Bool) async -> String? {
        guard let phoneId = item.phoneId, !phoneId.isEmpty else { return "Answer this one on the phone being paired." }
        #if DEBUG
        if launchArgumentEnabled("ControlDemo") {
            answers[item.id] = allow ? .paired : .declined
            if !allow { withAnimation { requests.removeAll { $0.id == item.id } } }
            return nil
        }
        #endif
        answers[item.id] = .busy
        if let message = await AndroidPairing.decide(phoneId: phoneId, approve: allow) {
            answers[item.id] = .open
            return message
        }
        answers[item.id] = allow ? .paired : .declined
        if !allow { withAnimation { requests.removeAll { $0.id == item.id } } }
        return nil
    }

    func stop(_ item: ControlRequestItem, _ grant: ControlGrant) async -> String? {
        #if DEBUG
        if launchArgumentEnabled("ControlDemo") { withAnimation { requests.removeAll { $0.id == item.id } }; return nil }
        #endif
        do {
            _ = try await ControlClient.shared.stop(computerId: grant.computerId, grantId: grant.id)
            withAnimation { requests.removeAll { $0.id == item.id } }
            return nil
        } catch {
            return (error as? LocalizedError)?.errorDescription ?? "Try again."
        }
    }

    var people: [TeamNode] { team?.nodes.filter { $0.kind == "person" } ?? [] }
    var bots: [TeamNode] { team?.nodes.filter(\.isBot) ?? [] }

    var botsLine: String {
        if let team {
            let working = team.nodes.filter { $0.isBot && $0.state == "working" }.count
            let total = team.nodes.filter(\.isBot).count
            return total == 0 ? "No bots yet" : (working > 0 ? "\(working) working" : "\(total) idle")
        }
        if let o = overview { let n = o.total("bot"); return n == 0 ? "No bots yet" : "\(n) bots" }
        return "Not checked"
    }

    var peopleLine: String? { team.map { _ in "\(people.count)" } }

    var subsLine: String {
        guard let subs else { return "Not checked" }
        if subs.isEmpty { return "None linked" }
        let ready = subs.filter(\.isReady).count
        return "\(ready) of \(subs.count) ready"
    }

    var subsShort: String? { subs.map { "\($0.count)" } }

    static func healthSummary(_ health: [Double]) -> String {
        let dips = health.filter { $0 < 0.95 }.count
        return dips == 0 ? "Healthy all day" : "\(dips) of \(health.count) half hours had problems"
    }

    static func placeIcon(_ name: String) -> String {
        let n = name.lowercased()
        if n.contains("cloud") { return "cloud" }
        if n.contains("office") { return "building.2" }
        if n.contains("shop") || n.contains("store") { return "storefront" }
        if n.contains("home") || n.contains("studio") { return "house" }
        return "square.grid.2x2"
    }

    #if DEBUG
    private func seedDemo() {
        phase = .ready(ControlDemo.overview)
        if requests.isEmpty { requests = ControlDemo.requests }
        team = nil
        subs = []
        if launchArgumentEnabled("ControlDemoNotLive") { phase = .notLive; requests = [] }
    }
    #endif
}

// MARK: - Tile

struct ControlTile: View {
    let icon: String
    let title: String
    let line: String
    var detail: String? = nil
    var warn = false

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Image(systemName: icon)
                .font(.system(size: 17))
                .foregroundColor(warn ? Theme.statusWarning : Color("TextSecondary"))
                .frame(height: 22, alignment: .leading)
                .padding(.bottom, 6)
            Text(title).font(.system(size: 15, weight: .semibold)).foregroundColor(Color("TextPrimary")).lineLimit(1)
            Text(line).font(.system(size: 12.5)).foregroundColor(Color("TextSecondary")).lineLimit(2)
            if let detail { Text(detail).font(.system(size: 11)).foregroundColor(Color("TextTertiary")).lineLimit(1) }
            Spacer(minLength: 0)
        }
        .padding(14)
        .frame(maxWidth: .infinity, minHeight: 112, alignment: .topLeading)
        .background(RoundedRectangle(cornerRadius: 22, style: .continuous).fill(Color("FillNeutral")))
        .overlay(RoundedRectangle(cornerRadius: 22, style: .continuous)
            .stroke(warn ? Theme.statusWarning.opacity(0.45) : Color("BorderSubtle"), lineWidth: 1))
        .accessibilityElement(children: .combine)
    }
}

// MARK: - Request card (the lock-screen card, in the app)

struct ControlRequestCard: View {
    let item: ControlRequestItem
    let state: ControlScreenModel.Answer
    let onAllow: () -> Void
    let onDecline: () -> Void
    let onStop: (ControlGrant) -> Void

    private static let coral = Color(red: 0xd9 / 255, green: 0x76 / 255, blue: 0x4f / 255)
    private var isAgent: Bool { ["agent", "bot"].contains((item.requesterRole ?? "").lowercased()) }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                Text(String(item.requesterName.prefix(1)).uppercased())
                    .font(.system(size: 12, weight: .bold))
                    .foregroundColor(isAgent ? .white : Color("TextPrimary"))
                    .frame(width: 28, height: 28)
                    .background(RoundedRectangle(cornerRadius: 7).fill(isAgent ? Self.coral : Color("BgPrimary")))
                VStack(alignment: .leading, spacing: 1) {
                    Text(item.title).font(.system(size: 14, weight: .semibold)).foregroundColor(Color("TextPrimary"))
                        .fixedSize(horizontal: false, vertical: true)
                    Text([item.requesterRole?.capitalized, Self.ago(item.askedAt)].compactMap { $0 }.joined(separator: " · "))
                        .font(.system(size: 12)).foregroundColor(Color("TextTertiary"))
                }
                Spacer(minLength: 0)
            }
            if item.kind == "control" {
                line("For", ControlCopy.durationLine(item.durationSecs))
                if let why = item.reason, !why.isEmpty { line("Why", why) }
                line("Can", ControlCopy.scopesLine(item.scopes))
                line("Cannot", ControlCopy.cannotLine)
            } else if item.kind == "pairing" {
                if let model = item.reason, !model.isEmpty, model != item.requesterName { line("Phone", model) }
                if let code = ControlCopy.pairCode(item.code) {
                    Text("Allow only if the phone shows \(code)")
                        .font(.system(size: 15, weight: .semibold))
                        .foregroundColor(Color("TextPrimary"))
                        .fixedSize(horizontal: false, vertical: true)
                        .padding(.horizontal, 12).padding(.vertical, 10)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Color("BgPrimary")))
                        .accessibilityLabel("Allow only if the phone shows \(code.filter(\.isNumber).map { String($0) }.joined(separator: " "))")
                        .accessibilityIdentifier("controlPairingCode")
                }
            } else if let why = item.reason, !why.isEmpty {
                line("Why", why)
            }
            footer.padding(.top, 4)
        }
        .padding(14)
        .background(RoundedRectangle(cornerRadius: 22, style: .continuous).fill(Color("FillNeutral")))
        .overlay(RoundedRectangle(cornerRadius: 22, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("controlRequestCard")
    }

    @ViewBuilder
    private var footer: some View {
        switch state {
        case .allowed(let grant):
            HStack(spacing: 8) {
                Text("Allowed until \(Self.time(grant.endsAt)) · Stop any time")
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundColor(Theme.statusSuccess)
                    .frame(maxWidth: .infinity, minHeight: 40)
                    .background(Capsule().fill(Theme.statusSuccess.opacity(0.14)))
                Button("Stop") { onStop(grant) }
                    .font(.system(size: 13.5, weight: .semibold))
                    .frame(minWidth: 64, minHeight: 40)
                    .overlay(Capsule().stroke(Color("BorderSubtle"), lineWidth: 1))
                    .accessibilityLabel("Stop this grant")
            }
        case .declined:
            Text("Declined").font(.system(size: 13)).foregroundColor(Color("TextSecondary"))
        case .paired:
            Text("Allowed. The phone is paired.")
                .font(.system(size: 13, weight: .semibold))
                .foregroundColor(Theme.statusSuccess)
                .frame(maxWidth: .infinity, minHeight: 40)
                .background(Capsule().fill(Theme.statusSuccess.opacity(0.14)))
        case .open, .busy:
            if item.canAnswerHere {
                HStack(spacing: 8) {
                    Button(action: onDecline) {
                        Text("Decline").font(.system(size: 14, weight: .medium)).foregroundColor(Color("TextPrimary"))
                            .frame(maxWidth: .infinity, minHeight: 42)
                            .background(Capsule().fill(Color("BgPrimary")))
                            .overlay(Capsule().stroke(Color("BorderSubtle"), lineWidth: 1))
                    }
                    .buttonStyle(.plain)
                    Button(action: onAllow) {
                        Text(state == .busy ? "…" : "Allow").font(.system(size: 14, weight: .semibold)).foregroundColor(Color("OnAccent"))
                            .frame(maxWidth: .infinity, minHeight: 42)
                            .background(Capsule().fill(Color("AccentPrimary")))
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("controlAllow")
                }
                .disabled(state == .busy)
            } else {
                Text(item.kind == "pairing" ? "This ask has no code to compare. Answer it on the phone being paired." : "Open it in Inbox to answer.")
                    .font(.system(size: 13)).foregroundColor(Color("TextSecondary"))
            }
        }
    }

    private func line(_ k: String, _ v: String) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 12) {
            Text(k).font(.system(size: 13)).foregroundColor(Color("TextTertiary")).frame(width: 52, alignment: .leading)
            Text(v).font(.system(size: 13)).foregroundColor(Color("TextPrimary")).fixedSize(horizontal: false, vertical: true)
        }
        .accessibilityElement(children: .combine)
    }

    static func time(_ iso: String) -> String {
        guard let date = ACIDates.parse(iso) else { return "the time you set" }
        return date.formatted(date: .omitted, time: .shortened)
    }

    static func ago(_ iso: String) -> String? {
        guard let date = ACIDates.parse(iso) else { return nil }
        if Date().timeIntervalSince(date) < 60 { return "now" }
        return RelativeDateTimeFormatter().localizedString(for: date, relativeTo: Date())
    }
}

// MARK: - Kinds: computers

/// Every paired computer; tap for its session, Ask and Wake. Below them, the
/// Wake-on-LAN devices: things with no agent (NAS, desk PC) that a computer in
/// the same place can wake (`control/wake-targets`).
struct ControlComputersList: View {
    @ObservedObject private var relay = RuntimeRelayStore.shared
    @StateObject private var waker = ControlWaker()
    private enum Load: Equatable { case loading, ready([ControlWakeTarget]), notLive, failed(String) }
    @State private var targets: Load = .loading
    @State private var places: [ControlPlace] = []
    @State private var adding = false
    @State private var removeError: String? = nil

    private var devices: [RelayRuntimeDevice] {
        #if DEBUG
        if launchArgumentEnabled("ControlDemo") && relay.devices.isEmpty { return ControlDemo.devices }
        #endif
        return relay.devices
    }

    var body: some View {
        List {
            Section {
                if devices.isEmpty {
                    Text("No computers paired yet. Add one from Computers.")
                        .font(.system(size: 14)).foregroundColor(Color("TextSecondary"))
                }
                ForEach(devices) { d in
                    NavigationLink(value: ControlRoute.computer(id: d.id, name: d.displayName)) {
                        HStack(spacing: 10) {
                            Circle().fill(d.isOnline ? Theme.statusSuccess : Color("TextTertiary")).frame(width: 8, height: 8)
                            VStack(alignment: .leading, spacing: 2) {
                                Text(d.displayName).font(.system(size: 15, weight: .semibold)).foregroundColor(Color("TextPrimary"))
                                Text(d.isOnline ? "Online" : d.status.capitalized).font(.system(size: 13)).foregroundColor(Color("TextSecondary"))
                            }
                        }
                    }
                }
            }
            .listRowBackground(Color("FillNeutral"))
            wakeSection
        }
        .filesListStyle()
        .navigationTitle("Computers")
        .navigationBarTitleDisplayMode(.inline)
        .refreshable { await relay.refresh(); await loadTargets() }
        .task { await loadTargets() }
        .sheet(item: $waker.pick) { pick in ControlWakeHostSheet(pick: pick, waker: waker) }
        .sheet(isPresented: $adding) {
            ControlAddWakeTargetSheet(places: places) { added in
                if case .ready(let list) = targets { targets = .ready(list + [added]) } else { targets = .ready([added]) }
            }
        }
    }

    @ViewBuilder
    private var wakeSection: some View {
        Section {
            switch targets {
            case .loading:
                Text("Loading…").font(.system(size: 14)).foregroundColor(Color("TextTertiary"))
            case .notLive:
                retryRow("Wake-on-LAN devices show here once Control is on your account.")
            case .failed(let message):
                retryRow(message)
            case .ready(let list):
                if list.isEmpty {
                    Text("Add a NAS, a desk PC or anything else with Wake-on-LAN. A computer in the same place sends the wake.")
                        .font(.system(size: 13)).foregroundColor(Color("TextSecondary"))
                        .fixedSize(horizontal: false, vertical: true)
                }
                ForEach(list) { t in targetRow(t) }
                if let removeError {
                    Text(removeError).font(.system(size: 13)).foregroundColor(Theme.statusWarning)
                }
                Button { Haptics.light(); adding = true } label: {
                    Label("Add device", systemImage: "plus").font(.system(size: 15, weight: .semibold)).foregroundColor(Color("TextPrimary"))
                }
                .accessibilityIdentifier("controlAddWakeTarget")
            }
        } header: {
            Text("Wake-on-LAN")
        }
        .listRowBackground(Color("FillNeutral"))
    }

    private func targetRow(_ t: ControlWakeTarget) -> some View {
        let target = ControlWaker.Target.device(t.id)
        return VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 10) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(t.name).font(.system(size: 15, weight: .semibold)).foregroundColor(Color("TextPrimary"))
                    Text([t.mac, places.first { $0.id == t.placeId }?.name].compactMap { $0 }.joined(separator: " · "))
                        .font(.system(size: 12, design: .monospaced)).foregroundColor(Color("TextSecondary"))
                }
                Spacer(minLength: 8)
                ACIPillButton(title: waker.busy == target ? "Waking…" : "Wake", accessibilityLabel: "Wake \(t.name)") {
                    Task { await waker.wake(target, name: t.name) }
                }
                .disabled(waker.busy != nil)
                Button { remove(t) } label: {
                    Image(systemName: "trash").font(.system(size: 15)).foregroundColor(Color("TextSecondary"))
                        .frame(width: 36, height: 44)
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Remove \(t.name)")
            }
            if let note = waker.notes[target.key] { ControlWakeNoteView(note: note) }
        }
        .accessibilityIdentifier("controlWakeTargetRow")
    }

    private func retryRow(_ text: String) -> some View {
        HStack(alignment: .firstTextBaseline) {
            Text(text).font(.system(size: 13)).foregroundColor(Color("TextSecondary")).fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 8)
            Button("Try again") { Task { await loadTargets() } }.font(.system(size: 13, weight: .semibold))
        }
    }

    private func loadTargets() async {
        #if DEBUG
        if launchArgumentEnabled("ControlDemo") {
            places = ControlDemo.overview.places
            targets = launchArgumentEnabled("ControlDemoNotLive") ? .notLive : .ready(ControlDemo.wakeTargets)
            if launchArgumentEnabled("ControlDemoWake"), waker.pick == nil {
                await waker.wake(.device(ControlDemo.wakeTargets[0].id), name: ControlDemo.wakeTargets[0].name)
            }
            return
        }
        #endif
        if case .ready = targets {} else { targets = .loading }
        do {
            targets = .ready(try await ControlClient.shared.wakeTargets())
            places = (try? await ControlClient.shared.overview().places) ?? places
        } catch ControlClient.Failure.notLive {
            targets = .notLive
        } catch is CancellationError {
        } catch {
            targets = .failed((error as? LocalizedError)?.errorDescription ?? "Couldn’t load wake devices. Try again.")
        }
    }

    private func remove(_ t: ControlWakeTarget) {
        NativeDeleteCenter.shared.confirm(label: AnyView(Text("Remove \(t.name) from Wake-on-LAN · can't undo")), irreversible: true) {
            Task {
                removeError = nil
                do {
                    #if DEBUG
                    if !launchArgumentEnabled("ControlDemo") { try await ControlClient.shared.removeWakeTarget(id: t.id) }
                    #else
                    try await ControlClient.shared.removeWakeTarget(id: t.id)
                    #endif
                    if case .ready(let list) = targets { withAnimation { targets = .ready(list.filter { $0.id != t.id }) } }
                } catch {
                    removeError = "Couldn’t remove \(t.name). " + ((error as? LocalizedError)?.errorDescription ?? "Try again.")
                }
            }
        }
    }
}

struct ControlComputerPage: View {
    let computerId: String
    let name: String
    @ObservedObject private var relay = RuntimeRelayStore.shared

    var body: some View {
        ScrollView {
            ControlComputerControls(computerId: computerId, name: name,
                                    isOnline: relay.devices.first { $0.id == computerId }?.isOnline ?? false)
                .padding(16)
        }
        .background(Color("BgPrimary"))
        .navigationTitle(name)
        .navigationBarTitleDisplayMode(.inline)
    }
}

// MARK: - Wake (computer or Wake-on-LAN device), with the host picker

/// One wake: `POST computers/:id/wake` or `POST control/wake-targets/:id/wake`.
/// A 409 `choose_host` opens the host picker (name + network) and the pick is
/// sent again as `via_host_id`; every other refusal (`via_host_unsuitable` with
/// its `reason`, `no_lan_facts`, `no_wake_host`…) is shown as its plain line.
@MainActor
final class ControlWaker: ObservableObject {
    enum Target: Hashable {
        case computer(String), device(String)
        var key: String {
            switch self {
            case .computer(let id): return "c:\(id)"
            case .device(let id): return "d:\(id)"
            }
        }
    }

    struct Pick: Identifiable {
        let id = UUID()
        let target: Target
        let name: String
        let message: String
        let hosts: [ControlWakeHost]
    }

    struct Note: Equatable { let ok: Bool; let text: String }

    @Published var pick: Pick? = nil
    @Published var busy: Target? = nil
    @Published var notes: [String: Note] = [:]

    func wake(_ target: Target, name: String, via host: ControlWakeHost? = nil) async {
        busy = target
        notes[target.key] = nil
        defer { busy = nil }
        do {
            let r = try await send(target, via: host?.id)
            if r.sent {
                Haptics.success()
                let through = host?.name ?? pickName(r.viaHostId)
                notes[target.key] = Note(ok: true, text: "Wake sent\(through.map { " through \($0)" } ?? ""). \(name) should be on in a minute.")
            } else {
                notes[target.key] = Note(ok: false, text: "No computer on its network could send the wake.")
            }
        } catch ControlClient.Failure.chooseHost(let message, let hosts) {
            lastHosts = hosts
            if hosts.isEmpty {
                notes[target.key] = Note(ok: false, text: message)
            } else {
                pick = Pick(target: target, name: name, message: message, hosts: hosts)
            }
        } catch ControlClient.Failure.notLive {
            notes[target.key] = Note(ok: false, text: "Wake works once Control is on your account. Try again later.")
        } catch is CancellationError {
        } catch {
            Haptics.error()
            notes[target.key] = Note(ok: false, text: (error as? LocalizedError)?.errorDescription ?? "Couldn’t wake it. Try again.")
        }
    }

    private var lastHosts: [ControlWakeHost] = []
    private func pickName(_ id: String?) -> String? { id.flatMap { id in lastHosts.first { $0.id == id }?.name } }

    private func send(_ target: Target, via: String?) async throws -> ControlWakeResult {
        #if DEBUG
        if launchArgumentEnabled("ControlDemo") {
            if via == nil, case .device = target {
                lastHosts = ControlDemo.wakeHosts
                throw ControlClient.Failure.chooseHost(
                    message: "This place has computers on more than one network. Pick the one on the same network as the device.",
                    hosts: ControlDemo.wakeHosts)
            }
            return try JSONDecoder().decode(ControlWakeResult.self, from: Data(#"{"sent":true,"via_host_id":"\#(via ?? "c1")"}"#.utf8))
        }
        #endif
        switch target {
        case .computer(let id): return try await ControlClient.shared.wake(computerId: id, viaHostId: via)
        case .device(let id): return try await ControlClient.shared.wakeTarget(id: id, viaHostId: via)
        }
    }
}

struct ControlWakeNoteView: View {
    let note: ControlWaker.Note
    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 6) {
            Image(systemName: note.ok ? "checkmark" : "exclamationmark.triangle.fill")
                .font(.system(size: 12))
                .foregroundColor(note.ok ? Color("TextSecondary") : Theme.statusWarning)
            Text(note.text).font(.system(size: 13)).foregroundColor(Color("TextSecondary"))
                .fixedSize(horizontal: false, vertical: true)
        }
        .accessibilityElement(children: .combine)
    }
}

/// "Wake Front desk PC": the place's computers on more than one network.
/// Pick the one on the device's network; Send wake resends with `via_host_id`.
struct ControlWakeHostSheet: View {
    let pick: ControlWaker.Pick
    @ObservedObject var waker: ControlWaker
    @Environment(\.dismiss) private var dismiss
    @State private var chosen: String? = nil

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("Wake \(pick.name)")
                .font(.system(size: 20, weight: .semibold)).foregroundColor(Color("TextPrimary"))
                .accessibilityAddTraits(.isHeader)
            Text(pick.message)
                .font(.system(size: 14)).foregroundColor(Color("TextSecondary"))
                .fixedSize(horizontal: false, vertical: true)
            VStack(spacing: 8) {
                ForEach(pick.hosts) { h in
                    let on = chosen == h.id
                    Button { Haptics.light(); chosen = h.id } label: {
                        HStack(spacing: 12) {
                            Image(systemName: on ? "largecircle.fill.circle" : "circle")
                                .font(.system(size: 18))
                                .foregroundColor(on ? Color("TextPrimary") : Color("TextTertiary"))
                            VStack(alignment: .leading, spacing: 2) {
                                Text(h.name).font(.system(size: 15, weight: .semibold)).foregroundColor(Color("TextPrimary"))
                                Text(h.networkLine).font(.system(size: 13)).foregroundColor(Color("TextSecondary"))
                            }
                            Spacer(minLength: 0)
                        }
                        .padding(14)
                        .frame(maxWidth: .infinity, minHeight: 56)
                        .background(RoundedRectangle(cornerRadius: 16, style: .continuous).fill(on ? Color("FillNeutral") : Color("BgPrimary")))
                        .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous)
                            .stroke(on ? Color("TextPrimary") : Color("BorderSubtle"), lineWidth: 1))
                    }
                    .buttonStyle(.plain)
                    .accessibilityAddTraits(on ? .isSelected : [])
                    .accessibilityIdentifier("controlWakeHost")
                }
            }
            HStack(spacing: 8) {
                Spacer()
                ACIPillButton(title: "Cancel") { dismiss() }
                Button {
                    guard let id = chosen, let host = pick.hosts.first(where: { $0.id == id }) else { return }
                    let target = pick.target, name = pick.name
                    dismiss()
                    Task { await waker.wake(target, name: name, via: host) }
                } label: {
                    Text("Send wake").font(.system(size: 14, weight: .semibold))
                        .foregroundColor(chosen == nil ? Color("TextTertiary") : Color("OnAccent"))
                        .padding(.horizontal, 18).frame(minHeight: 44)
                        .background(Capsule().fill(chosen == nil ? Color("FillNeutral") : Color("AccentPrimary")))
                }
                .buttonStyle(.plain)
                .disabled(chosen == nil)
                .accessibilityIdentifier("controlWakeSend")
            }
            .padding(.top, 4)
            Spacer(minLength: 0)
        }
        .padding(20)
        .padding(.top, 8)
        .background(Color("BgPrimary"))
        .presentationDetents([.medium, .large])
        .presentationDragIndicator(.visible)
        .onAppear { if pick.hosts.count == 1 { chosen = pick.hosts[0].id } }
        .accessibilityIdentifier("controlWakeHostSheet")
    }
}

/// Add a Wake-on-LAN device: name, network card address and the place whose computers send the wake.
struct ControlAddWakeTargetSheet: View {
    let places: [ControlPlace]
    let onAdded: (ControlWakeTarget) -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var name = ""
    @State private var mac = ""
    @State private var placeId: String? = nil
    @State private var saving = false
    @State private var error: String? = nil

    private var canSave: Bool {
        !name.trimmingCharacters(in: .whitespaces).isEmpty && mac.filter(\.isHexDigit).count == 12 && placeId != nil && !saving
    }

    var body: some View {
        NavigationStack {
            Form {
                if places.isEmpty {
                    Section {
                        Text("Wake-on-LAN devices belong to a place. Make a place in Control on the web first.")
                            .font(.system(size: 14)).foregroundColor(Color("TextSecondary"))
                    }
                } else {
                    Section {
                        TextField("Name, like NAS", text: $name)
                        TextField("Network card address", text: $mac)
                            .textInputAutocapitalization(.never).autocorrectionDisabled()
                            .font(.system(size: 15, design: .monospaced))
                    } footer: {
                        Text("Looks like aa:bb:cc:dd:ee:ff. A computer in the place you pick sends the wake on the device’s network.")
                    }
                    Section("Place") {
                        Picker("Place", selection: $placeId) {
                            ForEach(places) { p in Text(p.name).tag(Optional(p.id)) }
                        }
                        .pickerStyle(.inline)
                        .labelsHidden()
                    }
                    if let error {
                        Section { Text(error).font(.system(size: 13)).foregroundColor(Theme.statusWarning) }
                    }
                }
            }
            .navigationTitle("Add device")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button(saving ? "Adding…" : "Add") { save() }.disabled(!canSave)
                }
            }
            .onAppear { if placeId == nil { placeId = places.first?.id } }
        }
        .presentationDetents([.large])
    }

    private func save() {
        guard let placeId else { return }
        saving = true
        error = nil
        Task {
            defer { saving = false }
            do {
                #if DEBUG
                if launchArgumentEnabled("ControlDemo") {
                    onAdded(ControlWakeTarget(id: UUID().uuidString, placeId: placeId, name: name, mac: mac.lowercased()))
                    dismiss(); return
                }
                #endif
                let added = try await ControlClient.shared.addWakeTarget(placeId: placeId, name: name.trimmingCharacters(in: .whitespaces), mac: mac.trimmingCharacters(in: .whitespaces))
                Haptics.success()
                onAdded(added)
                dismiss()
            } catch ControlClient.Failure.notLive {
                error = "Wake-on-LAN devices work once Control is on your account."
            } catch {
                self.error = (error as? LocalizedError)?.errorDescription ?? "Couldn’t add it. Try again."
            }
        }
    }
}

// MARK: - One computer: session, Ask, Wake

/// Used by the computer's detail (Files drive), the console detail's
/// Overview and Control › Computers. Session facts come from
/// `GET computers/:id/session` (who holds it, the grant's time left, who
/// watches), with Stop for an active grant; Ask opens the Ask sheet; Wake
/// sends `POST computers/:id/wake` and opens the host picker on `choose_host`.
struct ControlComputerControls: View {
    let computerId: String
    let name: String
    let isOnline: Bool

    private enum Load: Equatable { case loading, ready(ComputerSession), notLive, failed(String) }
    @State private var session: Load = .loading
    @State private var asking = false
    @StateObject private var waker = ControlWaker()
    @State private var note: (ok: Bool, text: String)? = nil
    @State private var attempt = 0
    @State private var stopping = false

    private var target: ControlWaker.Target { .computer(computerId) }

    var body: some View {
        consoleCard {
            Text("Control").font(.system(size: 13, weight: .semibold)).foregroundColor(Color("TextPrimary"))
                .accessibilityAddTraits(.isHeader)
            sessionRows
            HStack(spacing: 8) {
                ACIPillButton(title: "Ask to control") { Haptics.light(); asking = true }
                    .accessibilityIdentifier("controlAskButton")
                if !isOnline {
                    ACIPillButton(title: waker.busy == target ? "Waking…" : "Wake") {
                        Task { await waker.wake(target, name: name) }
                    }
                    .disabled(waker.busy != nil)
                    .accessibilityIdentifier("controlWakeButton")
                }
            }
            if let wakeNote = waker.notes[target.key] { ControlWakeNoteView(note: wakeNote) }
            if let note { ControlWakeNoteView(note: .init(ok: note.ok, text: note.text)) }
        }
        .sheet(isPresented: $asking) { ControlAskSheet(computerId: computerId, name: name) }
        .sheet(item: $waker.pick) { pick in ControlWakeHostSheet(pick: pick, waker: waker) }
        .task(id: attempt) { await loadSession() }
    }

    @ViewBuilder
    private var sessionRows: some View {
        switch session {
        case .loading:
            Text("Checking who’s on it…").font(.system(size: 13)).foregroundColor(Color("TextTertiary"))
        case .notLive:
            HStack(alignment: .firstTextBaseline) {
                Text("Who’s on it, live viewers and time limits show here once Control is on your account.")
                    .font(.system(size: 13)).foregroundColor(Color("TextSecondary"))
                    .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 8)
                Button("Try again") { attempt += 1 }.font(.system(size: 13, weight: .semibold))
            }
        case .failed(let message):
            HStack(alignment: .firstTextBaseline) {
                Text(message).font(.system(size: 13)).foregroundColor(Color("TextSecondary"))
                    .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 8)
                Button("Try again") { attempt += 1 }.font(.system(size: 13, weight: .semibold))
            }
        case .ready(let s):
            consoleRow("In control", s.lease?.holder.label ?? (s.lease == nil ? "Nobody" : "Someone"))
            if let g = s.grant {
                consoleRow("Allowed", "\(g.granteeLabel ?? "Someone") · \(ControlCopy.timeLeft(g.endsAt))")
                consoleRow("Until", "\(ControlRequestCard.time(g.endsAt)) · \(ControlCopy.scopesLine(g.scopes, shared: g.shared))")
            }
            consoleRow("Watching", Self.viewersLine(s.viewers))
            if let os = s.os { consoleRow("System", os) }
            if let r = s.resolution { consoleRow("Screen", r) }
            if let up = s.uptimeSecs { consoleRow("Up for", Self.duration(up)) }
            if let v = s.agentVersion { consoleRow("Agent", v) }
            if let g = s.grant {
                ACIPillButton(title: stopping ? "Stopping…" : "Stop \(g.granteeLabel ?? "this grant")",
                              accessibilityLabel: "Stop \(g.granteeLabel ?? "this grant")’s control") { stop(g) }
                    .disabled(stopping)
                    .accessibilityIdentifier("controlStopGrant")
            }
        }
    }

    /// "Sam (screen), Gizzi (terminal)", or Nobody.
    static func viewersLine(_ viewers: [ControlViewer]) -> String {
        guard !viewers.isEmpty else { return "Nobody" }
        return viewers.map { v in v.kind.map { "\(v.label) (\($0))" } ?? v.label }.joined(separator: ", ")
    }

    private func loadSession() async {
        #if DEBUG
        if launchArgumentEnabled("ControlDemo") {
            session = launchArgumentEnabled("ControlDemoSession") ? .ready(ControlDemo.session) : .notLive
            return
        }
        #endif
        do { session = .ready(try await ControlClient.shared.session(computerId: computerId)) }
        catch ControlClient.Failure.notLive { session = .notLive }
        catch is CancellationError { }
        catch { session = .failed((error as? LocalizedError)?.errorDescription ?? "Couldn’t load this.") }
    }

    private func stop(_ g: ControlGrant) {
        stopping = true
        Task {
            defer { stopping = false }
            do {
                _ = try await ControlClient.shared.stop(computerId: computerId, grantId: g.id)
                Haptics.success()
                note = (true, "Stopped. Control is back with you.")
                attempt += 1
            } catch {
                Haptics.error()
                note = (false, (error as? LocalizedError)?.errorDescription ?? "Couldn’t stop it.")
            }
        }
    }

    private static func duration(_ secs: Int) -> String {
        let d = secs / 86_400, h = (secs % 86_400) / 3_600, m = (secs % 3_600) / 60
        if d > 0 { return "\(d)d \(h)h" }
        if h > 0 { return "\(h)h \(m)m" }
        return "\(max(m, 1))m"
    }
}

// MARK: - Ask sheet

/// Ask to control a computer: why, for how long, and what you can do.
/// The owner (or a place admin for org computers) answers with Allow or Decline.
struct ControlAskSheet: View {
    let computerId: String
    let name: String

    @Environment(\.dismiss) private var dismiss
    @State private var reason = ""
    @State private var duration: ControlDuration = .m30
    @State private var scopes: Set<ControlScope> = [.input]
    @State private var shared = false
    @State private var phase: Phase = .editing
    @FocusState private var reasonFocused: Bool

    private enum Phase: Equatable { case editing, sending, waiting, failed(String) }

    private var canSend: Bool { !reason.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && phase != .sending }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                HStack(alignment: .center) {
                    Text("Ask to control \(name)")
                        .font(.system(size: 22, weight: .semibold)).foregroundColor(Color("TextPrimary"))
                        .accessibilityAddTraits(.isHeader)
                    Spacer()
                    Button { dismiss() } label: {
                        Image(systemName: "xmark").font(.system(size: 16)).foregroundColor(Color("TextSecondary"))
                            .frame(width: 44, height: 44).contentShape(Circle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Close")
                }
                if phase == .waiting { waiting } else { form }
            }
            .padding(.horizontal, 20)
            .padding(.top, 20)
            .padding(.bottom, 28)
        }
        .scrollDismissesKeyboard(.interactively)
        .background(Color("BgPanel").ignoresSafeArea())
        .presentationDetents([.large])
        .presentationDragIndicator(.visible)
        .presentationCornerRadius(PolishTokens.sheetRadius)
        .accessibilityIdentifier("controlAskSheet")
        .onAppear {
            #if DEBUG
            if launchArgumentEnabled("ControlDemo") && reason.isEmpty { reason = "Fix the failed Xcode build from 9:12" }
            #endif
        }
    }

    @ViewBuilder
    private var form: some View {
        label("Why")
        TextField("", text: $reason, prompt: Text("What you need it for").foregroundColor(Color("TextTertiary")), axis: .vertical)
            .font(.system(size: 15)).foregroundColor(Color("TextPrimary"))
            .lineLimit(2...4)
            .focused($reasonFocused)
            .padding(12)
            .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Color("BgPrimary")))
            .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
            .accessibilityLabel("Why you need control")
            .accessibilityIdentifier("controlAskReason")
        label("For")
        HStack(spacing: 4) {
            ForEach(ControlDuration.allCases) { d in
                Button { Haptics.light(); duration = d } label: {
                    Text(d.label).font(.system(size: 14, weight: duration == d ? .semibold : .regular))
                        .foregroundColor(Color("TextPrimary"))
                        .frame(maxWidth: .infinity, minHeight: 36)
                        .background(RoundedRectangle(cornerRadius: 9).fill(duration == d ? Color("BgPrimary") : Color.clear))
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(duration == d ? .isSelected : [])
            }
        }
        .padding(3)
        .background(RoundedRectangle(cornerRadius: 12).fill(Color("FillNeutral")))
        label("You can")
        VStack(spacing: 0) {
            ForEach(ControlScope.allCases) { s in
                Toggle(isOn: Binding(get: { scopes.contains(s) }, set: { on in if on { scopes.insert(s) } else { scopes.remove(s) } })) {
                    Label(s.label, systemImage: s.icon).font(.system(size: 15)).foregroundColor(Color("TextPrimary"))
                }
                .padding(.horizontal, 12).frame(minHeight: 48)
                Divider().padding(.leading, 12)
            }
            Toggle(isOn: $shared) {
                VStack(alignment: .leading, spacing: 2) {
                    Label("Shared control", systemImage: "person.2").font(.system(size: 15)).foregroundColor(Color("TextPrimary"))
                    Text("The owner keeps control too. Their own keyboard always works.")
                        .font(.system(size: 12)).foregroundColor(Color("TextTertiary"))
                }
            }
            .padding(.horizontal, 12).padding(.vertical, 8)
        }
        .tint(Theme.statusSuccess)
        .background(RoundedRectangle(cornerRadius: 12).fill(Color("FillNeutral")))
        HStack(alignment: .firstTextBaseline, spacing: 12) {
            Text("Cannot").font(.system(size: 13)).foregroundColor(Color("TextTertiary"))
            Text(ControlCopy.cannotLine).font(.system(size: 13)).foregroundColor(Color("TextSecondary"))
        }
        if case .failed(let message) = phase {
            Text(message).font(.system(size: 13)).foregroundColor(Theme.statusError)
                .fixedSize(horizontal: false, vertical: true)
        }
        ACIPrimaryButton(title: phase == .sending ? "Asking…" : "Ask") { send() }
            .opacity(canSend ? 1 : 0.45)
            .disabled(!canSend)
            .padding(.top, 4)
            .accessibilityIdentifier("controlAskSend")
        Text("The time limit is enforced by Allternit. You can stop any time.")
            .font(.system(size: 12)).foregroundColor(Color("TextTertiary"))
    }

    private var waiting: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 8) {
                ControlPulseDot()
                Text("Asked. Waiting for an answer…").font(.system(size: 15, weight: .semibold)).foregroundColor(Color("TextPrimary"))
            }
            Text("The owner gets a notification with Allow and Decline. You can close this; the answer shows on the computer.")
                .font(.system(size: 14)).foregroundColor(Color("TextSecondary"))
                .fixedSize(horizontal: false, vertical: true)
            HStack { Spacer(); ACIPillButton(title: "Done") { dismiss() } }
        }
        .padding(14)
        .background(RoundedRectangle(cornerRadius: 12).fill(Color("FillNeutral")))
    }

    private func label(_ text: String) -> some View {
        Text(text).font(.system(size: 13, weight: .semibold)).foregroundColor(Color("TextSecondary"))
    }

    private func send() {
        guard canSend else { return }
        Haptics.light()
        reasonFocused = false
        phase = .sending
        let why = reason.trimmingCharacters(in: .whitespacesAndNewlines)
        Task {
            do {
                _ = try await ControlClient.shared.ask(computerId: computerId, reason: why, duration: duration,
                                                       scopes: scopes, shared: shared)
                Haptics.success()
                phase = .waiting
            } catch {
                Haptics.error()
                phase = .failed((error as? LocalizedError)?.errorDescription ?? "Couldn’t ask. Try again.")
            }
        }
    }
}

/// The amber "waiting" dot; still when Reduce Motion is on.
struct ControlPulseDot: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var dim = false

    var body: some View {
        Circle()
            .fill(Theme.statusWarning)
            .frame(width: 8, height: 8)
            .opacity(dim ? 0.35 : 1)
            .onAppear {
                guard !reduceMotion else { return }
                withAnimation(.easeInOut(duration: 0.9).repeatForever(autoreverses: true)) { dim = true }
            }
            .accessibilityHidden(true)
    }
}

// MARK: - Kinds: people, subscriptions, tools

struct ControlPeopleList: View {
    @ObservedObject var model: ControlScreenModel

    var body: some View {
        List {
            if model.team == nil {
                Text(model.teamError ?? "Loading…").font(.system(size: 14)).foregroundColor(Color("TextSecondary"))
            } else if model.people.isEmpty {
                Text("Only you so far. Invite people from Control on the web.").font(.system(size: 14)).foregroundColor(Color("TextSecondary"))
            }
            if !model.people.isEmpty {
                Section("People") { ForEach(model.people) { row($0) } }
                    .listRowBackground(Color("FillNeutral"))
            }
            if !model.bots.isEmpty {
                Section("Bots") { ForEach(model.bots) { row($0) } }
                    .listRowBackground(Color("FillNeutral"))
            }
        }
        .filesListStyle()
        .navigationTitle("People")
        .navigationBarTitleDisplayMode(.inline)
        .refreshable { await model.load() }
    }

    private func row(_ n: TeamNode) -> some View {
        HStack(spacing: 10) {
            Text(String(n.name.prefix(1)).uppercased())
                .font(.system(size: 13, weight: .semibold)).foregroundColor(Color("TextPrimary"))
                .frame(width: 30, height: 30).background(Circle().fill(Color("BgPrimary")))
            VStack(alignment: .leading, spacing: 2) {
                Text(n.name).font(.system(size: 15)).foregroundColor(Color("TextPrimary"))
                Text(n.subtitle).font(.system(size: 13)).foregroundColor(Color("TextSecondary"))
            }
            Spacer(minLength: 0)
            Text(n.state.replacingOccurrences(of: "_", with: " ").capitalized)
                .font(.system(size: 12)).foregroundColor(Color("TextTertiary"))
        }
        .accessibilityElement(children: .combine)
    }
}

struct ControlSubsList: View {
    @ObservedObject var model: ControlScreenModel

    var body: some View {
        List {
            if let subs = model.subs {
                if subs.isEmpty {
                    Text("No subscriptions linked. Link a Claude, ChatGPT or Gemini plan in Settings › Subscriptions.")
                        .font(.system(size: 14)).foregroundColor(Color("TextSecondary"))
                }
                ForEach(subs) { s in
                    HStack(spacing: 10) {
                        Circle().fill(s.isReady ? Theme.statusSuccess : Theme.statusWarning).frame(width: 8, height: 8)
                        VStack(alignment: .leading, spacing: 2) {
                            Text(s.label).font(.system(size: 15)).foregroundColor(Color("TextPrimary"))
                            Text([s.identity, s.isReady ? "Ready" : "Needs sign-in again"].compactMap { $0 }.joined(separator: " · "))
                                .font(.system(size: 13)).foregroundColor(Color("TextSecondary"))
                        }
                    }
                    .accessibilityElement(children: .combine)
                }
                .listRowBackground(Color("FillNeutral"))
            } else {
                Text(model.subsError ?? "Loading…").font(.system(size: 14)).foregroundColor(Color("TextSecondary"))
            }
        }
        .filesListStyle()
        .navigationTitle("Subscriptions")
        .navigationBarTitleDisplayMode(.inline)
        .refreshable { await model.load() }
    }
}

struct ControlToolsList: View {
    private enum Load { case loading, ready([ControlTool]), notLive, failed(String) }
    @State private var load: Load = .loading

    var body: some View {
        List {
            switch load {
            case .loading:
                Text("Loading…").font(.system(size: 14)).foregroundColor(Color("TextSecondary"))
            case .notLive:
                Text(ControlCopy.notLive).font(.system(size: 14)).foregroundColor(Color("TextSecondary"))
                    .accessibilityIdentifier("controlToolsNotLive")
                Button("Try again") { Task { await read() } }.font(.system(size: 14, weight: .semibold))
            case .failed(let message):
                Text(message).font(.system(size: 14)).foregroundColor(Color("TextSecondary"))
                Button("Try again") { Task { await read() } }.font(.system(size: 14, weight: .semibold))
            case .ready(let tools) where tools.isEmpty:
                Text("No connectors, keys or SSH hosts yet.").font(.system(size: 14)).foregroundColor(Color("TextSecondary"))
            case .ready(let tools):
                ForEach(ControlTool.groups) { group in
                    let rows = tools.filter { $0.kind == group.kind }
                    if !rows.isEmpty {
                        Section(group.title) {
                            ForEach(rows) { t in
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(t.name).font(.system(size: 15)).foregroundColor(Color("TextPrimary"))
                                    Text(Self.line(t)).font(.system(size: 13)).foregroundColor(Color("TextSecondary"))
                                }
                                .accessibilityElement(children: .combine)
                            }
                        }
                        .listRowBackground(Color("FillNeutral"))
                    }
                }
            }
        }
        .filesListStyle()
        .navigationTitle("Tools and connections")
        .navigationBarTitleDisplayMode(.inline)
        .task { await read() }
        .refreshable { await read() }
    }

    private func read() async {
        do { load = .ready(try await ControlClient.shared.tools()) }
        catch ControlClient.Failure.notLive { load = .notLive }
        catch is CancellationError { }
        catch { load = .failed((error as? LocalizedError)?.errorDescription ?? "Couldn’t load tools.") }
    }

    /// Status, who uses it, and last use (hidden when the server doesn't know it).
    private static func line(_ t: ControlTool) -> String {
        var parts = [t.status.isEmpty ? nil : t.status]
        if !t.usedBy.isEmpty { parts.append("Used by \(t.usedBy.joined(separator: ", "))") }
        if let raw = t.lastUsedAt, let d = ACIDates.parse(raw) {
            parts.append(RelativeDateTimeFormatter().localizedString(for: d, relativeTo: Date()))
        }
        return parts.compactMap { $0 }.joined(separator: " · ")
    }
}

// MARK: - Role editor on the web

/// The role editor is a place-tree by kind matrix that does not fit the
/// phone, so it opens web Control (ai.allternit.com) over the app.
struct ControlWebSheet: View {
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        SafariView(url: ControlCopy.webControlURL)
            .ignoresSafeArea()
            .presentationDragIndicator(.visible)
            .accessibilityIdentifier("controlWebSheet")
    }
}

// MARK: - Demo data (DEBUG, `-ControlDemo`)

#if DEBUG
/// Illustrative data for Simulator screenshots only. Never read in Release.
enum ControlDemo {
    static let overview = ControlOverview(
        places: [
            ControlPlace(id: "g1", name: "Studio", counts: ["computer": 2, "bot": 3]),
            ControlPlace(id: "g2", name: "Allternit Cloud", counts: ["computer": 3, "bot": 4]),
            ControlPlace(id: "g3", name: "Office", counts: ["computer": 1, "person": 4]),
        ],
        health: (0..<48).map { $0 == 19 ? 0.7 : 1.0 },
        needsAttention: [ControlAttention(kind: "computer", ref: "c3", title: "Front desk PC at 93% CPU",
                                          detail: "Office · for 20 minutes", action: "open")]
    )

    static let requests = [
        ControlRequestItem(kind: "control", id: "h1", computerId: "c1", requesterName: "Gizzi", requesterRole: "agent",
                           place: "Studio Mac", reason: "Fix the failed Xcode build from 9:12", durationSecs: 1800,
                           scopes: ["input", "terminal"], askedAt: ISO8601DateFormatter().string(from: Date())),
        ControlRequestItem(kind: "pairing", id: "phone:p1", computerId: nil, requesterName: "Pixel 9", requesterRole: nil,
                           place: nil, reason: "Google Pixel 9", durationSecs: nil, scopes: [],
                           askedAt: ISO8601DateFormatter().string(from: Date().addingTimeInterval(-90)),
                           phoneId: "p1", code: "482913", platform: "android"),
    ]

    static let wakeTargets = [
        ControlWakeTarget(id: "w1", placeId: "g3", name: "Front desk PC", mac: "a4:83:e7:12:9c:01"),
        ControlWakeTarget(id: "w2", placeId: "g1", name: "NAS", mac: "00:11:32:aa:bc:de"),
    ]

    static let wakeHosts = [
        ControlWakeHost(id: "c2", name: "Mac mini", subnet: "192.168.1.0/24"),
        ControlWakeHost(id: "c1", name: "Studio Mac", subnet: "10.0.8.0/24"),
    ]

    static let session: ComputerSession = {
        let end = ISO8601DateFormatter().string(from: Date().addingTimeInterval(23 * 60))
        let json = """
        {"lease":{"computer_id":"c1","holder":{"kind":"user","id":"u2","label":"Maya Chen"},"acquired_at":"2026-12-16T09:00:00Z","expires_at":"\(end)"},
         "grant":{"id":"g1","computer_id":"c1","grantee_kind":"user","grantee_label":"Maya Chen","reason":"Check the printer queue",
                  "scopes":["input","files"],"shared":true,"ends_at":"\(end)"},
         "viewers":[{"id":"v1","label":"Maya Chen","kind":"screen"},{"id":"v2","label":"You","kind":"screen"}],
         "os":"macOS 27.1","uptime_secs":540000,"resolution":"3024×1964","agent_version":"2.4.1"}
        """
        return try! JSONDecoder().decode(ComputerSession.self, from: Data(json.utf8))
    }()

    static let devices: [RelayRuntimeDevice] = {
        let json = """
        [{"id":"c1","name":"Studio Mac","runtimeType":"desktop","status":"online"},
         {"id":"c3","name":"Front desk PC","runtimeType":"desktop","status":"offline"}]
        """
        return (try? JSONDecoder().decode([RelayRuntimeDevice].self, from: Data(json.utf8))) ?? []
    }()

    static func grant(for item: ControlRequestItem) -> ControlGrant {
        let end = Date().addingTimeInterval(TimeInterval(item.durationSecs ?? 1800))
        let json = """
        {"id":"g1","computer_id":"\(item.computerId ?? "c1")","grantee_kind":"agent","grantee_label":"\(item.requesterName)",
         "reason":"\(item.reason ?? "")","scopes":["input"],"shared":false,"ends_at":"\(ISO8601DateFormatter().string(from: end))"}
        """
        return try! JSONDecoder().decode(ControlGrant.self, from: Data(json.utf8))
    }
}
#endif
