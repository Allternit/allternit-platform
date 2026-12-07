import Foundation

/// State behind the Agents wall: the runs, the counts and the breaker, kept
/// live from `GET /computer-agents/events` and read again by polling whenever
/// the stream is down. One store per filter (the wall: all of the owner's runs;
/// a chat's strip: `ComputerAgentFilter(sessionId:)`).
///
/// Use: `store.start()` when the view appears, `store.stop()` when it goes away.
@MainActor
final class ComputerAgentsStore: ObservableObject {
    @Published private(set) var agents: [ComputerAgent] = []
    @Published private(set) var counts: ComputerAgentCounts = .zero
    @Published private(set) var breaker: ComputerBreaker = .closed
    /// Cloud merged list only: runtimes that did not answer.
    @Published private(set) var unreachable: [String] = []
    @Published private(set) var isLoading = false
    /// Plain sentence for the last failed read or write; nil once a read works.
    @Published private(set) var errorMessage: String?
    /// True while the event stream is connected (false = polling).
    @Published private(set) var isLive = false
    @Published private(set) var lastRefreshed: Date?
    /// Run ids with a stop in flight (the tile shows "Stopping").
    @Published private(set) var stopping: Set<String> = []
    @Published private(set) var isStoppingAll = false
    /// Latest pointer position per run, from `agent.step` events that carry x/y.
    @Published private(set) var cursors: [String: ComputerAgentCursor] = [:]

    /// Latest `computer.subtask` per child run id (chat line fallback before the row arrives).
    @Published private(set) var subtasks: [String: ACISubtaskEvent] = [:]
    /// First load still running after 1.5 s: the pane says "Checking for running agents…".
    @Published private(set) var isSlowFirstLoad = false

    /// One store for the chat lines (all of the owner's runs), started while a line is on screen.
    static let shared = ComputerAgentsStore()
    private var retainCount = 0
    func retain() { retainCount += 1; start() }
    func release() { retainCount = max(0, retainCount - 1); if retainCount == 0 { stop() } }

    let filter: ComputerAgentFilter

    private let client: ComputerAgentsClient
    private var streamTask: Task<Void, Never>?
    private var pollTask: Task<Void, Never>?
    /// Polling interval while the stream is down; one reconcile read while it is up.
    private let pollInterval: Duration = .seconds(5)
    private let reconcileInterval: Duration = .seconds(60)

    init(filter: ComputerAgentFilter = ComputerAgentFilter(), client: ComputerAgentsClient = .shared) {
        self.filter = filter
        self.client = client
    }

    // MARK: Derived

    var activeAgents: [ComputerAgent] { agents.filter { $0.status.isActive } }
    var endedAgents: [ComputerAgent] { agents.filter { !$0.status.isActive } }
    var needsYou: [ComputerAgent] { agents.filter { $0.status == .needsYou } }
    var hasActive: Bool { counts.active > 0 }

    #if DEBUG
    /// `-AgentsWallDemo`: fake rows for screenshots. Never reads the network.
    func seedDemo(_ rows: [ComputerAgent], cursors: [String: ComputerAgentCursor]) {
        agents = rows
        self.cursors = cursors
        recount()
    }

    func seedDemoSubtask(_ t: ACISubtaskEvent) { subtasks[t.runId] = t }
    #endif

    func agent(runId: String) -> ComputerAgent? { agents.first { $0.runId == runId } }
    /// Sub-agents of a run (`parent_run_id`).
    func children(of runId: String) -> [ComputerAgent] { agents.filter { $0.parentRunId == runId } }

    // MARK: Lifecycle

    func start() {
        #if DEBUG
        if launchArgumentEnabled("AgentsWallDemo") { return }
        #endif
        guard streamTask == nil else { return }
        streamTask = Task { [weak self] in await self?.runStream() }
        pollTask = Task { [weak self] in await self?.runPolling() }
    }

    /// Sign-out, account switch or a changed runtime: end the stream and polling and drop every
    /// row, cursor, subtask and error, so nothing of the old account stays live or visible.
    func resetForAccountChange() {
        stop()
        agents = []; counts = .zero; breaker = .closed; unreachable = []
        cursors = [:]; subtasks = [:]; stopping = []
        isLoading = false; isSlowFirstLoad = false; isStoppingAll = false
        errorMessage = nil; lastRefreshed = nil
    }

    /// After a switch: connect again for the new account when a chat line is still on screen.
    func restartIfRetained() {
        if retainCount > 0 { start() }
    }

    func stop() {
        streamTask?.cancel(); streamTask = nil
        pollTask?.cancel(); pollTask = nil
        isLive = false
    }

    deinit {
        streamTask?.cancel()
        pollTask?.cancel()
    }

    /// Reads the list now (pull to refresh, after a stop).
    func refresh() async {
        isLoading = agents.isEmpty
        var slowTimer: Task<Void, Never>?
        if isLoading && lastRefreshed == nil {
            slowTimer = Task { [weak self] in
                try? await Task.sleep(for: .milliseconds(1500))
                if !Task.isCancelled { self?.isSlowFirstLoad = true }
            }
        }
        defer { slowTimer?.cancel(); isSlowFirstLoad = false; isLoading = false }
        do {
            let list = try await client.list(filter)
            apply(list)
            errorMessage = nil
        } catch {
            errorMessage = Self.plain(error)
        }
    }

    // MARK: Actions

    /// Stops one run. The server answers `stopped`; the stream's `agent.ended` follows.
    func stop(runId: String) async {
        stopping.insert(runId)
        defer { stopping.remove(runId) }
        do {
            _ = try await client.stop(runId: runId)
            update(runId) { $0.status = .stopped; $0.endedAt = $0.endedAt ?? Self.nowString() }
            recount()
            errorMessage = nil
        } catch {
            errorMessage = Self.plain(error)
        }
    }

    /// Stops every run of the owner and trips the breaker (instant, no confirm: pick P5).
    @discardableResult
    func stopAll(reason: String = "Stopped from iPhone") async -> ComputerStopAllResult? {
        isStoppingAll = true
        defer { isStoppingAll = false }
        do {
            let result = try await client.stopAll(reason: reason)
            let ids = Set(result.runIds)
            for i in agents.indices where ids.contains(agents[i].runId) {
                agents[i].status = .stopped
                agents[i].endedAt = agents[i].endedAt ?? Self.nowString()
            }
            recount()
            errorMessage = nil
            await refresh() // the breaker row and the server's counts
            return result
        } catch {
            errorMessage = Self.plain(error)
            return nil
        }
    }

    /// Lets agents act again ("Resume"). The server accepts only the person's own session.
    func resume(computerId: String? = nil, runId: String? = nil) async {
        do {
            try await client.resumeBreaker(computerId: computerId, runId: runId)
            errorMessage = nil
            await refresh()
        } catch {
            errorMessage = Self.plain(error)
        }
    }

    // MARK: Stream and polling

    /// Reads the stream; on any end waits (1, 2, 4 ... 30 s) and connects again.
    private func runStream() async {
        var delay = 1.0
        while !Task.isCancelled {
            do {
                await refresh()
                isLive = true
                for try await event in client.events() {
                    delay = 1
                    apply(event)
                }
            } catch is CancellationError {
                break
            } catch {
                errorMessage = Self.plain(error)
            }
            isLive = false
            if Task.isCancelled { break }
            try? await Task.sleep(for: .seconds(delay))
            delay = min(delay * 2, 30)
        }
        isLive = false
    }

    /// Polls fast while the stream is down, slowly (a reconcile) while it is up.
    private func runPolling() async {
        while !Task.isCancelled {
            try? await Task.sleep(for: isLive ? reconcileInterval : pollInterval)
            if Task.isCancelled { break }
            await refresh()
        }
    }

    // MARK: Applying data

    private func apply(_ list: ComputerAgentList) {
        // Server order is live first; keep it.
        agents = list.agents
        counts = list.counts
        breaker = list.breaker
        unreachable = list.unreachable ?? []
        lastRefreshed = Date()
    }

    /// Applies one stream event (`agent.upserted`, `agent.step`, `agent.ended`, `breaker.changed`).
    func apply(_ event: ComputerAgentEvent) {
        switch event {
        case .upserted(let agent):
            guard matches(agent) else { return }
            if let i = agents.firstIndex(where: { $0.runId == agent.runId }) {
                agents[i] = agent
            } else {
                // New runs go first among the live ones.
                agents.insert(agent, at: 0)
            }
            recount()
        case .step(let s):
            if let x = s.x, let y = s.y, let w = s.screenW, let h = s.screenH, w > 0, h > 0 {
                cursors[s.runId] = ComputerAgentCursor(x: Double(x) / Double(w), y: Double(y) / Double(h))
            }
            update(s.runId) {
                $0.stepCount = max($0.stepCount, s.stepCount)
                if let step = s.step { $0.step = step }
                if let f = s.frameStepId { $0.frameStepId = f }
                if let at = s.at { $0.updatedAt = at }
            }
        case .ended(let e):
            if let final = e.agent, matches(final) {
                if let i = agents.firstIndex(where: { $0.runId == final.runId }) { agents[i] = final } else { agents.append(final) }
            } else {
                update(e.runId) {
                    $0.status = e.status
                    $0.stopReason = e.stopReason
                    $0.endedAt = $0.endedAt ?? Self.nowString()
                }
            }
            recount()
        case .breakerChanged(let b):
            breaker = b
        case .subtask(let t):
            subtasks[t.runId] = t
        case .unknown:
            break
        }
        lastRefreshed = Date()
    }

    private func update(_ runId: String, _ change: (inout ComputerAgent) -> Void) {
        guard let i = agents.firstIndex(where: { $0.runId == runId }) else { return }
        change(&agents[i])
    }

    /// The stream is owner-wide; a filtered store keeps only its own rows.
    private func matches(_ a: ComputerAgent) -> Bool {
        if let v = filter.sessionId, !v.isEmpty, a.sessionId != v { return false }
        if let v = filter.botId, !v.isEmpty, a.botId != v { return false }
        if let v = filter.computerId, !v.isEmpty, a.computerId != v { return false }
        if filter.scope == .active, !a.status.isActive { return false }
        return true
    }

    /// Counts follow the rows after a local change; `endedRecent` rises by the runs that just ended.
    private func recount() {
        let live = agents.filter { $0.status.isActive }
        let nowEnded = agents.filter { !$0.status.isActive }.count
        counts = ComputerAgentCounts(
            active: live.count,
            working: live.filter { $0.status == .working }.count,
            needsYou: live.filter { $0.status == .needsYou }.count,
            paused: live.filter { $0.status == .paused }.count,
            endedRecent: filter.scope == .active ? counts.endedRecent : max(counts.endedRecent, nowEnded))
    }

    private static func nowString() -> String {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return f.string(from: Date())
    }

    private static func plain(_ error: Error) -> String {
        (error as? LocalizedError)?.errorDescription ?? "Couldn't load your agents. Try again."
    }
}
