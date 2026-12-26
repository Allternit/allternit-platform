import Foundation

/// The list, runs and live updates behind Automation Tasks.
///
/// With a computer: `GET /automation/items` plus the event stream, read again
/// after every reconnect. With an older computer: `place` is `.oldComputer` and
/// the screen draws today's routines, loops and goals itself. With no computer:
/// the account's copy, with no live view (contract sections 7, 10 and 14).
@MainActor
final class AutomationItemsStore: ObservableObject {
    enum Place: Equatable { case computer, oldComputer, account }
    enum Phase: Equatable { case loading, ready, failed(String), signedOut }

    @Published private(set) var phase: Phase = .loading
    @Published private(set) var place: Place = .computer
    @Published private(set) var items: [FlowListItem] = []
    @Published private(set) var definitions: [String: FlowDefinition] = [:]
    /// Every run read or heard about, by run id.
    @Published private(set) var runs: [String: FlowRun] = [:]
    /// Approvals that can be answered although the computer is off.
    @Published private(set) var waiting: [WaitingApproval] = []
    /// On or off, as just tapped, until the server's list says so.
    @Published private(set) var tappedEnabled: [String: Bool] = [:]
    /// Tasks and runs with a call in flight.
    @Published private(set) var busy: Set<String> = []
    /// What the last action couldn't do.
    @Published var notice: String? = nil

    private let client = AutomationFlowClient.shared
    /// One key per Run now tap, kept while its answer is unknown so that trying
    /// again can't start a second run.
    private var openTaps: [String: String] = [:]
    /// When an event last changed a run. A read that began before it is older.
    private var heardAt: [String: Int] = [:]
    private var clock = 0
    private var watched: Set<String> = []
    private var refresh: Task<Void, Never>? = nil

    private var api: AutomationFlowClient.Place { place == .account ? .account : .computer }

    // MARK: Reading

    func load() async {
        let began = clock
        do {
            let list = try await client.items()
            async let flows = client.flows(.computer)
            async let recent = client.runs()
            let (defs, summaries) = await ((try? flows) ?? Array(definitions.values), (try? recent) ?? [])
            try Task.checkCancellation()
            place = .computer
            items = list
            definitions = Self.byId(defs)
            keep(summaries, since: began)
            settle()
        } catch FlowFailure.oldVersion {
            place = .oldComputer
            items = []
            definitions = [:]
            settle()
        } catch FlowFailure.noComputer {
            await loadAccount()
        } catch is CancellationError {
            return
        } catch {
            fail(error)
        }
    }

    private func loadAccount() async {
        guard AuthManager.shared.canCallAccountAPIs else {
            items = []
            phase = .signedOut
            return
        }
        do {
            async let approvals = client.accountApprovals()
            let defs = try await client.flows(.account)
            waiting = (try? await approvals) ?? waiting
            show(account: defs)
        } catch FlowFailure.oldVersion {
            // An older cloud-api: nothing is stored in the account yet.
            show(account: [])
        } catch FlowFailure.refused(code: "unauthorized", _) {
            items = []
            phase = .signedOut
        } catch is CancellationError {
            return
        } catch {
            fail(error)
        }
    }

    private func show(account defs: [FlowDefinition]) {
        place = .account
        items = []
        definitions = Self.byId(defs)
        settle()
    }

    private func settle() {
        TaskNames.remember(definitions.mapValues(\.name))
        if place != .account { waiting = [] }
        tappedEnabled = tappedEnabled.filter { busy.contains($0.key) }
        phase = .ready
    }

    private func fail(_ error: Error) {
        let message = Self.message(error)
        // A list already on screen stays; the line above it says what happened.
        if phase == .ready { notice = message } else { phase = .failed(message) }
    }

    private static func byId(_ defs: [FlowDefinition]) -> [String: FlowDefinition] {
        Dictionary(defs.map { ($0.id, $0) }, uniquingKeysWith: { $1 })
    }

    static func message(_ error: Error) -> String {
        (error as? FlowFailure)?.message ?? plainErrorText(error)
    }

    private func hear(_ runId: String) {
        clock += 1
        heardAt[runId] = clock
    }

    private func keep(_ list: [FlowRun], since began: Int) {
        for run in list where heardAt[run.id, default: 0] <= began {
            runs[run.id] = runs[run.id]?.updated(with: run) ?? run
        }
    }

    func runs(of flowId: String) -> [FlowRun] {
        runs.values.filter { $0.automationId == flowId }.sorted { ($0.createdAt ?? "") > ($1.createdAt ?? "") }
    }

    func loadRuns(of flowId: String) async {
        let began = clock
        do {
            keep(try await client.runs(of: flowId, api), since: began)
        } catch is CancellationError {
        } catch {
            notice = Self.message(error)
        }
    }

    /// Reads one run in full. Nil when it worked, else what to show.
    func loadRun(_ id: String, tries: Int = 3) async -> String? {
        // The account keeps summaries only.
        guard place != .account else { return nil }
        do {
            let began = clock
            let run = try await client.runDetail(id)
            if heardAt[id, default: 0] > began, tries > 1 { return await loadRun(id, tries: tries - 1) }
            runs[id] = run
            return nil
        } catch is CancellationError {
            return nil
        } catch {
            return Self.message(error)
        }
    }

    // MARK: Live

    /// Follows the event stream while the screen is up. Waits 1, 2, 4… up to
    /// 30 seconds between tries; a connection that held that long starts over at 1.
    func follow() async {
        var wait = 1.0
        var first = true
        while !Task.isCancelled {
            let began = Date()
            if place == .computer {
                do {
                    for try await event in client.events() {
                        if case .connected = event {
                            // The first connection follows a fresh read.
                            if !first { await reread() }
                            first = false
                        } else {
                            apply(event)
                        }
                    }
                } catch {}
                if Date().timeIntervalSince(began) > 30 { wait = 1 }
            }
            try? await Task.sleep(for: .seconds(wait))
            if Task.isCancelled { return }
            wait = min(wait * 2, 30)
            // No computer: look again now and then, so one that connects shows up.
            if place == .account, phase == .ready, wait >= 30 { await load() }
        }
    }

    /// A run on screen: read again after a reconnect.
    func watch(_ runId: String, _ on: Bool) {
        if on { watched.insert(runId) } else { watched.remove(runId) }
    }

    private func reread() async {
        await load()
        for id in watched { _ = await loadRun(id) }
    }

    private func apply(_ event: AutomationFlowClient.Event) {
        switch event {
        case .connected:
            break
        case .changed:
            refreshSoon()
        case .run(let run):
            hear(run.id)
            runs[run.id] = runs[run.id]?.updated(with: run) ?? run
            if run.isFinal, watched.contains(run.id) { Task { _ = await loadRun(run.id) } }
            refreshSoon()
        case .step(let runId, let step):
            hear(runId)
            guard var run = runs[runId], var steps = run.steps else { return }
            if let at = steps.firstIndex(where: { $0.stepId == step.stepId }) { steps[at] = step } else { steps.append(step) }
            run.steps = steps
            runs[runId] = run
        case .approval(let runId):
            if watched.contains(runId) { Task { _ = await loadRun(runId) } }
            refreshSoon()
        }
    }

    /// Several events in a row read the list once.
    private func refreshSoon() {
        refresh?.cancel()
        refresh = Task {
            try? await Task.sleep(for: .milliseconds(600))
            guard !Task.isCancelled else { return }
            await load()
        }
    }

    // MARK: Actions

    /// Starts a run and returns it. A tap whose answer got lost keeps its key.
    func run(_ flowId: String) async -> FlowRun? {
        guard !busy.contains(flowId) else { return nil }
        busy.insert(flowId)
        defer { busy.remove(flowId) }
        notice = nil
        let key = openTaps[flowId] ?? UUID().uuidString.lowercased()
        openTaps[flowId] = key
        let began = clock
        do {
            let run = try await client.run(flowId, key: key, api)
            openTaps[flowId] = nil
            keep([run], since: began)
            return run
        } catch is CancellationError {
            return nil
        } catch {
            if case .lostAnswer? = error as? FlowFailure {} else { openTaps[flowId] = nil }
            notice = Self.message(error)
            return nil
        }
    }

    func stop(_ runId: String) async { await change(runId) { try await self.client.stop(runId) } }

    func retry(_ runId: String, step: String) async { await change(runId) { try await self.client.retry(runId, step: step) } }

    private func change(_ runId: String, _ call: () async throws -> FlowRun) async {
        guard !busy.contains(runId) else { return }
        busy.insert(runId)
        defer { busy.remove(runId) }
        notice = nil
        do {
            let run = try await call()
            runs[run.id] = runs[run.id]?.updated(with: run) ?? run
        } catch is CancellationError {
        } catch {
            notice = Self.message(error)
            _ = await loadRun(runId)
        }
    }

    func setEnabled(_ flowId: String, _ on: Bool) async {
        tappedEnabled[flowId] = on
        await edit(flowId) { $0.with(enabled: on) }
        tappedEnabled[flowId] = nil
    }

    func move(_ flowId: String, cron: String, timezone: String) async {
        await edit(flowId) { $0.with(cron: cron, timezone: timezone) }
    }

    /// The editor's save. Throws `FlowFailure.stale` when the version it read is old.
    func save(_ definition: FlowDefinition) async throws -> FlowDefinition {
        let saved = definition.id.isEmpty ? try await client.create(definition, api) : try await client.save(definition, api)
        definitions[saved.id] = saved
        await load()
        return saved
    }

    func delete(_ definition: FlowDefinition) async throws {
        try await client.delete(definition.id, version: definition.version, api)
        definitions[definition.id] = nil
        await load()
    }

    /// The answer to a run's question, or whether a lost send went out. Nil when it worked.
    func answer(_ request: AutomationReviewRequest, yes: Bool, note: String?) async -> String? {
        do {
            let run = request.reason == "result_unknown"
                ? try await client.resolveUnknown(request.runId, step: request.stepId, wentOut: yes)
                : try await client.answer(request.runId, step: request.stepId, yes: yes, note: note)
            runs[run.id] = runs[run.id]?.updated(with: run) ?? run
            return nil
        } catch {
            return Self.message(error)
        }
    }

    /// Changes the version the server has now, so only this field moves.
    private func edit(_ flowId: String, _ change: (FlowDefinition) -> FlowDefinition) async {
        guard !busy.contains(flowId) else { return }
        busy.insert(flowId)
        defer { busy.remove(flowId) }
        notice = nil
        do {
            let current = try await client.flow(flowId, api)
            definitions[flowId] = try await client.save(change(current), api)
        } catch is CancellationError {
        } catch {
            notice = Self.message(error)
        }
        if place != .account { await load() }
    }
}
