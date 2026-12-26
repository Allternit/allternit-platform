import Foundation

/// Why an Automation Tasks call didn't work, in the words the screen shows.
enum FlowFailure: Error, Equatable, Sendable {
    /// 404 or 405 with no `error.code`: this computer has no Automation Tasks routes yet.
    case oldVersion
    /// No computer is connected, or the one that is didn't answer.
    case noComputer
    /// The answer was lost, so the call may have gone through.
    case lostAnswer(String)
    case refused(code: String, message: String)
    /// The task was changed somewhere else since it was read.
    case stale(FlowDefinition)
    /// What the server found wrong, step by step.
    case problems([FlowProblem], message: String)

    static let updateComputer = "Update Allternit on your computer"

    var message: String {
        switch self {
        case .oldVersion: return Self.updateComputer
        case .noComputer: return "Your computer is off. Turn it on and try again."
        case .lostAnswer(let message): return message
        case .refused(_, let message), .problems(_, let message): return message
        case .stale: return "This was changed somewhere else since you opened it."
        }
    }

    var code: String? {
        if case .refused(let code, _) = self { return code }
        return nil
    }
}

/// One thing to fix before a task can be saved. No step: the task itself.
struct FlowProblem: Equatable, Sendable {
    let stepId: String?
    let field: String
    let message: String
}

/// The contract's routes. `.computer` goes through `APIClient.shared` (so the
/// app's own direct or relay routing); `.account` is cloud-api, for when no
/// computer is connected.
final class AutomationFlowClient: Sendable {
    enum Place: Sendable { case computer, account }

    static let shared = AutomationFlowClient()

    // MARK: Lists

    func items() async throws -> [FlowListItem] {
        struct Page: Decodable { let items: LossyList<FlowListItem>; let nextCursor: String? }
        var out: [FlowListItem] = []
        var cursor: String? = nil
        for _ in 0..<10 {
            let query = cursor.map { "?cursor=\(settingsQueryValue($0))" } ?? ""
            let page: Page = try await read(.computer, "automation/items\(query)")
            out += page.items.values
            guard let next = page.nextCursor, !next.isEmpty, next != cursor else { break }
            cursor = next
        }
        return out
    }

    func flows(_ place: Place) async throws -> [FlowDefinition] {
        struct Row: Decodable, Sendable { let definition: FlowDefinition }
        struct Body: Decodable { let automations: LossyList<Row> }
        let body: Body = try await read(place, Self.root(place))
        return body.automations.values.map(\.definition)
    }

    /// Every run this computer still lists, newest first.
    func runs() async throws -> [FlowRun] {
        struct Body: Decodable { let runs: LossyList<FlowRun> }
        let body: Body = try await read(.computer, "automation/runs")
        return body.runs.values
    }

    func runs(of flowId: String, _ place: Place) async throws -> [FlowRun] {
        struct Body: Decodable { let runs: LossyList<FlowRun> }
        let body: Body = try await read(place, "\(Self.root(place))/\(settingsPathSegment(flowId))/runs")
        return body.runs.values
    }

    // MARK: One task

    func flow(_ id: String, _ place: Place) async throws -> FlowDefinition {
        struct Body: Decodable { let definition: FlowDefinition }
        let body: Body = try await read(place, "\(Self.root(place))/\(settingsPathSegment(id))")
        return body.definition
    }

    /// Sends the version it read; a newer one on the server is `stale_version`.
    ///
    /// A computer writes only its own tasks. One that runs on another computer,
    /// or is moved to or from one, is saved in the account with the person's own
    /// session, and the computers take it over from there.
    @discardableResult
    func save(_ definition: FlowDefinition, _ place: Place) async throws -> FlowDefinition {
        guard place == .computer else { return try await put(definition, place) }
        let stored = try await storedHere(definition.id)
        guard await Self.isElsewhere(definition.runsOn, stored?.runsOn) else { return try await put(definition, place) }
        return try await put(try await inAccount(definition, stored), .account)
    }

    /// The connected computer's copy. Nil when it has none.
    private func storedHere(_ id: String) async throws -> FlowDefinition? {
        do { return try await flow(id, .computer) } catch FlowFailure.refused(code: "not_found", _) { return nil }
    }

    /// Whether one of these computers is not the one `.computer` calls reach.
    /// When that one can't be told, a move still is.
    private static func isElsewhere(_ owners: String?...) async -> Bool {
        let named = Set(owners.compactMap { $0 }.filter { !$0.isEmpty })
        guard let here = await computerInUse() else { return named.count > 1 }
        return named.contains { $0 != here }
    }

    /// The id of the computer `.computer` calls reach. Nil when it can't be told.
    @MainActor
    static func computerInUse() async -> String? {
        if EnvironmentStore.shared.environment == .cloud { return EnvironmentStore.shared.pairedRuntimeId }
        guard AppConfig.apiBaseURL.host == AppConfig.cloudAPIBaseURL.host else { return nil }
        return await RuntimeRelayStore.shared.resolveActiveRuntimeId()
    }

    /// The same edit with the account's version number: each side counts its own.
    private func inAccount(_ mine: FlowDefinition, _ stored: FlowDefinition?) async throws -> FlowDefinition {
        let kept: FlowDefinition
        do { kept = try await flow(mine.id, .account) } catch FlowFailure.refused(code: "not_found", _) {
            throw FlowFailure.refused(code: "not_found", message: "This task isn't in your account yet. Try again in a minute.")
        }
        if let stored, stored.version == mine.version {
            // It was read on the computer: that copy has to be the account's too.
            guard stored.isSame(as: kept) else {
                throw FlowFailure.refused(code: "syncing", message: "The last change to this task is still on its way to your account. Try again in a minute.")
            }
        } else if mine.version != kept.version {
            throw FlowFailure.stale(kept)
        }
        var next = mine
        next.fields["version"] = kept.fields["version"]
        return next
    }

    private func put(_ definition: FlowDefinition, _ place: Place) async throws -> FlowDefinition {
        struct Body: Codable { let definition: FlowDefinition }
        let data = try await send(place, "PUT", "\(Self.root(place))/\(settingsPathSegment(definition.id))",
                                  body: try JSONEncoder().encode(Body(definition: definition)))
        return try Self.decode(Body.self, data).definition
    }

    // MARK: Runs

    /// `key` is the tap's own key: sending it again returns the same run.
    func run(_ flowId: String, key: String, _ place: Place) async throws -> FlowRun {
        let data = try await send(place, "POST", "\(Self.root(place))/\(settingsPathSegment(flowId))/run",
                                  body: Data(#"{"source":"hand"}"#.utf8), key: key)
        return try Self.decode(RunBody.self, data).run
    }

    func runDetail(_ runId: String) async throws -> FlowRun {
        let body: RunBody = try await read(.computer, "automation/runs/\(settingsPathSegment(runId))")
        return body.run
    }

    func stop(_ runId: String) async throws -> FlowRun {
        let data = try await send(.computer, "POST", "automation/runs/\(settingsPathSegment(runId))/stop")
        return try Self.decode(RunBody.self, data).run
    }

    func retry(_ runId: String, step: String) async throws -> FlowRun {
        let data = try await send(.computer, "POST",
                                  "automation/runs/\(settingsPathSegment(runId))/steps/\(settingsPathSegment(step))/retry")
        return try Self.decode(RunBody.self, data).run
    }

    // MARK: Approvals (section 6)

    /// The whole approval, read as its review screen opens. This also makes the
    /// 30-minute jobs for texts from the person's own phone. With the computer
    /// off it is the account's copy of the same approval (section 6.5).
    func openApproval(_ id: String) async throws -> AutomationApproval {
        do {
            return try Self.approval(try await send(.computer, "POST", "automation/approvals/\(settingsPathSegment(id))/prepare",
                                                    body: Data("{}".utf8)), id)
        } catch FlowFailure.noComputer {
            return try await accountApproval(id)
        } catch let lost as FlowFailure {
            // Opening it changes nothing that a second read could double.
            guard case .lostAnswer = lost, let copy = try? await accountApproval(id) else { throw lost }
            return copy
        }
    }

    private func accountApproval(_ id: String) async throws -> AutomationApproval {
        var approval = try Self.approval(try await send(.account, "GET", "account-automations/approvals/\(settingsPathSegment(id))"), id)
        approval.fromAccount = true
        return approval
    }

    /// What still waits for an answer while the computer is off.
    func accountApprovals() async throws -> [WaitingApproval] {
        struct Body: Decodable { let approvals: LossyList<WaitingApproval> }
        let body: Body = try await read(.account, "account-automations/approvals?state=pending")
        return body.approvals.values
    }

    /// The only way this app answers an approval. `shown` is what was on
    /// screen: its hash goes along, so words that changed since are refused.
    /// With the computer off the account keeps the answer for 24 hours. An
    /// answer the computer may have got is never sent a second way.
    func decide(_ shown: AutomationApproval, _ decision: String, note: String? = nil) async throws -> AutomationApproval {
        var body = ["decision": decision, "hash": shown.hash]
        if let note { body["note"] = note }
        let data = try JSONEncoder().encode(body)
        let path = "approvals/\(settingsPathSegment(shown.id))/decision"
        if !shown.fromAccount {
            do {
                return try Self.approval(try await send(.computer, "POST", "automation/\(path)", body: data), shown.id)
            } catch FlowFailure.noComputer {}
        }
        var kept = try Self.approval(try await send(.account, "POST", "account-automations/\(path)", body: data), shown.id)
        kept.fromAccount = true
        return kept
    }

    private static func approval(_ data: Data, _ id: String) throws -> AutomationApproval {
        let object = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
        guard let approval = AutomationApproval(object?["approval"]), approval.id == id else {
            throw FlowFailure.refused(code: "unreadable", message: "This app can't show everything in it. Update Allternit, or open it on your computer.")
        }
        return approval
    }

    /// A question of the run, never an approval.
    func answer(_ runId: String, step: String, yes: Bool, note: String?) async throws -> FlowRun {
        var body = ["answer": yes ? "yes" : "no"]
        if let note, !note.isEmpty { body["note"] = note }
        let data = try await send(.computer, "POST",
                                  "automation/runs/\(settingsPathSegment(runId))/steps/\(settingsPathSegment(step))/answer",
                                  body: try JSONEncoder().encode(body))
        return try Self.decode(RunBody.self, data).run
    }

    func resolveUnknown(_ runId: String, step: String, wentOut: Bool) async throws -> FlowRun {
        let data = try await send(.computer, "POST",
                                  "automation/runs/\(settingsPathSegment(runId))/steps/\(settingsPathSegment(step))/resolve-unknown",
                                  body: try JSONEncoder().encode(["wentOut": wentOut]))
        return try Self.decode(RunBody.self, data).run
    }

    // MARK: Creating and removing

    /// A task for another computer is made in the account.
    func create(_ definition: FlowDefinition, _ asked: Place) async throws -> FlowDefinition {
        struct Body: Codable { let definition: FlowDefinition }
        let elsewhere = await Self.isElsewhere(definition.runsOn)
        let place = elsewhere ? .account : asked
        let data = try await send(place, "POST", Self.root(place), body: try JSONEncoder().encode(Body(definition: definition)))
        return try Self.decode(Body.self, data).definition
    }

    func delete(_ id: String, version: Int, _ asked: Place) async throws {
        var place = asked, version = version
        if asked == .computer, let stored = try await storedHere(id), await Self.isElsewhere(stored.runsOn) {
            var mine = stored
            mine.fields["version"] = .number(Double(version))
            version = try await inAccount(mine, stored).version
            place = .account
        }
        _ = try await send(place, "DELETE", "\(Self.root(place))/\(settingsPathSegment(id))?version=\(version)")
    }

    // MARK: Starts

    /// What a connected app can report, from the account's list.
    struct AppEvent: Decodable, Equatable, Sendable {
        let name: String
        let title: String?
        let servers: [String]
    }

    func appEvents() async throws -> [AppEvent] {
        struct Body: Decodable { let events: LossyList<AppEvent> }
        let body: Body = try await read(.account, "events/catalog")
        return body.events.values
    }

    /// A webhook start's address.
    struct Address: Equatable, Sendable {
        /// The task as it is after its webhook was made: a new version.
        var task: FlowDefinition
        var url: String?
        /// Given once, when the webhook is made.
        var secret: String?
        /// Why there is no address yet.
        var problem: String?
    }

    /// The address a task has. It lives on the computer the task runs on.
    func address(of task: FlowDefinition) async throws -> Address {
        let trigger = try await trigger(task.start?.triggerId ?? "", on: task.runsOn)
        return Address(task: task, url: trigger.publicUrl)
    }

    /// Makes what is missing of a saved task's webhook and public address. It
    /// can be called again: what was made before a failure is used.
    func makeAddress(for task: FlowDefinition) async -> Address {
        var made = Address(task: task)
        do {
            let path = "automation/flows/\(settingsPathSegment(task.id))"
            struct Body: Decodable { let definition: FlowDefinition }
            let on = task.runsOn
            made.task = try Self.decode(Body.self, try await send(.computer, "GET", path, on: on)).definition
            let hook: WebhookTrigger
            if made.task.needsAddress {
                let body = try JSONEncoder().encode(["name": task.name, "automation_id": task.id])
                let created = try Self.decode(WebhookTriggerCreated.self, try await send(.computer, "POST", "webhook-triggers", body: body, on: on))
                made.secret = created.secret
                hook = created.trigger
                made.task = try Self.decode(Body.self, try await send(.computer, "GET", path, on: on)).definition
            } else {
                hook = try await trigger(made.task.start?.triggerId ?? "", on: on)
            }
            if let url = hook.publicUrl, !url.isEmpty {
                made.url = url
                return made
            }
            let here = await Self.computerInUse()
            guard let runtime = on ?? here else { throw FlowFailure.noComputer }
            struct Route: Codable { let id: String; let url: String }
            let ask = try JSONEncoder().encode(["runtimeId": runtime, "provider": "webhook_trigger", "label": task.name, "botId": ""])
            let route = try Self.decode(Route.self, try await send(.account, "POST", "channel-inbound-routes", body: ask))
            let change = try JSONEncoder().encode(UpdateWebhookTriggerBody(routeId: route.id, publicUrl: route.url))
            _ = try await send(.computer, "PATCH", "webhook-triggers/\(settingsPathSegment(hook.id))", body: change, on: on)
            made.url = route.url
        } catch {
            made.problem = (error as? FlowFailure)?.message ?? CalmCopy.fallback
        }
        return made
    }

    private func trigger(_ id: String, on runtimeId: String?) async throws -> WebhookTrigger {
        struct Body: Decodable { let trigger: WebhookTrigger }
        return try Self.decode(Body.self, try await send(.computer, "GET", "webhook-triggers/\(settingsPathSegment(id))", on: runtimeId)).trigger
    }

    // MARK: Live events (section 11)

    enum Event: Sendable {
        /// The stream answered: read everything again, events before this are lost.
        case connected
        case changed
        case run(FlowRun)
        case step(runId: String, FlowRun.StepState)
        /// An approval was asked for or answered.
        case approval(runId: String)
    }

    /// One connection to `events/stream`. It ends when the connection does;
    /// the store connects again.
    func events() -> AsyncThrowingStream<Event, Error> {
        AsyncThrowingStream { continuation in
            let task = Task {
                do {
                    let api = APIClient.shared
                    var request = try await api.authorizedRequest(path: "events/stream")
                    request.setValue("text/event-stream", forHTTPHeaderField: "Accept")
                    request.timeoutInterval = 60
                    let (bytes, response) = try await api.sendStream(request)
                    guard let http = response as? HTTPURLResponse, http.statusCode == 200,
                          http.value(forHTTPHeaderField: "Content-Type")?.contains("event-stream") == true else {
                        throw FlowFailure.noComputer
                    }
                    continuation.yield(.connected)
                    var name = ""
                    // `lines` drops the blank line between events; each of ours is one data line.
                    for try await line in bytes.lines {
                        if line.hasPrefix("event:") {
                            name = line.dropFirst(6).trimmingCharacters(in: .whitespaces)
                        } else if line.hasPrefix("data:") {
                            if let event = Self.event(name, Data(line.dropFirst(5).utf8)) { continuation.yield(event) }
                            name = ""
                        }
                    }
                    continuation.finish()
                } catch {
                    continuation.finish(throwing: error)
                }
            }
            continuation.onTermination = { _ in task.cancel() }
        }
    }

    static func event(_ name: String, _ data: Data) -> Event? {
        struct StepBody: Decodable { let runId: String; let step: FlowRun.StepState }
        struct ApprovalBody: Decodable { let runId: String }
        let decoder = JSONDecoder()
        switch name {
        case "automation.changed":
            return .changed
        case "automation.run.changed":
            return (try? decoder.decode(RunBody.self, from: data)).map { .run($0.run) } ?? .changed
        case "automation.step.changed":
            return (try? decoder.decode(StepBody.self, from: data)).map { .step(runId: $0.runId, $0.step) }
        case "automation.approval.requested", "automation.approval.resolved":
            return (try? decoder.decode(ApprovalBody.self, from: data)).map { .approval(runId: $0.runId) }
        default:
            return nil
        }
    }

    // MARK: Plumbing

    private struct RunBody: Decodable { let run: FlowRun }

    private static func root(_ place: Place) -> String {
        place == .computer ? "automation/flows" : "account-automations"
    }

    private static func decode<T: Decodable>(_ type: T.Type, _ data: Data) throws -> T {
        do {
            return try JSONDecoder().decode(type, from: data)
        } catch {
            throw FlowFailure.refused(code: "internal", message: CalmCopy.fallback)
        }
    }

    private func read<T: Decodable>(_ place: Place, _ path: String) async throws -> T {
        try Self.decode(T.self, try await send(place, "GET", path))
    }

    /// `on`: a computer other than the connected one, reached through the account's relay.
    private func send(_ place: Place, _ method: String, _ path: String, body: Data? = nil, key: String? = nil,
                      on runtimeId: String? = nil) async throws -> Data {
        var other: String?
        if place == .computer, let runtimeId, let here = await Self.computerInUse(), here != runtimeId { other = runtimeId }
        let data: Data, response: URLResponse
        do {
            var request: URLRequest
            switch place {
            case .computer:
                request = try await APIClient.shared.authorizedRequest(path: path, method: method)
            case .account:
                guard let token = try await AuthManager.shared.getToken(),
                      let url = URL(string: "api/v1/\(path)", relativeTo: AppConfig.cloudAPIBaseURL)?.absoluteURL else {
                    throw FlowFailure.refused(code: "unauthorized", message: "Sign in again to continue.")
                }
                request = URLRequest(url: url)
                request.httpMethod = method
                request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
            }
            request.httpBody = body
            if body != nil { request.setValue("application/json", forHTTPHeaderField: "Content-Type") }
            if let key { request.setValue(key, forHTTPHeaderField: "Idempotency-Key") }
            if let other {
                (data, response) = try await RuntimeRelayClient.shared.send(request, runtimeId: other)
            } else {
                (data, response) = try await (place == .computer ? APIClient.shared.send(request) : URLSession.shared.data(for: request))
            }
        } catch let failure as FlowFailure {
            throw failure
        } catch is CancellationError {
            throw CancellationError()
        } catch let error as URLError where error.code == .cancelled {
            throw CancellationError()
        } catch let error as RuntimeRelayError where error == .noComputer || (error == .unreachable && other != nil) {
            throw FlowFailure.noComputer
        } catch APIError.httpError(503, _) {
            // `APIRoute.unavailable`: nothing was sent.
            throw FlowFailure.noComputer
        } catch {
            if method == "GET", place == .computer { throw FlowFailure.noComputer }
            throw FlowFailure.lostAnswer(place == .computer
                ? "Your computer didn't answer. Check the run before trying again."
                : "Can't reach Allternit. Check your connection and try again.")
        }
        guard let http = response as? HTTPURLResponse else { throw FlowFailure.lostAnswer(CalmCopy.fallback) }
        if (200..<300).contains(http.statusCode) { return data }
        throw Self.failure(status: http.statusCode, data: data)
    }

    /// For an answer that came without its own words.
    private static let words = [
        "needs_person": "This task runs on another computer. Change it yourself in the Allternit app.",
        "recipient_unnamed": "Only your phone can say who this chat is with. Open Allternit on it, then review this again.",
        "phone_not_chosen": "Several phones are connected, and this skill doesn't say which one it is for. Connect only that phone, or save the skill again from a run on it.",
        "web_with_outside_data": FlowDefinition.webIsOff,
    ]

    /// The error envelope is `{error: {code, message}}`; the relay's own
    /// answers are `{error: "runtime_offline"}`.
    static func failure(status: Int, data: Data) -> FlowFailure {
        let object = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
        let nested = object?["error"] as? [String: Any]
        let relay = object?["error"] as? String ?? ""
        let code = nested?["code"] as? String
        if relay.hasPrefix("runtime_") || code == "computer_offline" || code == "compute_required" { return .noComputer }
        let message = nested?["message"] as? String ?? code.flatMap { words[$0] } ?? statusSentence(status) ?? CalmCopy.fallback
        guard let code else {
            if status == 404 || status == 405 { return .oldVersion }
            return status >= 500 ? .lostAnswer(message) : .refused(code: status == 401 ? "unauthorized" : "", message: message)
        }
        let details = nested?["details"] as? [String: Any]
        if code == "stale_version", let current = details?["current"], JSONSerialization.isValidJSONObject(current),
           let raw = try? JSONSerialization.data(withJSONObject: current),
           let definition = try? JSONDecoder().decode(FlowDefinition.self, from: raw) {
            return .stale(definition)
        }
        if let list = details?["problems"] as? [[String: Any]], !list.isEmpty {
            return .problems(list.map {
                FlowProblem(stepId: $0["stepId"] as? String, field: $0["field"] as? String ?? "", message: $0["message"] as? String ?? message)
            }, message: message)
        }
        // Both mean "it may have started": the same key is safe to send again.
        return code == "computer_timeout" || code == "internal" ? .lostAnswer(message) : .refused(code: code, message: message)
    }
}
