import AppIntents
import Foundation

// Automation Tasks in Shortcuts and Siri (step I2): "Run a Task or Workflow",
// and what the stop, last result and create actions need for tasks. Contract:
// docs/contracts/CONTRACT-automation-tasks.md sections 2.2, 4 and 10.
//
// An iPhone automation (alarm, arrive, Focus, NFC…) starts a task with this
// same action. Nothing here can answer an approval: a run that needs a yes
// says so, and the person answers in Allternit.

// MARK: - Value types (no app types)

/// One row of the person's list. `id` is the list's own id: `flow:…`,
/// `routine:…` or `loop:…`. Goals are not here, they don't run.
struct TaskInfo: Sendable, Equatable, Hashable {
    var id: String
    var name: String
    /// `task` or `workflow`.
    var kind: String = "task"
    /// `off`, `on`, `running`, `waiting`, `needs_you`, `done`; empty when not known.
    var status: String = ""

    static func isId(_ id: String) -> Bool {
        ["flow:", "routine:", "loop:"].contains { id.hasPrefix($0) && id.count > $0.count }
    }
}

/// A run as it was last seen. `state` is a run state of the contract (4.1).
struct TaskRunInfo: Sendable, Equatable {
    var name: String
    var state: String
    var at: Date?
    /// The server's own sentence: what it needs, waits for or failed on.
    var message: String?
    var needsApproval = false
}

enum TaskStart: Sendable, Equatable {
    case started(TaskRunInfo, textUnused: Bool)
    case alreadyRunning(name: String)
}

/// Answers the generic gate has no words for.
enum TaskIntentFailure: Error, Sendable, Equatable, LocalizedError, CustomLocalizedStringResourceConvertible {
    case off(String)
    case gone
    case textTooLong
    /// The answer was lost twice, so it may have started.
    case unknown(String)
    /// The server's sentence, shown as is.
    case refused(String)

    var dialog: String {
        switch self {
        case .off(let name): return "\(name) is turned off. Turn it on in Allternit, then run it again."
        case .gone: return "That task isn't there any more. Pick another one in Shortcuts."
        case .textTooLong: return "That text is too long. A task takes up to 2,000 characters."
        case .unknown(let name): return "Your computer didn't answer, so \(name) may have started. Check it in Allternit before you run it again."
        case .refused(let message): return message
        }
    }

    var errorDescription: String? { dialog }
    var localizedStringResource: LocalizedStringResource { LocalizedStringResource(stringLiteral: dialog) }
}

/// Implemented by the app (App/AllternitShortcuts.swift) and reached through
/// `IntentServiceRegistry.current`, like `BarIntentServicing`.
protocol TaskIntentServicing: Sendable {
    func listTasks() async throws -> [TaskInfo]
    func isTaskRunning(id: String) async throws -> Bool
    /// `key` belongs to one press of the action: the same key never starts a second run.
    func startTask(id: String, name: String, text: String?, key: String) async throws -> TaskStart
    /// Stops what is running now; false when nothing was.
    func stopTask(id: String) async throws -> Bool
    /// nil when it has not run yet.
    func lastTaskRun(id: String, name: String) async throws -> TaskRunInfo?
    /// `cron` nil: it runs only when somebody starts it.
    func createTask(name: String, instructions: String, botId: String, cron: String?) async throws -> RoutineInfo
}

/// Runs `body` behind the gate. A `TaskIntentFailure` is carried out as a
/// value, because the gate turns other errors into an `IntentFailure`.
enum TaskIntentRun {
    static func run<T: Sendable>(
        needsComputer: Bool = true,
        _ body: @escaping @Sendable (any TaskIntentServicing) async throws -> T
    ) async throws -> T {
        let result: Result<T, TaskIntentFailure> = try await IntentGate.run(needsComputer: needsComputer) { svc in
            guard let tasks = svc as? any TaskIntentServicing else { throw IntentFailure.appRequired }
            do { return .success(try await body(tasks)) } catch let failure as TaskIntentFailure { return .failure(failure) }
        }
        return try result.get()
    }
}

// MARK: - Wording

enum TaskWording {
    static let maxText = 2000

    static func subtitle(_ task: TaskInfo) -> String {
        let kind = task.kind == "workflow" ? "Workflow" : "Task"
        switch task.status {
        case "off": return "\(kind), off"
        case "running": return "\(kind), running"
        case "needs_you": return "\(kind), needs you"
        default: return kind
        }
    }

    static func alreadyRunning(_ name: String) -> String {
        "\(name) is already running, so it was not started again."
    }

    static func start(_ start: TaskStart) -> String {
        switch start {
        case .alreadyRunning(let name):
            return alreadyRunning(name)
        case .started(let run, let textUnused):
            return started(run) + (textUnused ? " It doesn't take text, so yours was not used." : "")
        }
    }

    private static func started(_ run: TaskRunInfo) -> String {
        switch run.state {
        case "needs_you":
            return run.needsApproval
                ? "\(run.name) started and needs your yes. Open Allternit to review it."
                : "\(run.name) started and needs you.\(detail(run)) Open Allternit to continue."
        case "waiting": return "\(run.name) started and is waiting.\(detail(run))"
        case "done": return "\(run.name) is done."
        case "failed", "out_of_tries": return "\(run.name) started but didn't finish.\(detail(run))"
        case "stopped": return "\(run.name) started and was stopped."
        default: return "Started \(run.name)."
        }
    }

    static func last(_ run: TaskRunInfo?, name: String) -> String {
        guard let run else { return "\(name) has not run yet." }
        let when = run.at.map { ", \(StatusFormat.age(of: $0))" } ?? ""
        switch run.state {
        case "queued", "running": return "\(run.name) is running now."
        case "waiting": return "\(run.name) is waiting.\(detail(run))"
        case "needs_you":
            return run.needsApproval
                ? "\(run.name) needs your yes. Open Allternit to review it."
                : "\(run.name) needs you.\(detail(run)) Open Allternit to continue."
        case "done": return "\(run.name): done\(when)."
        case "failed": return "\(run.name): failed\(when).\(detail(run))"
        case "out_of_tries": return "\(run.name): used up its tries\(when).\(detail(run))"
        case "stopped": return "\(run.name): stopped\(when)."
        default: return "\(run.name): \(run.state.replacingOccurrences(of: "_", with: " "))\(when)."
        }
    }

    private static func detail(_ run: TaskRunInfo) -> String {
        guard let text = run.message?.trimmingCharacters(in: .whitespacesAndNewlines), let end = text.last else { return "" }
        return " \(text)" + (".!?…".contains(end) ? "" : ".")
    }
}

// MARK: - Run a task or workflow

struct RunTaskIntent: AppIntent {
    static let title: LocalizedStringResource = "Run a Task or Workflow"
    static let description = IntentDescription(
        "Starts one of your Automation Tasks now, with text if you add some. Use it in a personal automation to start a task when an alarm stops, you arrive somewhere or a Focus turns on. When the task needs your yes, you answer in Allternit.",
        categoryName: "Automation Tasks",
        resultValueName: "Result")

    @Parameter(title: "Task or workflow")
    var task: TaskEntity
    @Parameter(title: "Text", description: "Given to the task when it starts. Leave empty if it needs none.")
    var text: String?

    static var parameterSummary: some ParameterSummary {
        Summary("Run \(\.$task)") {
            \.$text
        }
    }

    init() {}

    func perform() async throws -> some IntentResult & ReturnsValue<String> & ProvidesDialog {
        let id = task.id, name = task.name
        // One key for this press. The wake and retry below send it again, so
        // they get the same run back instead of a second one.
        let key = "shortcuts-\(UUID().uuidString.lowercased())"
        let trimmed = text?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let words: String? = trimmed.isEmpty ? nil : trimmed
        guard trimmed.unicodeScalars.count <= TaskWording.maxText else { throw TaskIntentFailure.textTooLong }

        // With its own text a start is new work (one per message, say), so it
        // runs beside one that is still going. Without, a second one adds nothing.
        if words == nil {
            let running = try await TaskIntentRun.run { svc in try await svc.isTaskRunning(id: id) }
            if running {
                let said = TaskWording.alreadyRunning(name)
                return .result(value: said, dialog: IntentSpeech.dialog(said))
            }
        }
        let start = try await TaskIntentRun.run { svc in
            try await svc.startTask(id: id, name: name, text: words, key: key)
        }
        let said = TaskWording.start(start)
        return .result(value: said, dialog: IntentSpeech.dialog(said))
    }
}
