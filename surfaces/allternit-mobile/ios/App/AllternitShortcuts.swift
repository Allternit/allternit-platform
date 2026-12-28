import AppIntents
import Foundation

/// The 10 App Shortcuts (plan I4f). They show in Shortcuts, Siri and Spotlight
/// with no setup. Every phrase contains the app name, as the system requires.
/// Call `AllternitShortcuts.updateAppShortcutParameters()` when the bot list
/// changes so phrases with a bot name stay current.
///
/// Apple allows 10 App Shortcuts and all 10 are used. "Do with Allternit"
/// (DoWithAllternitIntent) is not one of them: it still shows in Shortcuts,
/// Spotlight and "Search or Ask" as an App Intent. Give it a phrase only by
/// replacing one of these 10. "Run a Routine" (RunRoutineIntent) gave its
/// place to "Run a Task or Workflow" the same way and still works.
struct AllternitShortcuts: AppShortcutsProvider {
    static var appShortcuts: [AppShortcut] {
        AppShortcut(
            intent: AskBotIntent(),
            phrases: [
                "Ask \(\.$bot) in \(.applicationName)",
                "Ask a bot in \(.applicationName)",
                "Ask my bot in \(.applicationName)",
            ],
            shortTitle: "Ask a bot",
            systemImageName: "bubble.left.fill")
        AppShortcut(
            intent: CallMainBotIntent(),
            phrases: [
                "Call my main bot in \(.applicationName)",
                "Call my bot with \(.applicationName)",
                "Start a call in \(.applicationName)",
            ],
            shortTitle: "Call main bot",
            systemImageName: "phone.fill")
        AppShortcut(
            intent: NewBotChatIntent(),
            phrases: [
                "New chat with \(\.$bot) in \(.applicationName)",
                "Start a chat in \(.applicationName)",
                "New \(.applicationName) chat",
            ],
            shortTitle: "New chat with a bot",
            systemImageName: "square.and.pencil")
        AppShortcut(
            intent: HandOffTaskIntent(),
            phrases: [
                "Hand off a task in \(.applicationName)",
                "Give the team a task in \(.applicationName)",
                "Delegate a task with \(.applicationName)",
            ],
            shortTitle: "Hand off a task",
            systemImageName: "arrowshape.turn.up.right.fill")
        AppShortcut(
            intent: RunTaskIntent(),
            phrases: [
                "Run \(\.$task) in \(.applicationName)",
                "Run a task in \(.applicationName)",
                "Run a workflow in \(.applicationName)",
                "Start a task with \(.applicationName)",
                "Run a routine in \(.applicationName)",
            ],
            shortTitle: "Run a task",
            systemImageName: "play.circle.fill")
        AppShortcut(
            intent: SendToBotIntent(),
            phrases: [
                "Send this to \(\.$bot) in \(.applicationName)",
                "Send to a bot in \(.applicationName)",
                "Share with a bot using \(.applicationName)",
            ],
            shortTitle: "Send to a bot",
            systemImageName: "paperplane.fill")
        AppShortcut(
            intent: ShowWhatNeedsMeIntent(),
            phrases: [
                "What needs me in \(.applicationName)",
                "Show what needs me in \(.applicationName)",
                "Anything waiting on me in \(.applicationName)",
            ],
            shortTitle: "What needs me",
            systemImageName: "tray.fill")
        AppShortcut(
            intent: BotStatusIntent(),
            phrases: [
                "Bot status in \(.applicationName)",
                "What are my bots doing in \(.applicationName)",
                "How are my bots in \(.applicationName)",
            ],
            shortTitle: "Bot status",
            systemImageName: "waveform.path.ecg")
        AppShortcut(
            intent: PauseAllBotsIntent(),
            phrases: [
                "Pause all bots in \(.applicationName)",
                "Pause my bots in \(.applicationName)",
                "Stop all bots with \(.applicationName)",
            ],
            shortTitle: "Pause all bots",
            systemImageName: "pause.circle.fill")
        AppShortcut(
            intent: RememberThisIntent(),
            phrases: [
                "Remember this in \(.applicationName)",
                "Tell \(\.$bot) to remember this in \(.applicationName)",
                "Save a note to my bot in \(.applicationName)",
            ],
            shortTitle: "Remember this",
            systemImageName: "brain.head.profile")
    }
}

// MARK: - Tasks and workflows (SystemSurfaces/Intents/TaskIntents.swift)

/// Over the same routes as the Automation Tasks screen. It starts, stops and
/// reads runs; it has no call that answers an approval.
extension IntentServices: TaskIntentServicing {
    private typealias Place = AutomationFlowClient.Place
    private var flows: AutomationFlowClient { .shared }

    /// `flow:atm_1` -> (`flow`, `atm_1`).
    private func split(_ id: String) throws -> (source: String, ref: String) {
        guard TaskInfo.isId(id), let colon = id.firstIndex(of: ":") else { throw TaskIntentFailure.gone }
        return (String(id[..<colon]), String(id[id.index(after: colon)...]))
    }

    /// Words for a failure that is not "computer off". That one becomes
    /// `unreachable`, so the gate wakes the computer once and tries again.
    private func plain(_ error: Error, name: String) -> Error {
        if case RuntimeRelayError.noComputer = error { return RuntimeRelayError.unreachable }
        guard let failure = error as? FlowFailure else { return error }
        switch failure {
        case .noComputer: return RuntimeRelayError.unreachable
        case .oldVersion: return TaskIntentFailure.refused("\(FlowFailure.updateComputer), then try again.")
        case .lostAnswer: return TaskIntentFailure.unknown(name)
        case .refused(code: "unauthorized", _): return IntentFailure.signedOut
        case .refused(code: "task_off", _): return TaskIntentFailure.off(name)
        case .refused(code: "not_found", _): return TaskIntentFailure.gone
        default: return TaskIntentFailure.refused(failure.message)
        }
    }

    func listTasks() async throws -> [TaskInfo] {
        do {
            return try await flows.items().filter { TaskInfo.isId($0.id) }.map {
                TaskInfo(id: $0.id, name: $0.name, kind: $0.kind, status: $0.status ?? "")
            }
        } catch FlowFailure.oldVersion {
            return try await AutomationClient.shared.listRoutines(recentRuns: 1).map {
                TaskInfo(id: "routine:\($0.id)", name: $0.name, status: $0.isEnabled ? "on" : "off")
            }
        } catch FlowFailure.noComputer {
            // The account's copy: it has the tasks, not what stays a routine.
            return try await flows.flows(.account).map { flow in
                TaskInfo(id: "flow:\(flow.id)", name: flow.name,
                         kind: flow.steps.filter { $0.kind != "ask" }.count > 1 ? "workflow" : "task",
                         status: flow.isEnabled ? "on" : "off")
            }
        }
    }

    /// Newest first, from the computer or else the account's summaries.
    private func runs(of ref: String) async throws -> [FlowRun] {
        let list: [FlowRun]
        do { list = try await flows.runs(of: ref, .computer) }
        catch FlowFailure.noComputer { list = try await flows.runs(of: ref, .account) }
        // None here: the task may run on another of the person's computers.
        let known = list.isEmpty ? ((try? await flows.runs(of: ref, .account)) ?? []) : list
        return known.sorted { ($0.createdAt ?? "") > ($1.createdAt ?? "") }
    }

    func isTaskRunning(id: String) async throws -> Bool {
        let (source, ref) = try split(id)
        // A routine's own route refuses a second start (`already_running`).
        guard source == "flow" else { return false }
        do {
            // One that waits for a person, a reply or a time doesn't hold up the next.
            return try await runs(of: ref).contains {
                ["queued", "running"].contains($0.state) || ($0.state == "waiting" && $0.waiting?.reason == "computer_busy")
            }
        } catch FlowFailure.noComputer {
            throw RuntimeRelayError.unreachable
        } catch is FlowFailure {
            // The start itself says what is wrong.
            return false
        }
    }

    func startTask(id: String, name: String, text: String?, key: String) async throws -> TaskStart {
        let (source, ref) = try split(id)
        let segment = settingsPathSegment(ref)
        do {
            guard source == "flow" else {
                _ = try await start("automation/\(source)s/\(segment)/run", account: nil, body: nil, key: key)
                return .started(TaskRunInfo(name: name, state: "running"), textUnused: text != nil)
            }
            struct Body: Encodable { let source: String; let text: String? }
            struct Answer: Decodable { let run: FlowRun }
            let (data, place) = try await start(
                "automation/flows/\(segment)/run", account: "account-automations/\(segment)/run",
                body: try JSONEncoder().encode(Body(source: "shortcuts", text: text)), key: key)
            guard var run = try? JSONDecoder().decode(Answer.self, from: data).run else {
                // It said yes in words this build can't read.
                return .started(TaskRunInfo(name: name, state: "running"), textUnused: false)
            }
            // A few seconds, so a task that needs the person right away says so.
            if place == .computer {
                for wait in [1.0, 2.0, 3.0] where !run.isFinal && run.state != "needs_you" {
                    try? await Task.sleep(for: .seconds(wait))
                    if let next = try? await flows.runDetail(run.id) { run = next }
                }
            }
            return .started(info(run, name: name), textUnused: false)
        } catch FlowFailure.refused(code: "already_running", _) {
            return .alreadyRunning(name: name)
        } catch {
            throw plain(error, name: name)
        }
    }

    /// Sends one start. A lost answer is asked for once more with the same
    /// key, which returns the run that began instead of starting another.
    private func start(_ path: String, account: String?, body: Data?, key: String) async throws -> (Data, Place) {
        func once() async throws -> (Data, Place) {
            do {
                return (try await post(path, .computer, body: body, key: key), .computer)
            } catch FlowFailure.noComputer {
                // The account passes it to the computer the task runs on, which
                // may be another one than the phone is connected to.
                guard let account else { throw FlowFailure.noComputer }
                return (try await post(account, .account, body: body, key: key), .account)
            }
        }
        do {
            return try await once()
        } catch FlowFailure.lostAnswer(let message) {
            try await Task.sleep(for: .seconds(2))
            do { return try await once() } catch FlowFailure.noComputer { throw FlowFailure.lostAnswer(message) }
        }
    }

    private func post(_ path: String, _ place: Place, body: Data?, key: String) async throws -> Data {
        let data: Data, response: URLResponse
        do {
            var request: URLRequest
            switch place {
            case .computer:
                request = try await APIClient.shared.authorizedRequest(path: path, method: "POST")
            case .account:
                guard let token = try await AuthManager.shared.getToken(),
                      let url = URL(string: "api/v1/\(path)", relativeTo: AppConfig.cloudAPIBaseURL)?.absoluteURL else {
                    throw FlowFailure.refused(code: "unauthorized", message: "Sign in again to continue.")
                }
                request = URLRequest(url: url)
                request.httpMethod = "POST"
                request.setValue("application/json", forHTTPHeaderField: "Content-Type")
                request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
            }
            request.httpBody = body
            request.setValue(key, forHTTPHeaderField: "Idempotency-Key")
            (data, response) = try await (place == .computer ? APIClient.shared.send(request) : URLSession.shared.data(for: request))
        } catch let failure as FlowFailure {
            throw failure
        } catch is CancellationError {
            throw CancellationError()
        } catch let error as RuntimeRelayError where error == .noComputer || error == .unreachable {
            throw FlowFailure.noComputer
        } catch APIError.httpError(503, _) {
            throw FlowFailure.noComputer
        } catch {
            throw FlowFailure.lostAnswer(CalmCopy.fallback)
        }
        guard let http = response as? HTTPURLResponse else { throw FlowFailure.lostAnswer(CalmCopy.fallback) }
        if (200..<300).contains(http.statusCode) { return data }
        // Routine routes answer `{error: "already_running", message}`.
        let object = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
        if let code = object?["error"] as? String, let message = object?["message"] as? String, !code.hasPrefix("runtime_") {
            throw FlowFailure.refused(code: code, message: message)
        }
        let failure = AutomationFlowClient.failure(status: http.statusCode, data: data)
        // The first try is still being answered.
        if failure.code?.hasSuffix("idempotency_conflict") == true { throw FlowFailure.lostAnswer(CalmCopy.fallback) }
        throw failure
    }

    private func info(_ run: FlowRun, name: String) -> TaskRunInfo {
        let known = run.automationName ?? ""
        return TaskRunInfo(
            name: known.isEmpty ? name : known, state: run.state,
            at: libraryParseDate(run.endedAt ?? run.startedAt ?? run.createdAt),
            message: run.needsYou?.message ?? run.waiting?.message ?? run.error?.message,
            needsApproval: run.needsYou?.reason == "approval")
    }

    func stopTask(id: String) async throws -> Bool {
        let (source, ref) = try split(id)
        do {
            switch source {
            case "flow":
                let going = try await flows.runs(of: ref, .computer).filter { !$0.isFinal }
                for run in going { _ = try await flows.stop(run.id) }
                if going.isEmpty, try await runs(of: ref).contains(where: { !$0.isFinal }) {
                    throw TaskIntentFailure.refused("It is running on another computer. Switch to that one in Allternit to stop it.")
                }
                return !going.isEmpty
            case "routine":
                let live = try await AutomationClient.shared.live(id: ref)
                guard live.running, let runId = live.runId else { return false }
                try await AutomationClient.shared.cancelRun(routineId: ref, runId: runId)
                return true
            default:
                guard let run = try await AutomationClient.shared.listLoopRuns(id: ref).first(where: { $0.status == "running" }) else { return false }
                try await AutomationClient.shared.cancelLoopRun(loopId: ref, runId: run.id)
                return true
            }
        } catch FlowFailure.lostAnswer {
            throw TaskIntentFailure.refused("Your computer didn't answer. Check the task in Allternit.")
        } catch {
            throw plain(error, name: "That task")
        }
    }

    func lastTaskRun(id: String, name: String) async throws -> TaskRunInfo? {
        let (source, ref) = try split(id)
        do {
            if source == "flow" { return try await runs(of: ref).first.map { info($0, name: name) } }
            guard let item = try await flows.items().first(where: { $0.id == id }) else { throw TaskIntentFailure.gone }
            guard let last = item.lastRun, let state = last.state else { return nil }
            return TaskRunInfo(name: item.name, state: state, at: libraryParseDate(last.at))
        } catch FlowFailure.lostAnswer(let message) {
            throw TaskIntentFailure.refused(message)
        } catch {
            throw plain(error, name: name)
        }
    }

    /// One bot step on a schedule or by hand is kept as a routine (contract section 8).
    func createTask(name: String, instructions: String, botId: String, cron: String?) async throws -> RoutineInfo {
        let made = try await AutomationClient.shared.createRoutine(CreateAutomationRoutineRequest(
            name: name, description: nil, agentId: botId,
            scheduleType: cron == nil ? "manual" : "cron", scheduleExpression: cron ?? "",
            timezone: TimeZone.current.identifier, executionDomain: "local",
            config: ["jobType": "agent", "prompt": instructions]))
        AllternitShortcuts.updateAppShortcutParameters()
        return RoutineInfo(id: made.id, name: made.name, state: made.status, schedule: cron)
    }
}
